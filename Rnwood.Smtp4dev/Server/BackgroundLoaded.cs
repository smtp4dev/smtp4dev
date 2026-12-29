using System;
using System.Threading;
using System.Threading.Tasks;

namespace Rnwood.Smtp4dev.Server
{
    /// <summary>
    /// Creates something which is slow to create, such as a compiled WebAssembly module, once and in the
    /// background. It is created on a thread of its own so that no thread-pool thread is held up.
    /// </summary>
    internal sealed class BackgroundLoaded<T> : IDisposable where T : class, IDisposable
    {
        // The compiler uses every processor, so two at once only get in each other's way
        private static readonly object OneAtATime = new object();

        private readonly object sync = new object();
        private readonly TaskCompletionSource<T> completion =
            new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly Func<T> create;
        private readonly Action<Exception> onFailure;
        private bool started;
        private bool disposed;
        private volatile bool failed;

        public BackgroundLoaded(Func<T> create, Action<Exception> onFailure)
        {
            this.create = create;
            this.onFailure = onFailure;
        }

        public bool Failed => failed;

        /// <summary>
        /// Starts creating the value if that has not happened yet. The result is null if it could not be
        /// created, and the task is cancelled if this is disposed first.
        /// </summary>
        public Task<T> LoadAsync()
        {
            lock (sync)
            {
                if (!started && !disposed)
                {
                    started = true;
                    new Thread(Load) { IsBackground = true, Name = "Load " + typeof(T).Name }.Start();
                }
            }

            return completion.Task;
        }

        private void Load()
        {
            T value = null;
            Exception failure = null;
            lock (OneAtATime)
            {
                if (IsDisposed())
                {
                    return;
                }

                try
                {
                    value = create();
                }
                catch (Exception ex)
                {
                    failure = ex;
                }
            }

            lock (sync)
            {
                if (disposed)
                {
                    value?.Dispose();
                    return;
                }

                if (failure != null)
                {
                    failed = true;
                    onFailure(failure);
                }

                completion.TrySetResult(value);
            }
        }

        private bool IsDisposed()
        {
            lock (sync)
            {
                return disposed;
            }
        }

        /// <summary>
        /// Does not wait for a value which is still being created; that is disposed once it is ready.
        /// </summary>
        public void Dispose()
        {
            lock (sync)
            {
                if (disposed)
                {
                    return;
                }

                disposed = true;
                if (!completion.TrySetCanceled() && completion.Task.IsCompletedSuccessfully)
                {
                    completion.Task.Result?.Dispose();
                }
            }
        }
    }
}
