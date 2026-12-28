using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Rnwood.Smtp4dev.Data;
using Rnwood.Smtp4dev.DbModel;
using Rnwood.Smtp4dev.Server;
using Rnwood.Smtp4dev.Server.Settings;
using Rnwood.Smtp4dev.Tests.TestHelpers;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.Server
{
    public class ImapUserAccessTests
    {
        [Theory]
        [InlineData(true, false)]
        [InlineData(false, true)]
        public void UserRemovedDuringSession_GetsDefaultMailboxOnlyWithoutAuthentication(bool authenticationRequired, bool seesDefault)
        {
            using var connection = new SqliteConnection("Data Source=:memory:");
            connection.Open();
            var dbOptions = new DbContextOptionsBuilder<Smtp4devDbContext>().UseSqlite(connection).Options;
            using (var db = new Smtp4devDbContext(dbOptions))
            {
                db.Database.Migrate();
                var mailbox = new Mailbox { Name = MailboxOptions.DEFAULTNAME };
                var inbox = new MailboxFolder { Name = MailboxFolder.INBOX, Mailbox = mailbox };
                db.Add(new DbModel.Message
                {
                    Id = Guid.NewGuid(),
                    Mailbox = mailbox,
                    MailboxFolder = inbox,
                    ImapUid = 1,
                    Subject = "admin mail",
                    Data = Encoding.ASCII.GetBytes("Subject: admin mail\r\n\r\nbody\r\n")
                });
                db.SaveChanges();
            }

            var services = new ServiceCollection();
            services.AddScoped<IMessagesRepository>(_ => new MessagesRepository(null, null, new Smtp4devDbContext(dbOptions)));
            using var provider = services.BuildServiceProvider();

            int port = GetFreePort();
            var options = new ServerOptions
            {
                ImapPort = port,
                DisableIPv6 = true,
                HostName = "localhost",
                AuthenticationRequired = authenticationRequired,
                Users = new[] { new UserOptions { Username = "shop", Password = "secret", DefaultMailbox = "Shop" } }
            };
            var server = new ImapServer(new TestOptionsMonitor<ServerOptions>(options), null, provider.GetRequiredService<IServiceScopeFactory>());
            server.TryStart();
            try
            {
                using var client = new TcpClient("127.0.0.1", port) { ReceiveTimeout = 10000 };
                using var reader = new StreamReader(client.GetStream(), Encoding.UTF8);
                using var writer = new StreamWriter(client.GetStream(), new UTF8Encoding(false)) { NewLine = "\r\n", AutoFlush = true };
                reader.ReadLine();

                string Send(string command)
                {
                    writer.WriteLine("tag " + command);
                    var response = new StringBuilder();
                    string line;
                    do
                    {
                        line = reader.ReadLine() ?? throw new EndOfStreamException(response.ToString());
                        response.AppendLine(line);
                    } while (!line.StartsWith("tag "));

                    return response.ToString();
                }

                Assert.Contains("tag OK", Send("LOGIN shop secret"));
                options.Users = [];

                string select = Send("SELECT INBOX");
                Assert.Equal(seesDefault, select.Contains("* 1 EXISTS"));
                if (!seesDefault)
                {
                    Assert.DoesNotContain("tag OK", select);
                }
            }
            finally
            {
                server.Stop();
            }
        }

        private static int GetFreePort()
        {
            var listener = new TcpListener(IPAddress.Loopback, 0);
            listener.Start();
            int port = ((IPEndPoint)listener.LocalEndpoint).Port;
            listener.Stop();
            return port;
        }
    }
}
