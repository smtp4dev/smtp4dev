using System;
using System.Threading.Tasks;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.Options;
using Rnwood.Smtp4dev.Server.Settings;
using Serilog;

namespace Rnwood.Smtp4dev
{
    /// <summary>
    /// Rejects state changing requests and notification hub connections which a browser sends from another origin.
    /// Clients which send neither Origin nor Referer are not affected.
    /// </summary>
    public class OriginCheckMiddleware
    {
        private readonly ILogger log = Log.ForContext<OriginCheckMiddleware>();
        private readonly RequestDelegate next;
        private readonly IOptionsMonitor<ServerOptions> serverOptions;

        public OriginCheckMiddleware(RequestDelegate next, IOptionsMonitor<ServerOptions> serverOptions)
        {
            this.next = next;
            this.serverOptions = serverOptions;
        }

        public Task InvokeAsync(HttpContext context)
        {
            HttpRequest request = context.Request;

            if (!RequiresCheck(request) || HasExpectedOrigin(request))
            {
                return next(context);
            }

            log.Warning("Rejected cross-origin request. Method: {method}, Path: {path}, Origin: {origin}, Referer: {referer}, Host: {host}, Scheme: {scheme}. " +
                "If smtp4dev is accessed through a reverse proxy, set ServerOptions:PublicOrigin to the address used in the browser.",
                request.Method, request.Path.Value, request.Headers["Origin"].ToString(), request.Headers["Referer"].ToString(), request.Host.Value, request.Scheme);

            context.Response.StatusCode = StatusCodes.Status403Forbidden;
            return Task.CompletedTask;
        }

        private static bool RequiresCheck(HttpRequest request)
        {
            // A WebSocket handshake is a GET which browsers allow cross-origin, so hubs are checked for every method.
            if (request.Path.StartsWithSegments("/hubs"))
            {
                return true;
            }

            return !(HttpMethods.IsGet(request.Method) || HttpMethods.IsHead(request.Method) || HttpMethods.IsOptions(request.Method));
        }

        private bool HasExpectedOrigin(HttpRequest request)
        {
            string originHeader = request.Headers["Origin"].ToString();
            string refererHeader = request.Headers["Referer"].ToString();

            // Non-browser API clients may not send either header.
            if (string.IsNullOrEmpty(originHeader) && string.IsNullOrEmpty(refererHeader))
            {
                return true;
            }

            Uri expected;
            string publicOrigin = serverOptions.CurrentValue.PublicOrigin;
            if (!string.IsNullOrWhiteSpace(publicOrigin))
            {
                if (!Uri.TryCreate(publicOrigin, UriKind.Absolute, out expected)
                    || (expected.Scheme != Uri.UriSchemeHttp && expected.Scheme != Uri.UriSchemeHttps)
                    || !string.IsNullOrEmpty(expected.UserInfo)
                    || expected.AbsolutePath != "/"
                    || !string.IsNullOrEmpty(expected.Query)
                    || !string.IsNullOrEmpty(expected.Fragment))
                {
                    log.Error("ServerOptions:PublicOrigin must be an absolute HTTP(S) origin without a path, query or fragment.");
                    return false;
                }
            }
            else if (!Uri.TryCreate($"{request.Scheme}://{request.Host}", UriKind.Absolute, out expected))
            {
                return false;
            }

            // Both headers have to match when both are present.
            return (string.IsNullOrEmpty(originHeader) || IsSameOrigin(originHeader, expected))
                && (string.IsNullOrEmpty(refererHeader) || IsSameOrigin(refererHeader, expected));
        }

        private static bool IsSameOrigin(string value, Uri expected)
        {
            return Uri.TryCreate(value, UriKind.Absolute, out var uri)
                && uri.Scheme.Equals(expected.Scheme, StringComparison.OrdinalIgnoreCase)
                && uri.IdnHost.Equals(expected.IdnHost, StringComparison.OrdinalIgnoreCase)
                && uri.Port == expected.Port;
        }
    }
}
