using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

namespace Rnwood.Smtp4dev.Server
{
    /// <summary>
    /// Resolves the wasmtime native library from the bundled runtimes folder when the upstream
    /// Wasmtime NuGet package does not ship a native asset for the current RID (linux-musl-x64
    /// and linux-arm are supplied separately from the matching Wasmtime GitHub release).
    /// </summary>
    internal static class WasmtimeNativeLibrary
    {
        private const string LibraryName = "wasmtime";

        private static readonly object InitializationLock = new object();
        private static bool initialized;

        public static void EnsureInitialized()
        {
            if (Volatile.Read(ref initialized))
            {
                return;
            }

            lock (InitializationLock)
            {
                if (initialized)
                {
                    return;
                }

                try
                {
                    NativeLibrary.SetDllImportResolver(typeof(Wasmtime.Engine).Assembly, Resolve);
                }
                catch (InvalidOperationException)
                {
                    // A resolver has already been registered for the Wasmtime assembly.
                }

                Volatile.Write(ref initialized, true);
            }
        }

        private static IntPtr Resolve(string libraryName, System.Reflection.Assembly assembly, DllImportSearchPath? searchPath)
        {
            if (!string.Equals(libraryName, LibraryName, StringComparison.OrdinalIgnoreCase))
            {
                return IntPtr.Zero;
            }

            string libraryFileName = GetLibraryFileName();
            foreach (string candidate in GetCandidatePaths(AppContext.BaseDirectory, libraryFileName, RuntimeInformation.RuntimeIdentifier))
            {
                if (File.Exists(candidate) && NativeLibrary.TryLoad(candidate, out IntPtr handle))
                {
                    return handle;
                }
            }

            string processDirectory = Path.GetDirectoryName(Environment.ProcessPath);
            if (!string.IsNullOrEmpty(processDirectory) &&
                !string.Equals(processDirectory, AppContext.BaseDirectory, StringComparison.Ordinal))
            {
                foreach (string candidate in GetCandidatePaths(processDirectory, libraryFileName, RuntimeInformation.RuntimeIdentifier))
                {
                    if (File.Exists(candidate) && NativeLibrary.TryLoad(candidate, out IntPtr handle))
                    {
                        return handle;
                    }
                }
            }

            return IntPtr.Zero;
        }

        internal static string GetLibraryFileName()
        {
            if (OperatingSystem.IsWindows())
            {
                return "wasmtime.dll";
            }

            if (OperatingSystem.IsMacOS())
            {
                return "libwasmtime.dylib";
            }

            return "libwasmtime.so";
        }

        internal static IEnumerable<string> GetCandidatePaths(string baseDirectory, string libraryFileName, string runtimeIdentifier)
        {
            if (string.IsNullOrWhiteSpace(baseDirectory))
            {
                yield break;
            }

            yield return Path.Combine(baseDirectory, libraryFileName);

            if (!string.IsNullOrWhiteSpace(runtimeIdentifier))
            {
                yield return Path.Combine(baseDirectory, "runtimes", runtimeIdentifier, "native", libraryFileName);
            }
        }
    }
}
