//! Server settings screen and field metadata.
use super::*;
use gpui_fluent_ui::{
    AnyElement, ClickEvent, Context, Entity, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_fluent_ui::component::{Checkbox, CheckboxState, DropdownState, InputState, Radio, RadioGroup, RadioGroupLayout, SettingsCard, SettingsExpander, Text, TextRole, TextTone};

pub(crate) struct UserRow {
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    pub default_mailbox: Entity<DropdownState>,
    pub default_mailbox_value: SharedString,
    pub is_admin: bool,
}

pub(crate) struct HeaderFilterRow {
    pub header: Entity<InputState>,
    pub pattern: Entity<InputState>,
}

pub(crate) struct SourceFilterRow {
    pub pattern: Entity<InputState>,
}

pub(crate) struct MailboxRow {
    pub name: Entity<InputState>,
    pub recipients: Entity<InputState>,
    pub header_filters: Vec<HeaderFilterRow>,
    pub source_filters: Vec<SourceFilterRow>,
}

#[derive(Clone, Copy)]
pub(crate) enum FieldKind {
    Text,
    NullableText,
    Number,
    NullableNumber,
    Bool,
    Select(&'static [&'static str]),
    StringList,
    CheckList,
    TagList,
    Secret,
}

pub(crate) struct SettingsField {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
    pub category: &'static str,
}

impl SettingsField {
    pub fn is_text_like(&self) -> bool {
        matches!(self.kind, FieldKind::Text | FieldKind::NullableText | FieldKind::Number | FieldKind::NullableNumber | FieldKind::Secret)
    }
}

const TLS_MODES: &[&str] = &["None", "StartTls", "ImplicitTls"];
const RELAY_TLS_MODES: &[&str] = &["Auto", "None", "SslOnConnect", "StartTls", "StartTlsWhenAvailable"];
const GRAMMAR_ENGINES: &[&str] = &["LanguageTool", "Harper", "Off"];
const GRAMMAR_LANGUAGES: &[&str] = &["ast", "be", "br", "ca", "da", "de", "de-DE-x-simple-language", "el", "en", "eo", "es", "fa", "fr", "gl", "is", "it", "ja", "km", "lt", "ml", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sr", "sv", "ta", "tl", "uk", "zh"];

pub(crate) const FIELDS: &[SettingsField] = &[
    // General (matches the reference SettingsDialog order/labels)
    SettingsField { key: "hostName", label: "Hostname (SMTP, IMAP, POP3)", kind: FieldKind::Text, category: "general" },
    SettingsField { key: "allowRemoteConnections", label: "Allow Remote Connections (SMTP, IMAP, POP3)", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "bindAddress", label: "Bind Address (SMTP, IMAP, POP3)", kind: FieldKind::NullableText, category: "general" },
    SettingsField { key: "disableIPv6", label: "Disable IPv6 (SMTP, IMAP, POP3)", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "authenticationRequired", label: "Require Authentication (SMTP, IMAP, POP3)", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "numberOfMessagesToKeep", label: "# of Messages to Keep", kind: FieldKind::Number, category: "general" },
    SettingsField { key: "numberOfSessionsToKeep", label: "# of Sessions to Keep", kind: FieldKind::Number, category: "general" },
    SettingsField { key: "webAuthenticationRequired", label: "Require Authentication (web, API)", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "restrictUsersToOwnMailbox", label: "Restrict users to their own mailbox", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "disableMessageSanitisation", label: "Disable HTML message sanitisation on display (DANGER!)", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "disableHtmlValidation", label: "Disable HTML validation in Analysis tab", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "disableHtmlCompatibilityCheck", label: "Disable HTML compatibility checks in Analysis tab", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "spamScoringEnabled", label: "Enable spam scoring", kind: FieldKind::Bool, category: "general" },
    SettingsField { key: "spamScoringConfigPath", label: "Spam scoring config path", kind: FieldKind::NullableText, category: "general" },
    SettingsField { key: "grammarChecker", label: "Grammar checking engine", kind: FieldKind::Select(GRAMMAR_ENGINES), category: "general" },
    SettingsField { key: "grammarLanguage", label: "Grammar checking language", kind: FieldKind::Select(GRAMMAR_LANGUAGES), category: "general" },
    // SMTP
    SettingsField { key: "port", label: "Port Number (0=auto assign)", kind: FieldKind::Number, category: "smtp" },
    SettingsField { key: "tlsMode", label: "TLS mode", kind: FieldKind::Select(TLS_MODES), category: "smtp" },
    SettingsField { key: "tlsCertificateStoreThumbprint", label: "TLS certificate store thumbprint", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "tlsCertificate", label: "TLS certificate file (.pfx, .cer or .crt)", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "tlsCertificatePrivateKey", label: "TLS certificate private key file (.key)", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "tlsCertificatePassword", label: "TLS certificate password", kind: FieldKind::Secret, category: "smtp" },
    SettingsField { key: "sslProtocols", label: "Allowed SSL/TLS protocols", kind: FieldKind::CheckList, category: "smtp" },
    SettingsField { key: "tlsCipherSuites", label: "Allowed TLS cipher suites", kind: FieldKind::TagList, category: "smtp" },
    SettingsField { key: "maxMessageSize", label: "Max message size (bytes, blank = unlimited)", kind: FieldKind::NullableNumber, category: "smtp" },
    SettingsField { key: "secureConnectionRequired", label: "Require Secure Connection", kind: FieldKind::Bool, category: "smtp" },
    SettingsField { key: "smtpEnabledAuthTypesWhenNotSecureConnection", label: "Auth Types when not secure connection", kind: FieldKind::StringList, category: "smtp" },
    SettingsField { key: "smtpEnabledAuthTypesWhenSecureConnection", label: "Auth Types when secure connection", kind: FieldKind::StringList, category: "smtp" },
    SettingsField { key: "smtpAllowAnyCredentials", label: "Allow Any Credentials (off = see 'Users')", kind: FieldKind::Bool, category: "smtp" },
    SettingsField { key: "oAuth2Authority", label: "OAuth2/XOAUTH2/OAUTHBEARER Authority URL (SMTP, IMAP, POP3)", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "oAuth2Audience", label: "OAuth2/XOAUTH2/OAUTHBEARER Audience (SMTP, IMAP, POP3)", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "oAuth2Issuer", label: "OAuth2/XOAUTH2/OAUTHBEARER Issuer (SMTP, IMAP, POP3)", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "credentialsValidationExpression", label: "Credentials validation expression", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "recipientValidationExpression", label: "Recipient validation expression", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "messageValidationExpression", label: "Message validation expression", kind: FieldKind::NullableText, category: "smtp" },
    SettingsField { key: "commandValidationExpression", label: "Command validation expression", kind: FieldKind::NullableText, category: "smtp" },
    // IMAP
    SettingsField { key: "imapPort", label: "Port Number (0=auto assign)", kind: FieldKind::NullableNumber, category: "imap" },
    SettingsField { key: "imapTlsMode", label: "TLS mode", kind: FieldKind::Select(TLS_MODES), category: "imap" },
    // POP3
    SettingsField { key: "pop3Port", label: "Port Number (0=auto assign)", kind: FieldKind::NullableNumber, category: "pop3" },
    SettingsField { key: "pop3TlsMode", label: "TLS mode", kind: FieldKind::Select(TLS_MODES), category: "pop3" },
    SettingsField { key: "pop3SecureConnectionRequired", label: "Require Secure Connection", kind: FieldKind::Bool, category: "pop3" },
    // Message Relay (relaySmtpServer drives the Message Relay Enabled switch)
    SettingsField { key: "relaySmtpServer", label: "SMTP server", kind: FieldKind::Text, category: "relay" },
    SettingsField { key: "relaySmtpPort", label: "SMTP port", kind: FieldKind::Number, category: "relay" },
    SettingsField { key: "relayTlsMode", label: "TLS mode", kind: FieldKind::Select(RELAY_TLS_MODES), category: "relay" },
    SettingsField { key: "relayLogin", label: "Login", kind: FieldKind::Text, category: "relay" },
    SettingsField { key: "relayPassword", label: "Password", kind: FieldKind::Secret, category: "relay" },
    SettingsField { key: "relaySenderAddress", label: "Sender Address - leave blank to use original sender", kind: FieldKind::Text, category: "relay" },
    SettingsField { key: "relayAutomaticRelayExpression", label: "Auto relay expression", kind: FieldKind::NullableText, category: "relay" },
    // Mailboxes
    SettingsField { key: "deliverMessagesToUsersDefaultMailbox", label: "Deliver messages to sending user's default mailbox", kind: FieldKind::Bool, category: "mailboxes" },
    // Desktop
    SettingsField { key: "desktopMinimiseToTrayIcon", label: "Minimise to system notification tray icon", kind: FieldKind::Bool, category: "desktop" },
];

const NAV_GROUPS: &[(&str, &[&str])] = &[
    ("Server", &["general", "smtp", "imap", "pop3", "relay"]),
    ("Accounts & routing", &["users", "mailboxes"]),
    ("Application", &["user", "desktop"]),
];

fn section_label(value: &str) -> &'static str {
    match value {
        "general" => "General",
        "user" => "User Settings",
        "smtp" => "SMTP Server",
        "imap" => "IMAP Server",
        "pop3" => "POP3 Server",
        "relay" => "Message Relay",
        "users" => "Users",
        "mailboxes" => "Mailboxes",
        "desktop" => "Desktop",
        _ => "Settings",
    }
}

fn section_title(value: &str) -> &'static str {
    match value {
        "general" => "General settings",
        "user" => "User settings",
        "smtp" => "SMTP server",
        "imap" => "IMAP server",
        "pop3" => "POP3 server",
        "relay" => "Message relay",
        "users" => "Users",
        "mailboxes" => "Mailboxes & routing",
        "desktop" => "Desktop app",
        _ => "Settings",
    }
}

fn section_description(value: &str) -> &'static str {
    match value {
        "general" => "Server identity, networking, retention, access control and message processing defaults.",
        "user" => "Page size, arrival behavior and appearance preferences stored locally on this device.",
        "smtp" => "Configure the incoming SMTP server used by applications to deliver test messages.",
        "imap" => "Configure mailbox access for IMAP clients, including TLS and live updates.",
        "pop3" => "Configure mailbox access for POP3 clients, including TLS and authentication policy.",
        "relay" => "Forward captured messages through an upstream SMTP server, manually or automatically.",
        "users" => "Accounts for SMTP, IMAP, POP3, web and API access, plus their default mailbox routing.",
        "mailboxes" => "Route messages into separate mailboxes by authenticated user, source, header values or recipients.",
        "desktop" => "Native desktop integration preferences for the menu bar and system tray.",
        _ => "",
    }
}

fn field_def(key: &'static str) -> Option<&'static SettingsField> {
    FIELDS.iter().find(|d| d.key == key)
}

fn field_title(key: &str) -> &'static str {
    match key {
        "hostName" => "Hostname",
        "allowRemoteConnections" => "Allow remote connections",
        "bindAddress" => "Bind address",
        "disableIPv6" => "Disable IPv6",
        "authenticationRequired" => "Require authentication",
        "numberOfMessagesToKeep" => "Messages to keep",
        "numberOfSessionsToKeep" => "Sessions to keep",
        "webAuthenticationRequired" => "Require web/API authentication",
        "restrictUsersToOwnMailbox" => "Restrict users to their own mailbox",
        "disableMessageSanitisation" => "Disable HTML sanitisation",
        "disableHtmlValidation" => "Disable HTML validation",
        "disableHtmlCompatibilityCheck" => "Disable HTML compatibility check",
        "spamScoringEnabled" => "Enable spam scoring",
        "spamScoringConfigPath" => "Spam scoring config path",
        "grammarChecker" => "Grammar checking engine",
        "grammarLanguage" => "Grammar checking language",
        "port" => "SMTP port",
        "tlsMode" => "SMTP TLS mode",
        "tlsCertificateStoreThumbprint" => "Certificate store thumbprint",
        "tlsCertificate" => "TLS certificate file",
        "tlsCertificatePrivateKey" => "TLS certificate private key file",
        "tlsCertificatePassword" => "TLS certificate password",
        "sslProtocols" => "Allowed SSL/TLS protocols",
        "tlsCipherSuites" => "Allowed TLS cipher suites",
        "maxMessageSize" => "Maximum message size",
        "secureConnectionRequired" => "Require secure connection",
        "smtpEnabledAuthTypesWhenNotSecureConnection" => "Auth mechanisms on plain connections",
        "smtpEnabledAuthTypesWhenSecureConnection" => "Auth mechanisms after TLS",
        "smtpAllowAnyCredentials" => "Allow any credentials",
        "oAuth2Authority" => "OAuth2 authority URL",
        "oAuth2Audience" => "OAuth2 audience",
        "oAuth2Issuer" => "OAuth2 issuer",
        "credentialsValidationExpression" => "Credentials validation expression",
        "recipientValidationExpression" => "Recipient validation expression",
        "messageValidationExpression" => "Message validation expression",
        "commandValidationExpression" => "Command validation expression",
        "imapPort" => "IMAP port",
        "imapTlsMode" => "IMAP TLS mode",
        "pop3Port" => "POP3 port",
        "pop3TlsMode" => "POP3 TLS mode",
        "pop3SecureConnectionRequired" => "Require secure connection",
        "relaySmtpServer" => "Relay SMTP server",
        "relaySmtpPort" => "Relay SMTP port",
        "relayTlsMode" => "Relay TLS mode",
        "relayLogin" => "Relay login",
        "relayPassword" => "Relay password",
        "relaySenderAddress" => "Relay sender address",
        "relayAutomaticRelayExpression" => "Auto-relay expression",
        "deliverMessagesToUsersDefaultMailbox" => "Deliver to authenticated user's default mailbox",
        "desktopMinimiseToTrayIcon" => "Minimise to notification tray",
        _ => "Setting",
    }
}

