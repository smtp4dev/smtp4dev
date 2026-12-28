using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Mvc;
using Microsoft.Extensions.Options;
using NSubstitute;
using Rnwood.Smtp4dev.Controllers;
using Rnwood.Smtp4dev.Server;
using Rnwood.Smtp4dev.Server.Settings;
using Rnwood.Smtp4dev.Service;
using Xunit;
using AwesomeAssertions;
using CommandLiners;

namespace Rnwood.Smtp4dev.Tests.Controllers
{
    public class ServerControllerTests
    {
        [Fact]
        public void GetServer_WhenSettingsAreLocked_OmitsRelayPassword()
        {
            var serverOptions = Substitute.For<IOptionsMonitor<ServerOptions>>();
            serverOptions.CurrentValue.Returns(new ServerOptions());
            var relayOptions = Substitute.For<IOptionsMonitor<RelayOptions>>();
            relayOptions.CurrentValue.Returns(new RelayOptions { Password = "secret" });
            var desktopOptions = Substitute.For<IOptionsMonitor<DesktopOptions>>();
            desktopOptions.CurrentValue.Returns(new DesktopOptions());
            var hostingEnvironmentHelper = Substitute.For<IHostingEnvironmentHelper>();
            hostingEnvironmentHelper.SettingsAreEditable.Returns(false);

            var controller = new ServerController(
                Substitute.For<ISmtp4devServer>(),
                null,
                null,
                serverOptions,
                relayOptions,
                desktopOptions,
                null,
                new CommandLineOptions(),
                hostingEnvironmentHelper)
            {
                ControllerContext = new ControllerContext
                {
                    HttpContext = new DefaultHttpContext()
                }
            };

            var result = controller.GetServer();
            using JsonDocument json = JsonDocument.Parse(
                JsonSerializer.Serialize(result, new JsonSerializerOptions(JsonSerializerDefaults.Web)));

            Assert.Null(result.RelayPassword);
            Assert.False(json.RootElement.TryGetProperty("relayPassword", out _));
        }

        [Fact]
        public void UpdateRelayPasswordSetting_WhenLocked_PreservesEditablePassword()
        {
            var editableSettings = new RelayOptionsSource { Password = "stored-password" };
            var serverUpdate = new Rnwood.Smtp4dev.ApiModel.Server { RelayPassword = null };

            ServerController.UpdateRelayPasswordSetting(
                editableSettings,
                serverUpdate,
                new RelayOptionsSource(),
                isLocked: true);

            Assert.Equal("stored-password", editableSettings.Password);
        }

        [Fact]
        public void GetServer_WhenUsersAreNotLocked_ReturnsUserPasswords()
        {
            using var context = new UsersTestContext(lockUsers: false);

            Assert.Equal("secret", context.Controller.GetServer().Users.Single().Password);
        }

        [Fact]
        public void UpdateServer_WhenUsersAreLocked_KeepsSavedUsersAndPasswords()
        {
            using var context = new UsersTestContext(lockUsers: true);
            var update = context.Controller.GetServer();
            Assert.Null(update.Users.Single().Password);
            update.NumberOfMessagesToKeep = 42;

            Assert.IsType<OkResult>(context.Controller.UpdateServer(update));

            string saved = File.ReadAllText(context.SettingsPath);
            using JsonDocument json = JsonDocument.Parse(saved);
            JsonElement user = json.RootElement.GetProperty("ServerOptions").GetProperty("Users")[0];
            Assert.Equal("saved", user.GetProperty("Username").GetString());
            Assert.Equal("saved-password", user.GetProperty("Password").GetString());
            // Reading the settings must not clear the passwords in use
            Assert.Equal("secret", context.ServerOptions.Users.Single().Password);
        }

