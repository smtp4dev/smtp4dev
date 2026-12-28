using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Http;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E
{
    public class E2ETests_OriginCheck : E2ETests
    {
        private static readonly Guid Id = Guid.Parse("7476cf62-03e4-4d58-93ac-1cd143ba8653");

        private static readonly (string Method, string Path)[] StateChangingRequests =
        {
            ("POST", "api/Messages/send"),
            ("POST", $"api/Messages/{Id}/reply"),
            ("POST", $"api/Messages/{Id}/relay"),
            ("POST", $"api/Messages/{Id}/markRead"),
            ("POST", "api/Messages/markAllRead"),
            ("POST", $"api/Messages/{Id}/analysis"),
            ("GET", $"api/Messages/{Id}/analysis"),
            ("PUT", "api/Messages"),
            ("DELETE", $"api/Messages/{Id}"),
            ("DELETE", "api/Messages/*"),
            ("DELETE", $"api/Sessions/{Id}"),
            ("DELETE", "api/Sessions/*"),
            ("POST", "api/Server"),
            ("DELETE", "api/ServerLog"),
            ("POST", "hubs/notifications/negotiate?negotiateVersion=1"),
            ("POST", "hubs/notifications?id=unknown"),
            ("DELETE", "hubs/notifications?id=unknown"),
            ("GET", "hubs/notifications?id=unknown")
        };

        public E2ETests_OriginCheck(ITestOutputHelper output) : base(output)
        {
        }

        [Theory]
        [InlineData("")]
        [InlineData("/smtp4dev")]
        public void CrossOriginRequestsAreRejected(string basePath)
        {
            RunE2ETest(context =>
            {
                using var client = new HttpClient();
                var baseUrl = new Uri(context.BaseUrl.AbsoluteUri.TrimEnd('/') + "/");

                foreach (var (method, path) in StateChangingRequests)
                {
                    var url = new Uri(baseUrl, path);

                    Assert.True(Send(client, method, url, "http://attacker.example") == HttpStatusCode.Forbidden,
                        $"Cross-origin {method} {path} was not rejected");
                    Assert.True(Send(client, method, url, url.GetLeftPart(UriPartial.Authority)) != HttpStatusCode.Forbidden,
                        $"Same-origin {method} {path} was rejected");
                    Assert.True(Send(client, method, url, null) != HttpStatusCode.Forbidden,
                        $"{method} {path} without Origin was rejected");
                }
            }, new E2ETestOptions { InMemoryDB = true, BasePath = basePath });
        }

        [Fact]
        public void HttpsProxyWhichRewritesHostWorksWithoutPublicOrigin()
        {
            RunE2ETest(context =>
            {
                using var client = new HttpClient();
                var baseUrl = new Uri(context.BaseUrl.AbsoluteUri.TrimEnd('/') + "/");

                // What a browser on https://public.example sends; Host is the address the proxy connects to.
                foreach (var (method, path) in StateChangingRequests)
                {
                    var url = new Uri(baseUrl, path);
                    Assert.True(Send(client, method, url, "https://public.example", "same-origin") != HttpStatusCode.Forbidden,
                        $"Same-origin {method} {path} was rejected");
                    Assert.True(Send(client, method, url, "https://public.example", "cross-site") == HttpStatusCode.Forbidden,
                        $"Cross-site {method} {path} was not rejected");
                }
            }, new E2ETestOptions { InMemoryDB = true });
        }

        [Fact]
        public void ConfiguredPublicOriginIsAccepted()
        {
            RunE2ETest(context =>
            {
                using var client = new HttpClient();
                var url = new Uri(new Uri(context.BaseUrl.AbsoluteUri.TrimEnd('/') + "/"), "api/Messages/markAllRead");

                Assert.Equal(HttpStatusCode.OK, Send(client, "POST", url, "https://smtp4dev.example"));
                Assert.Equal(HttpStatusCode.Forbidden, Send(client, "POST", url, url.GetLeftPart(UriPartial.Authority)));
            }, new E2ETestOptions
            {
                InMemoryDB = true,
                EnvironmentVariables = new Dictionary<string, string> { ["ServerOptions__PublicOrigin"] = "https://smtp4dev.example" }
            });
        }

        private static HttpStatusCode Send(HttpClient client, string method, Uri url, string origin, string secFetchSite = null)
        {
            using var request = new HttpRequestMessage(new HttpMethod(method), url);
            if (origin != null)
            {
                request.Headers.Add("Origin", origin);
            }

            if (secFetchSite != null)
            {
                request.Headers.Add("Sec-Fetch-Site", secFetchSite);
            }

            using var response = client.Send(request, HttpCompletionOption.ResponseHeadersRead);
            return response.StatusCode;
        }
    }
}
