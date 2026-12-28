using System;
using System.Linq;
using System.Security.Claims;
using Rnwood.Smtp4dev.Server.Settings;

namespace Rnwood.Smtp4dev.Access
{
    /// <summary>
    /// What a web/API user may see and change. Always resolved from the current settings, so changes apply immediately.
    /// </summary>
    public sealed record UserAccess
    {
        private static readonly UserAccess Full = new() { IsAdmin = true };
        private static readonly UserAccess None = new();

        private UserAccess()
        {
        }

        /// <summary>
        /// True if the user can access every mailbox, the sessions, the server log and the settings.
        /// </summary>
        public bool IsAdmin { get; private init; }

        /// <summary>
        /// The only mailbox available to a user who is not an admin.
        /// </summary>
        public string MailboxName { get; private init; }

        public bool CanAccessMailbox(string mailboxName)
        {
            return IsAdmin || (MailboxName != null && string.Equals(MailboxName, mailboxName, StringComparison.Ordinal));
        }

        public static UserAccess Resolve(ServerOptions options, ClaimsPrincipal principal)
        {
            if (!IsRestrictionActive(options))
            {
                return Full;
            }

            string username = principal?.Identity?.IsAuthenticated == true ? principal.Identity.Name : null;
            UserOptions user = FindUser(options, username);

            if (user == null)
            {
                return None;
            }

            return user.IsAdmin
                ? Full
                : new UserAccess { MailboxName = string.IsNullOrEmpty(user.DefaultMailbox) ? MailboxOptions.DEFAULTNAME : user.DefaultMailbox };
        }

        /// <summary>
        /// The restriction needs to know who the user is, so it only applies when web authentication is required.
        /// </summary>
        public static bool IsRestrictionActive(ServerOptions options)
        {
            return options.RestrictUsersToOwnMailbox && options.WebAuthenticationRequired;
        }

        /// <summary>
        /// The one user a name stands for. Login and access checks must agree on it.
        /// </summary>
        public static UserOptions FindUser(ServerOptions options, string username)
        {
            return username == null
                ? null
                : options.Users?.FirstOrDefault(u => username.Equals(u.Username, StringComparison.OrdinalIgnoreCase));
        }

        public static bool HasAdmin(UserOptions[] users)
        {
            return users?.Any(u => u.IsAdmin) ?? false;
        }
    }
}
