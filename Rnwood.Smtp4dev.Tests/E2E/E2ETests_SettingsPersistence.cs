using System.IO;
using System.Net;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;
using System.Text;
using System.Text.Json.Nodes;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E
{
    [Collection("E2E")]
    public class E2ETests_SettingsPersistence : E2ETests
    {
        public E2ETests_SettingsPersistence(ITestOutputHelper output) : base(output)
        {
        }

        [SkipInDockerTheory]
        [InlineData(false)]
        [InlineData(true)]
        public void BaseAppDataPath_SavedSettingsAreLoadedOnRestart(bool relativePath)
        {
            using var dataDir = new TempDirectory();
            string argument = relativePath
                // Relative to the directory the server is started in
                ? Path.GetRelativePath(Path.GetFullPath("../../../../Rnwood.Smtp4dev"), dataDir.Path)
                : dataDir.Path;

            RunE2ETest(context =>
            {
                using var client = new HttpClient { BaseAddress = context.BaseUrl };
                JsonObject server = GetServer(client);
                Assert.True((bool)server["settingsAreEditable"]);
                server["numberOfMessagesToKeep"] = 1234;

                Assert.Equal(HttpStatusCode.OK, Save(client, server));
            }, new E2ETestOptions { BaseAppDataPath = argument });

            Assert.Contains("1234", File.ReadAllText(Path.Combine(dataDir.Path, "appsettings.json")));

            RunE2ETest(context =>
            {
                using var client = new HttpClient { BaseAddress = context.BaseUrl };
                Assert.Equal(1234, (int)GetServer(client)["numberOfMessagesToKeep"]);
            }, new E2ETestOptions { BaseAppDataPath = argument });
        }

        // The server is given a folder on this machine, which a container does not have
        [SkipInDockerFact]
        public void NoUserSettings_SettingsCannotBeSaved()
        {
            using var dataDir = new TempDirectory();

            RunE2ETest(context =>
            {
                using var client = new HttpClient { BaseAddress = context.BaseUrl };
                JsonObject server = GetServer(client);
                Assert.False((bool)server["settingsAreEditable"]);
                server["numberOfMessagesToKeep"] = 1234;

                Assert.Equal(HttpStatusCode.Unauthorized, Save(client, server));
            }, new E2ETestOptions { Arguments = { $"--baseappdatapath={dataDir.Path}" } });

            Assert.False(File.Exists(Path.Combine(dataDir.Path, "appsettings.json")));
        }

        [Fact]
        public void SettingsStayEditableWhenRequestedConcurrently()
        {
            using var dataDir = new TempDirectory();

            RunE2ETest(context =>
            {
                using var client = new HttpClient { BaseAddress = context.BaseUrl };
                // The settings file must exist for it to be checked
                Assert.Equal(HttpStatusCode.OK, Save(client, GetServer(client)));

                int notEditable = 0;
                Parallel.For(0, 4000, new ParallelOptions { MaxDegreeOfParallelism = 4 }, _ =>
                {
                    if (!(bool)GetServer(client)["settingsAreEditable"])
                    {
                        Interlocked.Increment(ref notEditable);
                    }
                });

                Assert.Equal(0, notEditable);
            }, new E2ETestOptions { BaseAppDataPath = dataDir.Path });
        }

        private static JsonObject GetServer(HttpClient client) =>
            JsonNode.Parse(client.GetStringAsync("/api/Server").GetAwaiter().GetResult()).AsObject();

        private static HttpStatusCode Save(HttpClient client, JsonObject server)
        {
            using var content = new StringContent(server.ToJsonString(), Encoding.UTF8, "application/json");
            using HttpResponseMessage response = client.PostAsync("/api/Server", content).GetAwaiter().GetResult();
            return response.StatusCode;
        }
    }
}
