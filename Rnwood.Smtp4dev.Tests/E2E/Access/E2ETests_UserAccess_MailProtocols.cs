using System;
using System.Collections.Generic;
using System.IO;
using System.Net.Sockets;
using System.Text;
using Xunit;
using Xunit.Abstractions;

namespace Rnwood.Smtp4dev.Tests.E2E.Access
{
    /// <summary>
    /// The mailbox restriction over IMAP and POP3, using raw connections so that any command can be sent in any order.
    /// </summary>
    [Collection("E2E")]
    public class E2ETests_UserAccess_MailProtocols : E2ETests
    {
        public E2ETests_UserAccess_MailProtocols(ITestOutputHelper output) : base(output)
        {
        }

        private static E2ETestOptions CreateOptions(bool restrict)
        {
            var options = new E2ETestOptions();
            var env = options.EnvironmentVariables;
            env["ServerOptions__WebAuthenticationRequired"] = "true";
            env["ServerOptions__RestrictUsersToOwnMailbox"] = restrict.ToString();
            env["ServerOptions__Users__0__IsAdmin"] = "true";
            env["ServerOptions__AuthenticationRequired"] = "true";
            env["ServerOptions__SmtpAllowAnyCredentials"] = "false";
            string[] names = { "boss", "shop1" };
            string[] mailboxes = { "Default", "Shop1" };
            for (int i = 0; i < names.Length; i++)
            {
                env[$"ServerOptions__Users__{i}__Username"] = names[i];
                env[$"ServerOptions__Users__{i}__Password"] = "secret-" + names[i];
                env[$"ServerOptions__Users__{i}__DefaultMailbox"] = mailboxes[i];
            }

            env["ServerOptions__Mailboxes__0__Name"] = "Shop1";
            env["ServerOptions__Mailboxes__0__Recipients"] = "";
            return options;
        }

        private void SendMail(E2ETestContext context, string user)
        {
            var message = new MimeKit.MimeMessage();
            message.From.Add(MimeKit.MailboxAddress.Parse("from@example.com"));
            message.To.Add(MimeKit.MailboxAddress.Parse("to@example.com"));
            message.Subject = "mail of " + user;
            message.Body = new MimeKit.TextPart("plain") { Text = "body" };

            using var smtp = CreateSmtpClientWithLogging();
            smtp.CheckCertificateRevocation = false;
            smtp.ServerCertificateValidationCallback = (_, _, _, _) => true;
            smtp.Connect("localhost", context.SmtpPortNumber, MailKit.Security.SecureSocketOptions.StartTls);
            smtp.Authenticate(user, "secret-" + user);
            smtp.Send(message);
            smtp.Disconnect(true);
        }

        private sealed class LineClient : IDisposable
        {
            private readonly TcpClient client;
            private readonly StreamReader reader;
            private readonly Stream stream;
            private readonly ITestOutputHelper output;

            // The address in the server's startup output is not necessarily reachable, for example when
            // the port is published by Docker, so fall back to the loopback addresses.
            private static TcpClient Connect(string host, int port)
            {
                SocketException failure = null;
                foreach (string candidate in new[] { host, "127.0.0.1", "::1" })
                {
                    var result = new TcpClient();
                    try
                    {
                        result.Connect(candidate, port);
                        return result;
                    }
                    catch (SocketException e)
                    {
                        result.Dispose();
                        failure = e;
                    }
                }

                throw failure;
            }

            public LineClient(ITestOutputHelper output, string host, int port)
            {
                this.output = output;
                client = Connect(host, port);
                client.ReceiveTimeout = 10000;
                stream = client.GetStream();
                reader = new StreamReader(stream, new UTF8Encoding(false));
                ReadLine();
            }

            public string ReadLine()
            {
                string line = reader.ReadLine() ?? throw new EndOfStreamException();
                output.WriteLine("S: " + line);
                return line;
            }

            public void WriteLine(string line)
            {
                output.WriteLine("C: " + line);
                byte[] bytes = Encoding.UTF8.GetBytes(line + "\r\n");
                stream.Write(bytes, 0, bytes.Length);
            }

            /// <summary>Sends a POP3 command and returns the status line.</summary>
            public string Pop3(string command)
            {
                WriteLine(command);
                return ReadLine();
            }

            /// <summary>Reads the rest of a POP3 multi-line response.</summary>
            public string Pop3Body()
            {
                var result = new StringBuilder();
                for (string line = ReadLine(); line != "."; line = ReadLine())
                {
                    result.AppendLine(line);
                }

                return result.ToString();
            }

            /// <summary>Sends an IMAP command and returns everything up to and including its tagged response.</summary>
            public string Imap(string command)
            {
                WriteLine("tag " + command);
                var result = new StringBuilder();
                string line;
                do
                {
                    line = ReadLine();
                    result.AppendLine(line);
                } while (!line.StartsWith("tag "));

                return result.ToString();
            }

