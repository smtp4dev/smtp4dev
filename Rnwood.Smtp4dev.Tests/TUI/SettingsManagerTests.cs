using System;
using System.IO;
using System.Threading.Tasks;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Options;
using NSubstitute;
using Rnwood.Smtp4dev.Server.Settings;
using Rnwood.Smtp4dev.Tests.TestHelpers;
using Rnwood.Smtp4dev.TUI;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.TUI
{
    public class SettingsManagerTests
    {
        [Fact]
        public async Task NoUserSettings_NothingIsWritten()
        {
            using var dataDir = new TempDirectory();
            var host = Substitute.For<IHost>();
            host.Services.Returns(new ServiceCollection()
                .AddSingleton<IOptionsMonitor<ServerOptions>>(new TestOptionsMonitor<ServerOptions>(new ServerOptions()))
                .AddSingleton<IOptionsMonitor<RelayOptions>>(new TestOptionsMonitor<RelayOptions>(new RelayOptions()))
                .AddSingleton(new CommandLineOptions { NoUserSettings = true })
                .BuildServiceProvider());

            var manager = new SettingsManager(host, dataDir.Path);

            await Assert.ThrowsAsync<InvalidOperationException>(() => manager.SaveSettings(new ServerOptions(), new RelayOptions()));
            Assert.Empty(Directory.GetFileSystemEntries(dataDir.Path));
        }
    }
}
