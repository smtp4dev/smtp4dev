using System;
using System.Collections.Concurrent;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.AspNetCore.SignalR.Client;
using MimeKit;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E.Access
{
    /// <summary>
    /// RestrictUsersToOwnMailbox is off by default, and then every user can use everything.
    /// IMAP and POP3 are covered by <see cref="E2ETests_UserAccess_MailProtocols"/>.
    /// </summary>
    [Collection("E2E")]
    public class E2ETests_UserAccess_RestrictionOff : E2ETests
    {
        public E2ETests_UserAccess_RestrictionOff(ITestOutputHelper output) : base(output)
        {
        }

        private static E2ETestOptions CreateOptions()
        {
            var options = new E2ETestOptions();
            var env = options.EnvironmentVariables;
            env["ServerOptions__WebAuthenticationRequired"] = "true";
            string[] names = { "boss", "shop1" };
            string[] mailboxes = { "Default", "Shop1" };
            for (int i = 0; i < names.Length; i++)
            {
                env[$"ServerOptions__Users__{i}__Username"] = names[i];
                env[$"ServerOptions__Users__{i}__Password"] = "secret-" + names[i];
                env[$"ServerOptions__Users__{i}__DefaultMailbox"] = mailboxes[i];
            }

            // Being marked, or not, makes no difference while the restriction is off
            env["ServerOptions__Users__0__IsAdmin"] = "true";
            env["ServerOptions__Mailboxes__0__Name"] = "Shop1";
            env["ServerOptions__Mailboxes__0__Recipients"] = "";
            return options;
        }

        private static string Credentials(string user) =>
            "Basic " + Convert.ToBase64String(Encoding.UTF8.GetBytes($"{user}:secret-{user}"));

        private void SendMail(E2ETestContext context, string user)
        {
            var message = new MimeMessage();
            message.From.Add(MailboxAddress.Parse("from@example.com"));
            message.To.Add(MailboxAddress.Parse("to@example.com"));
            message.Subject = "mail of " + user;
            message.Body = new TextPart("plain") { Text = "body" };

            using var smtp = CreateSmtpClientWithLogging();
            smtp.CheckCertificateRevocation = false;
            smtp.ServerCertificateValidationCallback = (_, _, _, _) => true;
            smtp.Connect("localhost", context.SmtpPortNumber, MailKit.Security.SecureSocketOptions.StartTls);
            smtp.Authenticate(user, "secret-" + user);
            smtp.Send(message);
            smtp.Disconnect(true);
        }

        private static async Task<JsonElement> GetJson(HttpClient client, string url)
        {
            using HttpResponseMessage response = await client.GetAsync(url);
            string body = await response.Content.ReadAsStringAsync();
            Assert.True(response.IsSuccessStatusCode, $"{url}: {response.StatusCode} {body}");
            return JsonDocument.Parse(body).RootElement;
        }

        private static async Task<JsonElement> WaitForFirst(HttpClient client, string url)
        {
            for (int i = 0; i < 50; i++)
            {
                JsonElement results = (await GetJson(client, url)).GetProperty("results");
                if (results.GetArrayLength() > 0)
                {
                    return results[0];
                }

                await Task.Delay(200);
            }

            throw new TimeoutException("Nothing at " + url);
        }

        [Fact]
        public void EveryUser_CanUseEverything()
        {
            RunE2ETest(context => Check(context).GetAwaiter().GetResult(), CreateOptions());
        }

        private async Task Check(E2ETestContext context)
        {
            using var shop1 = new HttpClient { BaseAddress = context.BaseUrl };
            shop1.DefaultRequestHeaders.Add("Authorization", Credentials("shop1"));

            var received = new ConcurrentQueue<string>();
            await using HubConnection hub = new HubConnectionBuilder()
                .WithUrl(new Uri(context.BaseUrl, "/hubs/notifications"), o => o.Headers["Authorization"] = Credentials("shop1"))
                .Build();
            hub.On<string>("messageschanged", mailbox => received.Enqueue("messages " + mailbox));
            hub.On<JsonElement>("serverlogreceived", _ => received.Enqueue("log"));
            hub.On("sessionschanged", () => received.Enqueue("sessions"));
            await hub.StartAsync();

            SendMail(context, "boss");
            SendMail(context, "shop1");

            string foreignId = (await WaitForFirst(shop1, "/api/Messages?mailboxName=Default")).GetProperty("id").GetString();
            await WaitForFirst(shop1, "/api/Messages?mailboxName=Shop1");

            // Without a mailbox name it is still the default mailbox
            Assert.Equal("mail of boss", (await WaitForFirst(shop1, "/api/Messages")).GetProperty("subject").GetString());
            Assert.Equal(2, (await GetJson(shop1, "/api/Mailboxes")).GetArrayLength());
            await GetJson(shop1, $"/api/Messages/{foreignId}");

            JsonElement server = await GetJson(shop1, "/api/Server");
            Assert.False(server.GetProperty("restrictUsersToOwnMailbox").GetBoolean());
            Assert.True(server.GetProperty("currentUserIsAdmin").GetBoolean());
            // The users come from environment variables, so are locked and have no passwords even for admins
            Assert.Equal(2, server.GetProperty("users").GetArrayLength());
            Assert.DoesNotContain("secret-", server.GetRawText());

            string sessionId = (await WaitForFirst(shop1, "/api/Sessions")).GetProperty("id").GetString();
            foreach (string url in new[] { $"/api/Sessions/{sessionId}/log", "/api/ServerLog", "/api/ServerLog/entries" })
            {
                using HttpResponseMessage response = await shop1.GetAsync(url);
                Assert.Equal(HttpStatusCode.OK, response.StatusCode);
            }

            using var eml = new StringContent("Subject: imported\r\n\r\nbody\r\n", Encoding.UTF8, "message/rfc822");
            using HttpResponseMessage imported = await shop1.PutAsync("/api/Messages?mailboxName=Default", eml);
            Assert.Equal(HttpStatusCode.OK, imported.StatusCode);

            using HttpResponseMessage deleted = await shop1.DeleteAsync($"/api/Messages/{foreignId}");
            Assert.Equal(HttpStatusCode.OK, deleted.StatusCode);

            SpinWait.SpinUntil(() => new[] { "messages Default", "messages Shop1", "log", "sessions" }.All(received.Contains), TimeSpan.FromSeconds(10));
            Assert.Contains("messages Default", received);
            Assert.Contains("messages Shop1", received);
            Assert.Contains("log", received);
            Assert.Contains("sessions", received);
        }
    }
}
