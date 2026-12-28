using System.Threading.Tasks;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Http.Features;
using Microsoft.Extensions.Options;
using NSubstitute;
using Rnwood.Smtp4dev.Server.Settings;
using Xunit;

namespace Rnwood.Smtp4dev.Tests
{
    public class OriginCheckMiddlewareTests
    {
        [Theory]
        // Same origin and clients which send no browser headers
        [InlineData(null, "http://smtp4dev.example", null, true)]
        [InlineData(null, "http://smtp4dev.example:80", null, true)]
        [InlineData(null, null, "http://smtp4dev.example/page", true)]
        [InlineData(null, null, null, true)]
        // Other origins
        [InlineData(null, "http://attacker.example", null, false)]
        [InlineData(null, null, "http://attacker.example/", false)]
        [InlineData(null, "http://smtp4dev.example", "http://attacker.example/", false)]
        [InlineData(null, "null", null, false)]
        [InlineData(null, "http://smtp4dev.example:8080", null, false)]
        [InlineData(null, "https://smtp4dev.example", null, false)]
        // PublicOrigin replaces the request's own origin
        [InlineData("https://smtp4dev.example", "https://smtp4dev.example", null, true)]
        [InlineData("https://smtp4dev.example", null, null, true)]
        [InlineData("https://smtp4dev.example", "http://smtp4dev.example", null, false)]
        [InlineData("https://smtp4dev.example/path", "https://smtp4dev.example", null, false)]
        public async Task Post_OriginIsComparedWithExpectedOrigin(string publicOrigin, string origin, string referer, bool allowed)
        {
            var context = CreateContext("POST", "/api/Messages/send");
            if (origin != null)
            {
                context.Request.Headers["Origin"] = origin;
            }

            if (referer != null)
            {
                context.Request.Headers["Referer"] = referer;
            }

            await AssertResult(context, publicOrigin, allowed);
        }

        [Theory]
        [InlineData("POST", "/api/Messages/markAllRead", false)]
        [InlineData("PUT", "/api/Messages", false)]
        [InlineData("DELETE", "/api/Messages/*", false)]
        [InlineData("PATCH", "/api/Messages", false)]
        [InlineData("GET", "/hubs/notifications", false)]
        [InlineData("GET", "/Hubs/Notifications", false)]
        [InlineData("GET", "/api/Messages/1/analysis", false)]
        [InlineData("HEAD", "/api/messages/1/Analysis/", false)]
        [InlineData("OPTIONS", "/hubs/notifications", true)]
        [InlineData("GET", "/api/Messages", true)]
        [InlineData("HEAD", "/api/Messages", true)]
        [InlineData("OPTIONS", "/api/Messages", true)]
        public async Task CrossOrigin_IsRejectedForUnsafeMethodsAndHubs(string method, string path, bool allowed)
        {
            var context = CreateContext(method, path);
            context.Request.Headers["Origin"] = "http://attacker.example";

            await AssertResult(context, null, allowed);
        }

        [Theory]
        // same-origin is allowed whatever the other headers say, e.g. an HTTPS proxy which rewrites Host
        [InlineData("same-origin", null, "https://public.example", true)]
        [InlineData("same-origin", "https://smtp4dev.example", "https://public.example", true)]
        [InlineData("Same-Origin", null, null, true)]
        // Other sites are rejected, even if Origin matches the request, unless it is PublicOrigin
        [InlineData("cross-site", null, "http://smtp4dev.internal", false)]
        [InlineData("same-site", null, "http://smtp4dev.internal", false)]
        [InlineData("cross-site", null, null, false)]
        [InlineData("cross-site", "https://public.example", "https://public.example", true)]
        [InlineData("same-site", "https://public.example", "https://public.example", true)]
        [InlineData("same-site", "https://public.example", "https://other.public.example", false)]
        [InlineData("cross-site", "https://public.example/path", "https://public.example", false)]
        // none and unknown values use the Origin check
        [InlineData("none", null, null, true)]
        [InlineData("none", null, "http://smtp4dev.internal", true)]
        [InlineData("none", null, "https://public.example", false)]
        [InlineData("something-new", null, "http://attacker.example", false)]
        // Without the header, an HTTPS proxy which rewrites Host needs PublicOrigin
        [InlineData(null, null, "https://public.example", false)]
        [InlineData(null, "https://public.example", "https://public.example", true)]
        public async Task Post_SecFetchSiteIsHonoured(string secFetchSite, string publicOrigin, string origin, bool allowed)
        {
            var context = CreateContext("POST", "/api/Messages/send");
            context.Request.Host = new HostString("smtp4dev.internal");
            SetHeader(context, "Sec-Fetch-Site", secFetchSite);
            SetHeader(context, "Origin", origin);

            await AssertResult(context, publicOrigin, allowed);
        }

