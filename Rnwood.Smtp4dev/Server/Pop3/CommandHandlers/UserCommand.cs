namespace Rnwood.Smtp4dev.Server.Pop3.CommandHandlers
{
	using System.Threading;
	using System.Threading.Tasks;
	using Rnwood.Smtp4dev.Server.Pop3;

	internal class UserCommand : ICommandHandler
	{
		public Task ExecuteAsync(Pop3SessionContext context, string argument, CancellationToken cancellationToken)
		{
			// USER is only valid before authentication (RFC 1939). The other handlers select the
			// mailbox from Username, so changing it here would grant access to another user's
			// mailbox without their password.
			if (context.Authenticated)
			{
				return context.WriteLineAsync("-ERR Already authenticated");
			}

			if (string.IsNullOrWhiteSpace(argument))
			{
				return context.WriteLineAsync("-ERR Missing username");
			}

			context.Username = argument.Trim();
			return context.WriteLineAsync($"+OK user {context.Username} accepted");
		}
	}
}
