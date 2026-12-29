//! CLI, environment and appsettings.json layering compatible with smtp4dev (.NET).
use crate::model::*;
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::env;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

pub const DEFAULT_APPSETTINGS: &str = include_str!("../../../appsettings.json");
/// Complete build version: release/prerelease version from CI, or a
/// `<cargo version>-dev+<git hash>` identifier for local builds.
pub const VERSION: &str = env!("SMTP4DEV_BUILD_VERSION");
/// Informational version shown in the UI, logs, CLI and `/api/Version`.
pub const INFO_VERSION: &str = env!("SMTP4DEV_BUILD_VERSION");
/// Assembly-style version returned by `/api/Version`.
pub const ASSEMBLY_VERSION: &str = env!("SMTP4DEV_ASSEMBLY_VERSION");
/// Compiler runtime description captured by build.rs instead of a hand-written constant.
pub const RUSTC_VERSION: &str = env!("SMTP4DEV_RUSTC_VERSION");

/// Constant-time byte/string equality for credential checks (length is not secret
/// for our stored users, but byte values are compared without early exit).
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let mut diff = a.len() ^ b.len();
    let max = a.len().max(b.len());
    for i in 0..max {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TlsMode {
    None,
    StartTls,
    ImplicitTls,
}

impl TlsMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "starttls" => Ok(Self::StartTls),
            "implicittls" => Ok(Self::ImplicitTls),
            other => bail!("Invalid TLS mode '{other}'. Valid options: None, StartTls, ImplicitTls."),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::StartTls => "StartTls",
            Self::ImplicitTls => "ImplicitTls",
        }
    }
}

/// Default HTML validation configuration from the upstream `appsettings.json`.
pub const DEFAULT_HTML_VALIDATE_CONFIG: &str =
    r#"{ "$schema": "https://html-validate.org/schemas/config.json", "extends": [ "html-validate:recommended" ]}"#;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServerOptions {
    pub urls: Option<String>,
    pub public_origin: Option<String>,
    pub port: i32,
    pub allow_remote_connections: bool,
    pub bind_address: Option<String>,
    pub database: String,
    pub number_of_messages_to_keep: i32,
    pub number_of_sessions_to_keep: i32,
    pub base_path: String,
    pub tls_mode: TlsMode,
    pub imap_tls_mode: TlsMode,
    pub pop3_tls_mode: TlsMode,
    pub ssl_protocols: Option<String>,
    pub tls_cipher_suites: String,
    pub tls_certificate_store_thumbprint: Option<String>,
    pub tls_certificate: Option<String>,
    pub tls_certificate_private_key: Option<String>,
    pub tls_certificate_password: String,
    pub host_name: String,
    pub imap_port: Option<i32>,
    pub pop3_port: Option<i32>,
    pub recreate_db: bool,
    pub lock_settings: bool,
    pub disable_message_sanitisation: bool,
    pub credentials_validation_expression: Option<String>,
    pub authentication_required: bool,
    pub secure_connection_required: bool,
    pub smtp_allow_any_credentials: bool,
    pub recipient_validation_expression: Option<String>,
    pub message_validation_expression: Option<String>,
    pub command_validation_expression: Option<String>,
    pub disable_ipv6: bool,
    pub users: Vec<UserOptions>,
    pub web_authentication_required: bool,
    /// With web authentication required, users who are not admins reach only their own mailbox.
    pub restrict_users_to_own_mailbox: bool,
    pub deliver_messages_to_users_default_mailbox: bool,
    pub smtp_enabled_auth_types_when_not_secure_connection: String,
    pub smtp_enabled_auth_types_when_secure_connection: String,
    pub mailboxes: Vec<MailboxOptions>,
    pub html_validate_config: Option<String>,
    pub disable_html_validation: bool,
    pub disable_html_compatibility_check: bool,
    pub spam_scoring_enabled: bool,
    pub spam_scoring_config_path: String,
    /// Grammar checker backend: "LanguageTool" (default, WASI multilingual), "Harper" (English dialects), or "Off".
    pub grammar_checker: String,
    /// Language code for grammar checking (Harper: en/en-GB/en-AU/en-CA/en-IN; LanguageTool: 33 language codes, English bundled and others downloaded on first use).
    pub grammar_language: String,
    pub max_message_size: Option<i64>,
    pub validate_bare_line_feed: bool,
    pub pop3_secure_connection_required: bool,
    pub deliver_to_stdout: String,
    pub exit_after_messages: Option<i32>,
    pub oauth2_authority: Option<String>,
    pub oauth2_audience: Option<String>,
    pub oauth2_issuer: Option<String>,
}

impl ServerOptions {
    /// The users whose password may log `username` in over IMAP or POP3. The session's mailbox
    /// comes from the first entry with the name, so when users are restricted to their own
    /// mailbox only that entry's password counts.
    pub fn login_candidates(&self, username: &str) -> &[crate::model::UserOptions] {
        if !self.restrict_users_to_own_mailbox {
            return &self.users;
        }
        match self.users.iter().position(|u| u.username.eq_ignore_ascii_case(username)) {
            Some(i) => std::slice::from_ref(&self.users[i]),
            None => &[],
        }
    }
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            urls: Some("http://localhost:5000".to_string()),
            public_origin: None,
            port: 25,
            allow_remote_connections: running_in_container(),
            bind_address: None,
            database: "database.db".into(),
            number_of_messages_to_keep: 100,
            number_of_sessions_to_keep: 100,
            base_path: "/".into(),
            tls_mode: TlsMode::None,
            imap_tls_mode: TlsMode::None,
            pop3_tls_mode: TlsMode::None,
            ssl_protocols: None,
            tls_cipher_suites: String::new(),
            tls_certificate_store_thumbprint: None,
            tls_certificate: None,
            tls_certificate_private_key: None,
            tls_certificate_password: String::new(),
            host_name: default_hostname(),
            imap_port: Some(143),
            pop3_port: Some(110),
            recreate_db: false,
            lock_settings: false,
            disable_message_sanitisation: false,
            credentials_validation_expression: None,
            authentication_required: false,
            secure_connection_required: false,
            smtp_allow_any_credentials: false,
            recipient_validation_expression: None,
            message_validation_expression: None,
            command_validation_expression: None,
            disable_ipv6: false,
            users: Vec::new(),
            web_authentication_required: false,
            restrict_users_to_own_mailbox: false,
            deliver_messages_to_users_default_mailbox: true,
            smtp_enabled_auth_types_when_not_secure_connection: "PLAIN,LOGIN,CRAM-MD5".into(),
            smtp_enabled_auth_types_when_secure_connection: "PLAIN,LOGIN,CRAM-MD5".into(),
            mailboxes: Vec::new(),
            html_validate_config: Some(DEFAULT_HTML_VALIDATE_CONFIG.to_string()),
            disable_html_validation: false,
            disable_html_compatibility_check: false,
            spam_scoring_enabled: true,
            spam_scoring_config_path: String::new(),
            grammar_checker: "LanguageTool".into(),
            grammar_language: "en".into(),
            max_message_size: None,
            validate_bare_line_feed: false,
            pop3_secure_connection_required: false,
            deliver_to_stdout: String::new(),
            exit_after_messages: None,
            oauth2_authority: None,
            oauth2_audience: None,
            oauth2_issuer: None,
        }
    }
}

/// True inside a container. There the mail listeners must accept connections
/// from outside the container's own loopback interface or published ports stop
/// working, so `AllowRemoteConnections` defaults to true. Natively it defaults
/// to false. Explicit settings always win over this default.
pub fn running_in_container() -> bool {
    detect_container(|name| env::var(name).ok(), |path| Path::new(path).exists())
}

fn detect_container(var: impl Fn(&str) -> Option<String>, exists: impl Fn(&str) -> bool) -> bool {
    var("DOTNET_RUNNING_IN_CONTAINER").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        || var("KUBERNETES_SERVICE_HOST").is_some_and(|v| !v.is_empty())
        || exists("/.dockerenv")
        || exists("/run/.containerenv")
}

