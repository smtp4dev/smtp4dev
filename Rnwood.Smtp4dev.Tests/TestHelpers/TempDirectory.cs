using System;
using System.IO;

namespace Rnwood.Smtp4dev.Tests
{
    public sealed class TempDirectory : IDisposable
    {
        public string Path { get; } = Directory.CreateTempSubdirectory("smtp4dev-test-").FullName;

        public void Dispose()
        {
            try
            {
                Directory.Delete(Path, true);
            }
            catch (IOException)
            {
                // A server which has just exited can still hold the database open
            }
            catch (UnauthorizedAccessException)
            {
            }
        }
    }
}