fn field_description(key: &str) -> &'static str {
    match key {
        "hostName" => "Hostname advertised to clients and used for auto-generated TLS certificates.",
        "allowRemoteConnections" => "Listen on all network interfaces. Turn off to accept connections from this computer only.",
        "bindAddress" => "Bind SMTP, IMAP and POP3 to a specific IP address. Leave blank to follow Allow remote connections.",
        "disableIPv6" => "Do not open IPv6 listeners. With port 0, IPv4 and IPv6 can otherwise receive different ports.",
        "authenticationRequired" => "Require SMTP, IMAP and POP3 clients to sign in with a configured user.",
        "numberOfMessagesToKeep" => "Maximum number of messages retained per mailbox.",
        "numberOfSessionsToKeep" => "Maximum number of SMTP, IMAP and POP3 sessions kept in history.",
        "webAuthenticationRequired" => "Require a configured user to open the web interface, REST API and live updates.",
        "restrictUsersToOwnMailbox" => "With web/API authentication, users not marked Admin only see their default mailbox.",
        "disableMessageSanitisation" => "DANGER: render raw message HTML without sanitising. Only enable for messages you trust.",
        "disableHtmlValidation" => "Skip HTML validation checks in the message Analysis tab.",
        "disableHtmlCompatibilityCheck" => "Skip email-client HTML compatibility checks in the message Analysis tab.",
        "spamScoringEnabled" => "Score received and imported messages locally using the bundled Rspamd scanner.",
        "spamScoringConfigPath" => "Optional custom Rspamd configuration file or directory of overrides. Requires restart.",
        "grammarChecker" => "Choose LanguageTool (default, bundled multilingual WASI grammar engine), Harper (native harper-core, English dialects), or Off to disable grammar checking.",
        "grammarLanguage" => "Language used by the grammar checker. Harper supports English dialects (en, en-GB, en-AU, en-CA, en-IN); LanguageTool supports 33 languages and downloads non-English language data on first use.",
        "port" => "SMTP port for applications sending mail. Use 0 to choose an available port automatically.",
        "tlsMode" => "SMTP transport security: None, StartTls or ImplicitTls. Uses the configured certificate or an auto-generated self-signed certificate.",
        "tlsCertificateStoreThumbprint" => "Thumbprint of an X509 certificate with private key in the local machine store. Leave blank to use the certificate files.",
        "tlsCertificate" => "X509 certificate file (.pfx, .cer or .crt) shared by SMTP, IMAP and POP3. Leave blank to auto-generate a self-signed certificate.",
        "tlsCertificatePrivateKey" => "PEM private key file (.key) when the private key is not included in the certificate file.",
        "tlsCertificatePassword" => "Password for the TLS certificate or private key. Leave blank when it is not password protected.",
        "sslProtocols" => "Choose the allowed SSL/TLS protocol versions. Leave all unchecked to use the operating system defaults.",
        "tlsCipherSuites" => "Add IANA TLS cipher suite names as tags to restrict allowed suites. Leave empty to use the operating system defaults.",
        "maxMessageSize" => "Maximum accepted message size in bytes. Larger SIZE declarations, DATA and BDAT transfers are rejected with 552. Leave blank for no fixed limit.",
        "secureConnectionRequired" => "Reject SMTP delivery until the client has established TLS.",
        "smtpEnabledAuthTypesWhenNotSecureConnection" => "Choose the authentication mechanisms offered on plain SMTP connections. Clients can choose any enabled mechanism.",
        "smtpEnabledAuthTypesWhenSecureConnection" => "Choose the authentication mechanisms offered after TLS is established. Clients can choose any enabled mechanism.",
        "smtpAllowAnyCredentials" => "Accept any username and password without checking the configured Users list. Turn off to require a configured user.",
        "oAuth2Authority" => "OAuth2 identity provider authority URL used to validate XOAUTH2/OAUTHBEARER tokens for SMTP, IMAP and POP3. Leave blank to skip token validation.",
        "oAuth2Audience" => "Expected OAuth2 token audience. Optional; when set, tokens must be issued for this audience.",
        "oAuth2Issuer" => "Expected OAuth2 token issuer. Optional; defaults to the authority's issuer.",
        "credentialsValidationExpression" => "Optional JavaScript expression that validates presented credentials. Empty uses the configured Users.",
        "recipientValidationExpression" => "Optional JavaScript expression that accepts or rejects each recipient.",
        "messageValidationExpression" => "Optional JavaScript expression that accepts or rejects a message.",
        "commandValidationExpression" => "Optional JavaScript expression that accepts or rejects an SMTP command.",
        "imapPort" => "IMAP port for mailbox clients. Use 0 to auto-assign or leave blank to disable IMAP.",
        "imapTlsMode" => "IMAP transport security: None, StartTls or ImplicitTls. TLS shares the certificate configured in SMTP Server.",
        "pop3Port" => "POP3 port for mailbox clients. Use 0 to auto-assign or leave blank to disable POP3.",
        "pop3TlsMode" => "POP3 transport security: None, StartTls (STLS) or ImplicitTls. TLS shares the certificate configured in SMTP Server.",
        "pop3SecureConnectionRequired" => "Reject POP3 USER, PASS, APOP and AUTH until TLS is established. Use StartTls or ImplicitTls mode.",
        "relaySmtpServer" => "Hostname or IP address of the upstream SMTP server used to relay messages.",
        "relaySmtpPort" => "Port of the upstream relay SMTP server (1–65535).",
        "relayTlsMode" => "Transport security when connecting to the upstream relay server.",
        "relayLogin" => "Username for the relay server. Leave blank to skip authentication.",
        "relayPassword" => "Password for the relay server.",
        "relaySenderAddress" => "MAIL FROM address used when relaying. Leave blank to preserve the original sender.",
        "relayAutomaticRelayExpression" => "Optional JavaScript expression returning recipient address(es) to relay automatically.",
        "deliverMessagesToUsersDefaultMailbox" => "Deliver mail from authenticated users to their default mailbox instead of applying recipient rules.",
        "desktopMinimiseToTrayIcon" => "Minimise to the system notification tray instead of the taskbar when the window is closed.",
        _ => "",
    }
}

fn make_input(
    value: &str,
    placeholder: &str,
    masked: bool,
    disabled: bool,
    window: &mut Window,
    cx: &mut Context<DesktopApp>,
) -> Entity<InputState> {
    let entity = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        if masked { s = s.masked(true); }
        s
    });
    entity.update(cx, |state, cx| {
        state.set_value(value.to_string(), window, cx);
        state.set_disabled(disabled, cx);
    });
    entity
}

fn make_dropdown(window: &mut Window, cx: &mut Context<DesktopApp>) -> Entity<DropdownState> {
    cx.new(|cx| DropdownState::new(window, cx))
}

pub(crate) fn new_user_row(window: &mut Window, cx: &mut Context<DesktopApp>) -> UserRow {
    UserRow {
        username: make_input("", "Username", false, false, window, cx),
        password: make_input("", "Password", true, false, window, cx),
        default_mailbox: make_dropdown(window, cx),
        default_mailbox_value: "Default".into(),
        is_admin: false,
    }
}

pub(crate) fn new_mailbox_row(window: &mut Window, cx: &mut Context<DesktopApp>) -> MailboxRow {
    MailboxRow {
        name: make_input("", "e.g., Sales, Support", false, false, window, cx),
        recipients: make_input("", "e.g., *@example.com", false, false, window, cx),
        header_filters: Vec::new(),
        source_filters: Vec::new(),
    }
}

pub(crate) fn add_header_filter(row: &mut MailboxRow, window: &mut Window, cx: &mut Context<DesktopApp>) {
    row.header_filters.push(HeaderFilterRow {
        header: make_input("", "e.g., X-Application", false, false, window, cx),
        pattern: make_input("", "e.g., value, /regex/", false, false, window, cx),
    });
}

pub(crate) fn add_source_filter(row: &mut MailboxRow, window: &mut Window, cx: &mut Context<DesktopApp>) {
    row.source_filters.push(SourceFilterRow {
        pattern: make_input("", "e.g., *.example.org, 192.168.*", false, false, window, cx),
    });
}

pub(crate) fn add_automatic_email(app: &mut DesktopApp, window: &mut Window, cx: &mut Context<DesktopApp>) {
    app.settings_auto_emails.push(make_input("", "Auto-relay recipient", false, false, window, cx));
}

pub(crate) fn fill_settings_inputs(app: &mut DesktopApp, v: &Value, window: &mut Window, cx: &mut Context<DesktopApp>) {
    let editable = app.settings_editable;
    let locked = app.settings_locked.clone();
    for def in FIELDS.iter().filter(|d| d.is_text_like()) {
        let Some(entity) = app.settings_inputs.get(def.key).cloned() else { continue };
        let raw = sfield(v, def.key);
        let text = match &raw {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Null => String::new(),
            Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(","),
            other => other.to_string(),
        };
        let disabled = !editable || locked.contains_key(def.key);
        entity.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.set_disabled(disabled, cx);
        });
    }

    // User Settings tab inputs (local client preferences).
    app.client_page_size_input.update(cx, |state, cx| {
        state.set_value(app.client_page_size_value.to_string(), window, cx);
        state.set_disabled(false, cx);
    });
    // Clear pending tag-entry inputs for token-list settings.
    for def in FIELDS.iter().filter(|d| matches!(d.kind, FieldKind::TagList)) {
        if let Some(entity) = app.settings_inputs.get(def.key).cloned() {
            entity.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
    }

    // Relay enabled switch is driven by relaySmtpServer.
    app.relay_enabled = !sstr(v, "relaySmtpServer").trim().is_empty();
    app.settings_auto_emails.clear();
    let relay_locked = !editable || locked.contains_key("relaySmtpServer");
    if let Some(list) = sfield(v, "relayAutomaticEmails").as_array() {
        for item in list {
            let text = item.as_str().unwrap_or("");
            app.settings_auto_emails.push(make_input(text, "Auto-relay recipient", false, !editable || locked.contains_key("relayAutomaticEmails"), window, cx));
        }
    }
    let _ = relay_locked;

    // Users tab.
    let users_locked = !editable || locked.contains_key("users");
    let default_locked = !editable || locked.contains_key("defaultMailbox");
    app.settings_users.clear();
    if let Some(list) = sfield(v, "users").as_array() {
        for item in list {
            let username = sstr(item, "username");
            let password = sstr(item, "password");
            let default_mailbox = sstr(item, "defaultMailbox");
            app.settings_users.push(UserRow {
                username: make_input(&username, "Username", false, users_locked, window, cx),
                password: make_input(&password, if users_locked { "********" } else { "Password" }, true, users_locked, window, cx),
                default_mailbox: make_dropdown(window, cx),
                default_mailbox_value: if default_mailbox.is_empty() { "Default".into() } else { default_mailbox.into() },
                is_admin: sbool(item, "isAdmin"),
            });
            let _ = default_locked;
        }
    }

    // Mailboxes tab.
    let mailboxes_locked = !editable || locked.contains_key("mailboxes");
    app.settings_mailboxes.clear();
    if let Some(list) = sfield(v, "mailboxes").as_array() {
        for item in list {
            let name = make_input(&sstr(item, "name"), "e.g., Sales, Support", false, mailboxes_locked, window, cx);
            let recipients = make_input(&sstr(item, "recipients"), "e.g., *@example.com", false, mailboxes_locked, window, cx);
            let mut header_filters = Vec::new();
            if let Some(filters) = sfield(item, "headerFilters").as_array() {
                for f in filters {
                    header_filters.push(HeaderFilterRow {
                        header: make_input(&sstr(f, "header"), "e.g., X-Application", false, mailboxes_locked, window, cx),
                        pattern: make_input(&sstr(f, "pattern"), "e.g., value, /regex/", false, mailboxes_locked, window, cx),
                    });
                }
            }
            let mut source_filters = Vec::new();
            if let Some(filters) = sfield(item, "sourceFilters").as_array() {
                for f in filters {
                    source_filters.push(SourceFilterRow {
                        pattern: make_input(&sstr(f, "pattern"), "e.g., *.example.org, 192.168.*", false, mailboxes_locked, window, cx),
                    });
                }
            }
            app.settings_mailboxes.push(MailboxRow { name, recipients, header_filters, source_filters });
        }
    }
    app.settings_baseline = Some(settings_form(app, cx));
}

/// Everything the user can change on the server settings pages, used to tell
/// whether the form has been edited. Unlike `build_payload` it does not fail on
/// incomplete input, and unlike `settings_dirty` it notices typing.
pub(crate) fn settings_form(app: &DesktopApp, cx: &App) -> Value {
    let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
    let inputs: Vec<String> = FIELDS
        .iter()
        .filter_map(|def| app.settings_inputs.get(def.key))
        .map(text)
        .collect();
    let auto_emails: Vec<String> = app.settings_auto_emails.iter().map(text).collect();
    let users: Vec<Value> = app.settings_users.iter().map(|row| {
        json!([text(&row.username), text(&row.password), row.default_mailbox_value.to_string(), row.is_admin])
    }).collect();
    let mailboxes: Vec<Value> = app.settings_mailboxes.iter().map(|row| {
        let headers: Vec<[String; 2]> = row.header_filters.iter().map(|f| [text(&f.header), text(&f.pattern)]).collect();
        let sources: Vec<String> = row.source_filters.iter().map(|f| text(&f.pattern)).collect();
        json!([text(&row.name), text(&row.recipients), headers, sources])
    }).collect();
    json!([app.settings, app.relay_enabled, inputs, auto_emails, users, mailboxes])
}

fn set_bool(app: &mut DesktopApp, key: &str, value: bool) {
    if let Some(obj) = app.settings.as_object_mut() {
        if let Some((_, v)) = obj.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            *v = json!(value);
        } else {
            obj.insert(key.to_string(), json!(value));
        }
    }
    app.settings_dirty = true;
}

fn set_select(app: &mut DesktopApp, key: &str, value: String) {
    if let Some(obj) = app.settings.as_object_mut() {
        if let Some((_, v)) = obj.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            *v = json!(value);
        } else {
            obj.insert(key.to_string(), json!(value));
        }
    }
    app.settings_dirty = true;
}

fn parse_whole_number(raw: &str, label: &str) -> Result<i64, String> {
    raw.trim().parse().map_err(|_| format!("'{}' must be a whole number.", label))
}