impl ServerOptions {
    /// True when the SMTP, IMAP and POP3 listeners accept connections from other machines.
    pub fn mail_reachable_remotely(&self) -> bool {
        match self.bind_address.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            Some(address) => !address.parse::<IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback()),
            None => self.allow_remote_connections,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RelayOptions {
    pub smtp_server: String,
    pub smtp_port: i32,
    pub tls_mode: String,
    pub automatic_emails: Vec<String>,
    pub automatic_relay_expression: Option<String>,
    pub sender_address: String,
    pub login: String,
    pub password: String,
    pub ssl_cipher_suites_policy: Vec<String>,
    pub check_certificate_revocation: bool,
}

impl Default for RelayOptions {
    fn default() -> Self {
        Self {
            smtp_server: String::new(),
            smtp_port: 25,
            tls_mode: "Auto".into(),
            automatic_emails: Vec::new(),
            automatic_relay_expression: None,
            sender_address: String::new(),
            login: String::new(),
            password: String::new(),
            ssl_cipher_suites_policy: Vec::new(),
            check_certificate_revocation: true,
        }
    }
}

impl RelayOptions {
    pub fn is_enabled(&self) -> bool {
        !self.smtp_server.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DesktopOptions {
    pub minimise_to_tray_icon: bool,
}

impl Default for DesktopOptions {
    fn default() -> Self {
        Self { minimise_to_tray_icon: true }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClientOptions {
    pub page_size: i32,
    pub auto_view_new_messages: bool,
    pub dark_mode: String,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self { page_size: 30, auto_view_new_messages: false, dark_mode: "follow".into() }
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub server: ServerOptions,
    pub relay: RelayOptions,
    pub desktop: DesktopOptions,
    pub client: ClientOptions,
    pub raw: Value,
    /// Configuration tree after loading defaults + the user settings file,
    /// before environment/CLI overrides. Persisting editable settings starts
    /// from this tree so one-shot/overridden runtime options (for example
    /// `--recreatedb`) are never accidentally written into the user file.
    pub base_raw: Value,
    pub data_dir: PathBuf,
    pub content_root: PathBuf,
    pub editable_settings_path: Option<PathBuf>,
    pub no_user_settings: bool,
    pub debug_settings: bool,
    pub install_path: Option<String>,
    pub tui: bool,
    pub is_desktop: bool,
}

/// Values overridden by CLI parse, kept for --debugsettings.
#[derive(Debug, Default)]
pub struct CliOptions {
    pub overrides: Map<String, Value>,
    pub urls: Option<String>,
    pub no_user_settings: bool,
    pub debug_settings: bool,
    pub base_app_data_path: Option<String>,
    pub install_path: Option<String>,
    pub application_name: Option<String>,
    pub use_tui: bool,
    pub help: bool,
    pub bad_args: Vec<String>,
    pub error: Option<String>,
    pub service: bool,
    pub install_service: bool,
    pub uninstall_service: bool,
    pub positional_users: Vec<UserOptions>,
    pub positional_mailboxes: Vec<MailboxOptions>,
}

const VALUE_OPTIONS: &[(&str, &str)] = &[
    ("baseappdatapath", "baseappdatapath"),
    ("hostname", "ServerOptions.HostName"),
    ("bindaddress", "ServerOptions.BindAddress"),
    ("smtpport", "ServerOptions.Port"),
    ("db", "ServerOptions.Database"),
    ("messagestokeep", "ServerOptions.NumberOfMessagesToKeep"),
    ("sessionstokeep", "ServerOptions.NumberOfSessionsToKeep"),
    ("tlsmode", "ServerOptions.TlsMode"),
    ("tlscertificatestorethumbprint", "ServerOptions.TlsCertificateStoreThumbprint"),
    ("tlscertificate", "ServerOptions.TlsCertificate"),
    ("tlscertificateprivatekey", "ServerOptions.TlsCertificatePrivateKey"),
    ("tlscertificatepassword", "ServerOptions.TlsCertificatePassword"),
    ("relaysmtpserver", "RelayOptions.SmtpServer"),
    ("relaysmtpport", "RelayOptions.SmtpPort"),
    ("relayautomaticallyemails", "RelayOptions.AutomaticEmailsString"),
    ("relaysenderaddress", "RelayOptions.SenderAddress"),
    ("relayusername", "RelayOptions.Login"),
    ("relaypassword", "RelayOptions.Password"),
    ("relaytlsmode", "RelayOptions.TlsMode"),
    ("imapport", "ServerOptions.ImapPort"),
    ("imaptlsmode", "ServerOptions.ImapTlsMode"),
    ("pop3port", "ServerOptions.Pop3Port"),
    ("pop3tlsmode", "ServerOptions.Pop3TlsMode"),
    ("urls", "Urls"),
    ("basepath", "ServerOptions.BasePath"),
    ("installpath", "installpath"),
    ("smtpauthTypesNotSecure", "ServerOptions.SmtpEnabledAuthTypesWhenNotSecureConnection"),
    ("smtpauthTypesSecure", "ServerOptions.SmtpEnabledAuthTypesWhenSecureConnection"),
    ("sslprotocols", "ServerOptions.SslProtocols"),
    ("tlsciphersuites", "ServerOptions.TlsCipherSuites"),
    ("htmlvalidateconfigfile", "ServerOptions.HtmlValidateConfig"),
    ("maxmessagesize", "ServerOptions.MaxMessageSize"),
    ("delivertostdout", "ServerOptions.DeliverToStdout"),
    ("exitafter", "ServerOptions.ExitAfterMessages"),
    ("oauth2authority", "ServerOptions.OAuth2Authority"),
    ("oauth2audience", "ServerOptions.OAuth2Audience"),
    ("oauth2issuer", "ServerOptions.OAuth2Issuer"),
    ("spamscoringconfigpath", "ServerOptions.SpamScoringConfigPath"),
    ("grammarchecker", "ServerOptions.GrammarChecker"),
    ("grammarlanguage", "ServerOptions.GrammarLanguage"),
];

const FLAG_OPTIONS: &[(&str, &str)] = &[
    ("allowremoteconnections", "ServerOptions.AllowRemoteConnections"),
    ("disableipv6", "ServerOptions.DisableIPv6"),
    ("pop3secureconnectionrequired", "ServerOptions.Pop3SecureConnectionRequired"),
    ("nousersettings", "nousersettings"),
    ("debugsettings", "debugsettings"),
    ("recreatedb", "ServerOptions.RecreateDb"),
    ("locksettings", "ServerOptions.LockSettings"),
    ("disablemessagesanitisation", "ServerOptions.DisableMessageSanitisation"),
    ("authenticationrequired", "ServerOptions.AuthenticationRequired"),
    ("secureconnectionrequired", "ServerOptions.SecureConnectionRequired"),
    ("smtpallowanycredentials", "ServerOptions.SmtpAllowAnyCredentials"),
    ("webauthenticationrequired", "ServerOptions.WebAuthenticationRequired"),
    ("restrictuserstoownmailbox", "ServerOptions.RestrictUsersToOwnMailbox"),
    ("delivermessagestousersdefaultmailbox", "ServerOptions.DeliverMessagesToUsersDefaultMailbox"),
    ("tui", "tui"),
    ("spamscoringenabled", "ServerOptions.SpamScoringEnabled"),
];

/// Parse args exactly in the style of Mono.Options used by CommandLineParser.cs.
pub fn parse_cli(args: &[String], is_desktop: bool) -> CliOptions {
    let mut out = CliOptions::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "-h" || a == "--help" || a == "-?" || a == "/?" {
            out.help = true;
            i += 1;
            continue;
        }
        if !(a.starts_with('-') || a.starts_with('/')) || a == "-" {
            out.bad_args.push(a.clone());
            i += 1;
            continue;
        }
        let body = a.trim_start_matches('-').trim_start_matches('/');
        let (raw_name, inline_val) = match body.split_once('=') {
            Some((n, v)) => (n.to_string(), Some(v.to_string())),
            None => (body.to_string(), None),
        };
        let lower = raw_name.to_ascii_lowercase();
        let mut bool_suffix: Option<bool> = None;
        let mut base_lower = lower.clone();
        if lower.ends_with('-') {
            base_lower.pop();
            bool_suffix = Some(false);
        } else if lower.ends_with('+') {
            base_lower.pop();
            bool_suffix = Some(true);
        }

        // Office/Windows special options
        if !is_desktop && matches!(base_lower.as_str(), "service" | "install-service" | "uninstall-service") {
            match base_lower.as_str() {
                "service" => out.service = true,
                "install-service" => out.install_service = true,
                _ => out.uninstall_service = true,
            }
            i += 1;
            continue;
        }

        if let Some((_, path)) = VALUE_OPTIONS.iter().find(|(n, _)| n.eq_ignore_ascii_case(&base_lower)) {
            let val = if let Some(v) = inline_val {
                v
            } else if i + 1 < args.len() {
                i += 1;
                args[i].clone()
            } else {
                out.error = Some(format!("Invalid command line: Missing required value for option '--{raw_name}'."));
                i += 1;
                continue;
            };
            if out.overrides.contains_key(*path) && !matches!(*path, "RelayOptions.AutomaticEmailsString") {
                i += 1;
                continue;
            }
            if is_desktop && matches!(*path, "Urls" | "ServerOptions.BasePath") {
                out.bad_args.push(a.clone());
                i += 1;
                continue;
            }
            match *path {
                "baseappdatapath" => out.base_app_data_path = Some(val.clone()),
                "installpath" => out.install_path = Some(val.clone()),
                "Urls" => out.urls = Some(val.clone()),
                "ServerOptions.DeliverToStdout" => {
                    out.overrides.insert((*path).to_string(), Value::String(val.clone()));
                }
                "ServerOptions.HtmlValidateConfig" => match std::fs::read_to_string(&val) {
                    Ok(text) => {
                        out.overrides.insert((*path).to_string(), Value::String(text));
                    }
                    Err(e) => out.error = Some(format!("Invalid command line: could not read '{}': {e}", val)),
                },
                "ServerOptions.Database" => {
                    out.overrides.insert((*path).to_string(), Value::String(val.trim_matches('"').to_string()));
                }
                "RelayOptions.AutomaticEmailsString" => {
                    let arr: Vec<Value> = val.split(',').map(|s| Value::String(s.to_string())).collect();
                    out.overrides.insert("RelayOptions.AutomaticEmails".into(), Value::Array(arr));
                }
                _ => {
                    out.overrides.insert((*path).to_string(), Value::String(val));
                }
            }
            i += 1;
            continue;
        }

        if let Some((_, path)) = FLAG_OPTIONS.iter().find(|(n, _)| n.eq_ignore_ascii_case(&base_lower)) {
            let val = bool_suffix.unwrap_or(true);
            match *path {
                "nousersettings" => out.no_user_settings = val,
                "debugsettings" => out.debug_settings = val,
                "tui" => out.use_tui = val,
                _ => {
                    out.overrides.insert((*path).to_string(), Value::Bool(val));
                }
            }
            i += 1;
            continue;
        }

        if base_lower == "user" {
            let val = take_value(args, &mut i, inline_val, &mut out.error, "user");
            if let Some(val) = val {
                match parse_user(&val) {
                    Ok(u) => out.positional_users.push(u),
                    Err(e) => out.error = Some(format!("Invalid command line: {e}")),
                }
            }
            i += 1;
            continue;
        }
        if base_lower == "mailbox" {
            let val = take_value(args, &mut i, inline_val, &mut out.error, "mailbox");
            if let Some(val) = val {
                match parse_mailbox(&val) {
                    Ok(m) => out.positional_mailboxes.push(m),
                    Err(e) => out.error = Some(format!("Invalid command line: {e}")),
                }
            }
            i += 1;
            continue;
        }
        if base_lower == "applicationname" {
            let _ = take_value(args, &mut i, inline_val, &mut out.error, "applicationName");
            i += 1;
            continue;
        }

        out.bad_args.push(a.clone());
        i += 1;
    }
    out
}

fn take_value(args: &[String], i: &mut usize, inline: Option<String>, error: &mut Option<String>, name: &str) -> Option<String> {
    if let Some(v) = inline {
        return Some(v);
    }
    if *i + 1 < args.len() {
        *i += 1;
        return Some(args[*i].clone());
    }
    *error = Some(format!("Invalid command line: Missing required value for option '--{name}'."));
    None
}

pub fn parse_user(s: &str) -> Result<UserOptions> {
    let (u, p) = s.split_once('=').ok_or_else(|| anyhow!("User must be in format \"Username=Password\""))?;
    Ok(UserOptions { username: u.into(), password: p.into(), default_mailbox: "Default".into(), is_admin: false })
}

pub fn parse_mailbox(s: &str) -> Result<MailboxOptions> {
    if s.trim_start().starts_with('{') {
        return serde_json::from_str::<MailboxOptions>(s)
            .map_err(|e| anyhow!("Mailbox JSON format is invalid: {e}"));
    }
    let (name, recipients) = s.split_once('=').ok_or_else(|| anyhow!("Mailbox must be in format \"Name=Recipients\" or valid JSON"))?;
    Ok(MailboxOptions { name: name.into(), recipients: recipients.into(), ..Default::default() })
}

pub fn help_text(is_desktop: bool) -> String {
    let mut s = String::new();
    s.push_str("\n > For information about default values see documentation in appsettings.json.\n\n");
    let mut lines: Vec<(&str, &str)> = vec![
        ("-h, --help, -?", "Shows this message and exits"),
        ("--baseappdatapath=", "Set the base config and appData path"),
        ("--hostname=", "Specifies the server hostname. Used in auto-generated TLS certificate for SMTP if enabled."),
        ("--allowremoteconnections", "Specifies if remote connections will be allowed to the SMTP, IMAP and POP3 servers. Off by default, on in containers. Use --allowremoteconnections+ to enable or --allowremoteconnections- to disable"),
        ("--bindaddress=", "Specifies the IP address to bind to for SMTP and IMAP servers. If not specified, the behavior is determined by allowremoteconnections"),
        ("--disableipv6", "If true, SMTP and IMAP servers will NOT listen using IPv6 Dual Stack"),
        ("--smtpport=", "Set the port the SMTP server listens on. Specify 0 to assign automatically"),
        ("--db=", "Specifies the path where the database will be stored relative to APPDATA env var on Windows or XDG_CONFIG_HOME on non-Windows. Specify \"\" to use an in memory database."),
        ("--messagestokeep=", "Specifies the number of messages to keep per mailbox"),
        ("--sessionstokeep=", "Specifies the number of sessions to keep"),
        ("--tlsmode=", "Specifies the TLS mode to use for SMTP only. (POP3 uses --pop3tlsmode). Valid options: None, StartTls, ImplicitTls."),
        ("--tlscertificatestorethumbprint=", "Specifies the thumbprint to find the certificate from the computer's store to use for SMTP if TLS is enabled/requested. This must be an X509. Specify \"\" to use the path option, or an auto-generated self-signed certificate (then see console output on first startup)."),
        ("--tlscertificate=", "Specifies the TLS certificate file to use for SMTP if TLS is enabled/requested. This must be an X509 certificate - generally a .CER, .CRT or .PFX file. If using .CER or .CRT, you must provide the private key separately using --tlscertificateprivatekey.  Specify \"\" to use an auto-generated self-signed certificate (then see console output on first startup)."),
        ("--tlscertificateprivatekey=", "Specifies the corresponding private key file for the SMTP TLS certificate if the private key is not part of the TlsCertificate file"),
        ("--tlscertificatepassword=", "Specifies the password for  SMTP TLSCertificate/TlsCertificatePrivateKey"),
        ("--relaysmtpserver=", "Sets the name of the SMTP server that will be used to relay messages or \"\" if messages relay should not be allowed"),
        ("--relaysmtpport=", "Sets the port number for the SMTP server used to relay messages"),
        ("--relayautomaticallyemails=", "A comma separated list of recipient addresses for which messages will be relayed automatically. An empty list means that no messages are relayed"),
        ("--relaysenderaddress=", "Specifies the address used in MAIL FROM when relaying messages. (Sender address in message headers is left unmodified). The sender of each message is used if not specified."),
        ("--relayusername=", "The username for the SMTP server used to relay messages. If \"\" no authentication is attempted"),
        ("--relaypassword=", "The password for the SMTP server used to relay messages"),
        ("--relaytlsmode=", "Sets the TLS mode when connecting to relay SMTP server. See: http://www.mimekit.net/docs/html/T_MailKit_Security_SecureSocketOptions.htm"),
        ("--imapport=", "Specifies the port the IMAP server will listen on - allows standard email clients to view/retrieve messages. Specify --imapport=\"\" to disable the IMAP server."),
        ("--imaptlsmode=", "Specifies the TLS mode for IMAP (None|StartTls|ImplicitTls)."),
        ("--pop3port=", "Specifies the port the POP3 server will listen on - allows standard email clients to retrieve messages. Specify --pop3port=\"\" to disable the POP3 server."),
        ("--pop3tlsmode=", "Specifies the TLS mode for POP3 (None|StartTls|ImplicitTls)."),
        ("--pop3secureconnectionrequired", "Require secure connection (TLS) for POP3 clients"),
        ("--nousersettings", "Skip loading of appsetttings.json file in %APPDATA%"),
        ("--debugsettings", "Prints out most settings values on startup"),
        ("--recreatedb", "Recreates the DB on startup if it already exists"),
        ("--locksettings", "Locks settings from being changed by user via web interface"),
        ("--installpath=", "Sets path to folder containing wwwroot and other files"),
        ("--disablemessagesanitisation", "Disables message HTML sanitisation."),
        ("--applicationName=", ""),
        ("--authenticationrequired", "Requires that SMTP and IMAP clients authenticate"),
        ("--secureconnectionrequired", "Requires that SMTP clients use SSL/TLS"),
        ("--smtpallowanycredentials", "True if the SMTP server will allow any credentials to be used without checking them again the 'Users'"),
        ("--webauthenticationrequired", "Require authentication for web interface"),
        ("--restrictuserstoownmailbox", "Restrict web users who are not admins (IsAdmin) to their own mailbox"),
        ("--delivermessagestousersdefaultmailbox", "True if the mailbox recipient filter should be ignored for authenticated smtp sessions and messages should be delivered to the user's default mailbox instead"),
        ("--user=", "Adds a user and password combination for web, SMTP and IMAP. Use format username=password. This option can be repeated to add multiple users."),
        ("--SmtpAuthTypesNotSecure=", "SMTP auth type enabled when not using secure connection (choices: ANONYMOUS, PLAIN, LOGIN, CRAM-MD5, XOAUTH2, SCRAM-SHA-256, SCRAM-SHA-1). Separate values with comma."),
        ("--SmtpAuthTypesSecure=", "SMTP auth type enabled when using secure connection (choices: ANONYMOUS, PLAIN, LOGIN, CRAM-MD5, XOAUTH2, SCRAM-SHA-256, SCRAM-SHA-1). Separate values with comma."),
        ("--mailbox=", "Adds a mailbox in Name=Recipients format or as JSON. See appsettings.json for JSON format with header/source filters. This option can be repeated to add multiple mailboxes."),
        ("--sslprotocols=", "Specifies the SSL/TLS protocol version(s) that will be allowed. Separate with commas. See https://learn.microsoft.com/en-us/dotnet/api/system.security.authentication.sslprotocols?view=net-9.0"),
        ("--tlsciphersuites=", "Specifies the TLS cipher suites to be allowed. Not supported on Windows. Separate with commas. See https://learn.microsoft.com/en-us/dotnet/api/system.net.security.tlsciphersuite?view=net-9.0"),
        ("--HtmlValidateConfigfile=", "Defines path to a config file used for HTML validation. See https://html-validate.org/usage/index.html#configuration"),
        ("--maxmessagesize=", "Defines the maximum message size in bytes accepted by the SMTP server"),
        ("--tui", "Run with Terminal User Interface (TUI) instead of web interface"),
        ("--delivertostdout=", "Specifies mailboxes (comma-separated) or '*' to output received raw message content to stdout"),
        ("--exitafter=", "Specifies the number of messages to receive before exiting the application (used with delivertostdout)"),
        ("--oauth2authority=", "OAuth2/XOAUTH2 Identity Provider authority URL for token validation (e.g., https://login.microsoftonline.com/common/v2.0)"),
        ("--oauth2audience=", "OAuth2/XOAUTH2 expected audience value for token validation"),
        ("--oauth2issuer=", "OAuth2/XOAUTH2 expected issuer value for token validation (optional, defaults to authority's issuer)"),
        ("--spamscoringenabled", "Enables bundled spam scoring for received and imported messages"),
        ("--spamscoringconfigpath=", "Optional path to a custom Rspamd config file or directory of config overrides"),
        ("--grammarchecker=", "Grammar checker backend: LanguageTool (default, WASI, 33 languages), Harper (English), or Off"),
        ("--grammarlanguage=", "Grammar check language (Harper: en, en-GB, en-AU, en-CA, en-IN; LanguageTool: ast, be, br, ca, da, de, de-DE-x-simple-language, el, en, eo, es, fa, fr, gl, is, it, ja, km, lt, ml, nl, pl, pt, ro, ru, sk, sl, sr, sv, ta, tl, uk, zh)"),
    ];
    if !is_desktop {
        lines.extend([
            ("--service".into(), "Required when running as a Windows service (started by the Service Control Manager). To install the service use --install-service."),
            ("--install-service".into(), "Installs smtp4dev as a Windows service and exits. Requires administrator privileges. Windows only."),
            ("--uninstall-service".into(), "Uninstalls the smtp4dev Windows service and exits. Requires administrator privileges. Windows only."),
            ("--urls=".into(), "The URLs the web interface should listen on. For example, http://localhost:123. Use `*` in place of hostname to listen for requests on any IP address or hostname using the specified port and protocol (for example, http://*:5000). Separate multiple values with ;. For info about HTTPS see https://learn.microsoft.com/en-us/aspnet/core/fundamentals/servers/kestrel/endpoints?view=aspnetcore-8.0#configure-https-in-appsettingsjson"),
            ("--basepath=".into(), "Specifies the virtual path from web server root where SMTP4DEV web interface will be hosted. e.g. \"/\" or \"/smtp4dev\""),
        ]);
    }
    for (opt, desc) in lines {
        if opt.eq_ignore_ascii_case("--applicationName=") {
            continue;
        }
        if desc.trim().is_empty() {
            continue;
        }
        let display = match opt.strip_suffix('=') {
            Some(stem) => format!("{stem}=VALUE"),
            None => opt.to_string(),
        };
        let name_part = if opt.starts_with("-h") { format!("  {display}") } else { format!("      {display}") };
        let desc_col = 29usize;
        let cont_col = 31usize;
        if name_part.len() <= desc_col - 1 {
            let first_width = 80usize.saturating_sub(desc_col);
            let wrapped = wrap_help_text(desc, first_width, 80usize.saturating_sub(cont_col));
            for (i, line) in wrapped.iter().enumerate() {
                if i == 0 {
                    let pad = desc_col.saturating_sub(name_part.len());
                    s.push_str(&name_part);
                    for _ in 0..pad { s.push(' '); }
                    s.push_str(line);
                    s.push('\n');
                } else {
                    for _ in 0..cont_col { s.push(' '); }
                    s.push_str(line);
                    s.push('\n');
                }
            }
        } else {
            s.push_str(&name_part);
            s.push('\n');
            let wrapped = wrap_help_text(desc, 80usize.saturating_sub(desc_col), 80usize.saturating_sub(cont_col));
            for (i, line) in wrapped.iter().enumerate() {
                let indent = if i == 0 { desc_col } else { cont_col };
                for _ in 0..indent { s.push(' '); }
                s.push_str(line);
                s.push('\n');
            }
        }
    }
    s
}

/// Mono.Options `StringCoda.WrappedLines` implementation (OptionSet.WriteOptionDescriptions).
fn is_eol_char(c: char) -> bool {
    !c.is_alphanumeric()
}

fn get_wrapped_line_end(start: usize, length: usize, chars: &[char]) -> usize {
    let end = (start + length).min(chars.len());
    let mut sep: Option<usize> = None;
    for i in start..end {
        if i + 1 < chars.len() && chars[i] == '\r' && chars[i + 1] == '\n' {
            return i + 2;
        }
        if chars[i] == '\n' {
            return i + 1;
        }
        if is_eol_char(chars[i]) {
            sep = Some(i + 1);
        }
    }
    if sep.is_none() || end == chars.len() {
        end
    } else {
        sep.unwrap()
    }
}

/// Greedy wrapping compatible with Mono.Options help output:
/// breaks at non-alphanumeric separators and appends a continuation hyphen when a
/// line is cut inside an alphanumeric run (exactly like StringCoda.WrappedLines).
fn wrap_help_text(text: &str, first_width: usize, rest_width: usize) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let chars: Vec<char> = text.chars().collect();
    let widths = [first_width.max(2), rest_width.max(2)];
    let mut out: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut width_idx = 0usize;
    let mut width = widths[0];
    loop {
        let end = get_wrapped_line_end(start, width, &chars);
        let end_correction = if end >= 2 && chars[end - 2] == '\r' && chars[end - 1] == '\n' { 2 } else { 1 };
        let c = chars[end - end_correction];
        let mut line_end = end;
        if c.is_whitespace() {
            line_end -= end_correction;
        }
        let need_continuation = line_end != chars.len() && !is_eol_char(c);
        let mut continuation = "";
        if need_continuation {
            line_end -= 1;
            continuation = "-";
        }
        let mut line: String = chars[start..line_end.max(start)].iter().collect();
        line.push_str(continuation);
        out.push(line);
        start = line_end;
        if c.is_whitespace() {
            start += end_correction;
        }
        if width_idx + 1 < widths.len() {
            width_idx += 1;
            width = widths[width_idx];
        }
        if start >= chars.len() {
            break;
        }
    }
    out
}

pub fn default_hostname() -> String {
    env::var("COMPUTERNAME").or_else(|_| env::var("HOSTNAME")).unwrap_or_else(|_| "localhost".into()).to_ascii_lowercase()
}

pub fn get_data_dir(cli: &CliOptions) -> PathBuf {
    if let Some(p) = cli.base_app_data_path.as_ref().filter(|s| !s.is_empty()) {
        return PathBuf::from(p);
    }
    if is_hosted_by_iis() {
        // Upstream's in-process IIS hosting keeps its data/settings under
        // `<site root>/smtp4dev`. The native binary runs out-of-process behind
        // the same ASP.NET Core Module, so mirror that location whenever ANCM
        // supplies the internal port.
        if let Ok(root) = find_content_root() {
            return root.join("smtp4dev");
        }
    }
    default_data_dir()
}

fn is_hosted_by_iis() -> bool {
    env::var("ASPNETCORE_PORT").ok().filter(|p| !p.trim().is_empty()).is_some()
}

fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        // .NET resolves SpecialFolder.ApplicationData as %APPDATA%, falling
        // back to the known roaming-app-data folder under the user profile
        // when %APPDATA% is absent (e.g. minimal Windows containers).
        if let Ok(v) = env::var("APPDATA") {
            if !v.is_empty() {
                return PathBuf::from(v).join("smtp4dev");
            }
        }
        if let Ok(profile) = env::var("USERPROFILE") {
            if !profile.is_empty() {
                return PathBuf::from(profile).join("AppData").join("Roaming").join("smtp4dev");
            }
        }
    }
    if let Ok(v) = env::var("XDG_CONFIG_HOME") {
        if !v.is_empty() {
            return PathBuf::from(v).join("smtp4dev");
        }
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home).join(".config").join("smtp4dev");
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        return PathBuf::from(profile).join(".config").join("smtp4dev");
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join("smtp4dev")
}

pub fn find_content_root() -> Result<PathBuf> {
    let exe_dir = env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf()));
    let cwd = env::current_dir().context("Getting current dir")?;
    for candidate in [exe_dir, Some(cwd.clone())].into_iter().flatten() {
        if candidate.join("wwwroot").is_dir() || candidate.join("appsettings.json").is_file() {
            return Ok(candidate);
        }
    }
    Ok(cwd)
}