        [Theory]
        [InlineData(null, "boss", false, true)]
        [InlineData("", "boss", false, true)]
        [InlineData("secret", "boss", false, true)]
        [InlineData("other", "boss", false, false)]
        [InlineData(null, "other", false, false)]
        [InlineData(null, "boss", true, false)]
        public void UpdateServer_WhenUsersAreLocked_RejectsChanges(string password, string username, bool isAdmin, bool accepted)
        {
            using var context = new UsersTestContext(lockUsers: true);
            var update = context.Controller.GetServer();
            update.Users = [update.Users.Single() with { Username = username, Password = password, IsAdmin = isAdmin }];

            ActionResult result = context.Controller.UpdateServer(update);

            Assert.IsType(accepted ? typeof(OkResult) : typeof(UnauthorizedObjectResult), result);
        }

        private sealed class UsersTestContext : IDisposable
        {
            private readonly string directory = Directory.CreateTempSubdirectory("smtp4dev-settings").FullName;

            public UsersTestContext(bool lockUsers)
            {
                SettingsPath = Path.Join(directory, "appsettings.json");
                File.WriteAllText(SettingsPath,
                    """{ "ServerOptions": { "Users": [ { "Username": "saved", "Password": "saved-password" } ] } }""");
                string defaultsPath = Path.Join(directory, "defaults.json");
                File.WriteAllText(defaultsPath, """{ "ServerOptions": {}, "RelayOptions": {} }""");

                ServerOptions = new ServerOptions
                {
                    Users = [new UserOptions { Username = "boss", Password = "secret" }],
                    Mailboxes = [],
                    Pop3TlsMode = TlsMode.None,
                    SmtpEnabledAuthTypesWhenNotSecureConnection = "",
                    SmtpEnabledAuthTypesWhenSecureConnection = ""
                };
                var serverOptions = Substitute.For<IOptionsMonitor<ServerOptions>>();
                serverOptions.CurrentValue.Returns(ServerOptions);
                var relayOptions = Substitute.For<IOptionsMonitor<RelayOptions>>();
                relayOptions.CurrentValue.Returns(new RelayOptions());
                var desktopOptions = Substitute.For<IOptionsMonitor<DesktopOptions>>();
                desktopOptions.CurrentValue.Returns(new DesktopOptions());
                var environment = Substitute.For<IHostingEnvironmentHelper>();
                environment.SettingsAreEditable.Returns(true);
                environment.GetEditableSettingsFilePath().Returns(SettingsPath);
                environment.GetDefaultSettingsFilePath().Returns(defaultsPath);

                var commandLine = CommandLineParser.TryParseCommandLine(
                    lockUsers ? new[] { "--user=boss=secret" } : Array.Empty<string>(), false);

                Controller = new ServerController(
                    Substitute.For<ISmtp4devServer>(),
                    new ImapServer(serverOptions, null, null),
                    new Rnwood.Smtp4dev.Server.Pop3.Pop3Server(serverOptions, null, null),
                    serverOptions,
                    relayOptions,
                    desktopOptions,
                    commandLine,
                    new CommandLineOptions(),
                    environment)
                {
                    ControllerContext = new ControllerContext { HttpContext = new DefaultHttpContext() }
                };
            }

            public ServerController Controller { get; }

            public ServerOptions ServerOptions { get; }

            public string SettingsPath { get; }

            public void Dispose() => Directory.Delete(directory, true);
        }

        // TODO: Add tests for hostname preservation logic when mocking infrastructure is improved
        // The fix in ServerController.cs line 256 removes the problematic condition that caused
        // hostname to be reset when saving from other tabs.
        //
        // The fix changed this line:
        // FROM: newSettings.HostName = serverUpdate.HostName != defaultSettingsFile.ServerOptions.HostName && serverUpdate.HostName != currentSettings.HostName ? serverUpdate.HostName : null;
        // TO:   newSettings.HostName = serverUpdate.HostName != defaultSettingsFile.ServerOptions.HostName ? serverUpdate.HostName : null;
        //
        // This ensures that hostname is preserved when it differs from the default, regardless of whether
        // it matches the current settings (which it should when the frontend sends the unchanged value).
    }
}