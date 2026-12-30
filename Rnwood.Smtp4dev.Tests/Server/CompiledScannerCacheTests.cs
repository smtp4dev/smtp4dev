using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using Microsoft.Extensions.Logging;
using Rnwood.Smtp4dev.Server;
using Wasmtime;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.Server
{
    public sealed class CompiledScannerCacheTests : IDisposable
    {
        private readonly string folder = Directory.CreateTempSubdirectory("smtp4dev-cache-test-").FullName;
        private readonly string wasm;

        public CompiledScannerCacheTests()
        {
            wasm = Path.Combine(folder, "module.wasm");
            WriteModule(42);
        }

        private string Cache => Path.Combine(folder, "cache");

        [Fact]
        public void TheSecondLoadComesFromTheCache()
        {
            AssertLogged(Load(Cache), "Compiled scanner", "cached it in");
            AssertLogged(Load(Cache), "Loaded scanner from");
        }

        [Fact]
        public void ADamagedEntryIsCompiledAgainAndReplaced()
        {
            Load(Cache);
            string entry = Assert.Single(Entries());
            File.WriteAllText(entry, "not compiled code");

            AssertLogged(Load(Cache), "Compiled scanner", "cached it in");
            AssertLogged(Load(Cache), "Loaded scanner from");
        }

        [Fact]
        public void OtherEngineSettingsDoNotReuseAnEntry()
        {
            Load(Cache);

            AssertLogged(Load(Cache, () => new Config().WithFuelConsumption(true)), "Compiled scanner", "cached it in");
            Assert.Equal(2, Entries().Count);
        }

        [Fact]
        public void AnotherVersionOfTheModuleDoesNotReuseAnEntry()
        {
            Load(Cache);
            string first = Assert.Single(Directory.GetDirectories(Cache));
            WriteModule(43);

            AssertLogged(Load(Cache), "Compiled scanner", "cached it in");

            // The old one is only removed once it has not been used for a while
            Assert.True(Directory.Exists(first));
            Directory.SetLastWriteTimeUtc(first, DateTime.UtcNow.AddDays(-31));
            Load(Cache);
            Assert.False(Directory.Exists(first));
        }

        [Fact]
        public void AnUnusableFolderOnlyMeansNoCachingAndIsLoggedOnce()
        {
            // Nobody can create a folder where the parent is a file
            string unusable = Path.Combine(wasm, "cache");

            var messages = Load(unusable);
            AssertLogged(messages, "Not caching the compiled scanner");
            AssertLogged(messages, "Compiled scanner");

            messages = Load(unusable);
            Assert.DoesNotContain(messages, m => m.StartsWith("Not caching", StringComparison.Ordinal));
            AssertLogged(messages, "Compiled scanner");
        }

        [Fact]
        public void AFailedWriteStillCompiles()
        {
            // Find the name of the module's folder using another cache. Changing a cache which has been
            // used would race with Wasmtime tidying it up.
            string elsewhere = Path.Combine(folder, "elsewhere");
            Load(elsewhere);
            string name = Path.GetFileName(Assert.Single(Directory.GetDirectories(elsewhere)));
            // Stands in for a read-only or full disk: a file is where the entries' folder should be
            Directory.CreateDirectory(Path.Combine(Cache, name));
            File.WriteAllText(Path.Combine(Cache, name, "modules"), "");

            AssertLogged(Load(Cache), "Compiled scanner", "could not be saved");
        }

        [Fact]
        public void AnAbandonedTemporaryFileDoesNotBlockCaching()
        {
            Load(Cache);
            string entry = Assert.Single(Entries());
            string abandoned = entry + ".wip-atomic-write-mod";
            File.Move(entry, abandoned);
            File.SetLastWriteTimeUtc(abandoned, DateTime.UtcNow.AddHours(-1));

            AssertLogged(Load(Cache), "Compiled scanner", "cached it in");
            AssertLogged(Load(Cache), "Loaded scanner from");
        }

        [SkippableFact]
        public void OnUnixTheFolderIsPrivateAndASharedOneIsRefused()
        {
            Skip.If(OperatingSystem.IsWindows());
#pragma warning disable CA1416
            Load(Cache);
            Assert.Equal(UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute,
                File.GetUnixFileMode(Cache));

            File.SetUnixFileMode(Cache, (UnixFileMode)0b111_111_111);

            var messages = Load(Cache);
            AssertLogged(messages, "Not caching the compiled scanner", "other users could change");
            AssertLogged(messages, "Compiled scanner");

            // A folder above it which anyone could change is just as bad
            File.SetUnixFileMode(Cache, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
            File.SetUnixFileMode(folder, (UnixFileMode)0b111_111_111);
            AssertLogged(Load(Path.Combine(folder, "other")), "Not caching the compiled scanner", "other users could change");
#pragma warning restore CA1416
        }

        [Fact]
        public void TheOverrideIsNotTheFolderItselfSoThatV4CanUseThat()
        {
            string shared = Path.Combine(folder, "shared");

            string root = CompiledScannerCache.GetRootDirectory(
                name => name == CompiledScannerCache.DirectoryVariable ? shared + Path.DirectorySeparatorChar : null);

            Assert.Equal(shared + "-v3", root);
        }

        [Fact]
        public void TheDefaultFolderIsInTheUsersOwnCache()
        {
            var variables = new Dictionary<string, string>
            {
                ["LOCALAPPDATA"] = Path.Combine(folder, "local"),
                ["HOME"] = Path.Combine(folder, "home"),
                // Relative paths are ignored
                [CompiledScannerCache.DirectoryVariable] = "relative",
            };

            string root = CompiledScannerCache.GetRootDirectory(name => variables.GetValueOrDefault(name));

            string expected = OperatingSystem.IsWindows() ? Path.Combine(folder, "local")
                : OperatingSystem.IsMacOS() ? Path.Combine(folder, "home", "Library", "Caches")
                : Path.Combine(folder, "home", ".cache");
            Assert.Equal(Path.Combine(expected, "smtp4dev", "wasm-cache-v3"), root);
            Assert.Null(CompiledScannerCache.GetRootDirectory(_ => null));
        }

        private void WriteModule(int answer) => File.WriteAllBytes(wasm,
            Module.ConvertText($"(module (func (export \"answer\") (result i32) i32.const {answer}))"));

        /// <summary>
        /// Loads the module, returning what was logged about it.
        /// </summary>
        private List<string> Load(string cache, Func<Config> createConfig = null)
        {
            var logger = new ListLogger();
            var (engine, module) = CompiledScannerCache.Load(wasm, "scanner", "scanner",
                createConfig ?? (() => new Config()), logger, cache);
            module.Dispose();
            engine.Dispose();
            return logger.Messages;
        }

        private List<string> Entries() => Directory.GetFiles(Cache, "*", SearchOption.AllDirectories)
            .Where(f => Path.GetExtension(f).Length == 0 && f.Contains("modules", StringComparison.Ordinal))
            .ToList();

        private static void AssertLogged(List<string> messages, string start, string containing = "")
        {
            Assert.Contains(messages, m => m.StartsWith(start, StringComparison.Ordinal)
                && m.Contains(containing, StringComparison.Ordinal));
        }

        public void Dispose()
        {
            try
            {
                if (!OperatingSystem.IsWindows())
                {
                    File.SetUnixFileMode(folder, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
                }

                Directory.Delete(folder, recursive: true);
            }
            catch (Exception ex) when (ex is IOException || ex is UnauthorizedAccessException)
            {
                // Wasmtime may still be updating its statistics
            }
        }

        private sealed class ListLogger : ILogger
        {
            public List<string> Messages { get; } = new List<string>();

            public IDisposable BeginScope<TState>(TState state) where TState : notnull => null;

            public bool IsEnabled(LogLevel logLevel) => true;

            public void Log<TState>(LogLevel logLevel, EventId eventId, TState state, Exception exception,
                Func<TState, Exception, string> formatter) => Messages.Add(formatter(state, exception));
        }
    }
}