pub fn load_settings(cli: &CliOptions, content_root_override: Option<&Path>, is_desktop: bool) -> Result<Settings> {
    let content_root = content_root_override.map(Path::to_path_buf).unwrap_or(find_content_root().unwrap_or_else(|_| PathBuf::from(".")));
    let data_dir = get_data_dir(cli);
    std::fs::create_dir_all(&data_dir).with_context(|| format!("Creating data directory {}", data_dir.display()))?;

    // 1. application default appsettings.json (content root, then embedded)
    let mut root: Value = if content_root.join("appsettings.json").is_file() {
        parse_jsonc(&std::fs::read_to_string(content_root.join("appsettings.json"))?)?
    } else {
        parse_jsonc(DEFAULT_APPSETTINGS)?
    };
    // 2. user appsettings.json
    if !cli.no_user_settings {
        let user_file = data_dir.join("appsettings.json");
        if user_file.is_file() {
            let text = std::fs::read_to_string(&user_file)?;
            if !text.trim().is_empty() {
                let user = parse_jsonc(&text).with_context(|| format!("Loading user settings {}", user_file.display()))?;
                merge_json(&mut root, user);
            }
        }
    }
    let base_raw = root.clone();
    // 3. environment variables
    apply_env(&mut root);
    // 4. command line
    // Note: the .NET reference maps --urls to CommandLineOptions.Urls (runtime binding),
    // not ServerOptions.Urls, so ServerOptions.Urls stays as configured in appsettings.json.
    for (k, v) in &cli.overrides {
        if k == "installpath" {
            continue;
        }
        set_path(&mut root, k, v.clone());
    }
    if !cli.positional_users.is_empty() {
        let mut arr = get_path(&root, "ServerOptions.Users").and_then(Value::as_array).cloned().unwrap_or_default();
        for u in &cli.positional_users {
            arr.push(serde_json::to_value(u)?);
        }
        set_path(&mut root, "ServerOptions.Users", Value::Array(arr));
    }
    if !cli.positional_mailboxes.is_empty() {
        let mut arr = get_path(&root, "ServerOptions.Mailboxes").and_then(Value::as_array).cloned().unwrap_or_default();
        for m in &cli.positional_mailboxes {
            arr.push(serde_json::to_value(m)?);
        }
        set_path(&mut root, "ServerOptions.Mailboxes", Value::Array(arr));
    }

    let mut settings = settings_from_value(&root, data_dir.clone(), content_root, cli, is_desktop)?;
    settings.base_raw = base_raw;
    settings.editable_settings_path = resolve_editable_settings_path(cli, &data_dir);
    Ok(settings)
}

