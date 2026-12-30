using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.Extensions.Logging;
using Wasmtime;

namespace Rnwood.Smtp4dev.Server
{
    /// <summary>
    /// Saves the compiled WebAssembly scanners to disk, so that only the first use after an install or
    /// upgrade pays for compiling them.
    ///
    /// This is Wasmtime's own cache. It keys each entry on the module bytes, engine settings, Wasmtime
    /// version and processor, writes it to a temporary file which it then renames, and compiles again if
    /// an entry cannot be loaded.
    ///
    /// A cache entry is native code which is run as it is found. The folder must therefore be writable by
    /// nobody but the user running smtp4dev. It is never inside the data folder, which may be shared.
    ///
    /// The folder is not the one v4 uses, because Wasmtime removes files it does not expect, and old
    /// entries, from the whole of its folder.
    /// </summary>
    internal static class CompiledScannerCache
    {
        internal const string DirectoryVariable = "SMTP4DEV_WASM_CACHE_DIR";
        private const string Suffix = "-v3";
        private const string SizeLimit = "128Mi";

        // A temporary file older than this was abandoned by a killed process or a full disk
        private static readonly TimeSpan StaleWriteAge = TimeSpan.FromMinutes(10);

        // How long the entries for another version of a scanner are kept after they were last used
        private static readonly TimeSpan OldVersionAge = TimeSpan.FromDays(30);

        private static readonly ConcurrentDictionary<string, bool> Warned = new ConcurrentDictionary<string, bool>();

        /// <summary>
        /// The folder to use, or null if there is none for this user.
        /// </summary>
        internal static string GetRootDirectory(Func<string, string> getVariable = null)
        {
            getVariable ??= Environment.GetEnvironmentVariable;
            string FromVariable(string name)
            {
                string value = getVariable(name);
                return !string.IsNullOrWhiteSpace(value) && Path.IsPathFullyQualified(value) ? value : null;
            }

            string overridden = FromVariable(DirectoryVariable);
            if (overridden != null)
            {
                return Path.TrimEndingDirectorySeparator(overridden) + Suffix;
            }

            string home;
            string basePath;
            if (OperatingSystem.IsWindows())
            {
                home = FromVariable("USERPROFILE");
                basePath = FromVariable("LOCALAPPDATA") ?? (home == null ? null : Path.Combine(home, "AppData", "Local"));
            }
            else if (OperatingSystem.IsMacOS())
            {
                home = FromVariable("HOME");
                basePath = home == null ? null : Path.Combine(home, "Library", "Caches");
            }
            else
            {
                home = FromVariable("HOME");
                basePath = FromVariable("XDG_CACHE_HOME") ?? (home == null ? null : Path.Combine(home, ".cache"));
            }

            return basePath == null ? null : Path.Combine(basePath, "smtp4dev", "wasm-cache" + Suffix);
        }

        /// <summary>
        /// Compiles a module, or loads it from the cache. Problems with the cache are logged and never stop
        /// the module being compiled.
        /// </summary>
        /// <param name="wasmPath">The module.</param>
        /// <param name="id">A short name for the module, used for its folder.</param>
        /// <param name="name">What to call the module in the log.</param>
        /// <param name="createConfig">Creates the engine settings.</param>
        /// <param name="logger">The log.</param>
        /// <param name="root">The cache folder; by default <see cref="GetRootDirectory"/>.</param>
        internal static (Engine Engine, Module Module) Load(string wasmPath, string id, string name,
            Func<Config> createConfig, ILogger logger, string root = null)
        {
            root ??= GetRootDirectory();
            string directory = null;
            Config config = createConfig();
            Engine engine = null;

            if (root == null)
            {
                if (Warned.TryAdd("", true))
                {
                    logger.LogWarning("Not caching the compiled {Name}: no cache folder for this user", name);
                }
            }
            else
            {
                try
                {
                    directory = Open(root, id, wasmPath);
                    Configure(config, directory);
                    engine = new Engine(config);
                }
                catch (Exception ex)
                {
                    if (Warned.TryAdd(root, true))
                    {
                        logger.LogWarning("Not caching the compiled {Name} in {Directory}: {Error}", name, root, ex.Message);
                    }

                    directory = null;
                    config = createConfig();
                }
            }

            engine ??= new Engine(config);

            Dictionary<string, (long, DateTime)> before = directory == null ? null : ListEntries(directory);
            var timer = Stopwatch.StartNew();
            Module module;
            try
            {
                module = Module.FromFile(engine, wasmPath);
            }
            catch (Exception ex) when (directory != null)
            {
                logger.LogWarning("Could not load the {Name} using the cache in {Directory}: {Error}", name, root, ex.Message);
                engine.Dispose();
                engine = new Engine(createConfig());
                directory = null;
                module = Module.FromFile(engine, wasmPath);
            }

            string seconds = timer.Elapsed.TotalSeconds.ToString("0.00", CultureInfo.InvariantCulture);

            if (directory == null)
            {
                logger.LogInformation("Compiled {Name} in {Seconds} s", name, seconds);
                return (engine, module);
            }

            // Wasmtime does not say what it did, so look at what it wrote
            Dictionary<string, (long, DateTime)> after = ListEntries(directory);
            if (after.Any(entry => !before.TryGetValue(entry.Key, out var old) || old != entry.Value))
            {
                logger.LogInformation("Compiled {Name} in {Seconds} s and cached it in {Directory}", name, seconds, root);
            }
            else if (after.Count > 0)
            {
                logger.LogInformation("Loaded {Name} from {Directory} in {Seconds} s", name, root, seconds);
            }
            else
            {
                logger.LogInformation("Compiled {Name} in {Seconds} s; it could not be saved to {Directory}", name, seconds, root);
            }

            return (engine, module);
        }

