using System;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.E2E
{
    public sealed class SkipInDockerTheory : TheoryAttribute
    {
        public SkipInDockerTheory()
        {
            if (Environment.GetEnvironmentVariable("SMTP4DEV_E2E_BINARY") == "docker")
            {
                Skip = "This test needs a data folder which outlives the server.";
            }
        }
    }
}