/// Runtime changes are saved to the user settings file that startup reads.
/// With `--nousersettings` there is none, so settings cannot be saved. This
/// intentionally differs from 3.21.0, which saved to the default user settings
/// file in that case.
fn resolve_editable_settings_path(cli: &CliOptions, data_dir: &Path) -> Option<PathBuf> {
    (!cli.no_user_settings).then(|| data_dir.join("appsettings.json"))
}


/// Validates command-line-bound values before the settings files/environment binding
/// happens (matching the reference CommandLineOptions Bind step). Empty string
/// overrides are ignored here and validated later like configuration-file values.
pub fn validate_cli_overrides(cli: &CliOptions) -> Result<()> {
    let mut root = Value::Object(Map::new());
    for (k, v) in &cli.overrides {
        if k == "RelayOptions.AutomaticEmailsString" { continue; }
        if let Value::String(s) = v {
            if s.is_empty() { continue; }
        }
        set_path(&mut root, k, v.clone());
    }
    if root.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        return Ok(());
    }
    CONFIG_BIND_STAGE.store(1, Ordering::Relaxed);
    let result = settings_from_value(&root, PathBuf::new(), PathBuf::new(), cli, false).map(|_| ());
    CONFIG_BIND_STAGE.store(2, Ordering::Relaxed);
    result
}

pub fn reload_settings_from_raw(old: &Settings) -> Result<Settings> {
    let cli = CliOptions {
        no_user_settings: old.no_user_settings,
        debug_settings: old.debug_settings,
        install_path: old.install_path.clone(),
        use_tui: old.tui,
        ..Default::default()
    };
    let mut settings =
        settings_from_value(&old.raw, old.data_dir.clone(), old.content_root.clone(), &cli, old.is_desktop)?;
    settings.base_raw = old.base_raw.clone();
    settings.editable_settings_path = old.editable_settings_path.clone();
    Ok(settings)
}

pub fn normalize_grammar_checker(raw: Option<&str>) -> Result<String> {
    let value = raw.unwrap_or("").trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("languagetool")
        || value.eq_ignore_ascii_case("language-tool")
        || value.eq_ignore_ascii_case("lt")
    {
        return Ok("LanguageTool".into());
    }
    if value.eq_ignore_ascii_case("harper") {
        return Ok("Harper".into());
    }
    if value.eq_ignore_ascii_case("off")
        || value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("disabled")
        || value.eq_ignore_ascii_case("no")
        || value.eq_ignore_ascii_case("false")
    {
        return Ok("Off".into());
    }
    bail!("Invalid GrammarChecker '{value}'. Expected 'LanguageTool', 'Harper', or 'Off'.");
}

pub fn normalize_grammar_language(raw: Option<&str>) -> String {
    let value = raw.unwrap_or("").trim().replace('_', "-");
    if value.is_empty() {
        "en".into()
    } else {
        value
    }
}