        /// <summary>
        /// Prepares the folder for one version of one module. Each has its own, so that what is in it shows
        /// whether that version was loaded or compiled.
        /// </summary>
        private static string Open(string root, string id, string wasmPath)
        {
            CreatePrivate(root);

            string version;
            using (var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
            {
                using (var stream = File.OpenRead(wasmPath))
                {
                    var buffer = new byte[81920];
                    int read;
                    while ((read = stream.Read(buffer, 0, buffer.Length)) > 0)
                    {
                        hash.AppendData(buffer, 0, read);
                    }
                }

                hash.AppendData(Encoding.UTF8.GetBytes(typeof(Engine).Assembly.GetName().Version.ToString()));
                version = Convert.ToHexString(hash.GetHashAndReset(), 0, 8).ToLowerInvariant();
            }

            string directory = Path.Combine(root, $"{id}-{version}");
            CreatePrivate(directory);
            Directory.SetLastWriteTimeUtc(directory, DateTime.UtcNow);
            RemoveOldVersions(root, id, directory);
            RemoveStaleWrites(directory);
            return directory;
        }

        private static void Configure(Config config, string directory)
        {
            string escaped = directory.Replace("\\", "\\\\").Replace("\"", "\\\"");
            // Wasmtime only takes these settings from a file. It goes in the private folder, so that nobody
            // else can change it.
            string file = Path.Combine(directory, $"config-{Guid.NewGuid():N}.toml");
            File.WriteAllText(file,
                $"[cache]\ndirectory = \"{escaped}\"\nfiles-total-size-soft-limit = \"{SizeLimit}\"\n");
            try
            {
                config.WithCacheConfig(file);
            }
            finally
            {
                File.Delete(file);
            }
        }

        private static void CreatePrivate(string directory)
        {
            if (OperatingSystem.IsWindows())
            {
                // The default is in the user's profile, and so has its permissions
                Directory.CreateDirectory(directory);
            }
            else
            {
                UnixPrivateDirectory.Create(directory);
            }
        }

        /// <summary>
        /// Files holding compiled code, with their sizes and times.
        /// </summary>
        private static Dictionary<string, (long, DateTime)> ListEntries(string directory)
        {
            var entries = new Dictionary<string, (long, DateTime)>();
            try
            {
                var modules = new DirectoryInfo(Path.Combine(directory, "modules"));
                if (modules.Exists)
                {
                    foreach (FileInfo file in modules.EnumerateDirectories().SelectMany(d => d.EnumerateFiles()))
                    {
                        if (file.Extension.Length == 0)
                        {
                            entries[file.FullName] = (file.Length, file.LastWriteTimeUtc);
                        }
                    }
                }
            }
            catch (Exception ex) when (ex is IOException || ex is UnauthorizedAccessException)
            {
                // Only affects what is logged
            }

            return entries;
        }

        private static void RemoveOldVersions(string root, string id, string current)
        {
            try
            {
                var pattern = new Regex($"^{Regex.Escape(id)}-[0-9a-f]{{16}}$");
                foreach (var other in new DirectoryInfo(root).EnumerateDirectories())
                {
                    if (pattern.IsMatch(other.Name) && other.Name != Path.GetFileName(current)
                        && DateTime.UtcNow - other.LastWriteTimeUtc > OldVersionAge)
                    {
                        other.Delete(recursive: true);
                    }
                }
            }
            catch (Exception ex) when (ex is IOException || ex is UnauthorizedAccessException)
            {
                // Tried again next time
            }
        }

        /// <summary>
        /// Wasmtime will not write an entry while its temporary file exists.
        /// </summary>
        private static void RemoveStaleWrites(string directory)
        {
            try
            {
                var options = new EnumerationOptions { RecurseSubdirectories = true, AttributesToSkip = FileAttributes.ReparsePoint };
                foreach (var file in new DirectoryInfo(directory).EnumerateFiles("*", options))
                {
                    if (file.Extension.StartsWith(".wip-atomic-write-", StringComparison.Ordinal)
                        && DateTime.UtcNow - file.LastWriteTimeUtc > StaleWriteAge)
                    {
                        file.Delete();
                    }
                }
            }
            catch (Exception ex) when (ex is IOException || ex is UnauthorizedAccessException)
            {
                // Another instance may be doing the same
            }
        }
    }
}
