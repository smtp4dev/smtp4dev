namespace Rnwood.Smtp4dev.Server.Pop3.CommandHandlers
{
	using System;
	using System.Linq;
	using System.Threading;
	using System.Threading.Tasks;
	using Rnwood.Smtp4dev.Server.Pop3;

	internal class PassCommand : ICommandHandler
	{
		public Task ExecuteAsync(Pop3SessionContext context, string argument, CancellationToken cancellationToken)
		{
			if (string.IsNullOrEmpty(context.Username) || string.IsNullOrEmpty(argument))
			{
				return context.WriteLineAsync("-ERR Authentication failed");
			}

			// When authentication is enforced, verify the password against the configured
			// user, matching the IMAP handler. POP3 had no equivalent of the explicit
			// "allow any credentials" mode (SmtpAllowAnyCredentials) and effectively always
			// accepted any password, allowing a client to authenticate as any user and read
			// or delete that user's mailbox.
			if (context.Options.AuthenticationRequired)
			{
				var user = context.Options.Users?.FirstOrDefault(u =>
					string.Equals(u.Username, context.Username, StringComparison.OrdinalIgnoreCase));
				if (user == null || !string.Equals(argument, user.Password, StringComparison.Ordinal))
				{
					return context.WriteLineAsync("-ERR Authentication failed");
				}
			}

			context.Authenticated = true;
			return context.WriteLineAsync("+OK Authentication successful");
		}
	}
}