fn settings_from_value(raw: &Value, data_dir: PathBuf, content_root: PathBuf, cli: &CliOptions, _is_desktop: bool) -> Result<Settings> {
    let s = raw.get("ServerOptions").cloned().unwrap_or(Value::Object(Map::new()));
    let r = raw.get("RelayOptions").cloned().unwrap_or(Value::Object(Map::new()));
    let d = raw.get("DesktopOptions").cloned().unwrap_or(Value::Object(Map::new()));
    let c = raw.get("ClientOptions").cloned().unwrap_or(Value::Object(Map::new()));
    let def = ServerOptions::default();
    let relay_def = RelayOptions::default();
    let desktop_def = DesktopOptions::default();
    let client_def = ClientOptions::default();

    let mut server = ServerOptions {
        urls: opt_string(&s, "Urls").or(def.urls),
        public_origin: opt_string(&s, "PublicOrigin")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
        port: opt_i32(&s, "Port")?.unwrap_or(def.port),
        allow_remote_connections: opt_bool(&s, "AllowRemoteConnections")?.unwrap_or(def.allow_remote_connections),
        bind_address: opt_string(&s, "BindAddress"),
        database: opt_string(&s, "Database").unwrap_or(default_database()).trim_matches('"').to_string(),
        number_of_messages_to_keep: opt_i32(&s, "NumberOfMessagesToKeep")?.unwrap_or(def.number_of_messages_to_keep),
        number_of_sessions_to_keep: opt_i32(&s, "NumberOfSessionsToKeep")?.unwrap_or(def.number_of_sessions_to_keep),
        base_path: opt_string(&s, "BasePath").unwrap_or(def.base_path),
        tls_mode: parse_server_tls_mode(&s, "TlsMode")?.unwrap_or(TlsMode::None),
        imap_tls_mode: parse_server_tls_mode(&s, "ImapTlsMode")?.unwrap_or(TlsMode::None),
        pop3_tls_mode: parse_server_tls_mode(&s, "Pop3TlsMode")?.unwrap_or(TlsMode::None),
        ssl_protocols: opt_string(&s, "SslProtocols"),
        tls_cipher_suites: opt_string(&s, "TlsCipherSuites").unwrap_or(def.tls_cipher_suites),
        tls_certificate_store_thumbprint: opt_string(&s, "TlsCertificateStoreThumbprint"),
        tls_certificate: opt_string(&s, "TlsCertificate"),
        tls_certificate_private_key: opt_string(&s, "TlsCertificatePrivateKey"),
        tls_certificate_password: opt_string(&s, "TlsCertificatePassword").unwrap_or(def.tls_certificate_password),
        host_name: opt_string(&s, "HostName").filter(|v| !v.is_empty()).unwrap_or(def.host_name),
        imap_port: optional_nullable_i32(&s, "ImapPort")?,
        pop3_port: optional_nullable_i32(&s, "Pop3Port")?,
        recreate_db: opt_bool(&s, "RecreateDb")?.unwrap_or(false),
        lock_settings: opt_bool(&s, "LockSettings")?.unwrap_or(false),
        disable_message_sanitisation: opt_bool(&s, "DisableMessageSanitisation")?.unwrap_or(false),
        credentials_validation_expression: opt_string(&s, "CredentialsValidationExpression"),
        authentication_required: opt_bool(&s, "AuthenticationRequired")?.unwrap_or(false),
        secure_connection_required: opt_bool(&s, "SecureConnectionRequired")?.unwrap_or(false),
        smtp_allow_any_credentials: opt_bool(&s, "SmtpAllowAnyCredentials")?.unwrap_or(false),
        recipient_validation_expression: opt_string(&s, "RecipientValidationExpression"),
        message_validation_expression: opt_string(&s, "MessageValidationExpression"),
        command_validation_expression: opt_string(&s, "CommandValidationExpression"),
        disable_ipv6: opt_bool(&s, "DisableIPv6")?.unwrap_or(false),
        users: parse_users(&s)?,
        web_authentication_required: opt_bool(&s, "WebAuthenticationRequired")?.unwrap_or(false),
        restrict_users_to_own_mailbox: opt_bool(&s, "RestrictUsersToOwnMailbox")?.unwrap_or(false),
        deliver_messages_to_users_default_mailbox: opt_bool(&s, "DeliverMessagesToUsersDefaultMailbox")?.unwrap_or(true),
        smtp_enabled_auth_types_when_not_secure_connection: opt_string(&s, "SmtpEnabledAuthTypesWhenNotSecureConnection").unwrap_or_else(|| def.smtp_enabled_auth_types_when_not_secure_connection.clone()),
        smtp_enabled_auth_types_when_secure_connection: opt_string(&s, "SmtpEnabledAuthTypesWhenSecureConnection").unwrap_or_else(|| def.smtp_enabled_auth_types_when_secure_connection.clone()),
        mailboxes: parse_mailboxes(&s)?,
        html_validate_config: opt_string(&s, "HtmlValidateConfig"),
        disable_html_validation: opt_bool(&s, "DisableHtmlValidation")?.unwrap_or(false),
        disable_html_compatibility_check: opt_bool(&s, "DisableHtmlCompatibilityCheck")?.unwrap_or(false),
        spam_scoring_enabled: opt_bool(&s, "SpamScoringEnabled")?.unwrap_or(true),
        spam_scoring_config_path: opt_string(&s, "SpamScoringConfigPath").unwrap_or_default(),
        grammar_checker: normalize_grammar_checker(opt_string(&s, "GrammarChecker").as_deref())?,
        grammar_language: normalize_grammar_language(opt_string(&s, "GrammarLanguage").as_deref()),
        max_message_size: opt_i64(&s, "MaxMessageSize")?,
        validate_bare_line_feed: opt_bool(&s, "ValidateBareLineFeed")?.unwrap_or(false),
        pop3_secure_connection_required: opt_bool(&s, "Pop3SecureConnectionRequired")?.unwrap_or(false),
        deliver_to_stdout: opt_string(&s, "DeliverToStdout").unwrap_or_default(),
        exit_after_messages: opt_i32(&s, "ExitAfterMessages")?,
        oauth2_authority: opt_string(&s, "OAuth2Authority"),
        oauth2_audience: opt_string(&s, "OAuth2Audience"),
        oauth2_issuer: opt_string(&s, "OAuth2Issuer"),
    };
    if let Some(b) = &server.bind_address {
        if !b.is_empty() && b.parse::<IpAddr>().is_err() {
            bail!("Invalid BindAddress '{}'. Must be an IP address.", b);
        }
    }

    let relay = RelayOptions {
        smtp_server: opt_string(&r, "SmtpServer").unwrap_or(relay_def.smtp_server),
        smtp_port: opt_i32(&r, "SmtpPort")?.unwrap_or(relay_def.smtp_port),
        tls_mode: parse_relay_tls_mode(&r, "TlsMode")?.unwrap_or(relay_def.tls_mode),
        automatic_emails: parse_string_array(&r, "AutomaticEmails"),
        automatic_relay_expression: opt_string(&r, "AutomaticRelayExpression"),
        sender_address: opt_string(&r, "SenderAddress").unwrap_or_default(),
        login: opt_string(&r, "Login").unwrap_or_default(),
        password: opt_string(&r, "Password").unwrap_or_default(),
        ssl_cipher_suites_policy: parse_string_array(&r, "SslCipherSuitesPolicy"),
        check_certificate_revocation: opt_bool(&r, "CheckCertificateRevocation")?.unwrap_or(true),
    };
    if !(1..=65535).contains(&relay.smtp_port) {
        bail!("RelayOptions SmtpPort must be between 1 and 65535.");
    }

    let desktop = DesktopOptions {
        minimise_to_tray_icon: opt_bool(&d, "MinimiseToTrayIcon")?.unwrap_or(desktop_def.minimise_to_tray_icon),
    };
    let client = ClientOptions {
        page_size: opt_i32(&c, "PageSize")?.unwrap_or(client_def.page_size),
        auto_view_new_messages: opt_bool(&c, "AutoViewNewMessages")?.unwrap_or(client_def.auto_view_new_messages),
        dark_mode: opt_string(&c, "DarkMode").unwrap_or(client_def.dark_mode),
    };
    let _ = &mut server;
    Ok(Settings {
        server,
        relay,
        desktop,
        client,
        raw: raw.clone(),
        base_raw: raw.clone(),
        data_dir,
        content_root,
        editable_settings_path: None,
        no_user_settings: cli.no_user_settings,
        debug_settings: cli.debug_settings,
        install_path: cli.install_path.clone(),
        tui: cli.use_tui,
        is_desktop: _is_desktop,
    })
}

fn default_database() -> String {
    "database.db".into()
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    let o = v.as_object()?;
    o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
}

/// .NET `TlsMode` enum serialized numerically: StartTls=0, None=1, ImplicitTls=2.
fn parse_server_tls_mode(v: &Value, key: &str) -> Result<Option<TlsMode>> {
    let Some(val) = find_key(v, key) else { return Ok(None); };
    let path = format!("ServerOptions:{key}");
    match val {
        Value::Null => Ok(None),
        Value::Number(n) => {
            let mode = match n.as_i64().unwrap_or(-1) {
                0 => TlsMode::StartTls,
                1 => TlsMode::None,
                2 => TlsMode::ImplicitTls,
                other => return Err(cfg_enum_error(&other.to_string(), &path, "Rnwood.Smtp4dev.Server.TlsMode", "TlsMode")),
            };
            Ok(Some(mode))
        }
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Some(TlsMode::None)),
            "starttls" => Ok(Some(TlsMode::StartTls)),
            "implicittls" => Ok(Some(TlsMode::ImplicitTls)),
            _ => Err(cfg_enum_error(s, &path, "Rnwood.Smtp4dev.Server.TlsMode", "TlsMode")),
        },
        _ => Ok(None),
    }
}

