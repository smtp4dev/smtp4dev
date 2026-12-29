//! Shared runtime state: settings, database, notifications, analysis workers and protocol servers.
use crate::analysis::{self, AnalysisQueue, AnalysisServices, HtmlChecksService, HarperService, RspamdService};
use crate::languagetool::LanguageToolService;
use crate::config::{ClientOptions, DesktopOptions, RelayOptions, ServerOptions, Settings};
use crate::db::Database;
use crate::model::*;
use crate::scripting::ScriptingHost;
use crate::serverlog::ServerLog;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::Arc;
use tokio::sync::{broadcast, watch, Mutex, RwLock};
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct HubEvent {
    pub event: &'static str,
    pub args: Vec<Value>,
}

struct RunningServers {
    service_shutdowns: Vec<watch::Sender<bool>>,
    handles: Vec<JoinHandle<()>>,
}

impl RunningServers {
    async fn shutdown(&mut self) {
        for tx in self.service_shutdowns.drain(..) {
            let _ = tx.send(true);
        }
        let handles = std::mem::take(&mut self.handles);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        for mut handle in handles {
            if tokio::time::timeout_at(deadline, &mut handle).await.is_err() {
                handle.abort();
            }
        }
    }
}

pub struct AppState {
    pub settings: RwLock<Settings>,
    pub db: Arc<Database>,
    pub log: Arc<ServerLog>,
    notify_tx: broadcast::Sender<HubEvent>,
    pub analysis_queue: Arc<AnalysisQueue>,
    pub rspamd: Option<Arc<RspamdService>>,
    pub harper: Option<Arc<HarperService>>,
    pub languagetool: Option<Arc<LanguageToolService>>,
    pub html_checks: HtmlChecksService,
    pub scripting: RwLock<ScriptingHost>,
    pub is_running: AtomicBool,
    pub exception: RwLock<Option<String>>,
    pub desktop_app: bool,
    pub smtp_port: AtomicU16,
    pub imap_port: RwLock<Option<u16>>,
    pub pop3_port: RwLock<Option<u16>>,
    pub locked_settings: RwLock<BTreeMap<String, String>>,
    pub all_locked: AtomicBool,
    pub is_editable_file: AtomicBool,
    pub parse_error: RwLock<Option<String>>,
    servers: Mutex<RunningServers>,
    /// Serializes read-modify-write settings persistence + server restart.
    pub settings_update_lock: Mutex<()>,
    pub deliver_to_stdout_count: std::sync::atomic::AtomicI32,
    pub cert_available: AtomicBool,
}

// Re-export for consumers.
pub use crate::config as config_types;

/// Aborts spawned listener tasks when dropped, including when a server's run
/// future is cancelled by aborting its outer task during a settings restart.
pub(crate) struct AbortOnDrop(pub(crate) Vec<JoinHandle<()>>);

impl AbortOnDrop {
    /// Aborts the tasks and waits for them to end. An abort only asks: until the
    /// task has ended, whatever it owns, such as a listening socket, is still open.
    pub(crate) async fn stop(mut self) {
        for handle in &self.0 {
            handle.abort();
        }
        for handle in self.0.drain(..) {
            let _ = handle.await;
        }
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for handle in self.0.drain(..) { handle.abort(); }
    }
}

impl AppState {
    pub async fn new(settings: Settings, desktop_app: bool, locked: BTreeMap<String, String>, all_locked: bool, editable_file: bool) -> Result<Arc<Self>> {
        let log = Arc::new(ServerLog::new(500));
        log.info_detailed(
            "Rnwood.Smtp4dev.Program",
            format!("smtp4dev version \"{}\"", crate::config::INFO_VERSION),
            format!("smtp4dev version {}", crate::config::INFO_VERSION),
        );
        log.info("Rnwood.Smtp4dev.Program", "https://github.com/smtp4dev/smtp4dev");
        log.info_detailed(
            "Rnwood.Smtp4dev.Program",
            format!("Rust runtime version: \"{}\"", crate::config::RUSTC_VERSION),
            format!("Rust runtime version: {}", crate::config::RUSTC_VERSION),
        );
        Self::new_with_log(settings, desktop_app, locked, all_locked, editable_file, log).await
    }

