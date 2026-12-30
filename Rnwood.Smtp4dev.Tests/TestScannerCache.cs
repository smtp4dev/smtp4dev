using System;
using System.IO;
using System.Runtime.CompilerServices;
using Rnwood.Smtp4dev.Server;

namespace Rnwood.Smtp4dev.Tests
{
    /// <summary>
    /// Keeps tests, and the servers they start, out of the user's real cache of compiled scanners.
    /// </summary>
    internal static class TestScannerCache
    {
        [ModuleInitializer]
        internal static void UseTemporaryFolder()
        {
            string folder = Directory.CreateTempSubdirectory("smtp4dev-tests-scanners-").FullName;
            Environment.SetEnvironmentVariable(CompiledScannerCache.DirectoryVariable, Path.Combine(folder, "cache"));
            AppDomain.CurrentDomain.ProcessExit += (_, _) =>
            {
                try
                {
                    Directory.Delete(folder, recursive: true);
                }
                catch (Exception ex) when (ex is IOException || ex is UnauthorizedAccessException)
                {
                    // A server may still have it open
                }
            };
        }
    }
}
