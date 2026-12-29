using System;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Options;
using Rnwood.Smtp4dev.Server.Settings;

namespace Rnwood.Smtp4dev.Server
{
    /// <summary>
    /// Loads the grammar checker and spam scanner once the app has started, so that they are ready for the
    /// first message without anything having to wait for them to start.
    /// </summary>
    public class ScannerLoadingService : BackgroundService
    {
        private readonly HarperService harperService;
        private readonly RspamdService rspamdService;
        private readonly IOptionsMonitor<ServerOptions> serverOptions;
        private readonly IHostApplicationLifetime lifetime;

        public ScannerLoadingService(HarperService harperService, RspamdService rspamdService,
            IOptionsMonitor<ServerOptions> serverOptions, IHostApplicationLifetime lifetime)
        {
            this.harperService = harperService;
            this.rspamdService = rspamdService;
            this.serverOptions = serverOptions;
            this.lifetime = lifetime;
        }

        protected override async Task ExecuteAsync(CancellationToken stoppingToken)
        {
            var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            using var registration = lifetime.ApplicationStarted.Register(() => started.TrySetResult());
            try
            {
                await started.Task.WaitAsync(stoppingToken).ConfigureAwait(false);
                await harperService.LoadAsync().WaitAsync(stoppingToken).ConfigureAwait(false);

                // If spam scoring is turned on later, the scanner is loaded for the first message which needs it
                if (serverOptions.CurrentValue.SpamScoringEnabled)
                {
                    await rspamdService.LoadAsync().WaitAsync(stoppingToken).ConfigureAwait(false);
                }
            }
            catch (OperationCanceledException)
            {
                // Shutting down
            }
        }
    }
}