fn settings_tokens(app: &DesktopApp, key: &str) -> Vec<String> {
    match sfield(&app.settings, key) {
        Value::Array(items) => items.iter().filter_map(|item| item.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect(),
        Value::String(text) => text.split(',').map(|part| part.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        _ => Vec::new(),
    }
}

fn write_settings_tokens(app: &mut DesktopApp, key: &str, tokens: &[String], kind: FieldKind) {
    if let Some(obj) = app.settings.as_object_mut() {
        let value = match kind {
            FieldKind::StringList => json!(tokens),
            _ => json!(tokens.join(",")),
        };
        if let Some((_, slot)) = obj.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            *slot = value;
        } else {
            obj.insert(key.to_string(), value);
        }
    }
    app.settings_dirty = true;
}

fn set_settings_token_selected(app: &mut DesktopApp, key: &str, token: &str, selected: bool, kind: FieldKind) {
    let mut tokens = settings_tokens(app, key);
    if selected {
        if !tokens.iter().any(|t| t.eq_ignore_ascii_case(token)) {
            tokens.push(token.to_string());
        }
    } else {
        tokens.retain(|t| !t.eq_ignore_ascii_case(token));
    }
    write_settings_tokens(app, key, &tokens, kind);
}

fn add_settings_tokens(app: &mut DesktopApp, key: &str, values: &[String], kind: FieldKind) {
    let mut tokens = settings_tokens(app, key);
    for value in values {
        let value = value.trim();
        if !value.is_empty() && !tokens.iter().any(|t| t.eq_ignore_ascii_case(value)) {
            tokens.push(value.to_string());
        }
    }
    write_settings_tokens(app, key, &tokens, kind);
}

const AUTH_MECHANISMS: &[(&str, &str)] = &[
    ("PLAIN", "PLAIN"),
    ("LOGIN", "LOGIN"),
    ("CRAM-MD5", "CRAM-MD5"),
    ("XOAUTH2", "XOAUTH2"),
    ("SCRAM-SHA-256", "SCRAM-SHA-256"),
    ("SCRAM-SHA-1", "SCRAM-SHA-1"),
    ("ANONYMOUS", "ANONYMOUS"),
];

const SSL_PROTOCOL_OPTIONS: &[(&str, &str)] = &[
    ("Tls13", "TLS 1.3"),
    ("Tls12", "TLS 1.2"),
    ("Tls11", "TLS 1.1"),
    ("Tls", "TLS 1.0"),
    ("Ssl3", "SSL 3.0"),
    ("Ssl2", "SSL 2.0"),
];



#[derive(Clone, Debug)]
pub(crate) struct SettingsValidationError {
    pub field: Option<String>,
    pub message: String,
}

impl SettingsValidationError {
    fn field(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self { field: Some(field.into()), message: message.into() }
    }

    fn general(message: impl Into<String>) -> Self {
        Self { field: None, message: message.into() }
    }
}

pub(crate) fn build_payload(app: &DesktopApp, cx: &App) -> Result<Value, SettingsValidationError> {
    let mut payload = app.settings.clone();
    let web_auth_enabled = sbool(&payload, "webAuthenticationRequired");
    let obj = payload
        .as_object_mut()
        .ok_or_else(|| SettingsValidationError::general("Server settings are not loaded."))?;

    // Validate the same required fields/ranges the reference form enforces.
    let host_name = app.settings_inputs.get("hostName").map(|e| e.read(cx).value().to_string()).unwrap_or_default();
    if host_name.trim().is_empty() {
        return Err(SettingsValidationError::field("hostName", "Hostname is required"));
    }
    for (key, label) in [
        ("port", "Port number is required"),
        ("numberOfMessagesToKeep", "# of Messages to Keep is required"),
        ("numberOfSessionsToKeep", "# of Sessions to Keep is required"),
    ] {
        let raw = app.settings_inputs.get(key).map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        if raw.trim().is_empty() {
            return Err(SettingsValidationError::field(key, label));
        }
    }

    for def in FIELDS.iter().filter(|d| d.is_text_like()) {
        let Some(entity) = app.settings_inputs.get(def.key) else { continue };
        let raw_text = entity.read(cx).value().to_string();
        let trimmed = raw_text.trim().to_string();
        if !app.relay_enabled && def.category == "relay" {
            continue;
        }
        let value = match def.kind {
            FieldKind::Text => json!(raw_text),
            FieldKind::NullableText => {
                if trimmed.is_empty() { Value::Null } else { json!(raw_text) }
            }
            FieldKind::Secret => {
                if sfield(&app.settings, def.key).is_null() && trimmed.is_empty() { Value::Null } else { json!(raw_text) }
            }
            FieldKind::Number => {
                let n = parse_whole_number(&trimmed, def.label)
                    .map_err(|message| SettingsValidationError::field(def.key, message))?;
                match def.key {
                    "port" | "imapPort" | "pop3Port" if !(0..=65535).contains(&n) => {
                        return Err(SettingsValidationError::field(def.key, format!("'{}' must be between 0 and 65535.", def.label)));
                    }
                    "relaySmtpPort" if !(1..=65535).contains(&n) => {
                        return Err(SettingsValidationError::field(def.key, "SMTP port is required if relaying enabled"));
                    }
                    "numberOfMessagesToKeep" | "numberOfSessionsToKeep" if n < 1 || n > i32::MAX as i64 => {
                        return Err(SettingsValidationError::field(
                            def.key,
                            format!("'{}' must be between 1 and {}.", def.label, i32::MAX),
                        ));
                    }
                    _ => {}
                }
                json!(n)
            }
            FieldKind::NullableNumber => {
                if trimmed.is_empty() {
                    Value::Null
                } else {
                    let n = parse_whole_number(&trimmed, def.label)
                        .map_err(|message| SettingsValidationError::field(def.key, message))?;
                    if matches!(def.key, "imapPort" | "pop3Port") && !(0..=65535).contains(&n) {
                        return Err(SettingsValidationError::field(def.key, format!("'{}' must be between 0 and 65535.", def.label)));
                    }
                    if def.key == "maxMessageSize" && n < 0 {
                        return Err(SettingsValidationError::field(def.key, format!("'{}' must be zero or greater.", def.label)));
                    }
                    json!(n)
                }
            }
            FieldKind::StringList => {
                let list: Vec<String> = trimmed.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                json!(list)
            }
            _ => continue,
        };
        if let Some((_, slot)) = obj.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(def.key)) {
            *slot = value;
        } else {
            obj.insert(def.key.to_string(), value);
        }
    }

    // Structured list settings rendered as checkboxes or removable tags.
    for def in FIELDS.iter().filter(|d| matches!(d.kind, FieldKind::StringList | FieldKind::CheckList | FieldKind::TagList)) {
        let tokens = settings_tokens(app, def.key);
        let value = match def.kind {
            FieldKind::StringList => json!(tokens),
            FieldKind::CheckList => {
                if tokens.is_empty() { Value::Null } else { json!(tokens.join(",")) }
            }
            FieldKind::TagList => json!(tokens.join(",")),
            _ => continue,
        };
        if let Some((_, slot)) = obj.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(def.key)) {
            *slot = value;
        } else {
            obj.insert(def.key.to_string(), value);
        }
    }

    // Message Relay Enabled: disabling clears the server and automatic recipients.
    if !app.relay_enabled {
        obj.insert("relaySmtpServer".into(), json!(""));
        obj.insert("relayAutomaticEmails".into(), json!([]));
    } else {
        let server = app.settings_inputs.get("relaySmtpServer").map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        if server.trim().is_empty() {
            return Err(SettingsValidationError::field("relaySmtpServer", "SMTP server is required if relaying enabled"));
        }
        let port_raw = app.settings_inputs.get("relaySmtpPort").map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        if port_raw.trim().is_empty() {
            return Err(SettingsValidationError::field("relaySmtpPort", "SMTP port is required if relaying enabled"));
        }
        let mut emails: Vec<String> = Vec::new();
        for (index, input) in app.settings_auto_emails.iter().enumerate() {
            let email = input.read(cx).value().to_string();
            if email.trim().is_empty() {
                return Err(SettingsValidationError::field(format!("relayAutomaticEmails:{index}"), "Required"));
            }
            emails.push(email);
        }
        obj.insert("relayAutomaticEmails".into(), json!(emails));
    }

    // Users tab.
    // The server does not send the passwords of locked users.
    let users_locked = !app.settings_editable || app.settings_locked.contains_key("users");
    let mut users = Vec::new();
    let mut seen_users: Vec<String> = Vec::new();
    for (index, row) in app.settings_users.iter().enumerate() {
        let username = row.username.read(cx).value().to_string();
        let password = row.password.read(cx).value().to_string();
        let default_mailbox = row.default_mailbox_value.to_string();
        if username.is_empty() {
            return Err(SettingsValidationError::field(format!("users:{index}:username"), "Required"));
        }
        if seen_users.iter().any(|u| u == &username) {
            return Err(SettingsValidationError::field(format!("users:{index}:username"), "Username must be unique"));
        }
        if password.is_empty() && !users_locked {
            return Err(SettingsValidationError::field(format!("users:{index}:password"), "Required"));
        }
        if default_mailbox.is_empty() {
            return Err(SettingsValidationError::field(format!("users:{index}:defaultMailbox"), "Required"));
        }
        seen_users.push(username.clone());
        users.push(json!({
            "username": username,
            "password": password,
            "defaultMailbox": default_mailbox,
            "isAdmin": row.is_admin,
        }));
    }
    if web_auth_enabled && users.is_empty() {
        return Err(SettingsValidationError::field(
            "users",
            "You must add at least one user under 'Users' to enable this setting.",
        ));
    }
    let restrict = obj.get("restrictUsersToOwnMailbox").and_then(Value::as_bool).unwrap_or(false);
    if restrict && web_auth_enabled && !users.iter().any(|u| u["isAdmin"] == true) {
        return Err(SettingsValidationError::field(
            "users",
            "Mark at least one user as Admin to restrict users to their own mailbox.",
        ));
    }
    obj.insert("users".into(), Value::Array(users));

    // Mailboxes tab.
    let mut mailboxes = Vec::new();
    let mut seen_mailboxes: Vec<String> = Vec::new();
    for (index, row) in app.settings_mailboxes.iter().enumerate() {
        let name = row.name.read(cx).value().to_string();
        let recipients = row.recipients.read(cx).value().to_string();
        if name.is_empty() {
            return Err(SettingsValidationError::field(format!("mailboxes:{index}:name"), "Required"));
        }
        if name == "Default" {
            return Err(SettingsValidationError::field(format!("mailboxes:{index}:name"), "Name cannot be 'Default'"));
        }
        if seen_mailboxes.iter().any(|m| m == &name) {
            return Err(SettingsValidationError::field(format!("mailboxes:{index}:name"), "Name must be unique"));
        }
        if recipients.trim().is_empty() {
            return Err(SettingsValidationError::field(format!("mailboxes:{index}:recipients"), "Required"));
        }
        let mut header_filters = Vec::new();
        for (fi, filter) in row.header_filters.iter().enumerate() {
            let header = filter.header.read(cx).value().to_string();
            let pattern = filter.pattern.read(cx).value().to_string();
            if header.trim().is_empty() {
                return Err(SettingsValidationError::field(format!("mailboxes:{index}:header:{fi}:header"), "Required"));
            }
            if pattern.trim().is_empty() {
                return Err(SettingsValidationError::field(format!("mailboxes:{index}:header:{fi}:pattern"), "Required"));
            }
            header_filters.push(json!({ "header": header, "pattern": pattern }));
        }
        let mut source_filters = Vec::new();
        for (si, filter) in row.source_filters.iter().enumerate() {
            let pattern = filter.pattern.read(cx).value().to_string();
            if pattern.trim().is_empty() {
                return Err(SettingsValidationError::field(format!("mailboxes:{index}:source:{si}:pattern"), "Required"));
            }
            source_filters.push(json!({ "pattern": pattern }));
        }
        seen_mailboxes.push(name.clone());
        mailboxes.push(json!({
            "name": name,
            "recipients": recipients,
            "headerFilters": header_filters,
            "sourceFilters": source_filters,
        }));
    }
    obj.insert("mailboxes".into(), Value::Array(mailboxes));
    Ok(payload)
}

fn apply_client_settings_from_inputs(app: &mut DesktopApp, cx: &mut Context<DesktopApp>) -> Result<(), String> {
    let raw = app.client_page_size_input.read(cx).value().trim().to_string();
    let page_size: i32 = raw.parse().map_err(|_| "Page size must be a whole number between 1 and 100.".to_string())?;
    if !(1..=100).contains(&page_size) {
        return Err("Page size must be between 1 and 100.".into());
    }
    let dark_mode = app.client_dark_mode.to_string();
    let dark_mode = match dark_mode.as_str() {
        "follow" | "dark" | "light" => dark_mode,
        _ => "follow".into(),
    };
    app.client_page_size_value = page_size;
    app.page_size = page_size;
    app.page = 1;
    app.client_dark_mode = dark_mode.clone().into();
    save_client_preferences(page_size, app.auto_view_new, &dark_mode);
    app.apply_client_dark_mode(cx);
    app.refresh_messages(cx);
    Ok(())
}

fn settings_tab_for_field(field: &str) -> Option<&'static str> {
    if field == "clientPageSize" {
        return Some("user");
    }
    if field.starts_with("users") {
        return Some("users");
    }
    if field.starts_with("mailboxes") {
        return Some("mailboxes");
    }
    if field.starts_with("relay") {
        return Some("relay");
    }
    FIELDS.iter().find(|def| def.key == field).map(|def| def.category)
}

fn settings_scroll_offset_for_field(field: &str) -> f32 {
    match field {
        "numberOfMessagesToKeep" => 250.0,
        "numberOfSessionsToKeep" => 340.0,
        "maxMessageSize" => 230.0,
        _ => {
            let parts: Vec<&str> = field.split(':').collect();
            match parts.as_slice() {
                ["users", index, ..] => index
                    .parse::<usize>()
                    .map(|i| 130.0 + i as f32 * 260.0)
                    .unwrap_or(130.0),
                ["mailboxes", index, ..] => index
                    .parse::<usize>()
                    .map(|i| 130.0 + i as f32 * 440.0)
                    .unwrap_or(130.0),
                ["relayAutomaticEmails", index] => index
                    .parse::<usize>()
                    .map(|i| 420.0 + i as f32 * 48.0)
                    .unwrap_or(420.0),
                _ => 0.0,
            }
        }
    }
}

