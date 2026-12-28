using System;
using System.Threading.Tasks;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Http.Features;
using Microsoft.Extensions.Options;
using Rnwood.Smtp4dev.Server.Settings;
using Serilog;

namespace Rnwood.Smtp4dev
{
    /// <summary>
    /// Rejects state changing requests and notification hub connections which a browser sends from another origin.
    /// Clients which send none of Sec-Fetch-Site, Origin and Referer are not affected.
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

            if (!RequiresCheck(request) || IsAllowed(context))
            {
                return next(context);
            }

            log.Warning("Rejected cross-origin request. Method: {method}, Path: {path}, Sec-Fetch-Site: {secFetchSite}, Origin: {origin}, Referer: {referer}, Host: {host}, Scheme: {scheme}. " +
                "If smtp4dev is accessed through a reverse proxy, set ServerOptions:PublicOrigin to the address used in the browser.",
                request.Method, request.Path.Value, request.Headers["Sec-Fetch-Site"].ToString(), request.Headers["Origin"].ToString(), request.Headers["Referer"].ToString(), request.Host.Value, request.Scheme);

            context.Response.StatusCode = StatusCodes.Status403Forbidden;
            return Task.CompletedTask;
        }

        private static bool RequiresCheck(HttpRequest request)
        {
            if (HttpMethods.IsOptions(request.Method))
            {
                return false;
            }

            // A WebSocket handshake is a GET which browsers allow cross-origin, so hubs are checked for every method.
            if (request.Path.StartsWithSegments("/hubs"))
            {
                return true;
            }

            if (!HttpMethods.IsGet(request.Method) && !HttpMethods.IsHead(request.Method))
            {
                return true;
            }

            // Reading a message's analysis queues it if it has not run yet.
            return request.Path.StartsWithSegments("/api/Messages")
                && request.Path.Value.TrimEnd('/').EndsWith("/analysis", StringComparison.OrdinalIgnoreCase);
        }

        private bool IsAllowed(HttpContext context)
        {
            HttpRequest request = context.Request;
            string secFetchSite = request.Headers["Sec-Fetch-Site"].ToString();

            // The browser compares the page with the address it requested, so this holds behind proxies too.
            if (secFetchSite.Equals("same-origin", StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }

            if (secFetchSite.Equals("same-site", StringComparison.OrdinalIgnoreCase)
                || secFetchSite.Equals("cross-site", StringComparison.OrdinalIgnoreCase))
            {
                return IsPublicOrigin(request.Headers["Origin"].ToString());
            }

            // Chromium sends no Sec-Fetch-Site on WebSocket handshakes, so a proxy which terminates HTTPS
            // can only be recognised by the Host header it passes on.
            if (secFetchSite.Length == 0 && IsWebSocketHandshake(context))
            {
                string origin = request.Headers["Origin"].ToString();
                return origin.Length == 0 || IsSameHost(origin, request.Host) || IsPublicOrigin(origin);
            }

            // "none", unknown values and browsers or clients which do not send the header.
            return HasExpectedOrigin(request);
        }

        private static bool IsWebSocketHandshake(HttpContext context)
        {
            // HTTP/2 uses an extended CONNECT request instead of an Upgrade header.
            IHttpExtendedConnectFeature extendedConnect = context.Features.Get<IHttpExtendedConnectFeature>();
            if (extendedConnect?.IsExtendedConnect == true)
            {
                return string.Equals(extendedConnect.Protocol, "websocket", StringComparison.OrdinalIgnoreCase);
            }

            return HttpMethods.IsGet(context.Request.Method)
                && context.Request.Headers["Upgrade"].ToString().Equals("websocket", StringComparison.OrdinalIgnoreCase);
        }

        /// <summary>
        /// Compares host and port, ignoring whether the scheme is http or https.
        /// </summary>
        private static bool IsSameHost(string origin, HostString host)
        {
            if (!Uri.TryCreate(origin, UriKind.Absolute, out var uri)
                || (uri.Scheme != Uri.UriSchemeHttp && uri.Scheme != Uri.UriSchemeHttps)
                || !Uri.TryCreate($"http://{host}", UriKind.Absolute, out var hostUri))
            {
                return false;
            }

            static int Port(int port) => port == 443 ? 80 : port;

            return uri.IdnHost.Equals(hostUri.IdnHost, StringComparison.OrdinalIgnoreCase)
                && Port(uri.Port) == Port(hostUri.Port);
        }

        private bool IsPublicOrigin(string origin)
        {
            return !string.IsNullOrWhiteSpace(serverOptions.CurrentValue.PublicOrigin)
                && TryGetPublicOrigin(out var publicOrigin)
                && IsSameOrigin(origin, publicOrigin);
        }

        private bool TryGetPublicOrigin(out Uri publicOrigin)
        {
            if (!Uri.TryCreate(serverOptions.CurrentValue.PublicOrigin, UriKind.Absolute, out publicOrigin)
                || (publicOrigin.Scheme != Uri.UriSchemeHttp && publicOrigin.Scheme != Uri.UriSchemeHttps)
                || !string.IsNullOrEmpty(publicOrigin.UserInfo)
                || publicOrigin.AbsolutePath != "/"
                || !string.IsNullOrEmpty(publicOrigin.Query)
                || !string.IsNullOrEmpty(publicOrigin.Fragment))
            {
                log.Error("ServerOptions:PublicOrigin must be an absolute HTTP(S) origin without a path, query or fragment.");
                return false;
            }

            return true;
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
            if (!string.IsNullOrWhiteSpace(serverOptions.CurrentValue.PublicOrigin))
            {
                if (!TryGetPublicOrigin(out expected))
                {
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