    pub async fn new_with_log(settings: Settings, desktop_app: bool, locked: BTreeMap<String, String>, all_locked: bool, editable_file: bool, log: Arc<ServerLog>) -> Result<Arc<Self>> {
        let db_path = if settings.server.database.is_empty() { None } else { Some(crate::config::resolve_relative_to_data_dir(&settings.data_dir, &settings.server.database)) };
        if let Some(p) = &db_path {
            let exists = p.exists();
            let message_bool = if exists { "True" } else { "False" };
            let formatted_bool = if exists { "true" } else { "false" };
            log.info_detailed(
                "Unknown",
                format!("Using SQLite database. Location: \"{}\", FileExists: {message_bool}", p.display()),
                format!("Using SQLite database. Location: {}, FileExists: {formatted_bool}", p.display()),
            );
        } else {
            log.info("Unknown", "Using in-memory database for message storage");
        }
        let db = Arc::new(Database::open_with_log(db_path.as_deref(), settings.server.recreate_db, Some(&log))?);
        let (queue, rx) = AnalysisQueue::new();
        let rspamd = std::sync::Arc::new(RspamdService::new(&settings.server.spam_scoring_config_path, &log));
        let rspamd_opt = if rspamd.is_available { Some(rspamd) } else { None };
        let harper = HarperService::new(&log).map(Arc::new);
        let languagetool = LanguageToolService::new(&settings.data_dir, &log).map(Arc::new);
        let (tx, _) = broadcast::channel(4096);
        log.attach_hub(tx.clone());
        let scripting = ScriptingHost::new(&settings.server, &settings.relay);
        let state = Arc::new(Self {
            settings: RwLock::new(settings),
            db,
            log,
            notify_tx: tx,
            analysis_queue: queue.clone(),
            rspamd: rspamd_opt,
            harper,
            languagetool,
            html_checks: HtmlChecksService,
            scripting: RwLock::new(scripting),
            is_running: AtomicBool::new(false),
            exception: RwLock::new(None),
            desktop_app,
            smtp_port: AtomicU16::new(0),
            imap_port: RwLock::new(None),
            pop3_port: RwLock::new(None),
            locked_settings: RwLock::new(locked),
            all_locked: AtomicBool::new(all_locked),
            is_editable_file: AtomicBool::new(editable_file),
            parse_error: RwLock::new(None),
            servers: Mutex::new(RunningServers { service_shutdowns: Vec::new(), handles: Vec::new() }),
            settings_update_lock: Mutex::new(()),
            deliver_to_stdout_count: std::sync::atomic::AtomicI32::new(0),
            cert_available: AtomicBool::new(false),
        });
        state.sync_mailboxes().await;
        state.start_analysis_worker(rx).await;
        Ok(state)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HubEvent> {
        self.notify_tx.subscribe()
    }

    pub fn notify(&self, event: &'static str, args: Vec<Value>) {
        let _ = self.notify_tx.send(HubEvent { event, args });
    }

    pub async fn server_options(&self) -> ServerOptions { self.settings.read().await.server.clone() }
    pub async fn relay_options(&self) -> RelayOptions { self.settings.read().await.relay.clone() }
    pub async fn desktop_options(&self) -> DesktopOptions { self.settings.read().await.desktop.clone() }
    pub async fn client_options(&self) -> ClientOptions { self.settings.read().await.client.clone() }
    pub async fn scripting_host(&self) -> ScriptingHost { self.scripting.read().await.clone() }

    pub async fn on_settings_changed(&self) {
        {
            let s = self.settings.read().await;
            *self.scripting.write().await = ScriptingHost::new(&s.server, &s.relay);
        }
        let _ = self.sync_mailboxes().await;
        self.notify("serverchanged", vec![]);
        self.notify("mailboxeschanged", vec![]);
    }

    pub async fn sync_mailboxes(&self) {
        let settings = self.settings.read().await.server.clone();
        // The reference database seeds its built-in mailbox before configured
        // mailboxes, which is observable in /api/Mailboxes ordering on a fresh DB.
        let mut names = vec!["Default".to_string()];
        for configured in settings.mailboxes.iter().map(|m| m.name.trim()).filter(|n| !n.is_empty()) {
            if !names.iter().any(|name| name.eq_ignore_ascii_case(configured)) {
                names.push(configured.to_string());
            }
        }
        let existing_mailboxes = self.db.run(|db| db.mailboxes()).await.unwrap_or_default();
        for name in &names {
            let existing = existing_mailboxes.iter().find(|m| m.name.eq_ignore_ascii_case(name));
            if existing.is_none() {
                self.log.info_detailed(
                    "Rnwood.Smtp4dev.Server.Smtp4devServer",
                    format!("Creating mailbox \"{name}\""),
                    format!("Creating mailbox {name}"),
                );
            }
            let existing_folders: Vec<String> = existing
                .map(|m| m.folders.iter().filter_map(|f| f.name.clone()).collect())
                .unwrap_or_default();
            let name_for_db = name.to_string();
            if let Err(e) = self.db.run(move |db| db.ensure_mailbox_and_folders(&name_for_db)).await {
                self.log.warn("Rnwood.Smtp4dev.Server.Smtp4devServer", format!("Failed to ensure mailbox '{name}': {e}"));
            } else {
                for folder in ["INBOX", "Sent"] {
                    if !existing_folders.iter().any(|f| f.eq_ignore_ascii_case(folder)) {
                        self.log.info_detailed(
                            "Rnwood.Smtp4dev.Server.Smtp4devServer",
                            format!("Creating {folder} folder for mailbox \"{name}\""),
                            format!("Creating {folder} folder for mailbox {name}"),
                        );
                    }
                }
            }
        }
        let names_for_db = names.clone();
        if let Ok(deleted) = self.db.run(move |db| db.delete_mailboxes_not_named(&names_for_db)).await {
            for name in deleted {
                self.log.info_detailed(
                    "Rnwood.Smtp4dev.Server.Smtp4devServer",
                    format!("Deleting mailbox \"{name}\""),
                    format!("Deleting mailbox {name}"),
                );
            }
        }
        // Trim messages/sessions according to retention.
        let keep_msgs = settings.number_of_messages_to_keep;
        let keep_sessions = settings.number_of_sessions_to_keep;
        let _ = self.db.run(move |db| db.trim_all(keep_msgs, keep_sessions)).await;
        let _ = self.db.run(|db| db.cleanup_orphan_messages()).await;
    }

    async fn start_analysis_worker(self: &Arc<Self>, rx: tokio::sync::mpsc::UnboundedReceiver<Uuid>) {
        // Backfill existing unanalysed messages.
        if let Ok(ids) = self.db.run(|db| db.analysis_backfill_ids()).await {
            if !ids.is_empty() {
                self.log.info("MessageAnalysisWorker", format!("Backfilling analysis for {} messages", ids.len()));
                for id in ids { self.analysis_queue.enqueue(id, false); }
            }
        }
        let state = self.clone();
        tokio::spawn(async move {
            let mut rx = rx;
            while let Some(id) = rx.recv().await {
                loop {
                    let _ = analyze_and_save(&state, id).await;
                    if !state.analysis_queue.mark_completed(id) { break; }
                }
            }
        });
    }

    pub async fn start_servers(self: &Arc<Self>) {
        // Serialize the complete stop/bind/start transition. Concurrent settings
        // updates cannot double-bind ports or orphan listener tasks.
        let mut servers = self.servers.lock().await;
        servers.shutdown().await;
        self.is_running.store(false, Ordering::SeqCst);
        let opts = self.server_options().await;
        let data_dir = self.settings.read().await.data_dir.clone();
        let mut shutdowns = Vec::new();
        let mut handles = Vec::new();

        self.log.info_detailed(
            "Rnwood.Smtp4dev.Server.Smtp4devServer",
            format!("TLS mode: {} ImapTlsMode: {} Pop3TlsMode: {}", opts.tls_mode.as_str(), opts.imap_tls_mode.as_str(), opts.pop3_tls_mode.as_str()),
            format!("TLS mode: \"{}\" ImapTlsMode: \"{}\" Pop3TlsMode: \"{}\"", opts.tls_mode.as_str(), opts.imap_tls_mode.as_str(), opts.pop3_tls_mode.as_str()),
        );

        let advertised_addrs = |opts: &ServerOptions| -> Vec<String> {
            if let Some(b) = opts.bind_address.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
                return vec![b.to_string()];
            }
            if opts.disable_ipv6 {
                return vec![if opts.allow_remote_connections { "0.0.0.0" } else { "127.0.0.1" }.to_string()];
            }
            if opts.allow_remote_connections {
                vec!["::".into(), "0.0.0.0".into()]
            } else {
                vec!["::1".into(), "127.0.0.1".into()]
            }
        };

        // SMTP
        {
            let (tx, rx) = watch::channel(false);
            match crate::smtp::SmtpServer::bind(&opts, Some(&data_dir)).await {
                Ok(server) => {
                    self.smtp_port.store(server.port, Ordering::SeqCst);
                    self.exception.write().await.take();
                    self.is_running.store(true, Ordering::SeqCst);
                    // Like 3.x, log each loopback address separately.
                    let addrs = if server.bound_desc == "loopback" { advertised_addrs(&opts) } else { vec![server.bound_desc.clone()] };
                    for addr in addrs {
                        self.log.info_detailed(
                            "Rnwood.Smtp4dev.Server.Smtp4devServer",
                            format!("SMTP Server is listening on port {} (\"{addr}\") with TLS mode ({}).", server.port, opts.tls_mode.as_str()),
                            format!("SMTP Server is listening on port {} ({addr}) with TLS mode (\"{}\").", server.port, opts.tls_mode.as_str()),
                        );
                    }
                    let state = self.clone();
                    handles.push(tokio::spawn(async move { server.run(state, rx).await; }));
                    shutdowns.push(tx);
                }
                Err(e) => {
                    self.is_running.store(false, Ordering::SeqCst);
                    *self.exception.write().await = Some(e.to_string());
                    self.log.error("Rnwood.Smtp4dev.Server.Smtp4devServer", format!("Failed to start SMTP server: {e}"));
                }
            }
        }
        if opts.mail_reachable_remotely() && !opts.authentication_required {
            self.log.warn(
                "Rnwood.Smtp4dev.Server.Smtp4devServer",
                "SMTP, IMAP and POP3 accept connections from other machines without authentication, so anyone who can reach them can read captured mail. Set AuthenticationRequired and add users, or set AllowRemoteConnections to false.",
            );
        }
        self.log.info("Rnwood.Smtp4dev.Server.Smtp4devServer", format!("Keeping last {} messages per mailbox and {} sessions.", opts.number_of_messages_to_keep, opts.number_of_sessions_to_keep));

        // IMAP
        if let Some(port) = opts.imap_port {
            let (tx, rx) = watch::channel(false);
            match crate::imap::ImapServer::bind(&opts, port, Some(&data_dir)).await {
                Ok(server) => {
                    *self.imap_port.write().await = Some(server.port);
                    let mut addrs = advertised_addrs(&opts);
                    // 3.x IMAP binds IPv4 loopback first.
                    if addrs.first().is_some_and(|a| a == "::1") {
                        addrs.reverse();
                    }
                    for addr in addrs {
                        self.log.info_detailed(
                            "Rnwood.Smtp4dev.Server.ImapServer",
                            format!("IMAP Server is listening on port {} (\"{addr}\") with TLS mode {}", server.port, opts.imap_tls_mode.as_str()),
                            format!("IMAP Server is listening on port {} ({addr}) with TLS mode {}", server.port, opts.imap_tls_mode.as_str()),
                        );
                    }
                    let state = self.clone();
                    handles.push(tokio::spawn(async move { server.run(state, rx).await; }));
                    shutdowns.push(tx);
                }
                Err(e) => {
                    self.log.error("Rnwood.Smtp4dev.Server.ImapServer", format!("Failed to start IMAP server: {e}"));
                }
            }
        } else {
            *self.imap_port.write().await = None;
            self.log.info("Rnwood.Smtp4dev.Server.ImapServer", "IMAP server disabled - no port configured");
        }

        // POP3
        if let Some(port) = opts.pop3_port {
            let (tx, rx) = watch::channel(false);
            match crate::pop3::Pop3Server::bind(&opts, port, Some(&data_dir)).await {
                Ok(server) => {
                    *self.pop3_port.write().await = Some(server.port);
                    let addr = advertised_addrs(&opts).into_iter().next().unwrap_or_else(|| "::".into());
                    self.log.info(
                        "Rnwood.Smtp4dev.Server.Pop3.Pop3Server",
                        format!("POP3 Server is listening on port {} ({}) with TLS mode {}", server.port, addr, opts.pop3_tls_mode.as_str()),
                    );
                    let state = self.clone();
                    handles.push(tokio::spawn(async move { server.run(state, rx).await; }));
                    shutdowns.push(tx);
                }
                Err(e) => {
                    self.log.error("Rnwood.Smtp4dev.Server.Pop3.Pop3Server", format!("Failed to start POP3 server: {e}"));
                }
            }
        } else {
            *self.pop3_port.write().await = None;
            self.log.info("Rnwood.Smtp4dev.Server.Pop3.Pop3Server", "POP3 server disabled - no port configured");
        }

        servers.service_shutdowns = shutdowns;
        servers.handles = handles;
    }