        [Theory]
        // No Sec-Fetch-Site (Chromium): Host and port have to match, whichever of http and https
        [InlineData(null, "smtp4dev.example", null, "https://smtp4dev.example", true)]
        [InlineData(null, "smtp4dev.example:443", null, "http://smtp4dev.example", true)]
        [InlineData(null, "smtp4dev.example:80", null, "https://smtp4dev.example", true)]
        [InlineData(null, "smtp4dev.example:8443", null, "https://smtp4dev.example:8443", true)]
        [InlineData(null, "smtp4dev.example", null, "https://smtp4dev.example:8443", false)]
        [InlineData(null, "smtp4dev.example", null, "https://attacker.example", false)]
        [InlineData(null, "smtp4dev.example", null, "null", false)]
        [InlineData(null, "smtp4dev.example", null, null, true)]
        [InlineData(null, "smtp4dev.internal", "https://smtp4dev.example", "https://smtp4dev.example", true)]
        [InlineData(null, "smtp4dev.internal", "https://smtp4dev.example", "http://smtp4dev.internal", true)]
        [InlineData(null, "smtp4dev.internal", null, "https://smtp4dev.example", false)]
        // With Sec-Fetch-Site (Firefox) the same rules as other requests apply
        [InlineData("same-origin", "smtp4dev.internal", null, "https://smtp4dev.example", true)]
        [InlineData("cross-site", "smtp4dev.example", null, "https://smtp4dev.example", false)]
        public async Task WebSocketHandshake_IsChecked(string secFetchSite, string host, string publicOrigin, string origin, bool allowed)
        {
            var context = CreateContext("GET", "/hubs/notifications");
            context.Request.Host = new HostString(host);
            context.Request.Headers["Upgrade"] = "websocket";
            SetHeader(context, "Sec-Fetch-Site", secFetchSite);
            SetHeader(context, "Origin", origin);

            await AssertResult(context, publicOrigin, allowed);
        }

        [Theory]
        [InlineData("https://smtp4dev.example", true)]
        [InlineData("https://attacker.example", false)]
        public async Task Http2WebSocketHandshake_IsChecked(string origin, bool allowed)
        {
            var context = CreateContext("CONNECT", "/hubs/notifications");
            var extendedConnect = Substitute.For<IHttpExtendedConnectFeature>();
            extendedConnect.IsExtendedConnect.Returns(true);
            extendedConnect.Protocol.Returns("websocket");
            context.Features.Set(extendedConnect);
            context.Request.Headers["Origin"] = origin;

            await AssertResult(context, null, allowed);
        }

        private static void SetHeader(HttpContext context, string name, string value)
        {
            if (value != null)
            {
                context.Request.Headers[name] = value;
            }
        }

        private static DefaultHttpContext CreateContext(string method, string path)
        {
            var context = new DefaultHttpContext();
            context.Request.Method = method;
            context.Request.Path = path;
            context.Request.Scheme = "http";
            context.Request.Host = new HostString("smtp4dev.example");
            return context;
        }

        private static async Task AssertResult(HttpContext context, string publicOrigin, bool allowed)
        {
            var serverOptions = Substitute.For<IOptionsMonitor<ServerOptions>>();
            serverOptions.CurrentValue.Returns(new ServerOptions { PublicOrigin = publicOrigin });
            bool nextCalled = false;
            var middleware = new OriginCheckMiddleware(_ =>
            {
                nextCalled = true;
                return Task.CompletedTask;
            }, serverOptions);

            await middleware.InvokeAsync(context);

            Assert.Equal(allowed, nextCalled);
            Assert.Equal(allowed ? StatusCodes.Status200OK : StatusCodes.Status403Forbidden, context.Response.StatusCode);
        }
    }
}
