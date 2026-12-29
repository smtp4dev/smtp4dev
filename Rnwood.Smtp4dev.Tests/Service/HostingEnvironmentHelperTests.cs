using System;
using System.IO;
using Microsoft.Extensions.Hosting;
using NSubstitute;
using Rnwood.Smtp4dev.Server.Settings;
using Rnwood.Smtp4dev.Service;
using Rnwood.Smtp4dev.Tests.TestHelpers;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.Service
{
    public class HostingEnvironmentHelperTests
    {
        private static HostingEnvironmentHelper Create(CommandLineOptions options) =>
            new HostingEnvironmentHelper(Substitute.For<IHostEnvironment>(),
                new TestOptionsMonitor<ServerOptions>(new ServerOptions()), options);

        [Fact]
        public void BaseAppDataPath_SettingsAreSavedThere()
        {
            using var dataDir = new TempDirectory();

            var helper = Create(new CommandLineOptions { BaseAppDataPath = dataDir.Path });

            Assert.Equal(Path.Join(dataDir.Path, "appsettings.json"), helper.GetEditableSettingsFilePath());
            Assert.True(helper.SettingsAreEditable);
        }

        [Theory]
        [InlineData(false)]
        [InlineData(true)]
        public void NoUserSettings_SettingsCannotBeSaved(bool withBaseAppDataPath)
        {
            using var dataDir = new TempDirectory();

            var helper = Create(new CommandLineOptions
            {
                NoUserSettings = true,
                BaseAppDataPath = withBaseAppDataPath ? dataDir.Path : null
            });

            Assert.Null(helper.GetEditableSettingsFilePath());
            Assert.False(helper.SettingsAreEditable);
        }

        [Fact]
        public void NoOptions_SettingsAreSavedInUserProfile()
        {
            var helper = Create(new CommandLineOptions());

            Assert.Equal(
                Path.Join(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "smtp4dev", "appsettings.json"),
                helper.GetEditableSettingsFilePath());
        }
    }
}