    pub async fn stop_servers(&self) {
        let mut servers = self.servers.lock().await;
        servers.shutdown().await;
        self.is_running.store(false, Ordering::SeqCst);
    }

    pub async fn restart_servers(self: &Arc<Self>) {
        self.start_servers().await;
        self.notify("serverchanged", vec![]);
    }

    pub async fn update_analysis_change(&self, id: Uuid, mailbox: Option<String>, summary: &AnalysisSummary) {
        self.notify("messageanalysischanged", vec![json!({"messageId": id, "mailbox": mailbox, "analysis": summary})]);
    }

    pub async fn score_message_now(&self, data: &[u8]) -> Option<crate::analysis::RspamdScanResult> {
        let opts = self.server_options().await;
        if !opts.spam_scoring_enabled { return None; }
        let rspamd = self.rspamd.as_ref()?;
        match rspamd.check(data).await {
            Ok(r) => r,
            Err(e) => { self.log.warn("RspamdService", format!("Rspamd WASI check failed: {e}")); None }
        }
    }

    pub async fn deliver_to_stdout_if_needed(&self, mailbox: &str, data: &[u8]) {
        let opts = self.server_options().await;
        let setting = opts.deliver_to_stdout.trim();
        if setting.is_empty() { return; }
        let matches = setting == "*" || setting.split(',').map(str::trim).any(|m| m.eq_ignore_ascii_case(mailbox));
        if !matches { return; }
        let data = data.to_vec();
        let _ = tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            let _ = writeln!(stdout, "--- BEGIN SMTP4DEV MESSAGE ---");
            let _ = stdout.write_all(&data);
            let _ = writeln!(stdout);
            let _ = writeln!(stdout, "--- END SMTP4DEV MESSAGE ---");
            let _ = stdout.flush();
        }).await;
        let count = self.deliver_to_stdout_count.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(exit_after) = opts.exit_after_messages {
            if count >= exit_after {
                tokio::spawn(async {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    std::process::exit(0);
                });
            }
        }
    }
}

