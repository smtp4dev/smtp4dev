using System.Threading.Tasks;
using Microsoft.AspNetCore.Http;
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
        [InlineData("GET", "/api/Messages", true)]
        [InlineData("HEAD", "/api/Messages", true)]
        [InlineData("OPTIONS", "/api/Messages", true)]
        public async Task CrossOrigin_IsRejectedForUnsafeMethodsAndHubs(string method, string path, bool allowed)
        {
            var context = CreateContext(method, path);
            context.Request.Headers["Origin"] = "http://attacker.example";

            await AssertResult(context, null, allowed);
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
