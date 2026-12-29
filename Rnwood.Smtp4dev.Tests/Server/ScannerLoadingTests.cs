using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.AspNetCore.Mvc;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using Microsoft.Extensions.Logging.Abstractions;
using Rnwood.Smtp4dev.ApiModel;
using Rnwood.Smtp4dev.Controllers;
using Rnwood.Smtp4dev.Server;
using Rnwood.Smtp4dev.Server.Settings;
using Rnwood.Smtp4dev.Tests.TestHelpers;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.Server
{
    /// <summary>
    /// The scanners are slow to load. These tests stand in for that with scanners which finish loading
    /// only when the test says so, and need neither bundled runtime.
    /// </summary>
    public class ScannerLoadingTests
    {
        // Only to stop a broken test from hanging
        private static readonly TimeSpan HangGuard = TimeSpan.FromSeconds(60);

        [Fact]
        public async Task CreatingTheMessagesController_DoesNotWaitForTheScannersToLoad()
        {
            using var harperLoad = new SlowLoad<FakeHarperScanner>();
            using var rspamdLoad = new SlowLoad<FakeRspamdScanner>();
            using var harper = new HarperService(NullLogger<HarperService>.Instance, harperLoad.Create);
            using var rspamd = CreateRspamd(new ServerOptions(), rspamdLoad);

            // Neither load can finish until released, so getting here means nothing waited for one
            var controller = new MessagesController(null, null, new MimeProcessingService(), harper);

            Assert.NotNull(controller);
            Assert.True(harper.IsAvailable);
            Assert.True(rspamd.IsAvailable);
            Assert.Equal(0, harperLoad.Count);
            Assert.Equal(0, rspamdLoad.Count);

            Task loading = harper.LoadAsync();
            Assert.False(loading.IsCompleted);
            harperLoad.Release();
            await loading.WaitAsync(HangGuard);
        }

        [Fact]
        public async Task MessageReceivedWhileTheScannersLoad_IsFullyAnalysed()
        {
            using var harperLoad = new SlowLoad<FakeHarperScanner>();
            using var rspamdLoad = new SlowLoad<FakeRspamdScanner>();
            using var harper = new HarperService(NullLogger<HarperService>.Instance, harperLoad.Create);
            var options = new ServerOptions();
            using var rspamd = CreateRspamd(options, rspamdLoad);

            Task<MessageAnalysisOutcome> analysis = CreateRunner(options, rspamd, harper).AnalyzeAsync(CreateMessage());
            Assert.False(analysis.IsCompleted);

            harperLoad.Release();
            rspamdLoad.Release();
            MessageAnalysisOutcome outcome = await analysis.WaitAsync(HangGuard);

            Assert.Equal(AnalysisCheckStatuses.Complete, outcome.Results.Checks.Spam.Status);
            Assert.Equal(1.5, outcome.Results.Checks.Spam.Score);
            Assert.Equal(AnalysisCheckStatuses.Complete, outcome.Results.Checks.Grammar.Status);
            Assert.Single(outcome.Results.Checks.Grammar.Lints);
            Assert.Equal(1, harperLoad.Count);
            Assert.Equal(1, rspamdLoad.Count);
        }

        [Fact]
        public async Task ScannersWhichFailToLoad_AreLoggedOnceAndReportedAsUnavailable()
        {
            var logger = new CountingLogger<HarperService>();
            using var harperLoad = new SlowLoad<FakeHarperScanner>(new InvalidOperationException("bad module"));
            using var rspamdLoad = new SlowLoad<FakeRspamdScanner>(new InvalidOperationException("bad module"));
            using var harper = new HarperService(logger, harperLoad.Create);
            var options = new ServerOptions();
            using var rspamd = CreateRspamd(options, rspamdLoad);
            MessageAnalysisRunner runner = CreateRunner(options, rspamd, harper);

            Task<MessageAnalysisOutcome> duringLoad = runner.AnalyzeAsync(CreateMessage());
            harperLoad.Release();
            rspamdLoad.Release();

            foreach (MessageAnalysisOutcome outcome in new[]
            {
                await duringLoad.WaitAsync(HangGuard),
                await runner.AnalyzeAsync(CreateMessage()).WaitAsync(HangGuard)
            })
            {
                Assert.Equal(AnalysisCheckStatuses.Skipped, outcome.Results.Checks.Spam.Status);
                Assert.Equal(AnalysisCheckStatuses.Skipped, outcome.Results.Checks.Grammar.Status);
            }

            Assert.False(harper.IsAvailable);
            Assert.False(rspamd.IsAvailable);
            Assert.Equal("unavailable", (await harper.CheckAsync("text")).Status);
            Assert.Equal(1, harperLoad.Count);
            Assert.Equal(1, rspamdLoad.Count);
            Assert.Equal(1, logger.Warnings);
        }

        [Fact]
        public async Task WaitingForAScannerToLoad_CanBeCancelled()
        {
            using var harperLoad = new SlowLoad<FakeHarperScanner>();
            using var harper = new HarperService(NullLogger<HarperService>.Instance, harperLoad.Create);
            using var cancellation = new CancellationTokenSource();

            Task<HarperScanResult> check = harper.CheckAsync("text", cancellationToken: cancellation.Token);
            cancellation.Cancel();

            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => check.WaitAsync(HangGuard));
            harperLoad.Release();
        }

        [Fact]
        public async Task DisposingWhileAScannerLoads_DoesNotWaitAndDisposesItOnceLoaded()
        {
            using var harperLoad = new SlowLoad<FakeHarperScanner>();
            var harper = new HarperService(NullLogger<HarperService>.Instance, harperLoad.Create);
            Task<HarperScanResult> check = harper.CheckAsync("text");
            await harperLoad.Entered.WaitAsync(HangGuard);

            harper.Dispose();

            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => check.WaitAsync(HangGuard));
            harperLoad.Release();
            FakeHarperScanner scanner = await harperLoad.Created.WaitAsync(HangGuard);
            await scanner.Disposed.WaitAsync(HangGuard);
            Assert.False(scanner.Used);
        }

        [Theory]
        [InlineData(true, 1)]
        [InlineData(false, 0)]
        public async Task AfterStartup_TheSpamScannerIsOnlyLoadedIfScoringIsEnabled(bool enabled, int expectedLoads)
        {
            using var harperLoad = new SlowLoad<FakeHarperScanner>();
            using var rspamdLoad = new SlowLoad<FakeRspamdScanner>();
            harperLoad.Release();
            rspamdLoad.Release();
            using var harper = new HarperService(NullLogger<HarperService>.Instance, harperLoad.Create);
            var options = new ServerOptions { SpamScoringEnabled = enabled };
            using var rspamd = CreateRspamd(options, rspamdLoad);
            var lifetime = new StartedLifetime();
            using var service = new ScannerLoadingService(harper, rspamd, new TestOptionsMonitor<ServerOptions>(options), lifetime);

            await service.StartAsync(CancellationToken.None);
            await service.ExecuteTask.WaitAsync(HangGuard);

            Assert.Equal(1, harperLoad.Count);
            Assert.Equal(expectedLoads, rspamdLoad.Count);
        }

        [Theory]
        [InlineData(1, 1)]
        [InlineData(2, 1)]
        [InlineData(4, 3)]
        [InlineData(16, 12)]
        public void CompilingLeavesProcessorsForEverythingElse(int processors, int threads)
        {
            Assert.Equal(threads, WasmtimeNativeLibrary.GetCompilerThreadCount(processors));
        }

        [Fact]
        public void TheCompilerThreadLimit_IsSeenByNativeCode()
        {
            WasmtimeNativeLibrary.EnsureInitialized();
            string limit = Environment.GetEnvironmentVariable("RAYON_NUM_THREADS");

            Assert.False(string.IsNullOrEmpty(limit));
            // Windows has one environment. Elsewhere native code has its own, which getenv reads.
            if (!OperatingSystem.IsWindows())
            {
                Assert.True(NativeLibrary.TryGetExport(NativeLibrary.GetMainProgramHandle(), "getenv", out IntPtr export));
                var getenv = Marshal.GetDelegateForFunctionPointer<GetEnvironment>(export);
                Assert.Equal(limit, Marshal.PtrToStringUTF8(getenv("RAYON_NUM_THREADS")));
            }
        }

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate IntPtr GetEnvironment(string name);

        private static RspamdService CreateRspamd(ServerOptions options, SlowLoad<FakeRspamdScanner> load) =>
            new RspamdService(new TestOptionsMonitor<ServerOptions>(options), NullLogger<RspamdService>.Instance, load.Create);

        private static MessageAnalysisRunner CreateRunner(ServerOptions options, RspamdService rspamd, HarperService harper) =>
            new MessageAnalysisRunner(
                rspamd,
                harper,
                null,
                new MimeProcessingService(),
                new TestOptionsMonitor<ServerOptions>(options),
                NullLogger<MessageAnalysisRunner>.Instance);

        private static DbModel.Message CreateMessage() => new DbModel.Message
        {
            Id = Guid.NewGuid(),
            Data = Encoding.UTF8.GetBytes("From: a@example.com\r\nTo: b@example.com\r\nSubject: Test\r\n\r\nI could of finished it."),
            ReceivedDate = DateTime.Now
        };

        private sealed class SlowLoad<T> : IDisposable where T : class, new()
        {
            private readonly ManualResetEventSlim released = new ManualResetEventSlim();
            private readonly TaskCompletionSource entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            private readonly TaskCompletionSource<T> created = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
            private readonly Exception failure;
            private int count;

            public SlowLoad(Exception failure = null) => this.failure = failure;

            public int Count => count;
            public Task Entered => entered.Task;
            public Task<T> Created => created.Task;

            public T Create()
            {
                Interlocked.Increment(ref count);
                entered.TrySetResult();
                if (!released.Wait(HangGuard))
                {
                    throw new TimeoutException("The test did not release the load");
                }

                if (failure != null)
                {
                    throw failure;
                }

                var result = new T();
                created.TrySetResult(result);
                return result;
            }

            public void Release() => released.Set();

            // Lets a load which a failed test left waiting finish, as others queue behind it
            public void Dispose() => released.Set();
        }

        private sealed class FakeHarperScanner : IHarperScanner
        {
            private readonly TaskCompletionSource disposed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

            public bool Used { get; private set; }
            public Task Disposed => disposed.Task;

            public Task<string> ScanAsync(string text, string dialect, CancellationToken cancellationToken = default)
            {
                Used = true;
                return Task.FromResult("{\"lints\":[{\"message\":\"Did you mean could have?\",\"problem_text\":\"could of\"}]}");
            }

            public void Dispose() => disposed.TrySetResult();
        }

        private sealed class FakeRspamdScanner : IRspamdScanner
        {
            public Task<string> ScanAsync(RspamdWasmScanRequest request, CancellationToken cancellationToken = default) =>
                Task.FromResult("{\"score\":1.5,\"required_score\":15,\"action\":\"no action\",\"symbols\":{}}");

            public void Dispose()
            {
            }
        }

        private sealed class CountingLogger<T> : ILogger<T>
        {
            private int warnings;

            public int Warnings => warnings;

            public IDisposable BeginScope<TState>(TState state) => null;

            public bool IsEnabled(LogLevel logLevel) => true;

            public void Log<TState>(LogLevel logLevel, EventId eventId, TState state, Exception exception, Func<TState, Exception, string> formatter)
            {
                if (logLevel == LogLevel.Warning)
                {
                    Interlocked.Increment(ref warnings);
                }
            }
        }

        private sealed class StartedLifetime : IHostApplicationLifetime
        {
            public CancellationToken ApplicationStarted => new CancellationToken(true);
            public CancellationToken ApplicationStopping => CancellationToken.None;
            public CancellationToken ApplicationStopped => CancellationToken.None;

            public void StopApplication()
            {
            }
        }
    }
}
