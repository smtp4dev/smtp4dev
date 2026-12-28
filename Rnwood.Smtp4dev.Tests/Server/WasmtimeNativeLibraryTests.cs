using System.IO;
using System.Linq;
using AwesomeAssertions;
using Rnwood.Smtp4dev.Server;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.Server
{
    public class WasmtimeNativeLibraryTests
    {
        [Fact]
        public void GetCandidatePaths_IncludesRuntimeSpecificNativeFolder()
        {
            string baseDirectory = Path.Combine("some", "app");

            string[] paths = WasmtimeNativeLibrary.GetCandidatePaths(baseDirectory, "libwasmtime.so", "linux-musl-x64").ToArray();

            paths.Should().Equal(
                Path.Combine(baseDirectory, "libwasmtime.so"),
                Path.Combine(baseDirectory, "runtimes", "linux-musl-x64", "native", "libwasmtime.so"));
        }

        [Fact]
        public void EnsureInitialized_IsSafeToCallRepeatedly()
        {
            WasmtimeNativeLibrary.EnsureInitialized();
            WasmtimeNativeLibrary.EnsureInitialized();
        }
    }
}