/// MailKit `SecureSocketOptions` serialized numerically: None=0, Auto=1, SslOnConnect=2,
/// StartTls=3, StartTlsWhenAvailable=4.
fn parse_relay_tls_mode(v: &Value, key: &str) -> Result<Option<String>> {
    let Some(val) = find_key(v, key) else { return Ok(None); };
    let path = "RelayOptions:TlsMode";
    match val {
        Value::Null => Ok(None),
        Value::Number(n) => {
            let mode = match n.as_i64().unwrap_or(-1) {
                0 => "None",
                1 => "Auto",
                2 => "SslOnConnect",
                3 => "StartTls",
                4 => "StartTlsWhenAvailable",
                other => return Err(cfg_enum_error(&other.to_string(), path, "MailKit.Security.SecureSocketOptions", "SecureSocketOptions")),
            };
            Ok(Some(mode.to_string()))
        }
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Some("None".into())),
            "auto" => Ok(Some("Auto".into())),
            "sslonconnect" => Ok(Some("SslOnConnect".into())),
            "starttls" => Ok(Some("StartTls".into())),
            "starttlswhenavailable" => Ok(Some("StartTlsWhenAvailable".into())),
            _ => Err(cfg_enum_error(s, path, "MailKit.Security.SecureSocketOptions", "SecureSocketOptions")),
        },
        _ => Ok(None),
    }
}

#[allow(dead_code)]
fn normalize_relay_tls(s: &str) -> String {
    match s.to_ascii_lowercase().as_str() {
        "none" => "None".into(),
        "starttls" => "StartTls".into(),
        "starttlswhenavailable" => "StartTlsWhenAvailable".into(),
        "sslontls" | "ssl-on-connect" | "sslonconnect" => "SslOnConnect".into(),
        "auto" => "Auto".into(),
        _ => s.to_string(),
    }
}

pub fn parse_jsonc(text: &str) -> Result<Value> {
    // appsettings.json uses // comments and trailing commas, supported by json5.
    json5::from_str::<Value>(text).context("Parsing JSON configuration")
}

fn merge_json(dst: &mut Value, src: Value) {
    match (dst, src) {
        (Value::Object(d), Value::Object(s)) => {
            for (k, v) in s {
                if let Some(existing) = d.keys().find(|ek| ek.eq_ignore_ascii_case(&k)).cloned() {
                    if let Some(dv) = d.get_mut(&existing) {
                        merge_json(dv, v);
                    }
                } else {
                    d.insert(k, v);
                }
            }
        }
        (d, s) => *d = s,
    }
}

pub fn get_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for part in path.split('.') {
        let obj = cur.as_object()?;
        cur = obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(part)).map(|(_, v)| v)?;
    }
    Some(cur)
}

pub fn get_mut_path<'a>(root: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    let mut cur = root;
    for part in path.split('.') {
        let obj = cur.as_object_mut()?;
        let key = obj.keys().find(|k| k.eq_ignore_ascii_case(part)).cloned()?;
        cur = obj.get_mut(&key)?;
    }
    Some(cur)
}

pub fn set_path(root: &mut Value, path: &str, value: Value) {
    let parts: Vec<&str> = path.split('.').collect();
    let mut cur = root;
    for (idx, part) in parts.iter().enumerate() {
        if cur.as_object().is_none() {
            *cur = Value::Object(Map::new());
        }
        let obj = cur.as_object_mut().unwrap();
        if idx + 1 == parts.len() {
            if let Some(key) = obj.keys().find(|k| k.eq_ignore_ascii_case(part)).cloned() {
                obj.insert(key, value);
            } else {
                obj.insert((*part).to_string(), value);
            }
            return;
        }
        if let Some(key) = obj.keys().find(|k| k.eq_ignore_ascii_case(part)).cloned() {
            cur = obj.get_mut(&key).unwrap();
        } else {
            obj.insert((*part).to_string(), Value::Object(Map::new()));
            cur = obj.get_mut(*part).unwrap();
        }
    }
}

fn apply_env(root: &mut Value) {
    let keys: Vec<(String, String)> = env::vars().collect();
    for (raw_key, raw_val) in keys {
        let key_lower = raw_key.to_ascii_lowercase();
        if !(key_lower.starts_with("serveroptions")
            || key_lower.starts_with("relayoptions")
            || key_lower.starts_with("desktopoptions")
            || key_lower.starts_with("clientoptions")
            || key_lower.starts_with("kestrel"))
        {
            continue;
        }
        // .NET's AddEnvironmentVariables only treats "__" as the section delimiter;
        // single underscores remain part of the key.
        let normalized = raw_key.replace("__", ":");
        let parts: Vec<&str> = normalized.split(':').filter(|s| !s.is_empty()).collect();
        if parts.len() < 2 {
            continue;
        }
        // Environment arrays: Section__Array__0__Field (Users, Mailboxes, AutomaticEmails, ...)
        if parts.len() >= 3 && parts[2].parse::<usize>().is_ok() {
            let section = parts[0];
            let array_name = parts[1];
            let idx: usize = parts[2].parse().unwrap_or(0);
            let base = format!("{section}.{array_name}");
            let mut arr = get_path(root, &base).and_then(Value::as_array).cloned().unwrap_or_default();
            while arr.len() <= idx {
                arr.push(Value::Object(Map::new()));
            }
            if parts.len() == 3 {
                arr[idx] = env_value(&raw_val);
            } else {
                if !arr[idx].is_object() {
                    arr[idx] = Value::Object(Map::new());
                }
                let field = parts[3..].join(".");
                set_path(&mut arr[idx], &field, env_value(&raw_val));
            }
            set_path(root, &base, Value::Array(arr));
            continue;
        }
        let path = parts.join(".");
        set_path(root, &path, env_value(&raw_val));
    }
}

fn env_value(s: &str) -> Value {
    // Configuration binder handles primitive conversion when reading; keeping strings preserves secrets.
    Value::String(s.to_string())
}

fn opt_string(v: &Value, key: &str) -> Option<String> {
    let o = v.as_object()?;
    let (_, val) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))?;
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => None,
        _ => None,
    }
}

fn configuration_path(key: &str) -> String {
    match key {
        "SmtpPort" => "RelayOptions:SmtpPort".into(),
        "CheckCertificateRevocation" => "RelayOptions:CheckCertificateRevocation".into(),
        "MinimiseToTrayIcon" => "DesktopOptions:MinimiseToTrayIcon".into(),
        "AutoViewNewMessages" => "ClientOptions:AutoViewNewMessages".into(),
        "PageSize" => "ClientOptions:PageSize".into(),
        _ => format!("ServerOptions:{key}"),
    }
}

use std::sync::atomic::{AtomicU8, Ordering};
static CONFIG_BIND_STAGE: AtomicU8 = AtomicU8::new(2);

fn cfg_conversion_tail() -> &'static str {
    if CONFIG_BIND_STAGE.load(Ordering::Relaxed) == 1 {
        "   at Microsoft.Extensions.Configuration.ConfigurationBinder.TryConvertValue(Type type, String value, String path, Object& result, Exception& error)\n   --- End of inner exception stack trace ---\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindInstance(Type type, BindingPoint bindingPoint, IConfiguration config, BinderOptions options, Boolean isParentCollection)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindProperty(PropertyInfo property, Object instance, IConfiguration config, BinderOptions options)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindProperties(Object instance, IConfiguration configuration, BinderOptions options, ParameterInfo[] constructorParameters)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindInstance(Type type, BindingPoint bindingPoint, IConfiguration config, BinderOptions options, Boolean isParentCollection)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindProperty(PropertyInfo property, Object instance, IConfiguration config, BinderOptions options)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindProperties(Object instance, IConfiguration configuration, BinderOptions options, ParameterInfo[] constructorParameters)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindInstance(Type type, BindingPoint bindingPoint, IConfiguration config, BinderOptions options, Boolean isParentCollection)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.Bind(IConfiguration configuration, Object instance, Action`1 configureOptions)\n   at Rnwood.Smtp4dev.Program.StartApp(IEnumerable`1 args, Boolean isDesktopApp, Action`1 fixedOptions)\n   at Rnwood.Smtp4dev.Program.Main(String[] args)"
    } else {
        "   at Microsoft.Extensions.Configuration.ConfigurationBinder.TryConvertValue(Type type, String value, String path, Object& result, Exception& error)\n   --- End of inner exception stack trace ---\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindInstance(Type type, BindingPoint bindingPoint, IConfiguration config, BinderOptions options, Boolean isParentCollection)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindProperty(PropertyInfo property, Object instance, IConfiguration config, BinderOptions options)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindProperties(Object instance, IConfiguration configuration, BinderOptions options, ParameterInfo[] constructorParameters)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.BindInstance(Type type, BindingPoint bindingPoint, IConfiguration config, BinderOptions options, Boolean isParentCollection)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.Get(IConfiguration configuration, Type type, Action`1 configureOptions)\n   at Microsoft.Extensions.Configuration.ConfigurationBinder.Get[T](IConfiguration configuration, Action`1 configureOptions)\n   at Rnwood.Smtp4dev.Program.<>c__DisplayClass18_0.<BuildWebHost>b__1(IWebHostBuilder c)\n   at Microsoft.Extensions.Hosting.GenericHostWebHostBuilderExtensions.ConfigureWebHost(IHostBuilder builder, Func`3 createWebHostBuilder, Action`1 configure, Action`1 configureWebHostBuilder)\n   at Rnwood.Smtp4dev.Program.BuildWebHost(String[] args, CommandLineOptions cmdLineOptions, MapOptions`1 commandLineOptions)\n   at Rnwood.Smtp4dev.Program.StartApp(IEnumerable`1 args, Boolean isDesktopApp, Action`1 fixedOptions)\n   at Rnwood.Smtp4dev.Program.Main(String[] args)"
    }
}

fn cfg_int_error(value: &str, path: &str, bits: u8) -> anyhow::Error {
    let (type_name, short) = if bits == 32 { ("System.Int32", "Int32") } else { ("System.Int64", "Int64") };
    let inner = if value.is_empty() {
        format!(" ---> System.ArgumentException: {value} is not a valid value for {short}. (Parameter 'value')\n ---> System.IndexOutOfRangeException: Index was outside the bounds of the array.\n   at System.ComponentModel.BaseNumberConverter.ConvertFrom(ITypeDescriptorContext context, CultureInfo culture, Object value)")
    } else {
        format!(" ---> System.ArgumentException: {value} is not a valid value for {short}. (Parameter 'value')\n ---> System.FormatException: The input string '{value}' was not in a correct format.\n   at System.Number.ThrowFormatException[TChar](ReadOnlySpan`1 value)\n   at System.{short}.Parse(String s, NumberStyles style, IFormatProvider provider)\n   at System.ComponentModel.{short}Converter.FromString(String value, NumberFormatInfo formatInfo)\n   at System.ComponentModel.BaseNumberConverter.ConvertFrom(ITypeDescriptorContext context, CultureInfo culture, Object value)")
    };
    anyhow!(format!(
        "System.InvalidOperationException: Failed to convert configuration value '{value}' at '{path}' to type '{type_name}'.\n{inner}\n   --- End of inner exception stack trace ---\n   at System.ComponentModel.BaseNumberConverter.ConvertFrom(ITypeDescriptorContext context, CultureInfo culture, Object value)\n{tail}",
        tail = cfg_conversion_tail()
    ))
}

