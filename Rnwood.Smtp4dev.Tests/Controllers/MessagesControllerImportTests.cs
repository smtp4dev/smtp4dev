using System.IO;
using System.Linq;
using System.Text;
using System.Threading.Tasks;
using AwesomeAssertions;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using NSubstitute;
using Rnwood.Smtp4dev.Controllers;
using Rnwood.Smtp4dev.Data;
using Rnwood.Smtp4dev.DbModel;
using Rnwood.Smtp4dev.Server;
using Rnwood.Smtp4dev.Tests.DBMigrations.Helpers;
using Xunit;

namespace Rnwood.Smtp4dev.Tests.Controllers
{
    public class MessagesControllerImportTests
    {
        private const string Eml = "From: from@example.com\r\nTo: to@example.com\r\nSubject: imported\r\n\r\nbody\r\n";

        [Theory]
        [InlineData(null, "INBOX")]
        [InlineData("", "INBOX")]
        [InlineData("inbox", "INBOX")]
        [InlineData("Sent", "Sent")]
        [InlineData("Projects/2026", "Projects/2026")]
        public async Task ImportMessage_StoresInRequestedFolder(string folderName, string expected)
        {
            using var db = new SqliteInMemory();
            using var context = CreateContext(db);
            AddMailbox(context, "Shop", MailboxFolder.INBOX, MailboxFolder.SENT, "Projects/2026");

            ActionResult<System.Guid> result = await CreateController(context).ImportMessage("Shop", folderName);

            result.Result.Should().BeOfType<OkObjectResult>();
            Message message = context.Messages.Include(m => m.MailboxFolder).Single();
            message.MailboxFolder.Name.Should().Be(expected);
        }

        [Theory]
        [InlineData("Shop", "Missing")]
        [InlineData("Shop", "sent")]
        [InlineData("NewMailbox", "Missing")]
        public async Task ImportMessage_UnknownFolder_IsNotFoundAndNothingIsStored(string mailboxName, string folderName)
        {
            using var db = new SqliteInMemory();
            using var context = CreateContext(db);
            AddMailbox(context, "Shop", MailboxFolder.INBOX, MailboxFolder.SENT);

            ActionResult<System.Guid> result = await CreateController(context).ImportMessage(mailboxName, folderName);

            result.Result.Should().BeOfType<NotFoundObjectResult>();
            context.Messages.Should().BeEmpty();
            context.Mailboxes.Select(m => m.Name).Should().Equal("Shop");
            context.MailboxFolders.Should().HaveCount(2);
        }

        [Theory]
        [InlineData("INBOX")]
        [InlineData("Sent")]
        public async Task ImportMessage_NewMailbox_GetsDefaultFolders(string folderName)
        {
            using var db = new SqliteInMemory();
            using var context = CreateContext(db);

            await CreateController(context).ImportMessage("NewMailbox", folderName);

            Message message = context.Messages.Include(m => m.MailboxFolder).Include(m => m.Mailbox).Single();
            message.Mailbox.Name.Should().Be("NewMailbox");
            message.MailboxFolder.Name.Should().Be(folderName);
            context.MailboxFolders.Select(f => f.Name).Should().BeEquivalentTo(new[] { "INBOX", "Sent" });
        }

        private static Smtp4devDbContext CreateContext(SqliteInMemory db) => new(db.ContextOptions);

        private static void AddMailbox(Smtp4devDbContext context, string name, params string[] folders)
        {
            var mailbox = new Mailbox { Name = name };
            context.Mailboxes.Add(mailbox);
            foreach (string folder in folders)
            {
                context.MailboxFolders.Add(new MailboxFolder { Name = folder, Mailbox = mailbox });
            }

            context.SaveChanges();
        }

        private static MessagesController CreateController(Smtp4devDbContext context)
        {
            var repository = Substitute.For<IMessagesRepository>();
            repository.DbContext.Returns(context);
            var httpContext = new DefaultHttpContext();
            httpContext.Request.Body = new MemoryStream(Encoding.ASCII.GetBytes(Eml));

            return new MessagesController(repository, null, new MimeProcessingService())
            {
                ControllerContext = new ControllerContext { HttpContext = httpContext }
            };
        }
    }
}