fn focus_settings_field(
    app: &mut DesktopApp,
    field: &str,
    window: &mut Window,
    cx: &mut Context<DesktopApp>,
) {
    app.e2e_last_focused_settings_field = Some(field.to_string());
    if field == "clientPageSize" {
        let entity = app.client_page_size_input.clone();
        entity.update(cx, |state, cx| state.focus(window, cx));
        return;
    }
    if let Some(entity) = app.settings_inputs.get(field).cloned() {
        entity.update(cx, |state, cx| state.focus(window, cx));
        return;
    }
    let parts: Vec<&str> = field.split(':').collect();
    match parts.as_slice() {
        ["users", index, "username"] => {
            if let Ok(i) = index.parse::<usize>() {
                if let Some(row) = app.settings_users.get(i) {
                    let entity = row.username.clone();
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        ["users", index, "password"] => {
            if let Ok(i) = index.parse::<usize>() {
                if let Some(row) = app.settings_users.get(i) {
                    let entity = row.password.clone();
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        ["mailboxes", index, "name"] => {
            if let Ok(i) = index.parse::<usize>() {
                if let Some(row) = app.settings_mailboxes.get(i) {
                    let entity = row.name.clone();
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        ["mailboxes", index, "recipients"] => {
            if let Ok(i) = index.parse::<usize>() {
                if let Some(row) = app.settings_mailboxes.get(i) {
                    let entity = row.recipients.clone();
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        ["mailboxes", index, "header", filter_index, "header"] => {
            if let (Ok(i), Ok(fi)) = (index.parse::<usize>(), filter_index.parse::<usize>()) {
                if let Some(row) = app.settings_mailboxes.get(i).and_then(|m| m.header_filters.get(fi)) {
                    let entity = row.header.clone();
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        ["mailboxes", index, "header", filter_index, "pattern"] => {
            if let (Ok(i), Ok(fi)) = (index.parse::<usize>(), filter_index.parse::<usize>()) {
                if let Some(row) = app.settings_mailboxes.get(i).and_then(|m| m.header_filters.get(fi)) {
                    let entity = row.pattern.clone();
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        ["mailboxes", index, "source", filter_index, "pattern"] => {
            if let (Ok(i), Ok(fi)) = (index.parse::<usize>(), filter_index.parse::<usize>()) {
                if let Some(row) = app.settings_mailboxes.get(i).and_then(|m| m.source_filters.get(fi)) {
                    let entity = row.pattern.clone();
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        ["relayAutomaticEmails", index] => {
            if let Ok(i) = index.parse::<usize>() {
                if let Some(entity) = app.settings_auto_emails.get(i).cloned() {
                    entity.update(cx, |state, cx| state.focus(window, cx));
                }
            }
        }
        _ => {}
    }
}

fn apply_settings_validation_error(
    app: &mut DesktopApp,
    error: &SettingsValidationError,
    window: &mut Window,
    cx: &mut Context<DesktopApp>,
) {
    app.settings_error = Some(error.message.clone());
    app.settings_field_errors.clear();
    if let Some(field) = &error.field {
        app.settings_field_errors.insert(field.clone(), error.message.clone());
        if let Some(tab) = settings_tab_for_field(field) {
            app.settings_tab = tab.into();
        }
        let offset = settings_scroll_offset_for_field(field);
        app.e2e_last_settings_scroll_offset = offset;
        app.settings_scroll
            .set_offset(gpui_fluent_ui::point(px(0.), px(offset)));
        focus_settings_field(app, field, window, cx);
    } else {
        app.e2e_last_settings_scroll_offset = 0.0;
        app.settings_scroll.set_offset(gpui_fluent_ui::point(px(0.), px(0.)));
    }
}

pub(crate) fn save_settings(app: &mut DesktopApp, window: &mut Window, cx: &mut Context<DesktopApp>) {
    if app.settings_saving { return; }
    app.settings_error = None;
    app.settings_field_errors.clear();
    if let Err(e) = apply_client_settings_from_inputs(app, cx) {
        let error = SettingsValidationError::field("clientPageSize", e);
        apply_settings_validation_error(app, &error, window, cx);
        cx.notify();
        return;
    }
    // User Settings are stored locally like the reference ClientSettingsManager.
    if app.settings_tab.as_ref() == "user" || app.mailbox_restricted() {
        app.pending_toast = Some((true, "Settings saved".into(), "User settings were updated.".into()));
        cx.notify();
        return;
    }
    let payload = match build_payload(app, cx) {
        Ok(p) => p,
        Err(e) => {
            apply_settings_validation_error(app, &e, window, cx);
            cx.notify();
            return;
        }
    };
    // The response may replace the form, unless it is edited again meanwhile.
    app.settings_baseline = Some(settings_form(app, cx));
    app.settings_saving = true;
    app.settings_error = None;
    app.settings_field_errors.clear();
    app.settings_dirty = false;
    let api = app.api.clone();
    let tx = app.tx.clone();
    spawn(tx, async move {
        let result = match api.post_json("/api/Server", &payload).await {
            Ok(_) => api.get_value("/api/Server").await,
            Err(e) => Err(e),
        };
        Msg::SettingsSaved(result)
    });
    cx.notify();
}

fn reload_settings(app: &mut DesktopApp, cx: &mut Context<DesktopApp>) {
    app.settings_error = None;
    app.settings_field_errors.clear();
    app.settings_dirty = false;
    app.settings_baseline = None;
    let api = app.api.clone();
    let tx = app.tx.clone();
    spawn(tx, async move { Msg::Server(api.get_value("/api/Server").await.unwrap_or(Value::Null)) });
    cx.notify();
}

fn settings_badge(id: impl Into<ElementId>, label: impl Into<SharedString>, color: BadgeColor) -> AnyElement {
    Badge::new(id)
        .label(label)
        .with_color(color)
        .with_appearance(gpui_fluent_ui::component::BadgeAppearance::Tint)
        .small()
        .into_any_element()
}

pub(crate) fn is_expression_field(key: &str) -> bool {
    matches!(key, "credentialsValidationExpression" | "recipientValidationExpression" | "messageValidationExpression" | "commandValidationExpression" | "relayAutomaticRelayExpression")
}

fn set_text_value(app: &mut DesktopApp, key: &str, value: String, window: &mut Window, cx: &mut Context<DesktopApp>) {
    if let Some(input) = app.settings_inputs.get(key).cloned() {
        input.update(cx, |state, cx| state.set_value(value, window, cx));
    }
}

fn settings_section_icon(category: &str, color: gpui_fluent_ui::Hsla, edge: f32) -> AnyElement {
    let icon = match category {
        "general" => Icon::from_path("upstream-icons/setting.svg"),
        "smtp" => Icon::from_path("upstream-icons/message.svg"),
        "imap" => Icon::from_path("upstream-icons/folder.svg"),
        "pop3" => Icon::from_path("upstream-icons/files.svg"),
        "relay" => Icon::from_path("upstream-icons/connection.svg"),
        "users" => Icon::new(IconName::People),
        "mailboxes" => Icon::from_path("upstream-icons/message-box.svg"),
        "user" => Icon::new(IconName::DarkTheme),
        "desktop" => Icon::from_path("upstream-icons/monitor.svg"),
        _ => Icon::new(IconName::Settings24),
    };
    icon.with_edge(px(edge)).with_color(color).into_any_element()
}

pub(crate) fn field_placeholder(key: &str) -> &'static str {
    match key {
        "hostName" => "e.g. localhost",
        "bindAddress" => "e.g. 127.0.0.1 or ::1",
        "numberOfMessagesToKeep" | "numberOfSessionsToKeep" => "100",
        "spamScoringConfigPath" => "Path to Rspamd config file or directory",
        "port" | "relaySmtpPort" => "25",
        "tlsCertificateStoreThumbprint" => "Certificate thumbprint",
        "tlsCertificate" => "Leave blank for auto-generated certificate",
        "tlsCertificatePrivateKey" => "PEM private key (.key) path",
        "tlsCertificatePassword" => "Not password protected",
        "sslProtocols" => "Choose SSL/TLS versions",
        "tlsCipherSuites" => "Add cipher suite name…",
        "maxMessageSize" => "Unlimited",
        "smtpEnabledAuthTypesWhenNotSecureConnection" | "smtpEnabledAuthTypesWhenSecureConnection" => "PLAIN,LOGIN,CRAM-MD5,XOAUTH2",
        "oAuth2Authority" => "https://login.microsoftonline.com/common/v2.0",
        "oAuth2Audience" => "Expected token audience",
        "oAuth2Issuer" => "Expected token issuer",
        "credentialsValidationExpression" | "recipientValidationExpression" | "messageValidationExpression" | "commandValidationExpression" | "relayAutomaticRelayExpression" => "No expression set",
        "imapPort" => "143 (blank disables IMAP)",
        "pop3Port" => "110 (blank disables POP3)",
        "relaySmtpServer" => "e.g. smtp.example.com",
        "relayLogin" => "Optional username",
        "relayPassword" => "Optional password",
        "relaySenderAddress" => "Blank keeps original sender",
        _ => "",
    }
}

fn field_label_text(label: &'static str) -> AnyElement {
    Text::new(label)
        .with_role(TextRole::Caption1Strong)
        .with_tone(TextTone::Secondary)
        .into_any_element()
}

fn select_option_label(value: &str) -> String {
    match value {
        "StartTls" => "STARTTLS".into(),
        "ImplicitTls" | "SslOnConnect" => "Implicit TLS".into(),
        "StartTlsWhenAvailable" => "STARTTLS when available".into(),
        "Harper" => "Harper (English, native)".into(),
        "LanguageTool" => "LanguageTool (multilingual, WASI)".into(),
        "Off" => "Off".into(),
        "ast" => "Asturian (ast)".into(),
        "be" => "Belarusian (be)".into(),
        "br" => "Breton (br)".into(),
        "ca" => "Catalan (ca)".into(),
        "da" => "Danish (da)".into(),
        "de" => "German (de)".into(),
        "de-DE-x-simple-language" => "Simple German (de-DE-x-simple-language)".into(),
        "el" => "Greek (el)".into(),
        "en" => "English (en)".into(),
        "eo" => "Esperanto (eo)".into(),
        "es" => "Spanish (es)".into(),
        "fa" => "Persian (fa)".into(),
        "fr" => "French (fr)".into(),
        "gl" => "Galician (gl)".into(),
        "is" => "Icelandic (is)".into(),
        "it" => "Italian (it)".into(),
        "ja" => "Japanese (ja)".into(),
        "km" => "Khmer (km)".into(),
        "lt" => "Lithuanian (lt)".into(),
        "ml" => "Malayalam (ml)".into(),
        "nl" => "Dutch (nl)".into(),
        "pl" => "Polish (pl)".into(),
        "pt" => "Portuguese (pt)".into(),
        "ro" => "Romanian (ro)".into(),
        "ru" => "Russian (ru)".into(),
        "sk" => "Slovak (sk)".into(),
        "sl" => "Slovenian (sl)".into(),
        "sr" => "Serbian (sr)".into(),
        "sv" => "Swedish (sv)".into(),
        "ta" => "Tamil (ta)".into(),
        "tl" => "Tagalog (tl)".into(),
        "uk" => "Ukrainian (uk)".into(),
        "zh" => "Chinese (zh)".into(),
        _ => value.to_string(),
    }
}

fn select_option_subtext(key: &str, value: &str) -> Option<&'static str> {
    if key != "relayTlsMode" {
        return None;
    }
    match value {
        "Auto" => Some("Choose STARTTLS or implicit TLS automatically"),
        "None" => Some("No encryption"),
        "SslOnConnect" => Some("Implicit TLS from the start of the connection"),
        "StartTls" => Some("Require a STARTTLS upgrade"),
        "StartTlsWhenAvailable" => Some("Upgrade when the server advertises STARTTLS"),
        _ => None,
    }
}

fn render_choice_control(
    app: &mut DesktopApp,
    def: &SettingsField,
    options: &'static [&'static str],
    locked: bool,
    cx: &mut Context<DesktopApp>,
) -> AnyElement {
    let key = def.key;
    let selected = sstr(&app.settings, key);
    if key == "grammarLanguage" {
        let state = app.grammar_language_select.clone();
        let selected_value = SharedString::from(selected);
        let choices: Vec<ListboxOption> = options
            .iter()
            .map(|option| ListboxOption::new((*option).to_string(), select_option_label(option)))
            .collect();
        return Select::new("grammar-language-select", &state)
            .w(px(360.))
            .accessibility_label(field_title(key))
            .options(choices)
            .selected_value(selected_value)
            .disabled(locked)
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                set_select(this, "grammarLanguage", value.to_string());
                cx.notify();
            }))
            .into_any_element();
    }
    let selected_index = options.iter().position(|option| option.eq_ignore_ascii_case(&selected));
    let radios: Vec<Radio> = options.iter().enumerate().map(|(index, option)| {
        let mut radio = Radio::new(format!("radio-{key}-{index}"))
            .label(select_option_label(option));
        if let Some(subtext) = select_option_subtext(key, option) {
            radio = radio.subtext(subtext);
        }
        radio
    }).collect();
    let layout = if key == "relayTlsMode" { RadioGroupLayout::Vertical } else { RadioGroupLayout::Horizontal };
    RadioGroup::new(format!("radiogroup-{key}"))
        .accessibility_label(field_title(key))
        .with_layout(layout)
        .disabled(locked)
        .selected_index(selected_index)
        .radios(radios)
        .on_change(cx.listener(move |this, index: &usize, _, cx| {
            if let Some(value) = options.get(*index) {
                set_select(this, key, (*value).to_string());
                cx.notify();
            }
        }))
        .into_any_element()
}

fn settings_group(title: &'static str, description: Option<&'static str>, cards: Vec<AnyElement>) -> AnyElement {
    let mut head = v_flex().gap(px(1.))
        .child(Text::new(title).with_role(TextRole::Body1Strong).with_heading_level(2));
    if let Some(desc) = description.filter(|d| !d.is_empty()) {
        head = head.child(Text::new(desc).with_role(TextRole::Caption1).with_tone(TextTone::Secondary));
    }
    v_flex().gap(px(8.))
        .child(head)
        .child(v_flex().gap(px(4.)).children(cards))
        .into_any_element()
}

fn settings_tip_card(
    id: &'static str,
    title: &'static str,
    body: impl Into<SharedString>,
    action: Option<AnyElement>,
    colors: gpui_fluent_ui::tokens::ColorTokens,
) -> AnyElement {
    let card = h_flex().id(id)
        .w_full()
        .gap(px(12.))
        .items_center()
        .p(px(14.))
        .rounded_lg()
        .bg(colors.neutral_background_1)
        .border_1()
        .border_color(colors.neutral_stroke_2)
        .child(
            div().flex_none().w(px(32.)).h(px(32.))
                .rounded_md().items_center().justify_center()
                .bg(colors.brand_background_2)
                .border_1().border_color(colors.compound_brand_stroke)
                .child(Icon::new(IconName::Info).with_edge(px(18.)).with_color(colors.brand_foreground_1)),
        )
        .child(
            v_flex().gap(px(2.)).flex_1().min_w(px(0.))
                .child(Text::new(title).with_role(TextRole::Body1Strong))
                .child(Text::new(body).with_role(TextRole::Caption1).with_tone(TextTone::Secondary)),
        )
        .when_some(action, |el, action| el.child(action));
    card.into_any_element()
}

fn settings_empty_state(
    id: &'static str,
    category: &str,
    title: &'static str,
    body: &'static str,
    action: Option<AnyElement>,
    colors: gpui_fluent_ui::tokens::ColorTokens,
) -> AnyElement {
    let mut state = v_flex().id(id)
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(36.))
        .rounded_lg()
        .bg(colors.neutral_background_1)
        .border_1()
        .border_color(colors.neutral_stroke_2)
        .child(
            div().w(px(48.)).h(px(48.))
                .rounded_lg().items_center().justify_center()
                .bg(colors.neutral_background_2)
                .child(settings_section_icon(category, colors.neutral_foreground_3, 22.)),
        )
        .child(Text::new(title).with_role(TextRole::Subtitle2))
        .child(
            div().max_w(px(440.)).child(
                Text::new(body)
                    .with_role(TextRole::Caption1)
                    .with_tone(TextTone::Secondary)
                    .with_alignment(gpui_fluent_ui::component::TextAlignment::Center),
            ),
        );
    if let Some(action) = action {
        state = state.child(action);
    }
    state.into_any_element()
}

fn render_section_header(category: &str, badges: Vec<AnyElement>, colors: gpui_fluent_ui::tokens::ColorTokens) -> AnyElement {
    h_flex().gap(px(12.)).items_start()
        .child(
            div().flex_none().w(px(40.)).h(px(40.))
                .rounded_lg().items_center().justify_center()
                .bg(colors.brand_background_2)
                .border_1().border_color(colors.compound_brand_stroke)
                .child(settings_section_icon(category, colors.brand_foreground_1, 22.)),
        )
        .child(
            v_flex().gap(px(2.)).flex_1().min_w(px(0.))
                .child(
                    h_flex().gap(px(8.)).items_center().flex_wrap()
                        .child(Text::new(section_title(category)).with_role(TextRole::Subtitle1).with_heading_level(2))
                        .children(badges),
                )
                .child(Text::new(section_description(category)).with_role(TextRole::Body1).with_tone(TextTone::Secondary)),
        )
        .into_any_element()
}

fn render_section_badges(app: &DesktopApp, category: &str) -> Vec<AnyElement> {
    let running = app.server.get("isRunning").and_then(Value::as_bool).unwrap_or(false);
    match category {
        "smtp" => {
            let port = app.server.get("port").and_then(Value::as_i64).unwrap_or(0);
            let tls = sstr(&app.settings, "tlsMode");
            let label = if !running {
                "Server stopped".to_string()
            } else if port > 0 {
                format!("Listening on port {port}")
            } else {
                "Listening on auto-assigned port".to_string()
            };
            vec![
                settings_badge("settings-badge-smtp-status", label, if running { BadgeColor::Success } else { BadgeColor::Danger }),
                settings_badge("settings-badge-smtp-tls", format!("TLS: {tls}"), if tls.eq_ignore_ascii_case("None") { BadgeColor::Informative } else { BadgeColor::Success }),
            ]
        }
        "imap" => {
            let port = app.server.get("imapPort").and_then(Value::as_i64);
            let tls = sstr(&app.settings, "imapTlsMode");
            let (label, color) = match port {
                Some(p) if p > 0 && running => (format!("Listening on port {p}"), BadgeColor::Success),
                Some(p) if p > 0 => (format!("Configured port {p}"), BadgeColor::Informative),
                Some(0) if running => ("Listening on auto-assigned port".into(), BadgeColor::Success),
                Some(0) => ("Configured auto-assigned".into(), BadgeColor::Informative),
                _ => ("Disabled".into(), BadgeColor::Subtle),
            };
            vec![
                settings_badge("settings-badge-imap-status", label, color),
                settings_badge("settings-badge-imap-tls", format!("TLS: {tls}"), if tls.eq_ignore_ascii_case("None") { BadgeColor::Informative } else { BadgeColor::Success }),
            ]
        }
        "pop3" => {
            let port = app.server.get("pop3Port").and_then(Value::as_i64);
            let tls = sstr(&app.settings, "pop3TlsMode");
            let (label, color) = match port {
                Some(p) if p > 0 && running => (format!("Listening on port {p}"), BadgeColor::Success),
                Some(p) if p > 0 => (format!("Configured port {p}"), BadgeColor::Informative),
                Some(0) if running => ("Listening on auto-assigned port".into(), BadgeColor::Success),
                Some(0) => ("Configured auto-assigned".into(), BadgeColor::Informative),
                _ => ("Disabled".into(), BadgeColor::Subtle),
            };
            vec![
                settings_badge("settings-badge-pop3-status", label, color),
                settings_badge("settings-badge-pop3-tls", format!("TLS: {tls}"), if tls.eq_ignore_ascii_case("None") { BadgeColor::Informative } else { BadgeColor::Success }),
            ]
        }
        "relay" => vec![settings_badge(
            "settings-badge-relay-status",
            if app.relay_enabled { "Enabled" } else { "Disabled" },
            if app.relay_enabled { BadgeColor::Success } else { BadgeColor::Subtle },
        )],
        "users" => vec![settings_badge("settings-badge-users-count", format!("{} configured", app.settings_users.len()), BadgeColor::Informative)],
        "mailboxes" => vec![settings_badge("settings-badge-mailboxes-count", format!("{} routing rules", app.settings_mailboxes.len()), BadgeColor::Informative)],
        _ => Vec::new(),
    }
}

fn render_checklist_control(
    app: &mut DesktopApp,
    def: &SettingsField,
    locked: bool,
    cx: &mut Context<DesktopApp>,
) -> AnyElement {
    let key = def.key;
    let kind = def.kind;
    let current = settings_tokens(app, key);
    let base: &[(&str, &str)] = match kind {
        FieldKind::CheckList => SSL_PROTOCOL_OPTIONS,
        _ => AUTH_MECHANISMS,
    };
    let mut options: Vec<(String, String)> = base.iter().map(|(value, label)| ((*value).to_string(), (*label).to_string())).collect();
    for token in &current {
        if !options.iter().any(|(value, _)| value.eq_ignore_ascii_case(token)) {
            options.push((token.clone(), token.clone()));
        }
    }
    let mut controls = Vec::new();
    let (item_width, container_width) = match kind {
        FieldKind::CheckList => (px(140.), px(430.)),
        _ => (px(190.), px(400.)),
    };
    for (value, label) in options {
        let selected = current.iter().any(|t| t.eq_ignore_ascii_case(&value));
        let value_for_click = value.clone();
        controls.push(
            div().w(item_width).flex_none().child(
                Checkbox::new(format!("check-{key}-{value}"))
                    .label(label)
                    .checked(selected)
                    .disabled(locked)
                    .on_change(cx.listener(move |this, state: &CheckboxState, _, cx| {
                        let selected = matches!(state, CheckboxState::Checked);
                        set_settings_token_selected(this, key, &value_for_click, selected, kind);
                        cx.notify();
                    })),
            )
            .into_any_element(),
        );
    }
    h_flex().w(container_width).flex_wrap().gap_x(px(4.)).gap_y(px(6.)).children(controls).into_any_element()
}

fn render_tag_list_control(
    app: &mut DesktopApp,
    def: &SettingsField,
    locked: bool,
    colors: gpui_fluent_ui::tokens::ColorTokens,
    cx: &mut Context<DesktopApp>,
) -> AnyElement {
    let key = def.key;
    let kind = def.kind;
    let tokens = settings_tokens(app, key);
    let mut chips = Vec::new();
    for (idx, token) in tokens.iter().enumerate() {
        let token_for_click = token.clone();
        chips.push(
            h_flex().id(SharedString::from(format!("settings-tag-{key}-{idx}")))
                .gap(px(4.)).items_center().px(px(8.)).py(px(4.)).rounded_full()
                .bg(colors.neutral_background_2)
                .border_1().border_color(colors.neutral_stroke_1)
                .child(Text::new(token.clone()).with_role(TextRole::Caption1).with_tone(TextTone::Primary))
                .when(!locked, |el| {
                    el.child(
                        h_flex().id(SharedString::from(format!("token-remove-{key}-{idx}")))
                            .cursor_pointer().items_center().justify_center()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                set_settings_token_selected(this, key, &token_for_click, false, kind);
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::Dismiss12).with_edge(px(12.)).with_color(colors.neutral_foreground_3)),
                    )
                })
                .into_any_element(),
        );
    }
    let tags: AnyElement = if chips.is_empty() {
        Text::new("Using operating system defaults").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary).into_any_element()
    } else {
        h_flex().flex_wrap().gap(px(6.)).children(chips).into_any_element()
    };
    let add_row: AnyElement = match app.settings_inputs.get(key).cloned() {
        Some(state) => {
            let input = Input::new(&state).w_full().accessibility_label("Add TLS cipher suite name");
            let add_button = Button::new(format!("tag-add-{key}"))
                .icon(IconName::Add).label("Add").disabled(locked)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let raw = this.settings_inputs.get(key).map(|entity| entity.read(cx).value().to_string()).unwrap_or_default();
                    let parts: Vec<String> = raw.split(',').map(|part| part.trim().to_string()).filter(|part| !part.is_empty()).collect();
                    if parts.is_empty() { return; }
                    add_settings_tokens(this, key, &parts, kind);
                    set_text_value(this, key, String::new(), window, cx);
                    cx.notify();
                }));
            h_flex().gap(px(6.)).items_center()
                .child(div().flex_1().min_w(px(0.)).child(input))
                .child(add_button)
                .into_any_element()
        }
        None => div().into_any_element(),
    };
    v_flex().gap(px(8.)).w(px(400.))
        .child(tags)
        .child(add_row)
        .into_any_element()
}

fn render_field_control(
    app: &mut DesktopApp,
    def: &SettingsField,
    locked: bool,
    colors: gpui_fluent_ui::tokens::ColorTokens,
    cx: &mut Context<DesktopApp>,
) -> AnyElement {
    let key = def.key;
    let title = field_title(key);
    match def.kind {
        FieldKind::Bool => {
            let checked = sbool(&app.settings, key);
            Switch::new(format!("switch-{key}"))
                .checked(checked)
                .disabled(locked)
                .accessibility_label(title)
                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                    set_bool(this, key, *on);
                    cx.notify();
                }))
                .into_any_element()
        }
        FieldKind::StringList | FieldKind::CheckList => render_checklist_control(app, def, locked, cx),
        FieldKind::TagList => render_tag_list_control(app, def, locked, colors, cx),
        FieldKind::Select(options) => render_choice_control(app, def, options, locked, cx),
        _ => match app.settings_inputs.get(key).cloned() {
            Some(state) => {
                let mut input = Input::new(&state).w_full().accessibility_label(title);
                if matches!(def.kind, FieldKind::Secret) {
                    input = input.before(Icon::new(IconName::LockClosed).with_edge(px(16.)).with_color(colors.neutral_foreground_3));
                }
                if is_expression_field(key) {
                    h_flex().gap(px(8.)).items_center()
                        .child(div().w(px(260.)).child(input))
                        .child(
                            Button::new(format!("edit-expr-{key}"))
                                .small()
                                .label("Edit")
                                .icon(IconName::Edit)
                                .disabled(locked)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.open_expression_editor(key, window, cx))),
                        )
                        .into_any_element()
                } else {
                    let width = match key {
                        "port" | "relaySmtpPort" => px(140.),
                        "maxMessageSize" | "numberOfMessagesToKeep" | "numberOfSessionsToKeep" | "imapPort" | "pop3Port" => px(170.),
                        _ => px(360.),
                    };
                    div().w(width).child(input).into_any_element()
                }
            }
            None => div().into_any_element(),
        },
    }
}

fn render_field_card(app: &mut DesktopApp, def: &SettingsField, cx: &mut Context<DesktopApp>) -> SettingsCard {
    let colors = cx.fluent().colors;
    let key = def.key;
    let locked = !app.settings_editable || app.settings_locked.contains_key(key);
    let mut description = field_description(key).to_string();
    if app.running_in_container() && matches!(key, "port" | "imapPort" | "pop3Port") {
        description.push_str(" Running in Docker: container port numbers are locked; change the port mapping in the container host.");
    }
    let lock_reason = app.settings_locked.get(key).cloned();
    if locked {
        match lock_reason {
            Some(reason) if !reason.is_empty() => description.push_str(&format!(" Locked: {reason}.")),
            _ => description.push_str(" Locked by settings configuration."),
        }
    }
    let control = render_field_control(app, def, locked, colors, cx);
    let control = if locked {
        h_flex().gap(px(8.)).items_center()
            .child(settings_badge(format!("lock-{key}"), "Locked", BadgeColor::Warning))
            .child(control)
            .into_any_element()
    } else {
        control
    };
    SettingsCard::new(format!("settings-field-{key}"))
        .title(field_title(key))
        .description(description)
        .control(control)
        .control_below(false)
}

fn field_card_any(app: &mut DesktopApp, key: &'static str, cx: &mut Context<DesktopApp>) -> AnyElement {
    match field_def(key) {
        Some(def) => {
            let error = app.settings_field_errors.get(key).cloned();
            let card = render_field_card(app, def, cx).into_any_element();
            if let Some(error) = error {
                let colors = cx.fluent().colors;
                v_flex().w_full().gap_1().p(px(1.)).rounded_lg()
                    .border_1().border_color(colors.status_danger_foreground_1)
                    .child(card)
                    .child(
                        div().px(px(8.)).pb(px(6.)).child(
                            MessageBar::new(format!("field-error-{key}"), error)
                                .with_intent(MessageBarIntent::Error),
                        ),
                    )
                    .into_any_element()
            } else {
                card
            }
        }
        None => div().into_any_element(),
    }
}

fn inline_field_error(error: Option<String>, colors: gpui_fluent_ui::tokens::ColorTokens) -> Option<AnyElement> {
    error.map(|message| {
        div().text_xs().text_color(colors.status_danger_foreground_1).child(message).into_any_element()
    })
}

fn render_auto_relay_card(app: &mut DesktopApp, colors: gpui_fluent_ui::tokens::ColorTokens, cx: &mut Context<DesktopApp>) -> AnyElement {
    let editable = app.settings_editable;
    let emails_locked = !editable || app.settings_locked.contains_key("relayAutomaticEmails");
    let count = app.settings_auto_emails.len();
    let has_error = app.settings_field_errors.keys().any(|k| k.starts_with("relayAutomaticEmails:"));
    let mut rows = Vec::new();
    for (i, input) in app.settings_auto_emails.iter().enumerate() {
        let input = input.clone();
        let error = app.settings_field_errors.get(&format!("relayAutomaticEmails:{i}")).cloned();
        rows.push(
            h_flex().gap(px(8.)).items_center().px(px(16.)).py(px(8.))
                .border_t_1().border_color(colors.neutral_stroke_1)
                .child(
                    v_flex().gap(px(4.)).flex_1().min_w(px(0.))
                        .child(Input::new(&input).w_full().accessibility_label(format!("Auto-relay recipient {}", i + 1)))
                        .children(inline_field_error(error, colors)),
                )
                .child(
                    Button::new(format!("relay-auto-email-remove-{i}"))
                        .small().subtle().icon(IconName::Dismiss).label("Remove").disabled(emails_locked)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if i < this.settings_auto_emails.len() {
                                this.settings_auto_emails.remove(i);
                                this.settings_dirty = true;
                                cx.notify();
                            }
                        })),
                )
                .into_any_element(),
        );
    }
    let mut card = v_flex().w_full().rounded_lg()
        .bg(colors.neutral_background_1)
        .border_1().border_color(if has_error { colors.status_danger_foreground_1 } else { colors.neutral_stroke_2 })
        .overflow_hidden()
        .child(
            h_flex().px(px(16.)).py(px(14.)).gap(px(12.)).items_center()
                .child(
                    v_flex().gap(px(2.)).flex_1().min_w(px(0.))
                        .child(Text::new("Auto-relay recipients").with_role(TextRole::Body1Strong))
                        .child(Text::new("Every message addressed to these recipients is relayed automatically. Add one recipient per row.").with_role(TextRole::Caption1).with_tone(TextTone::Secondary)),
                )
                .when(emails_locked, |el| el.child(settings_badge("lock-relayAutomaticEmails", "Locked", BadgeColor::Warning)))
                .child(
                    Button::new("relay-auto-email-add")
                        .small().icon(IconName::Add).label("Add recipient").disabled(emails_locked)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            add_automatic_email(this, window, cx);
                            this.settings_dirty = true;
                            cx.notify();
                        })),
                ),
        );
    if count == 0 {
        card = card.child(
            div().px(px(16.)).py(px(14.)).border_t_1().border_color(colors.neutral_stroke_1)
                .child(Text::new("No automatic relay recipients.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary)),
        );
    } else {
        card = card.children(rows);
    }
    card.into_any_element()
}

fn render_user_card(
    app: &mut DesktopApp,
    i: usize,
    mailbox_names: &[SharedString],
    users_locked: bool,
    default_locked: bool,
    colors: gpui_fluent_ui::tokens::ColorTokens,
    cx: &mut Context<DesktopApp>,
) -> AnyElement {
    let Some(row) = app.settings_users.get(i) else { return div().into_any_element(); };
    let username = row.username.clone();
    let password = row.password.clone();
    let default_state = row.default_mailbox.clone();
    let selected = row.default_mailbox_value.clone();
    let options: Vec<ListboxOption> = mailbox_names.iter().map(|n| ListboxOption::new(n.clone(), n.clone())).collect();
    let default_select = Select::new(format!("user-default-mailbox-{i}"), &default_state)
        .w_full()
        .accessibility_label("Default mailbox")
        .options(options)
        .selected_value(selected)
        .disabled(default_locked)
        .on_change(cx.listener(move |this, value: &SharedString, _, cx| {
            if let Some(row) = this.settings_users.get_mut(i) {
                row.default_mailbox_value = value.clone();
                this.settings_dirty = true;
            }
            cx.notify();
        }));
    let username_error = app.settings_field_errors.get(&format!("users:{i}:username")).cloned();
    let password_error = app.settings_field_errors.get(&format!("users:{i}:password")).cloned();
    let mailbox_error = app.settings_field_errors.get(&format!("users:{i}:defaultMailbox")).cloned();
    let has_error = username_error.is_some() || password_error.is_some() || mailbox_error.is_some();
    v_flex().w_full().rounded_lg()
        .bg(colors.neutral_background_1)
        .border_1().border_color(if has_error { colors.status_danger_foreground_1 } else { colors.neutral_stroke_2 })
        .overflow_hidden()
        .child(
            h_flex().px(px(16.)).py(px(12.)).gap(px(10.)).items_center()
                .border_b_1().border_color(colors.neutral_stroke_2)
                .child(
                    div().flex_none().w(px(32.)).h(px(32.))
                        .rounded_full().items_center().justify_center()
                        .bg(colors.brand_background_2)
                        .border_1().border_color(colors.compound_brand_stroke)
                        .child(Icon::new(IconName::Person).with_edge(px(16.)).with_color(colors.brand_foreground_1)),
                )
                .child(
                    v_flex().gap(px(1.)).min_w(px(0.))
                        .child(Text::new(format!("User #{}", i + 1)).with_role(TextRole::Body1Strong))
                        .child(Text::new("Profile and default mailbox").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary)),
                )
                .child(div().flex_1())
                .when(users_locked, |el| el.child(settings_badge("lock-users-row", "Locked", BadgeColor::Warning)))
                .child(
                    Button::new(format!("user-remove-{i}"))
                        .small().subtle().icon(IconName::Delete).label("Remove").disabled(users_locked)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if i < this.settings_users.len() {
                                this.settings_users.remove(i);
                                this.settings_dirty = true;
                                cx.notify();
                            }
                        })),
                ),
        )
        .child(
            v_flex().p(px(16.)).gap(px(12.))
                .child(
                    h_flex().gap(px(12.)).items_start()
                        .child(
                            v_flex().gap(px(6.)).flex_1().min_w(px(0.))
                                .child(field_label_text("Username"))
                                .child(Input::new(&username).w_full().accessibility_label("Username"))
                                .children(inline_field_error(username_error, colors)),
                        )
                        .child(
                            v_flex().gap(px(6.)).flex_1().min_w(px(0.))
                                .child(field_label_text("Password"))
                                .child(Input::new(&password).w_full().accessibility_label("Password"))
                                .children(inline_field_error(password_error, colors)),
                        )
                        .child(
                            v_flex().gap(px(6.)).w(px(190.)).flex_none()
                                .child(field_label_text("Default mailbox"))
                                .child(default_select)
                                .children(inline_field_error(mailbox_error, colors)),
                        ),
                )
                .child(
                    Checkbox::new(format!("user-admin-{i}"))
                        .label("Admin (sees every mailbox and the settings when users are restricted)")
                        .disabled(users_locked)
                        .checked(app.settings_users.get(i).is_some_and(|row| row.is_admin))
                        .on_change(cx.listener(move |this, state: &CheckboxState, _, cx| {
                            if let Some(row) = this.settings_users.get_mut(i) {
                                row.is_admin = matches!(state, CheckboxState::Checked);
                                this.settings_dirty = true;
                            }
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

fn render_mailbox_card(
    app: &mut DesktopApp,
    i: usize,
    mailboxes_locked: bool,
    colors: gpui_fluent_ui::tokens::ColorTokens,
    cx: &mut Context<DesktopApp>,
) -> AnyElement {
    let mailbox_len = app.settings_mailboxes.len();
    let Some(row) = app.settings_mailboxes.get(i) else { return div().into_any_element(); };
    let name = row.name.clone();
    let recipients = row.recipients.clone();
    let header_count = row.header_filters.len();
    let source_count = row.source_filters.len();
    let name_error = app.settings_field_errors.get(&format!("mailboxes:{i}:name")).cloned();
    let recipients_error = app.settings_field_errors.get(&format!("mailboxes:{i}:recipients")).cloned();
    let has_error = name_error.is_some() || recipients_error.is_some()
        || app.settings_field_errors.keys().any(|k| k.starts_with(&format!("mailboxes:{i}:")));
    let mut header_rows = Vec::new();
    for fi in 0..header_count {
        let Some(filter) = app.settings_mailboxes.get(i).and_then(|m| m.header_filters.get(fi)) else { continue; };
        let header = filter.header.clone();
        let pattern = filter.pattern.clone();
        let header_error = app.settings_field_errors.get(&format!("mailboxes:{i}:header:{fi}:header")).cloned();
        let pattern_error = app.settings_field_errors.get(&format!("mailboxes:{i}:header:{fi}:pattern")).cloned();
        header_rows.push(
            h_flex().gap(px(8.)).items_end().p(px(8.)).rounded_md()
                .bg(colors.neutral_background_1)
                .border_1().border_color(colors.neutral_stroke_2)
                .child(
                    v_flex().gap(px(4.)).flex_1().min_w(px(0.))
                        .child(field_label_text("Header"))
                        .child(Input::new(&header).w_full().accessibility_label("Header name"))
                        .children(inline_field_error(header_error, colors)),
                )
                .child(
                    v_flex().gap(px(4.)).flex_1().min_w(px(0.))
                        .child(field_label_text("Pattern"))
                        .child(Input::new(&pattern).w_full().accessibility_label("Header pattern"))
                        .children(inline_field_error(pattern_error, colors)),
                )
                .child(
                    Button::new(format!("mailbox-{i}-header-remove-{fi}"))
                        .small().subtle().icon(IconName::Dismiss).label("Remove").disabled(mailboxes_locked)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(mb) = this.settings_mailboxes.get_mut(i) {
                                if fi < mb.header_filters.len() { mb.header_filters.remove(fi); }
                            }
                            this.settings_dirty = true;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
    }
    let mut source_rows = Vec::new();
    for si in 0..source_count {
        let Some(filter) = app.settings_mailboxes.get(i).and_then(|m| m.source_filters.get(si)) else { continue; };
        let pattern = filter.pattern.clone();
        let pattern_error = app.settings_field_errors.get(&format!("mailboxes:{i}:source:{si}:pattern")).cloned();
        source_rows.push(
            h_flex().gap(px(8.)).items_end().p(px(8.)).rounded_md()
                .bg(colors.neutral_background_1)
                .border_1().border_color(colors.neutral_stroke_2)
                .child(
                    v_flex().gap(px(4.)).flex_1().min_w(px(0.))
                        .child(field_label_text("Source pattern"))
                        .child(Input::new(&pattern).w_full().accessibility_label("Source pattern"))
                        .children(inline_field_error(pattern_error, colors)),
                )
                .child(
                    Button::new(format!("mailbox-{i}-source-remove-{si}"))
                        .small().subtle().icon(IconName::Dismiss).label("Remove").disabled(mailboxes_locked)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(mb) = this.settings_mailboxes.get_mut(i) {
                                if si < mb.source_filters.len() { mb.source_filters.remove(si); }
                            }
                            this.settings_dirty = true;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
    }
    let header_section = v_flex().gap(px(8.)).p(px(12.)).rounded_md()
        .bg(colors.neutral_background_2)
        .border_1().border_color(colors.neutral_stroke_1)
        .child(
            h_flex().gap(px(8.)).items_center()
                .child(Text::new("Header filters").with_role(TextRole::Body1Strong))
                .when(header_count > 0, |el| el.child(settings_badge(format!("mailbox-{i}-header-count"), header_count.to_string(), BadgeColor::Informative)))
                .child(Text::new("All must match.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary))
                .child(div().flex_1())
                .child(
                    Button::new(format!("mailbox-{i}-header-add"))
                        .small().outline().icon(IconName::Add).label("Add header filter").disabled(mailboxes_locked)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if let Some(mb) = this.settings_mailboxes.get_mut(i) { add_header_filter(mb, window, cx); }
                            this.settings_dirty = true;
                            cx.notify();
                        })),
                ),
        )
        .when(header_count == 0, |el| el.child(Text::new("No header filters — matches any headers.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary)))
        .children(header_rows)
        .when(header_count > 0, |el| el.child(Text::new("Pattern examples: value | *value* | /regex/").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary)));
    let source_section = v_flex().gap(px(8.)).p(px(12.)).rounded_md()
        .bg(colors.neutral_background_2)
        .border_1().border_color(colors.neutral_stroke_1)
        .child(
            h_flex().gap(px(8.)).items_center()
                .child(Text::new("Source filters").with_role(TextRole::Body1Strong))
                .when(source_count > 0, |el| el.child(settings_badge(format!("mailbox-{i}-source-count"), source_count.to_string(), BadgeColor::Informative)))
                .child(Text::new("Client hostname or IP must match.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary))
                .child(div().flex_1())
                .child(
                    Button::new(format!("mailbox-{i}-source-add"))
                        .small().outline().icon(IconName::Add).label("Add source filter").disabled(mailboxes_locked)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if let Some(mb) = this.settings_mailboxes.get_mut(i) { add_source_filter(mb, window, cx); }
                            this.settings_dirty = true;
                            cx.notify();
                        })),
                ),
        )
        .when(source_count == 0, |el| el.child(Text::new("No source filters — matches clients from any source.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary)))
        .children(source_rows);
    v_flex().w_full().rounded_lg()
        .bg(colors.neutral_background_1)
        .border_1().border_color(if has_error { colors.status_danger_foreground_1 } else { colors.neutral_stroke_2 })
        .overflow_hidden()
        .child(
            h_flex().px(px(16.)).py(px(12.)).gap(px(10.)).items_center()
                .border_b_1().border_color(colors.neutral_stroke_2)
                .child(
                    div().flex_none().w(px(32.)).h(px(32.))
                        .rounded_md().items_center().justify_center()
                        .bg(colors.neutral_background_2)
                        .child(Icon::from_path("upstream-icons/folder.svg").with_edge(px(18.)).with_color(colors.neutral_foreground_2)),
                )
                .child(
                    v_flex().gap(px(1.)).min_w(px(0.))
                        .child(Text::new(format!("Mailbox #{}", i + 1)).with_role(TextRole::Body1Strong))
                        .child(Text::new("Routing rule").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary)),
                )
                .child(div().flex_1())
                .child(
                    Button::new(format!("mailbox-{i}-up"))
                        .small().subtle().icon(IconName::ArrowUp).accessibility_label("Move mailbox up")
                        .disabled(mailboxes_locked || i == 0)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if i > 0 && i < this.settings_mailboxes.len() { this.settings_mailboxes.swap(i, i - 1); this.settings_dirty = true; }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(format!("mailbox-{i}-down"))
                        .small().subtle().icon(IconName::ArrowDown).accessibility_label("Move mailbox down")
                        .disabled(mailboxes_locked || i + 1 >= mailbox_len)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if i + 1 < this.settings_mailboxes.len() { this.settings_mailboxes.swap(i, i + 1); this.settings_dirty = true; }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(format!("mailbox-{i}-delete"))
                        .small().subtle().icon(IconName::Delete).label("Delete").disabled(mailboxes_locked)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if i < this.settings_mailboxes.len() { this.settings_mailboxes.remove(i); this.settings_dirty = true; }
                            cx.notify();
                        })),
                ),
        )
        .child(
            v_flex().p(px(16.)).gap(px(14.))
                .child(
                    h_flex().gap(px(12.)).items_start()
                        .child(
                            v_flex().gap(px(6.)).w(px(220.)).flex_none()
                                .child(field_label_text("Name"))
                                .child(Input::new(&name).w_full().accessibility_label("Mailbox name"))
                                .children(inline_field_error(name_error, colors)),
                        )
                        .child(
                            v_flex().gap(px(6.)).flex_1().min_w(px(0.))
                                .child(field_label_text("Recipients"))
                                .child(Input::new(&recipients).w_full().accessibility_label("Mailbox recipients"))
                                .children(inline_field_error(recipients_error, colors))
                                .child(Text::new("Match exact addresses, * wildcards or /regex/. Separate multiple patterns with commas.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary)),
                        ),
                )
                .child(header_section)
                .child(source_section),
        )
        .into_any_element()
}

fn render_section_body(
    app: &mut DesktopApp,
    category: &str,
    colors: gpui_fluent_ui::tokens::ColorTokens,
    cx: &mut Context<DesktopApp>,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    out.push(render_section_header(category, render_section_badges(app, category), colors));
    if matches!(category, "smtp" | "imap" | "pop3") && app.running_in_container() {
        out.push(
            MessageBar::new(
                "settings-container-notice",
                format!("{DOCKER_PORT_MESSAGE} Container port numbers are shown as locked because they must be changed in the container host configuration."),
            )
            .with_intent(MessageBarIntent::Info)
            .title("Running in Docker")
            .into_any_element(),
        );
    }
    match category {
        "general" => {
            out.push(settings_group(
                "Identity & networking",
                Some("How clients address smtp4dev and which network interfaces the protocol listeners use."),
                vec![
                    field_card_any(app, "hostName", cx),
                    field_card_any(app, "allowRemoteConnections", cx),
                    field_card_any(app, "bindAddress", cx),
                    field_card_any(app, "disableIPv6", cx),
                ],
            ));
            out.push(settings_group(
                "Storage & history",
                Some("How many messages and sessions smtp4dev keeps available."),
                vec![
                    field_card_any(app, "numberOfMessagesToKeep", cx),
                    field_card_any(app, "numberOfSessionsToKeep", cx),
                ],
            ));
            out.push(settings_group(
                "Access control",
                Some("Require configured users for mail protocols, the web interface and API."),
                vec![
                    field_card_any(app, "authenticationRequired", cx),
                    field_card_any(app, "webAuthenticationRequired", cx),
                    field_card_any(app, "restrictUsersToOwnMailbox", cx),
                ],
            ));
            if (sbool(&app.settings, "authenticationRequired") || sbool(&app.settings, "webAuthenticationRequired")) && app.settings_users.is_empty() {
                let action = Button::new("settings-manage-users")
                    .small().label("Manage users")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings_tab = "users".into();
                        this.settings_error = None;
                        this.settings_scroll.set_offset(gpui_fluent_ui::point(px(0.), px(0.)));
                        cx.notify();
                    }))
                    .into_any_element();
                out.push(
                    MessageBar::new("settings-auth-warning", "Authentication is required but no users are configured. Add a user or turn authentication off.")
                        .with_intent(MessageBarIntent::Warning)
                        .title("No users configured")
                        .action(action)
                        .into_any_element(),
                );
            }
            out.push(settings_group(
                "Message processing & analysis",
                Some("HTML display safety, analysis checks and bundled spam scoring."),
                vec![
                    field_card_any(app, "disableMessageSanitisation", cx),
                    field_card_any(app, "disableHtmlValidation", cx),
                    field_card_any(app, "disableHtmlCompatibilityCheck", cx),
                    field_card_any(app, "spamScoringEnabled", cx),
                    field_card_any(app, "spamScoringConfigPath", cx),
                    field_card_any(app, "grammarChecker", cx),
                    field_card_any(app, "grammarLanguage", cx),
                ],
            ));
        }
        "smtp" => {
            out.push(settings_group(
                "Transport & limits",
                Some("Listener port, TLS mode, size limit and transport security enforcement for SMTP."),
                vec![
                    field_card_any(app, "port", cx),
                    field_card_any(app, "tlsMode", cx),
                    field_card_any(app, "maxMessageSize", cx),
                    field_card_any(app, "secureConnectionRequired", cx),
                ],
            ));
            out.push(settings_group(
                "Authentication",
                Some("Authentication mechanisms offered to SMTP clients and credential policy."),
                vec![
                    field_card_any(app, "smtpEnabledAuthTypesWhenNotSecureConnection", cx),
                    field_card_any(app, "smtpEnabledAuthTypesWhenSecureConnection", cx),
                    field_card_any(app, "smtpAllowAnyCredentials", cx),
                ],
            ));
            let tls_cards = vec![
                render_field_card(app, field_def("tlsCertificateStoreThumbprint").unwrap(), cx),
                render_field_card(app, field_def("tlsCertificate").unwrap(), cx),
                render_field_card(app, field_def("tlsCertificatePrivateKey").unwrap(), cx),
                render_field_card(app, field_def("tlsCertificatePassword").unwrap(), cx),
                render_field_card(app, field_def("sslProtocols").unwrap(), cx),
                render_field_card(app, field_def("tlsCipherSuites").unwrap(), cx),
            ];
            out.push(
                SettingsExpander::new("settings-expander-tls")
                    .icon(Icon::new(IconName::LockClosed))
                    .title("TLS certificate & protocols")
                    .description("Shared by SMTP, IMAP and POP3. Leave the certificate blank to auto-generate a self-signed certificate.")
                    .items(tls_cards)
                    .default_open(false)
                    .into_any_element(),
            );
            let oauth_cards = vec![
                render_field_card(app, field_def("oAuth2Authority").unwrap(), cx),
                render_field_card(app, field_def("oAuth2Audience").unwrap(), cx),
                render_field_card(app, field_def("oAuth2Issuer").unwrap(), cx),
            ];
            out.push(
                SettingsExpander::new("settings-expander-oauth2")
                    .icon(Icon::from_path("upstream-icons/connection.svg"))
                    .title("OAuth2 token validation")
                    .description("Validate XOAUTH2 and OAUTHBEARER tokens for SMTP, IMAP and POP3. Leave blank to skip token validation.")
                    .items(oauth_cards)
                    .default_open(false)
                    .into_any_element(),
            );
            let expression_cards = vec![
                render_field_card(app, field_def("credentialsValidationExpression").unwrap(), cx),
                render_field_card(app, field_def("recipientValidationExpression").unwrap(), cx),
                render_field_card(app, field_def("messageValidationExpression").unwrap(), cx),
                render_field_card(app, field_def("commandValidationExpression").unwrap(), cx),
            ];
            out.push(
                SettingsExpander::new("settings-expander-expressions")
                    .icon(Icon::new(IconName::Code))
                    .title("Validation expressions")
                    .description("Optional JavaScript hooks to accept, reject or alter SMTP credentials, recipients, messages and commands.")
                    .items(expression_cards)
                    .default_open(false)
                    .into_any_element(),
            );
        }
        "imap" => {
            out.push(settings_group(
                "Connection",
                Some("Port and transport security for IMAP clients. Clear the port to disable IMAP."),
                vec![field_card_any(app, "imapPort", cx), field_card_any(app, "imapTlsMode", cx)],
            ));
            let tls_action = Button::new("settings-open-tls")
                .small().label("Open TLS settings")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings_tab = "smtp".into();
                    this.settings_error = None;
                    this.settings_scroll.set_offset(gpui_fluent_ui::point(px(0.), px(0.)));
                    cx.notify();
                }))
                .into_any_element();
            out.push(settings_tip_card(
                "settings-imap-tls-tip",
                "Shared TLS certificate",
                "IMAP uses the TLS certificate, protocols and cipher suites configured in SMTP Server. Leave those blank to use an auto-generated self-signed certificate.",
                Some(tls_action),
                colors,
            ));
            let users_action = Button::new("settings-imap-manage-users")
                .small().label("Manage users")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings_tab = "users".into();
                    this.settings_error = None;
                    this.settings_scroll.set_offset(gpui_fluent_ui::point(px(0.), px(0.)));
                    cx.notify();
                }))
                .into_any_element();
            out.push(settings_tip_card(
                "settings-imap-info-tip",
                "Folders, live updates & authentication",
                "Each mailbox exposes INBOX, Sent, Drafts, Trash, Junk and Archive with special-use attributes. IDLE pushes new mail and flag changes live. Authentication follows Require authentication in General and uses configured users.",
                Some(users_action),
                colors,
            ));
        }
        "pop3" => {
            out.push(settings_group(
                "Connection",
                Some("Port, transport security and plain-connection policy for POP3 clients. Clear the port to disable POP3."),
                vec![
                    field_card_any(app, "pop3Port", cx),
                    field_card_any(app, "pop3TlsMode", cx),
                    field_card_any(app, "pop3SecureConnectionRequired", cx),
                ],
            ));
            let tls_action = Button::new("settings-pop3-open-tls")
                .small().label("Open TLS settings")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings_tab = "smtp".into();
                    this.settings_error = None;
                    this.settings_scroll.set_offset(gpui_fluent_ui::point(px(0.), px(0.)));
                    cx.notify();
                }))
                .into_any_element();
            out.push(settings_tip_card(
                "settings-pop3-tls-tip",
                "Shared TLS certificate",
                "POP3 uses STLS with StartTls or TLS from connect with ImplicitTls, sharing the certificate, protocols and cipher suites configured in SMTP Server.",
                Some(tls_action),
                colors,
            ));
            let users_action = Button::new("settings-pop3-manage-users")
                .small().label("Manage users")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings_tab = "users".into();
                    this.settings_error = None;
                    this.settings_scroll.set_offset(gpui_fluent_ui::point(px(0.), px(0.)));
                    cx.notify();
                }))
                .into_any_element();
            out.push(settings_tip_card(
                "settings-pop3-info-tip",
                "Authentication & capabilities",
                "POP3 supports USER/PASS, APOP and SASL AUTH PLAIN or XOAUTH2, plus TOP, UIDL and pipelining. Authentication follows Require authentication in General and uses configured users.",
                Some(users_action),
                colors,
            ));
        }
        "relay" => {
            let relay_locked = !app.settings_editable || app.settings_locked.contains_key("relaySmtpServer");
            let enabled = app.relay_enabled;
            let switch = Switch::new("switch-relay-enabled")
                .checked(enabled)
                .disabled(relay_locked)
                .accessibility_label("Message relay enabled")
                .on_change(cx.listener(|this, on: &bool, window, cx| {
                    this.relay_enabled = *on;
                    this.settings_dirty = true;
                    if !*on {
                        set_text_value(this, "relaySmtpServer", String::new(), window, cx);
                        this.settings_auto_emails.clear();
                    }
                    cx.notify();
                }));
            let control = if relay_locked {
                h_flex().gap(px(8.)).items_center()
                    .child(settings_badge("lock-relaySmtpServer", "Locked", BadgeColor::Warning))
                    .child(switch)
                    .into_any_element()
            } else {
                switch.into_any_element()
            };
            out.push(
                SettingsCard::new("settings-relay-enabled")
                    .title("Message relay enabled")
                    .description("Forward captured messages to an upstream SMTP server, either manually or automatically by rule.")
                    .control(control)
                    .control_below(false)
                    .into_any_element(),
            );
            if enabled {
                out.push(settings_group(
                    "Upstream SMTP server",
                    Some("Connection, TLS and authentication details for the relay server."),
                    vec![
                        field_card_any(app, "relaySmtpServer", cx),
                        field_card_any(app, "relaySmtpPort", cx),
                        field_card_any(app, "relayTlsMode", cx),
                        field_card_any(app, "relayLogin", cx),
                        field_card_any(app, "relayPassword", cx),
                        field_card_any(app, "relaySenderAddress", cx),
                    ],
                ));
                out.push(settings_group(
                    "Automatic relay",
                    Some("Forward matching messages automatically using an expression or a recipient list."),
                    vec![
                        field_card_any(app, "relayAutomaticRelayExpression", cx),
                        render_auto_relay_card(app, colors, cx),
                    ],
                ));
            } else {
                out.push(settings_tip_card(
                    "settings-relay-disabled-tip",
                    "Relay is off",
                    "Messages stay in the local mailboxes. Enable message relay above to send messages through an upstream SMTP server.",
                    None,
                    colors,
                ));
            }
        }
        "users" => {
            out.push(
                MessageBar::new("settings-users-info", "Users sign in to SMTP, IMAP, POP3, the web interface and API. Their default mailbox is used for authenticated-user routing.")
                    .with_intent(MessageBarIntent::Info)
                    .into_any_element(),
            );
            if let Some(error) = app.settings_field_errors.get("users").cloned() {
                out.push(
                    MessageBar::new("field-error-users", error)
                        .with_intent(MessageBarIntent::Error)
                        .into_any_element(),
                );
            }
            let users_locked = !app.settings_editable || app.settings_locked.contains_key("users");
            let default_locked = !app.settings_editable || app.settings_locked.contains_key("defaultMailbox");
            let count = app.settings_users.len();
            out.push(
                h_flex().w_full().gap(px(12.)).items_center().justify_between()
                    .child(
                        h_flex().gap(px(8.)).items_center().flex_wrap()
                            .child(Text::new("Configured users").with_role(TextRole::Body1Strong))
                            .when(count > 0, |el| el.child(settings_badge("settings-users-count", count.to_string(), BadgeColor::Informative)))
                            .when(users_locked, |el| el.child(settings_badge("lock-users", "Locked", BadgeColor::Warning)))
                            .when(users_locked, |el| el.child(Text::new("User accounts are locked by configuration.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary))),
                    )
                    .child(
                        Button::new("user-add")
                            .small().icon(IconName::Add).label("New user").disabled(users_locked)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.settings_users.push(new_user_row(window, cx));
                                this.settings_dirty = true;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            let mailbox_names: Vec<SharedString> = std::iter::once("Default".to_string())
                .chain(app.settings_mailboxes.iter().map(|m| m.name.read(cx).value().to_string()))
                .filter(|n| !n.is_empty())
                .map(SharedString::from)
                .collect();
            if count == 0 {
                out.push(settings_empty_state(
                    "settings-users-empty",
                    "users",
                    "No users configured",
                    "Add a user to require credentials for mail protocols, web and API access, or to route authenticated mail to a default mailbox.",
                    None,
                    colors,
                ));
            } else {
                for i in 0..count {
                    out.push(render_user_card(app, i, &mailbox_names, users_locked, default_locked, colors, cx));
                }
            }
        }
        "mailboxes" => {
            if let Some(def) = field_def("deliverMessagesToUsersDefaultMailbox") {
                out.push(render_field_card(app, def, cx).into_any_element());
            }
            out.push(
                MessageBar::new("settings-mailboxes-info", "Messages go to the first mailbox whose filters all match; unmatched messages go to Default. Filters are evaluated as Authenticated users → Source → Headers → Recipients.")
                    .with_intent(MessageBarIntent::Info)
                    .with_layout(MessageBarLayout::Multiline)
                    .into_any_element(),
            );
            let mailboxes_locked = !app.settings_editable || app.settings_locked.contains_key("mailboxes");
            let count = app.settings_mailboxes.len();
            out.push(
                h_flex().w_full().gap(px(12.)).items_center().justify_between()
                    .child(
                        h_flex().gap(px(8.)).items_center().flex_wrap()
                            .child(Text::new("Routing rules").with_role(TextRole::Body1Strong))
                            .when(count > 0, |el| el.child(settings_badge("settings-mailboxes-count", count.to_string(), BadgeColor::Informative)))
                            .when(mailboxes_locked, |el| el.child(settings_badge("lock-mailboxes", "Locked", BadgeColor::Warning)))
                            .when(mailboxes_locked, |el| el.child(Text::new("Mailbox rules are locked by configuration.").with_role(TextRole::Caption1).with_tone(TextTone::Tertiary))),
                    )
                    .child(
                        Button::new("mailbox-add")
                            .small().icon(IconName::Add).label("New mailbox").disabled(mailboxes_locked)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.settings_mailboxes.insert(0, new_mailbox_row(window, cx));
                                this.settings_dirty = true;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            if count == 0 {
                out.push(settings_empty_state(
                    "settings-mailboxes-empty",
                    "mailboxes",
                    "No custom mailboxes",
                    "Create a mailbox to route matching messages away from Default using recipients, authenticated users, headers or source host patterns.",
                    None,
                    colors,
                ));
            } else {
                for i in 0..count {
                    out.push(render_mailbox_card(app, i, mailboxes_locked, colors, cx));
                }
            }
        }
        "user" => {
            out.push(
                MessageBar::new("settings-user-info", "These preferences are stored locally on this device and are not written to appsettings.json. Save preferences applies them immediately.")
                    .with_intent(MessageBarIntent::Info)
                    .into_any_element(),
            );
            let page_input = app.client_page_size_input.clone();
            let page_error = app.settings_field_errors.get("clientPageSize").cloned();
            let page_card = SettingsCard::new("settings-client-page-size")
                .title("Messages per page")
                .description("Number of messages loaded per page in the message list (1-100).")
                .control(div().w(px(160.)).child(Input::new(&page_input).w_full().accessibility_label("Page size")))
                .control_below(false);
            if let Some(error) = page_error {
                out.push(
                    v_flex().w_full().gap_1().p(px(1.)).rounded_lg()
                        .border_1().border_color(colors.status_danger_foreground_1)
                        .child(page_card)
                        .child(
                            div().px(px(8.)).pb(px(6.)).child(
                                MessageBar::new("field-error-clientPageSize", error)
                                    .with_intent(MessageBarIntent::Error),
                            ),
                        )
                        .into_any_element(),
                );
            } else {
                out.push(page_card.into_any_element());
            }
            let auto_view = app.auto_view_new;
            out.push(
                SettingsCard::new("settings-client-auto-view")
                    .title("Auto view new messages")
                    .description("Open new messages as they arrive instead of waiting for you to select them.")
                    .control(
                        Switch::new("client-auto-view-new")
                            .checked(auto_view)
                            .accessibility_label("Auto view new messages as they arrive")
                            .on_change(cx.listener(|this, on: &bool, _, cx| { this.auto_view_new = *on; cx.notify(); })),
                    )
                    .control_below(false)
                    .into_any_element(),
            );
            let dark_selected = app.client_dark_mode.to_string();
            let dark_index = match dark_selected.as_str() { "dark" => Some(1), "light" => Some(2), _ => Some(0) };
            let dark_choices: &'static [(&'static str, &'static str)] = &[("follow", "Follow system"), ("dark", "Dark"), ("light", "Light")];
            let dark_group = RadioGroup::new("client-dark-mode-select")
                .accessibility_label("Appearance")
                .with_layout(RadioGroupLayout::Horizontal)
                .selected_index(dark_index)
                .radios(dark_choices.iter().enumerate().map(|(index, (_, label))| Radio::new(format!("client-dark-mode-{index}")).label(*label)))
                .on_change(cx.listener(|this, index: &usize, _, cx| {
                    let value = match *index { 1 => "dark", 2 => "light", _ => "follow" };
                    this.client_dark_mode = value.into();
                    cx.notify();
                }));
            out.push(
                SettingsCard::new("settings-client-dark-mode")
                    .title("Appearance")
                    .description("Follow the system setting or force the light or dark Fluent theme.")
                    .control(dark_group)
                    .control_below(false)
                    .into_any_element(),
            );
        }
        "desktop" => {
            out.push(settings_group(
                "System integration",
                Some("Behavior of the native desktop window and system tray."),
                vec![field_card_any(app, "desktopMinimiseToTrayIcon", cx)],
            ));
            out.push(settings_tip_card(
                "settings-desktop-tip",
                "Desktop-only preference",
                "This option applies to the native desktop app and is saved with the server settings in appsettings.json.",
                None,
                colors,
            ));
        }
        _ => {}
    }
    out
}

pub(crate) fn render_settings(app: &mut DesktopApp, cx: &mut Context<DesktopApp>) -> AnyElement {
    let colors = cx.fluent().colors;
    if !app.settings.is_object() {
        return v_flex().size_full().items_center().justify_center()
            .bg(colors.neutral_background_1)
            .child(Spinner::new("settings-loading").label("Loading settings…"))
            .into_any_element();
    }
    let editable = app.settings_editable;
    let is_desktop = sbool(&app.settings, "isDesktopApp");
    // Users restricted to their own mailbox only have their local preferences.
    let restricted = app.mailbox_restricted();
    let mut current = if restricted { "user".to_string() } else { app.settings_tab.to_string() };
    let valid_sections = ["general", "smtp", "imap", "pop3", "relay", "users", "mailboxes", "user", "desktop"];
    if !valid_sections.contains(&current.as_str()) || (current == "desktop" && !is_desktop) {
        current = "general".to_string();
        app.settings_tab = current.clone().into();
    }

    let save_disabled = app.settings_saving || (!editable && current != "user");
    let save_label = if app.settings_saving {
        "Saving…".to_string()
    } else if current == "user" {
        "Save preferences".to_string()
    } else {
        "Save changes".to_string()
    };
    let dirty = app.settings_dirty && !app.settings_saving;

    let header = h_flex().w_full().flex_none().px(px(24.)).py(px(14.)).gap(px(12.)).items_center()
        .bg(colors.neutral_background_1)
        .border_b_1().border_color(colors.neutral_stroke_2)
        .child(
            div().flex_none().w(px(40.)).h(px(40.))
                .rounded_lg().items_center().justify_center()
                .bg(colors.brand_background_2)
                .border_1().border_color(colors.compound_brand_stroke)
                .child(Icon::new(IconName::Settings24).with_edge(px(24.)).with_color(colors.brand_foreground_1)),
        )
        .child(
            v_flex().gap(px(1.)).min_w(px(0.)).flex_1()
                .child(Text::new("Settings").with_role(TextRole::Title3).with_heading_level(1))
                .child(Text::new(if current == "user" {
                    "Preferences are stored locally on this device and applied immediately."
                } else {
                    "Changes are saved to appsettings.json and applied immediately."
                }).with_role(TextRole::Caption1).with_tone(TextTone::Secondary)),
        )
        .when(dirty, |el| el.child(settings_badge("settings-dirty", "Unsaved changes", BadgeColor::Warning)))
        .when(!editable && current != "user", |el| el.child(settings_badge("settings-locked", "Read-only", BadgeColor::Warning)))
        .child(
            Button::new("settings-reload")
                .small().label("Reload").icon(IconName::ArrowClockwise24)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| reload_settings(this, cx))),
        )
        .child(
            Button::new("settings-save")
                .small().primary().icon(IconName::Save).label(save_label).disabled(save_disabled)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| save_settings(this, window, cx))),
        );

    let mut nav_children: Vec<AnyElement> = Vec::new();
    for (group, items) in NAV_GROUPS {
        let mut rows = Vec::new();
        for value in *items {
            let value = *value;
            if (value == "desktop" && !is_desktop) || (restricted && value != "user") {
                continue;
            }
            let selected = current == value;
            let count = match value {
                "users" => Some(app.settings_users.len()),
                "mailboxes" => Some(app.settings_mailboxes.len()),
                _ => None,
            };
            let icon_color = if selected { colors.brand_foreground_1 } else { colors.neutral_foreground_2 };
            let value_owned = value.to_string();
            let row = h_flex().id(SharedString::from(format!("settings-nav-{value}")))
                .w_full().items_center().gap(px(8.)).px(px(8.)).py(px(7.)).rounded_md().cursor_pointer()
                .when(selected, |el| el.bg(colors.neutral_background_2_selected))
                .child(
                    div().w(px(3.)).h(px(16.)).flex_none().rounded_full()
                        .bg(if selected { colors.brand_foreground_1 } else { gpui_fluent_ui::transparent_black() }),
                )
                .child(settings_section_icon(value, icon_color, 16.))
                .child(
                    div().flex_1().min_w(px(0.)).child(
                        Text::new(section_label(value))
                            .with_role(if selected { TextRole::Body1Strong } else { TextRole::Body1 })
                            .with_tone(if selected { TextTone::Primary } else { TextTone::Secondary }),
                    ),
                )
                .when_some(count, |el, c| el.child(settings_badge(format!("settings-nav-count-{value}"), c.to_string(), BadgeColor::Informative)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.settings_tab = value_owned.clone().into();
                    this.settings_error = None;
                    this.settings_field_errors.clear();
                    this.settings_scroll.set_offset(gpui_fluent_ui::point(px(0.), px(0.)));
                    cx.notify();
                }));
            rows.push(row.into_any_element());
        }
        if !rows.is_empty() {
            nav_children.push(
                div().px(px(10.)).pt(px(10.)).pb(px(4.))
                    .child(Text::new(*group).with_role(TextRole::Caption1Strong).with_tone(TextTone::Tertiary))
                    .into_any_element(),
            );
            nav_children.extend(rows);
        }
    }
    let nav_scroll = app.settings_nav_scroll.clone();
    let nav = div().relative()
        .w(px(210.)).flex_none().h_full().min_h(px(0.))
        .bg(colors.neutral_background_1)
        .border_r_1().border_color(colors.neutral_stroke_2)
        .child(
            v_flex().id("settings-nav")
                .size_full().h_full().min_h(px(0.)).overflow_y_scroll().track_scroll(&nav_scroll)
                .p(px(8.)).gap(px(1.))
                .children(nav_children),
        )
        .child(vertical_scrollbar("settings-nav-scrollbar", &nav_scroll, cx));

    let scroll = app.settings_scroll.clone();
    let mut body = render_section_body(app, &current, colors, cx);
    if let Some(error) = app.settings_error.clone() {
        body.insert(
            0,
            MessageBar::new("settings-error", error).with_intent(MessageBarIntent::Error).title("Could not save settings").into_any_element(),
        );
    }
    let detail = div().relative()
        .flex_1().min_w(px(0.)).h_full().min_h(px(0.))
        .bg(colors.neutral_background_2)
        .child(
            v_flex().id("settings-scroll")
                .size_full().min_w(px(0.)).h_full().min_h(px(0.)).overflow_y_scroll().track_scroll(&scroll)
                .items_center()
                .child(
                    v_flex().flex_none().w_full().max_w(px(960.)).p(px(24.)).gap(px(18.))
                        .children(body)
                        .child(div().h(px(24.))),
                ),
        )
        .child(vertical_scrollbar("settings-scrollbar", &scroll, cx));

    v_flex().size_full().min_h(px(0.)).bg(colors.neutral_background_2)
        .child(header)
        .child(
            h_flex().w_full().flex_1().min_h(px(0.))
                .child(nav)
                .child(detail),
        )
        .into_any_element()
}
