using System;
using System.Collections.Concurrent;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using MailKit.Security;
using Microsoft.AspNetCore.SignalR.Client;
using MimeKit;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E.Access
{
    /// <summary>
    /// An SMTP session log shows the credentials and every recipient, including Bcc, of all its messages,
    /// so only admins may see sessions.
    /// </summary>
    [Collection("E2E")]
    public class E2ETests_UserAccess_Sessions : E2ETests
    {
        public E2ETests_UserAccess_Sessions(ITestOutputHelper output) : base(output)
        {
        }

        private static E2ETestOptions CreateOptions()
        {
            var options = new E2ETestOptions();
            var env = options.EnvironmentVariables;
            env["ServerOptions__WebAuthenticationRequired"] = "true";
            env["ServerOptions__RestrictUsersToOwnMailbox"] = "true";
            env["ServerOptions__Users__0__IsAdmin"] = "true";
            env["ServerOptions__SmtpAllowAnyCredentials"] = "false";
            env["ServerOptions__DeliverMessagesToUsersDefaultMailbox"] = "false";
            string[] names = { "boss", "shop1", "shop2" };
            string[] mailboxes = { "Default", "Shop1", "Shop2" };
            for (int i = 0; i < names.Length; i++)
            {
                env[$"ServerOptions__Users__{i}__Username"] = names[i];
                env[$"ServerOptions__Users__{i}__Password"] = "secret-" + names[i];
                env[$"ServerOptions__Users__{i}__DefaultMailbox"] = mailboxes[i];
            }

            for (int i = 1; i < mailboxes.Length; i++)
            {
                env[$"ServerOptions__Mailboxes__{i - 1}__Name"] = mailboxes[i];
                env[$"ServerOptions__Mailboxes__{i - 1}__Recipients"] = $"*@{names[i]}.example";
            }

            return options;
        }

        private static string Credentials(string user) =>
            "Basic " + Convert.ToBase64String(Encoding.UTF8.GetBytes($"{user}:secret-{user}"));

        private static HttpClient Client(E2ETestContext context, string user)
        {
            var client = new HttpClient { BaseAddress = context.BaseUrl };
            client.DefaultRequestHeaders.Add("Authorization", Credentials(user));
            return client;
        }

        private MailKit.Net.Smtp.SmtpClient ConnectSmtp(E2ETestContext context)
        {
            var smtp = CreateSmtpClientWithLogging();
            smtp.CheckCertificateRevocation = false;
            smtp.ServerCertificateValidationCallback = (_, _, _, _) => true;
            smtp.Connect("localhost", context.SmtpPortNumber, SecureSocketOptions.StartTls);
            return smtp;
        }

        private static MimeMessage Message(string subject, string body, params string[] to)
        {
            var message = new MimeMessage();
            message.From.Add(MailboxAddress.Parse("from@example.com"));
            message.To.AddRange(to.Select(MailboxAddress.Parse));
            message.Subject = subject;
            message.Body = new TextPart("plain") { Text = body };
            return message;
        }

        private static async Task<JsonElement> GetJson(HttpClient client, string url)
        {
            using HttpResponseMessage response = await client.GetAsync(url);
            string body = await response.Content.ReadAsStringAsync();
            Assert.True(response.IsSuccessStatusCode, $"{url}: {response.StatusCode} {body}");
            return JsonDocument.Parse(body).RootElement;
        }

        private static async Task<JsonElement[]> WaitForResults(HttpClient client, string url, int count)
        {
            for (int i = 0; i < 50; i++)
            {
                JsonElement[] results = (await GetJson(client, url)).GetProperty("results").EnumerateArray().ToArray();
                if (results.Length >= count)
                {
                    return results;
                }

                await Task.Delay(200);
            }

            throw new TimeoutException($"Fewer than {count} results from {url}");
        }

        private async Task<(HubConnection, ConcurrentQueue<string>)> Listen(E2ETestContext context, string user)
        {
            var received = new ConcurrentQueue<string>();
            HubConnection hub = new HubConnectionBuilder()
                .WithUrl(new Uri(context.BaseUrl, "/hubs/notifications"), o => o.Headers["Authorization"] = Credentials(user))
                .Build();
            hub.On<string>("messageschanged", _ => received.Enqueue("messageschanged"));
            hub.On<JsonElement>("serverlogreceived", _ => received.Enqueue("serverlogreceived"));
            hub.On("sessionschanged", () => received.Enqueue("sessionschanged"));
            hub.On<Guid>("sessionupdated", _ => received.Enqueue("sessionupdated"));
            await hub.StartAsync();
            return (hub, received);
        }

        [Fact]
        public void Sessions_AreOnlyForAdmins()
        {
            RunE2ETest(context => CheckSessions(context).GetAwaiter().GetResult(), CreateOptions());
        }

        private async Task CheckSessions(E2ETestContext context)
        {
            using HttpClient boss = Client(context, "boss");
            using HttpClient shop1 = Client(context, "shop1");
            (HubConnection bossHub, ConcurrentQueue<string> bossReceived) = await Listen(context, "boss");
            (HubConnection shopHub, ConcurrentQueue<string> shopReceived) = await Listen(context, "shop1");
            await using var disposeBossHub = bossHub;
            await using var disposeShopHub = shopHub;

            // A failed login
            using (var smtp = ConnectSmtp(context))
            {
                Assert.ThrowsAny<AuthenticationException>(() => smtp.Authenticate("shop1", "wrong-password"));
                smtp.Disconnect(true);
            }

            // Several messages in one session without authentication, one of them to three mailboxes
            using (var smtp = ConnectSmtp(context))
            {
                smtp.Send(Message("only shop2", "shop2 body", "a@shop2.example"));
                var shared = Message("shared", "shared body", "a@shop1.example", "a@shop2.example", "a@boss.example");
                shared.Bcc.Add(MailboxAddress.Parse("hidden@shop2.example"));
                smtp.Send(shared);
                smtp.Disconnect(true);
            }

            // Sent by one user, delivered to another
            using (var smtp = ConnectSmtp(context))
            {
                smtp.Authenticate("shop2", "secret-shop2");
                smtp.Send(Message("from shop2 to shop1", "body", "b@shop1.example"));
                smtp.Disconnect(true);
            }

            JsonElement[] messages = await WaitForResults(shop1, "/api/Messages?pageSize=50", 2);
            Assert.Equal(new[] { "from shop2 to shop1", "shared" }, messages.Select(m => m.GetProperty("subject").GetString()).OrderBy(s => s));
            JsonElement[] sessions = await WaitForResults(boss, "/api/Sessions?pageSize=50", 3);

            // Positive control: the logs really show other users' recipients and the credentials
            var logs = new StringBuilder();
            foreach (JsonElement session in sessions)
            {
                string id = session.GetProperty("id").GetString();
                logs.Append(await boss.GetStringAsync($"/api/Sessions/{id}/log"));

                foreach (var (method, url) in new[] { ("GET", $"/api/Sessions/{id}"), ("GET", $"/api/Sessions/{id}/log"), ("DELETE", $"/api/Sessions/{id}") })
                {
                    using var response = await shop1.SendAsync(new HttpRequestMessage(new HttpMethod(method), url));
                    Assert.Equal(HttpStatusCode.Forbidden, response.StatusCode);
                }
            }

            Assert.Contains("hidden@shop2.example", logs.ToString());
            Assert.Contains("AUTH ", logs.ToString());

            foreach (var (method, url) in new[]
            {
                ("GET", "/api/Sessions"), ("DELETE", "/api/Sessions/*"), ("GET", "/api/ServerLog"), ("GET", "/api/ServerLog/entries"),
                ("GET", "/api/ServerLog/sources"), ("GET", "/api/ServerLog/levels"), ("DELETE", "/api/ServerLog")
            })
            {
                using var response = await shop1.SendAsync(new HttpRequestMessage(new HttpMethod(method), url));
                Assert.Equal(HttpStatusCode.Forbidden, response.StatusCode);
            }

            Assert.Equal(sessions.Length, (await GetJson(boss, "/api/Sessions?pageSize=50")).GetProperty("results").GetArrayLength());

            // A user's own copy of a shared message leads to neither the session nor the other copies
            string sharedId = messages.Single(m => m.GetProperty("subject").GetString() == "shared").GetProperty("id").GetString();
            foreach (string part in new[] { "", "/source", "/raw", "/download" })
            {
                string content = await shop1.GetStringAsync($"/api/Messages/{sharedId}{part}");
                Assert.DoesNotContain("shop2 body", content);
                Assert.DoesNotContain("secret-", content);
                Assert.DoesNotContain("sessionId", content, StringComparison.OrdinalIgnoreCase);
            }

            Assert.DoesNotContain("hidden@shop2.example", await shop1.GetStringAsync($"/api/Messages/{sharedId}/raw"));

            // Live notifications
            SpinWait.SpinUntil(() => bossReceived.Contains("sessionschanged") && shopReceived.Contains("messageschanged"), TimeSpan.FromSeconds(10));
            Assert.Contains("sessionschanged", bossReceived);
            Assert.Contains("sessionupdated", bossReceived);
            Assert.Contains("serverlogreceived", bossReceived);
            Assert.NotEmpty(shopReceived);
            Assert.All(shopReceived, n => Assert.Equal("messageschanged", n));
        }
    }
}
