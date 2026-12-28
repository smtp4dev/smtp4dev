using System.Text.Json;
using System.Threading.Tasks;
using Microsoft.Playwright;
using Rnwood.Smtp4dev.Tests.E2E.WebUI.PageModel;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E.WebUI
{
    [Collection("E2ETests")]
    public class E2ETests_WebUI_LockedUsers : E2ETestsWebUIBase
    {
        public E2ETests_WebUI_LockedUsers(ITestOutputHelper output) : base(output)
        {
        }

        [Fact]
        public void SettingsWithLockedUsers_CanBeSaved()
        {
            using var dataDir = new TempDirectory();
            var options = new UITestOptions { BaseAppDataPath = dataDir.Path };
            options.EnvironmentVariables["ServerOptions__Users__0__Username"] = "boss";
            options.EnvironmentVariables["ServerOptions__Users__0__Password"] = "secret-boss";

            RunUITestAsync(nameof(SettingsWithLockedUsers_CanBeSaved), async (page, baseUrl, _) =>
            {
                // Answer the save here to inspect what the page posts.
                // ServerControllerTests covers that the server accepts users without passwords.
                string posted = null;
                await page.RouteAsync("**/api/Server", async route =>
                {
                    if (route.Request.Method != "POST")
                    {
                        await route.ContinueAsync();
                        return;
                    }

                    posted = route.Request.PostData;
                    await route.FulfillAsync(new RouteFulfillOptions { Status = 200 });
                });

                await page.GotoAsync(baseUrl.ToString());
                var home = new HomePage(page);
                await home.OpenSettingsAsync();
                ILocator dialog = page.Locator(".el-dialog:visible");
                await dialog.Locator(".el-tabs__item").Filter(new() { HasText = "Users" }).ClickAsync();
                await Assertions.Expect(dialog.GetByPlaceholder("********").Locator("visible=true")).ToBeDisabledAsync();

                await home.SettingsDialog.SaveAsync();
                await dialog.WaitForAsync(new() { State = WaitForSelectorState.Hidden });

                JsonElement user = JsonDocument.Parse(posted).RootElement.GetProperty("users")[0];
                Assert.Equal("boss", user.GetProperty("username").GetString());
                Assert.False(user.TryGetProperty("password", out var password) && password.GetString() != "");
            }, options);
        }
    }
}