fn cfg_bool_error(value: &str, path: &str) -> anyhow::Error {
    let text = format!(
        "System.InvalidOperationException: Failed to convert configuration value '{value}' at '{path}' to type 'System.Boolean'.\n ---> System.FormatException: {value} is not a valid value for Boolean.\n ---> System.FormatException: String '{value}' was not recognized as a valid Boolean.\n   at System.Boolean.Parse(String value)\n   at System.ComponentModel.BooleanConverter.ConvertFrom(ITypeDescriptorContext context, CultureInfo culture, Object value)\n   --- End of inner exception stack trace ---\n   at System.ComponentModel.BooleanConverter.ConvertFrom(ITypeDescriptorContext context, CultureInfo culture, Object value)\n{tail}",
        tail = cfg_conversion_tail()
    );
    anyhow!(text)
}

fn cfg_enum_error(value: &str, path: &str, type_name: &str, short: &str) -> anyhow::Error {
    let text = format!(
        "System.InvalidOperationException: Failed to convert configuration value '{value}' at '{path}' to type '{type_name}'.\n ---> System.FormatException: {value} is not a valid value for {short}.\n ---> System.ArgumentException: Requested value '{value}' was not found.\n   at System.Enum.TryParseByName[TStorage](RuntimeType enumType, ReadOnlySpan`1 value, Boolean ignoreCase, Boolean throwOnFailure, TStorage& result)\n   at System.Enum.TryParseByValueOrName[TUnderlying,TStorage](RuntimeType enumType, ReadOnlySpan`1 value, Boolean ignoreCase, Boolean throwOnFailure, TUnderlying& result)\n   at System.Enum.TryParse(Type enumType, ReadOnlySpan`1 value, Boolean ignoreCase, Boolean throwOnFailure, Object& result)\n   at System.Enum.Parse(Type enumType, String value, Boolean ignoreCase)\n   at System.ComponentModel.EnumConverter.ConvertFrom(ITypeDescriptorContext context, CultureInfo culture, Object value)\n   --- End of inner exception stack trace ---\n   at System.ComponentModel.EnumConverter.ConvertFrom(ITypeDescriptorContext context, CultureInfo culture, Object value)\n{tail}",
        tail = cfg_conversion_tail()
    );
    anyhow!(text)
}

fn opt_bool(v: &Value, key: &str) -> Result<Option<bool>> {
    let Some(o) = v.as_object() else { return Ok(None) };
    let Some((_, val)) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else { return Ok(None) };
    Ok(match val {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            "" => Some(false),
            _ => return Err(cfg_bool_error(s, &configuration_path(key))),
        },
        Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
        Value::Null => Some(false),
        _ => None,
    })
}

fn opt_i64(v: &Value, key: &str) -> Result<Option<i64>> {
    let Some(o) = v.as_object() else { return Ok(None) };
    let Some((_, val)) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else { return Ok(None) };
    Ok(match val {
        Value::Number(n) => Some(n.as_i64().ok_or_else(|| cfg_int_error(&n.to_string(), &configuration_path(key), 64))?),
        Value::String(s) if s.trim().is_empty() => None,
        Value::String(s) => Some(s.trim().parse::<i64>().map_err(|_| cfg_int_error(s, &configuration_path(key), 64))?),
        Value::Null => None,
        _ => None,
    })
}

fn opt_i32(v: &Value, key: &str) -> Result<Option<i32>> {
    let Some(o) = v.as_object() else { return Ok(None) };
    let Some((_, val)) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else { return Ok(None) };
    Ok(match val {
        Value::Number(n) => Some(n.as_i64().and_then(|v| i32::try_from(v).ok()).ok_or_else(|| cfg_int_error(&n.to_string(), &configuration_path(key), 32))?),
        Value::String(s) if s.trim().is_empty() => return Err(cfg_int_error(s, &configuration_path(key), 32)),
        Value::String(s) => Some(s.trim().parse::<i32>().map_err(|_| cfg_int_error(s, &configuration_path(key), 32))?),
        Value::Null => None,
        _ => None,
    })
}

fn optional_nullable_i32(v: &Value, key: &str) -> Result<Option<i32>> {
    let Some(o) = v.as_object() else { return Ok(None) };
    let Some((_, val)) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else { return Ok(None) };
    Ok(match val {
        Value::Number(n) => Some(n.as_i64().ok_or_else(|| anyhow!("Invalid integer for {key}"))? as i32),
        Value::String(s) if s.trim().is_empty() => None,
        Value::String(s) => Some(s.trim().parse::<i32>().map_err(|_| cfg_int_error(s, &configuration_path(key), 32))?),
        Value::Null => None,
        _ => None,
    })
}

fn parse_string_array(v: &Value, key: &str) -> Vec<String> {
    let Some(o) = v.as_object() else { return Vec::new() };
    let Some((_, val)) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else { return Vec::new() };
    match val {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        Value::String(s) => s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        _ => Vec::new(),
    }
}

fn parse_users(v: &Value) -> Result<Vec<UserOptions>> {
    let Some(o) = v.as_object() else { return Ok(Vec::new()) };
    let Some((_, val)) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case("Users")) else { return Ok(Vec::new()) };
    let Value::Array(arr) = val else { return Ok(Vec::new()) };
    let mut users = Vec::new();
    for item in arr {
        let username = opt_string(item, "Username").unwrap_or_default();
        let password = opt_string(item, "Password").unwrap_or_default();
        let default_mailbox = opt_string(item, "DefaultMailbox").unwrap_or_else(default_mailbox);
        let is_admin = opt_bool(item, "IsAdmin")?.unwrap_or(false);
        users.push(UserOptions { username, password, default_mailbox, is_admin });
    }
    Ok(users)
}

fn parse_mailboxes(v: &Value) -> Result<Vec<MailboxOptions>> {
    let Some(o) = v.as_object() else { return Ok(Vec::new()) };
    let Some((_, val)) = o.iter().find(|(k, _)| k.eq_ignore_ascii_case("Mailboxes")) else { return Ok(Vec::new()) };
    let Value::Array(arr) = val else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for item in arr {
        let name = opt_string(item, "Name").unwrap_or_default();
        let recipients = opt_string(item, "Recipients").unwrap_or_default();
        let header_filters = item
            .as_object()
            .and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case("HeaderFilters")).map(|(_, v)| v))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|f| HeaderFilterOptions {
                        header: opt_string(f, "Header").unwrap_or_default(),
                        pattern: opt_string(f, "Pattern").unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let source_filters = item
            .as_object()
            .and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case("SourceFilters")).map(|(_, v)| v))
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|f| SourceFilterOptions { pattern: opt_string(f, "Pattern").unwrap_or_default() }).collect())
            .unwrap_or_default();
        let authenticated_users = item
            .as_object()
            .and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case("AuthenticatedUsers")).map(|(_, v)| v))
            .map(|v| match v {
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                Value::String(s) if !s.is_empty() => vec![s.clone()],
                _ => Vec::new(),
            })
            .unwrap_or_default();
        out.push(MailboxOptions { name, recipients, header_filters, source_filters, authenticated_users });
    }
    Ok(out)
}

