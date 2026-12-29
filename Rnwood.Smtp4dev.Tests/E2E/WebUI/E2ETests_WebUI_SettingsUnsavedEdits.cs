using System;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Text.Json.Nodes;
using System.Threading.Tasks;
using Microsoft.Playwright;
using Rnwood.Smtp4dev.Tests.E2E.WebUI.PageModel;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E.WebUI
{
    [Collection("E2ETests")]
    public class E2ETests_WebUI_SettingsUnsavedEdits : E2ETestsWebUIBase
    {
        public E2ETests_WebUI_SettingsUnsavedEdits(ITestOutputHelper output) : base(output)
        {
        }

        [Fact]
        public void SettingsChangedElsewhere_UnsavedEditsAreKeptAndUneditedFormFollows()
        {
            using var dataDir = new TempDirectory();
            var options = new UITestOptions { BaseAppDataPath = dataDir.Path };

            RunUITestAsync(nameof(SettingsChangedElsewhere_UnsavedEditsAreKeptAndUneditedFormFollows), async (page, baseUrl, _) =>
            {
                await page.RouteAsync("**/api/Server", async route =>
                {
                    if (route.Request.Method != "POST")
                    {
                        await route.ContinueAsync();
                        return;
                    }

                    await route.FulfillAsync(new RouteFulfillOptions { Status = 500, Body = "Save failed" });
                });

                // Saves a setting as another client would, and waits for the page to have loaded it.
                // Waiting for any response is not enough, as an earlier change can still be causing some.
                async Task ChangeElsewhereAsync(int sessions)
                {
                    var loaded = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                    async void OnResponse(object sender, IResponse pageResponse)
                    {
                        if (pageResponse.Request.Method == "GET" && pageResponse.Url.EndsWith("/api/Server")
                            && (int)JsonNode.Parse(await pageResponse.TextAsync())["numberOfSessionsToKeep"] == sessions)
                        {
                            loaded.TrySetResult();
                        }
                    }

                    page.Response += OnResponse;
                    try
                    {
                        using var client = new HttpClient { BaseAddress = baseUrl };
                        JsonObject server = JsonNode.Parse(await client.GetStringAsync("api/Server")).AsObject();
                        server["numberOfSessionsToKeep"] = sessions;

                        using var content = new StringContent(server.ToJsonString(), Encoding.UTF8, "application/json");
                        using HttpResponseMessage response = await client.PostAsync("api/Server", content);
                        Assert.Equal(HttpStatusCode.OK, response.StatusCode);

                        // Docker polls for changes to the settings file, so this can take several seconds
                        await loaded.Task.WaitAsync(TimeSpan.FromSeconds(60));
                    }
                    finally
                    {
                        page.Response -= OnResponse;
                    }

                    // The form is updated after a further request for the client settings
                    await page.WaitForTimeoutAsync(2000);
                }

                await page.GotoAsync(baseUrl.ToString());
                var home = new HomePage(page);
                ILocator dialog = page.Locator(".el-dialog:visible");
                ILocator Input(string label) => dialog.Locator(".el-form-item").Filter(new() { HasText = label }).Locator("input");
                ILocator messagesToKeep = Input("# of Messages to Keep");
                ILocator sessionsToKeep = Input("# of Sessions to Keep");

                // An unedited form follows changes made elsewhere
                await home.OpenSettingsAsync();
                await messagesToKeep.WaitForAsync();
                await ChangeElsewhereAsync(51);
                await Assertions.Expect(sessionsToKeep).ToHaveValueAsync("51");
                await ChangeElsewhereAsync(54);
                await Assertions.Expect(sessionsToKeep).ToHaveValueAsync("54");

                // Unsaved edits are kept
                await messagesToKeep.FillAsync("77");
                await messagesToKeep.PressAsync("Tab");
                await ChangeElsewhereAsync(52);
                await Assertions.Expect(messagesToKeep).ToHaveValueAsync("77");

                // ...including after a save which failed
                await home.SettingsDialog.SaveAsync();
                await dialog.Locator(".el-alert--error").WaitForAsync();
                await ChangeElsewhereAsync(53);
                await Assertions.Expect(messagesToKeep).ToHaveValueAsync("77");

                // Closing the dialog gives up the edits, and it follows changes again
                await dialog.Locator(".el-dialog__headerbtn").ClickAsync();
                await dialog.WaitForAsync(new() { State = WaitForSelectorState.Hidden });
                await ChangeElsewhereAsync(55);
                await home.OpenSettingsAsync();
                await Assertions.Expect(messagesToKeep).ToHaveValueAsync("100");
                await Assertions.Expect(sessionsToKeep).ToHaveValueAsync("55");

                // The settings kept by the browser count as edits too
                await dialog.Locator(".el-tabs__item").Filter(new() { HasText = "User Settings" }).ClickAsync();
                ILocator pageSize = Input("Page size");
                await pageSize.FillAsync("17");
                await pageSize.PressAsync("Tab");
                await ChangeElsewhereAsync(56);
                await Assertions.Expect(pageSize).ToHaveValueAsync("17");
            }, options);
        }
    }
}