async fn analyze_and_save(state: &Arc<AppState>, id: Uuid) -> Option<AnalysisSummary> {
    let message = state.db.run(move |db| db.message_by_id(id)).await.ok().flatten()?;
    let mailbox = message.mailbox_name.clone();
    let opts = state.server_options().await;
    let previous = message.analysis_status.clone();
    if previous.as_deref() != Some("pending") {
        let _ = state.db.run(move |db| db.set_analysis_status(id, "pending")).await;
    }
    if let Some(delay) = analysis::analysis_delay() {
        tokio::time::sleep(delay).await;
    }
    let services = AnalysisServices { rspamd: state.rspamd.clone(), harper: state.harper.clone(), languagetool: state.languagetool.clone(), html: state.html_checks.clone() };
    let outcome = analysis::run_analysis(&message, &opts, &services, &state.log).await;
    if outcome.results.checks.spam.status == "complete" {
        let spam = &outcome.results.checks.spam;
        let update = crate::db::SpamUpdate {
            score: spam.score,
            threshold: spam.threshold,
            is_spam: spam.is_spam,
            action: spam.action.clone(),
            rules: Some(serde_json::to_string(&spam.rules).unwrap_or_else(|_| "[]".into())),
            symbols: Some(serde_json::to_string(&spam.symbols).unwrap_or_else(|_| "[]".into())),
            thresholds: Some(serde_json::to_string(&spam.thresholds).unwrap_or_else(|_| "{}".into())),
        };
        let _ = state.db.run(move |db| db.set_spam(id, &update)).await;
    }
    let summary_json = serde_json::to_string(&outcome.summary).unwrap_or_else(|_| "{}".into());
    let results_json = serde_json::to_string(&outcome.results).unwrap_or_else(|_| "{}".into());
    let status = outcome.summary.status.clone();
    let warning_count = outcome.summary.warning_count;
    if let Err(e) = state.db.run(move |db| db.set_analysis(id, &status, warning_count, &summary_json, &results_json)).await {
        state.log.warn("MessageAnalysisService", format!("Failed saving analysis for {id}: {e}"));
    } else if mailbox.is_some() {
        state.update_analysis_change(id, mailbox, &outcome.summary).await;
    }
    Some(outcome.summary)
}


#[cfg(test)]
mod abort_on_drop_tests {
    use super::AbortOnDrop;

    #[tokio::test]
    async fn stop_returns_only_once_the_tasks_have_released_what_they_own() {
        let owned = std::sync::Arc::new(());
        let held = owned.clone();
        let task = tokio::spawn(async move {
            let _held = held;
            std::future::pending::<()>().await;
        });
        AbortOnDrop(vec![task]).stop().await;
        assert_eq!(std::sync::Arc::strong_count(&owned), 1);
    }
}