fn first_lower_setting_key(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn setting_is_locked(
    locked: &std::collections::BTreeMap<String, String>,
    section: &str,
    key: &str,
) -> bool {
    let camel = first_lower_setting_key(key);
    let candidate = match section {
        "ServerOptions" => camel,
        "RelayOptions" => format!("relay{camel}"),
        "DesktopOptions" => format!("desktop{camel}"),
        _ => camel,
    };
    locked.keys().any(|k| k.eq_ignore_ascii_case(&candidate) || k.eq_ignore_ascii_case(key))
}

fn settings_defaults_root(settings: &Settings) -> Value {
    let content_file = settings.content_root.join("appsettings.json");
    let text = std::fs::read_to_string(content_file).unwrap_or_else(|_| DEFAULT_APPSETTINGS.to_string());
    parse_jsonc(&text).unwrap_or_else(|_| Value::Object(Map::new()))
}

fn value_overlay_diff(value: &Value, defaults: &Value) -> Option<Value> {
    if value == defaults {
        return None;
    }
    match (value, defaults) {
        (Value::Object(values), Value::Object(default_values)) => {
            let mut out = Map::new();
            for (key, val) in values {
                match default_values.get(key) {
                    Some(def) => {
                        if let Some(changed) = value_overlay_diff(val, def) {
                            out.insert(key.clone(), changed);
                        }
                    }
                    None => {
                        out.insert(key.clone(), val.clone());
                    }
                }
            }
            if out.is_empty() { None } else { Some(Value::Object(out)) }
        }
        _ => Some(value.clone()),
    }
}

/// Persist editable settings to the reference-compatible user settings path in the same section layout as .NET.
pub fn persist_settings(
    settings: &Settings,
    server: &ServerDto,
    locked: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    // Start from the configuration loaded from defaults + the existing user
    // file, not the runtime-merged tree: CLI/environment overrides (including
    // one-shot options such as RecreateDb) must not become sticky on disk.
    let mut root = settings.base_raw.clone();
    let old_s = root.get("ServerOptions").cloned().unwrap_or(Value::Object(Map::new()));
    let mut s = Map::new();
    for (k, v) in old_s.as_object().cloned().unwrap_or_default() {
        s.insert(k, v);
    }
    let mut put = |key: &str, value: Value| {
        if !setting_is_locked(locked, "ServerOptions", key) {
            s.insert(key.to_string(), value);
        }
    };
    put("LockSettings", json!(settings.server.lock_settings));
    put("Port", json!(server.port));
    put("AllowRemoteConnections", json!(server.allow_remote_connections));
    put("BindAddress", json!(server.bind_address));
    put("NumberOfMessagesToKeep", json!(server.number_of_messages_to_keep));
    put("NumberOfSessionsToKeep", json!(server.number_of_sessions_to_keep));
    put("ImapPort", json!(server.imap_port));
    put("ImapTlsMode", json!(server.imap_tls_mode));
    put("Pop3Port", json!(server.pop3_port));
    put("Pop3TlsMode", json!(server.pop3_tls_mode));
    put("Pop3SecureConnectionRequired", json!(server.pop3_secure_connection_required));
    put("DisableMessageSanitisation", json!(server.disable_message_sanitisation));
    put("TlsMode", json!(server.tls_mode));
    put("TlsCertificateStoreThumbprint", json!(server.tls_certificate_store_thumbprint));
    put("TlsCertificate", json!(server.tls_certificate));
    put("TlsCertificatePrivateKey", json!(server.tls_certificate_private_key));
    put("TlsCertificatePassword", json!(server.tls_certificate_password));
    put("SslProtocols", json!(server.ssl_protocols));
    put("TlsCipherSuites", json!(server.tls_cipher_suites));
    put("MaxMessageSize", json!(server.max_message_size));
    put("AuthenticationRequired", json!(server.authentication_required));
    put("CredentialsValidationExpression", json!(server.credentials_validation_expression));
    put("SecureConnectionRequired", json!(server.secure_connection_required));
    put("RecipientValidationExpression", json!(server.recipient_validation_expression));
    put("MessageValidationExpression", json!(server.message_validation_expression));
    put("CommandValidationExpression", json!(server.command_validation_expression));
    put("DisableIPv6", json!(server.disable_ipv6));
    put("Users", serde_json::to_value(&server.users)?);
    put("Mailboxes", serde_json::to_value(&server.mailboxes)?);
    put("WebAuthenticationRequired", json!(server.web_authentication_required));
    if let Some(restrict) = server.restrict_users_to_own_mailbox {
        put("RestrictUsersToOwnMailbox", json!(restrict));
    }
    put("DeliverMessagesToUsersDefaultMailbox", json!(server.deliver_messages_to_users_default_mailbox));
    put("SmtpAllowAnyCredentials", json!(server.smtp_allow_any_credentials));
    put("SmtpEnabledAuthTypesWhenSecureConnection", json!(server.smtp_enabled_auth_types_when_secure_connection.join(",")));
    put("SmtpEnabledAuthTypesWhenNotSecureConnection", json!(server.smtp_enabled_auth_types_when_not_secure_connection.join(",")));
    put("HtmlValidateConfig", json!(server.html_validate_config));
    put("DisableHtmlValidation", json!(server.disable_html_validation));
    put("DisableHtmlCompatibilityCheck", json!(server.disable_html_compatibility_check));
    put("SpamScoringEnabled", json!(server.spam_scoring_enabled));
    put("SpamScoringConfigPath", json!(server.spam_scoring_config_path));
    put("GrammarChecker", json!(server.grammar_checker));
    put("GrammarLanguage", json!(server.grammar_language));
    put("OAuth2Authority", json!(server.oauth2_authority));
    put("OAuth2Audience", json!(server.oauth2_audience));
    put("OAuth2Issuer", json!(server.oauth2_issuer));
    put("HostName", json!(server.host_name));
    root["ServerOptions"] = Value::Object(s);

    let old_r = root.get("RelayOptions").cloned().unwrap_or(Value::Object(Map::new()));
    let mut r = Map::new();
    for (k, v) in old_r.as_object().cloned().unwrap_or_default() {
        r.insert(k, v);
    }
    let mut put_relay = |key: &str, value: Value| {
        if !setting_is_locked(locked, "RelayOptions", key) {
            r.insert(key.to_string(), value);
        }
    };
    put_relay("SmtpServer", json!(server.relay_smtp_server));
    put_relay("SmtpPort", json!(server.relay_smtp_port));
    put_relay("AutomaticEmails", json!(server.relay_automatic_emails));
    put_relay("AutomaticRelayExpression", json!(server.relay_automatic_relay_expression));
    put_relay("SenderAddress", json!(server.relay_sender_address));
    put_relay("Login", json!(server.relay_login));
    if let Some(p) = &server.relay_password {
        put_relay("Password", json!(p));
    }
    put_relay("TlsMode", json!(server.relay_tls_mode));
    root["RelayOptions"] = Value::Object(r);

    if !setting_is_locked(locked, "DesktopOptions", "MinimiseToTrayIcon") {
        let mut d = root
            .get("DesktopOptions")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        d.insert("MinimiseToTrayIcon".into(), json!(server.desktop_minimise_to_tray_icon));
        root["DesktopOptions"] = Value::Object(d);
    } else if !root.get("DesktopOptions").is_some_and(Value::is_object) {
        root["DesktopOptions"] = Value::Object(Map::new());
    }

    let file = settings
        .editable_settings_path
        .clone()
        .ok_or_else(|| anyhow!("Settings are not editable"))?;
    // Write only the non-default overlay so saving once does not freeze all
    // current defaults into the user file (matching the reference's compact
    // appsettings.json shape and keeping future default changes effective).
    let defaults_root = settings_defaults_root(settings);
    let mut overlay = value_overlay_diff(&root, &defaults_root).unwrap_or_else(|| Value::Object(Map::new()));
    // The settings file is shared with 3.x, which allows remote connections
    // when the key is absent, so a disabled value must always be written.
    if !setting_is_locked(locked, "ServerOptions", "AllowRemoteConnections") {
        if !server.allow_remote_connections {
            set_path(&mut overlay, "ServerOptions.AllowRemoteConnections", Value::Bool(false));
        } else if running_in_container()
            && get_path(&settings.base_raw, "ServerOptions.AllowRemoteConnections").is_none()
        {
            // Don't pin the container default into a volume nobody set it in.
            if let Some(options) = get_mut_path(&mut overlay, "ServerOptions").and_then(Value::as_object_mut) {
                options.retain(|key, _| !key.eq_ignore_ascii_case("AllowRemoteConnections"));
            }
        }
    }
    let text = serde_json::to_string_pretty(&overlay)?;
    crate::fsutil::write_atomic_private(&file, text.as_bytes())
        .with_context(|| format!("Saving settings to {}", file.display()))?;
    Ok(())
}

pub fn resolve_relative_to_data_dir(data_dir: &Path, path: &str) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() { p.to_path_buf() } else { data_dir.join(p) }
}

#[cfg(test)]
mod remote_access_default_tests {
    use super::{detect_container, ServerOptions};

    #[test]
    fn detects_containers_from_environment_and_marker_files() {
        let none = |_: &str| None;
        assert!(!detect_container(none, |_| false));
        for marker in ["/.dockerenv", "/run/.containerenv"] {
            assert!(detect_container(none, |path| path == marker), "{marker}");
        }
        for (name, value) in [("DOTNET_RUNNING_IN_CONTAINER", "true"), ("DOTNET_RUNNING_IN_CONTAINER", "1"), ("KUBERNETES_SERVICE_HOST", "10.0.0.1")] {
            assert!(detect_container(|n| (n == name).then(|| value.to_string()), |_| false), "{name}={value}");
        }
        assert!(!detect_container(|n| (n == "DOTNET_RUNNING_IN_CONTAINER").then(|| "false".to_string()), |_| false));
    }

    #[test]
    fn remote_reachability_follows_bind_address_then_allow_remote_connections() {
        let reachable = |allow, bind: Option<&str>| {
            ServerOptions { allow_remote_connections: allow, bind_address: bind.map(str::to_string), ..Default::default() }
                .mail_reachable_remotely()
        };
        assert!(reachable(true, None));
        assert!(!reachable(false, None));
        assert!(reachable(false, Some("192.168.1.10")));
        assert!(reachable(false, Some("0.0.0.0")));
        assert!(!reachable(true, Some("127.0.0.1")));
        assert!(!reachable(true, Some("::1")));
    }
}

#[cfg(test)]
mod editable_settings_path_tests {
    use super::value_overlay_diff;
    use serde_json::json;

    #[test]
    fn overlay_only_persists_values_that_differ_from_defaults() {
        let defaults = json!({
            "ServerOptions": {"Port": 25, "HostName": "localhost", "Users": []},
            "RelayOptions": {"SmtpServer": ""},
            "Serilog": {"MinimumLevel": "Information"}
        });
        let changed = json!({
            "ServerOptions": {"Port": 0, "HostName": "audit-host", "Users": [{"username": "alice"}]},
            "RelayOptions": {"SmtpServer": ""},
            "Serilog": {"MinimumLevel": "Information"},
            "CustomSection": {"Keep": true}
        });
        let overlay = value_overlay_diff(&changed, &defaults).unwrap();
        assert_eq!(overlay, json!({
            "ServerOptions": {"Port": 0, "HostName": "audit-host", "Users": [{"username": "alice"}]},
            "CustomSection": {"Keep": true}
        }));
        assert!(value_overlay_diff(&defaults, &defaults).is_none());
    }

    use super::resolve_editable_settings_path;
    use super::CliOptions;
    use std::path::{Path, PathBuf};

    #[test]
    fn baseappdatapath_persists_into_data_dir_unless_nousersettings() {
        let data_dir = Path::new("smtp4dev-data");
        let expected = data_dir.join("appsettings.json");
        let cli = CliOptions {
            base_app_data_path: Some("smtp4dev-data".into()),
            ..Default::default()
        };
        assert_eq!(resolve_editable_settings_path(&cli, data_dir), Some(expected.clone()));
        let cli_no_settings = CliOptions {
            base_app_data_path: Some("smtp4dev-data".into()),
            no_user_settings: true,
            ..Default::default()
        };
        assert_eq!(resolve_editable_settings_path(&cli_no_settings, data_dir), None);
        let cli_no_settings_default_path = CliOptions {
            no_user_settings: true,
            ..Default::default()
        };
        assert_eq!(resolve_editable_settings_path(&cli_no_settings_default_path, data_dir), None);
    }

    #[test]
    fn public_origin_is_loaded_from_server_options() {
        let raw = json!({
            "ServerOptions": {"PublicOrigin": " https://smtp4dev.example "}
        });
        let settings = super::settings_from_value(
            &raw,
            PathBuf::from("smtp4dev-data"),
            PathBuf::from("."),
            &CliOptions::default(),
            false,
        )
        .unwrap();
        assert_eq!(settings.server.public_origin.as_deref(), Some("https://smtp4dev.example"));

        let empty = json!({"ServerOptions": {"PublicOrigin": ""}});
        let settings = super::settings_from_value(
            &empty,
            PathBuf::from("smtp4dev-data"),
            PathBuf::from("."),
            &CliOptions::default(),
            false,
        )
        .unwrap();
        assert_eq!(settings.server.public_origin, None);
    }
}