            public void Dispose() => client.Dispose();
        }

        private static void WaitForPop3Message(ITestOutputHelper output, E2ETestContext context, string user)
        {
            for (int i = 0; i < 50; i++)
            {
                using var pop = new LineClient(output, context.Pop3Host, context.Pop3PortNumber);
                pop.Pop3("USER " + user);
                pop.Pop3("PASS secret-" + user);
                if (!pop.Pop3("STAT").StartsWith("+OK 0 "))
                {
                    return;
                }

                System.Threading.Thread.Sleep(200);
            }

            throw new TimeoutException("No message for " + user);
        }

        // These protocols have no admin view, with or without the restriction
        [Theory]
        [InlineData(false)]
        [InlineData(true)]
        public void Pop3_GivesOnlyOwnMailbox(bool restrict)
        {
            RunE2ETest(context =>
            {
                SendMail(context, "boss");
                SendMail(context, "shop1");
                WaitForPop3Message(output, context, "boss");
                WaitForPop3Message(output, context, "shop1");

                // Another user's mailbox needs that user's password
                foreach (string name in new[] { "boss", "nobody" })
                {
                    using var pop = new LineClient(output, context.Pop3Host, context.Pop3PortNumber);
                    pop.Pop3("USER " + name);
                    Assert.StartsWith("-ERR", pop.Pop3("PASS secret-shop1"));
                    Assert.StartsWith("-ERR", pop.Pop3("RETR 1"));
                }

                foreach ((string user, string other) in new[] { ("shop1", "boss"), ("boss", "shop1") })
                {
                    using var pop = new LineClient(output, context.Pop3Host, context.Pop3PortNumber);
                    pop.Pop3("USER " + user);
                    Assert.StartsWith("+OK", pop.Pop3("PASS secret-" + user));

                    // Switching user after login
                    Assert.StartsWith("-ERR", pop.Pop3("USER " + other));

                    // Admins too only get their own mailbox over POP3
                    Assert.StartsWith("+OK 1 ", pop.Pop3("STAT"));
                    Assert.StartsWith("+OK", pop.Pop3("RETR 1"));
                    string content = pop.Pop3Body();
                    Assert.Contains("mail of " + user, content);
                    Assert.DoesNotContain("mail of " + other, content);
                }
            }, CreateOptions(restrict));
        }

        // These protocols have no admin view, with or without the restriction
        [Theory]
        [InlineData(false)]
        [InlineData(true)]
        public void Imap_GivesOnlyOwnMailbox(bool restrict)
        {
            RunE2ETest(context =>
            {
                SendMail(context, "boss");
                SendMail(context, "shop1");
                WaitForPop3Message(output, context, "boss");
                WaitForPop3Message(output, context, "shop1");

                LineClient Connect() => new(output, "localhost", context.ImapPortNumber);

                using (LineClient imap = Connect())
                {
                    Assert.Contains("tag NO", imap.Imap("LOGIN boss secret-shop1"));
                    Assert.DoesNotContain("tag OK", imap.Imap("SELECT INBOX"));
                }

                // Names which only a culture-aware comparison takes for the configured one must not
                // log in and then be looked up as an unknown user, which gets the default mailbox.
                foreach (string name in new[] { "shop1\u00AD", "sh\u0001op1" })
                {
                    using LineClient imap = Connect();
                    if (imap.Imap($"LOGIN \"{name}\" secret-shop1").Contains("tag OK"))
                    {
                        imap.Imap("SELECT INBOX");
                        Assert.DoesNotContain("mail of boss", imap.Imap("FETCH 1:* (BODY.PEEK[HEADER])"));
                    }
                }

                foreach ((string user, string other) in new[] { ("SHOP1", "boss"), ("boss", "shop1") })
                {
                    using LineClient imap = Connect();
                    Assert.Contains("tag OK", imap.Imap($"LOGIN {user} secret-{user.ToLowerInvariant()}"));

                    // Switching user after login
                    Assert.Contains("tag NO", imap.Imap($"LOGIN {other} secret-{other}"));
                    Assert.DoesNotContain("tag OK", imap.Imap("AUTHENTICATE PLAIN"));

                    Assert.Contains("* 1 EXISTS", imap.Imap("SELECT INBOX"));
                    string content = imap.Imap("FETCH 1:* (BODY.PEEK[])");
                    Assert.Contains("mail of " + user.ToLowerInvariant(), content);
                    Assert.DoesNotContain("mail of " + other, content);
                    Assert.DoesNotContain(other, imap.Imap("LIST \"\" \"*\""), StringComparison.OrdinalIgnoreCase);
                }
            }, CreateOptions(restrict));
        }
    }
}
