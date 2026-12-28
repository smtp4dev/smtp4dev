using System;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Text.Json.Nodes;
using System.Threading.Tasks;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E.Access
{
    /// <summary>
    /// When the users setting is locked, nobody may read the passwords.
    /// </summary>
    [Collection("E2E")]
    public class E2ETests_LockedUsers : E2ETests
    {
        public E2ETests_LockedUsers(ITestOutputHelper output) : base(output)
        {
        }

        public enum LockedBy
        {
            CommandLine,
            EnvironmentVariable,
            AllSettingsLocked
        }

        [Theory]
        [InlineData(LockedBy.CommandLine)]
        [InlineData(LockedBy.EnvironmentVariable)]
        [InlineData(LockedBy.AllSettingsLocked)]
        public void LockedUsers_PasswordsAreNotReturned(LockedBy lockedBy)
        {
            var options = new E2ETestOptions();
            options.EnvironmentVariables["ServerOptions__WebAuthenticationRequired"] = "true";

            if (lockedBy == LockedBy.CommandLine)
            {
                options.Arguments.Add("--user=boss=secret-boss");
            }
            else
            {
                options.EnvironmentVariables["ServerOptions__Users__0__Username"] = "boss";
                options.EnvironmentVariables["ServerOptions__Users__0__Password"] = "secret-boss";
            }

            if (lockedBy == LockedBy.AllSettingsLocked)
            {
                options.Arguments.Add("--locksettings");
            }

            RunE2ETest(context => Check(context, lockedBy).GetAwaiter().GetResult(), options);
        }

        // Nothing here may get a save accepted: it would be written to the real user settings file.
        // Saving is covered by ServerControllerTests and E2ETests_WebUI_LockedUsers.
        private static async Task Check(E2ETestContext context, LockedBy lockedBy)
        {
            using var client = new HttpClient { BaseAddress = context.BaseUrl };
            client.DefaultRequestHeaders.Add("Authorization",
                "Basic " + Convert.ToBase64String(Encoding.UTF8.GetBytes("boss:secret-boss")));

            string body = await client.GetStringAsync("/api/Server");
            Assert.DoesNotContain("secret-", body);

            JsonObject server = JsonNode.Parse(body).AsObject();
            Assert.NotNull(server["lockedSettings"]["users"]);
            Assert.Equal("boss", (string)server["users"][0]["username"]);

            if (lockedBy == LockedBy.AllSettingsLocked)
            {
                using var content = new StringContent(server.ToJsonString(), Encoding.UTF8, "application/json");
                using HttpResponseMessage response = await client.PostAsync("/api/Server", content);
                Assert.Equal(HttpStatusCode.Unauthorized, response.StatusCode);
            }
        }
    }
}
