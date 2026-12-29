//! In-memory server log buffer (max 500 entries), mirroring Serilog's ServerLogService.
use crate::model::ServerLogEntryDto;
use crate::runtime::HubEvent;
use chrono::{Local, Utc};
use parking_lot::Mutex;
use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use tokio::sync::broadcast;

/// Enables ANSI virtual-terminal processing on Windows consoles. Safe to call
/// repeatedly; does nothing when output is redirected or on other platforms.
pub fn enable_virtual_terminal() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        };
        for handle_id in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let handle: HANDLE = GetStdHandle(handle_id);
            if handle.is_null() || handle == (-1isize as HANDLE) {
                continue;
            }
            let mut mode = 0;
            if GetConsoleMode(handle, &mut mode) != 0 {
                let _ = SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}

fn emoji_supported() -> bool {
    static EMOJI: OnceLock<bool> = OnceLock::new();
    *EMOJI.get_or_init(|| {
        let env = |key: &str| std::env::var(key).unwrap_or_default();
        let truthy = |value: &str| value.eq_ignore_ascii_case("1") || value.eq_ignore_ascii_case("true");
        if truthy(&env("SMTP4DEV_NO_EMOJI")) {
            return false;
        }
        if truthy(&env("SMTP4DEV_FORCE_EMOJI")) {
            return true;
        }
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return false;
        }
        if !env("WT_SESSION").is_empty() {
            return true;
        }
        let term_program = env("TERM_PROGRAM");
        if term_program.to_ascii_lowercase().contains("vscode") {
            return true;
        }
        if !env("ConEmuANSI").is_empty() {
            return true;
        }
        #[cfg(not(windows))]
        {
            let term = env("TERM");
            if term.to_ascii_lowercase().contains("256color") || term.to_ascii_lowercase().contains("truecolor") {
                return true;
            }
            let tp = term_program.to_ascii_lowercase();
            if tp.contains("apple_terminal") || tp.contains("iterm") {
                return true;
            }
            let lang = env("LANG");
            let lc_all = env("LC_ALL");
            if lang.to_ascii_lowercase().contains("utf-8") || lc_all.to_ascii_lowercase().contains("utf-8") {
                return true;
            }
        }
        false
    })
}

fn console_colors_enabled(quiet_stdout: bool) -> bool {
    if quiet_stdout {
        std::io::stderr().is_terminal()
    } else {
        std::io::stdout().is_terminal()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Verbose,
    Debug,
    Information,
    Warning,
    Error,
    Fatal,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verbose => "Verbose",
            Self::Debug => "Debug",
            Self::Information => "Information",
            Self::Warning => "Warning",
            Self::Error => "Error",
            Self::Fatal => "Fatal",
        }
    }
    fn short(self) -> &'static str {
        match self {
            Self::Verbose => "VRB",
            Self::Debug => "DBG",
            Self::Information => "INF",
            Self::Warning => "WRN",
            Self::Error => "ERR",
            Self::Fatal => "FTL",
        }
    }
}

/// Set while a full-screen UI owns the terminal. Process-wide because every
/// `ServerLog` writes to the same console.
static TERMINAL_IN_USE: AtomicBool = AtomicBool::new(false);

/// Keeps log output off the terminal until dropped. A line written under a
/// full-screen UI scrolls it, so that what the user clicks on is not what they
/// see. Entries are still recorded, and output redirected to a file or pipe is
/// still written.
#[must_use]
pub struct TerminalReservation(());

impl TerminalReservation {
    pub fn new() -> Self {
        TERMINAL_IN_USE.store(true, Ordering::SeqCst);
        Self(())
    }
}

impl Default for TerminalReservation {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TerminalReservation {
    fn drop(&mut self) {
        TERMINAL_IN_USE.store(false, Ordering::SeqCst);
    }
}

fn writes_to_console(terminal_in_use: bool, stream_is_terminal: bool) -> bool {
    !(terminal_in_use && stream_is_terminal)
}

pub struct ServerLog {
    entries: Mutex<Vec<ServerLogEntryDto>>,
    tx: broadcast::Sender<ServerLogEntryDto>,
    hub_tx: Mutex<Option<broadcast::Sender<HubEvent>>>,
    max_entries: usize,
    quiet_stdout: bool,
}

impl Default for ServerLog {
    fn default() -> Self {
        Self::new(500)
    }
}

impl ServerLog {
    pub fn new(max_entries: usize) -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self {
            entries: Mutex::new(Vec::new()),
            tx,
            hub_tx: Mutex::new(None),
            max_entries,
            quiet_stdout: std::env::args().any(|a| a.to_ascii_lowercase().starts_with("--delivertostdout")),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerLogEntryDto> {
        self.tx.subscribe()
    }

    pub fn attach_hub(&self, tx: broadcast::Sender<HubEvent>) {
        *self.hub_tx.lock() = Some(tx);
    }

    pub fn log(&self, level: Level, source: &str, message: impl Into<String>, exception: Option<&str>) {
        let message = message.into();
        self.emit(level, source, message.clone(), message, exception, None);
    }

    /// Logs an entry whose API `message` field carries Serilog's quoted
    /// template values while `formattedMessage`/console show the rendered text,
    /// matching the reference Serilog output.
    pub fn log_detailed(
        &self,
        level: Level,
        source: &str,
        message: impl Into<String>,
        formatted_body: impl Into<String>,
        exception: Option<&str>,
    ) {
        self.emit(level, source, message.into(), formatted_body.into(), exception, None);
    }

    fn emit(
        &self,
        level: Level,
        source: &str,
        message: String,
        formatted_body: String,
        exception: Option<&str>,
        _console_override: Option<String>,
    ) {
        let now = Utc::now();
        let exception = exception.unwrap_or("").to_string();
        let local = now.with_timezone(&Local);
        let formatted = format!(
            "{} [{}] {}{}",
            local.format("%Y-%m-%d %H:%M:%S%.3f %:z"),
            level.short(),
            formatted_body,
            if exception.is_empty() { String::new() } else { format!("\r\n{exception}") }
        );
        let formatted = format!("{formatted}\r\n");
        let use_colors = console_colors_enabled(self.quiet_stdout);
        let use_emoji = emoji_supported();
        let (color, prefix) = match level {
            Level::Verbose => ("\x1b[90m", "[VRB] "),
            Level::Debug => ("\x1b[90m", "[DBG] "),
            Level::Information => ("\x1b[36m", "[INF] "),
            Level::Warning if use_emoji => ("\x1b[33m", "⚠️  "),
            Level::Warning => ("\x1b[33m", "[WRN] "),
            Level::Error if use_emoji => ("\x1b[31m", "❌ "),
            Level::Error => ("\x1b[31m", "[ERR] "),
            Level::Fatal if use_emoji => ("\x1b[91m", "💀 "),
            Level::Fatal => ("\x1b[91m", "[FTL] "),
        };
        let body = formatted_body.trim_end();
        let console_message = if use_colors {
            format!("{color}{prefix}{body}\x1b[0m")
        } else {
            format!("{prefix}{body}")
        };
        let console_exception = if exception.is_empty() {
            String::new()
        } else if use_colors {
            format!("\x1b[31m{exception}\x1b[0m")
        } else {
            exception.clone()
        };
        let entry = ServerLogEntryDto {
            timestamp: now,
            level: level.as_str().to_string(),
            message,
            exception,
            source: if source.is_empty() { "Unknown".into() } else { source.to_string() },
            formatted_message: formatted,
        };
        {
            let mut entries = self.entries.lock();
            entries.push(entry.clone());
            if entries.len() > self.max_entries {
                let excess = entries.len() - self.max_entries;
                entries.drain(0..excess);
            }
        }
        let _ = self.tx.send(entry.clone());
        if let Some(hub) = self.hub_tx.lock().clone() {
            let value = serde_json::to_value(&entry).unwrap_or(serde_json::Value::Null);
            let _ = hub.send(HubEvent { event: "serverlogreceived", args: vec![value] });
        }
        let stream_is_terminal = if self.quiet_stdout {
            std::io::stderr().is_terminal()
        } else {
            std::io::stdout().is_terminal()
        };
        if !writes_to_console(TERMINAL_IN_USE.load(Ordering::SeqCst), stream_is_terminal) {
            return;
        }
        if self.quiet_stdout {
            eprintln!("{console_message}");
            if !console_exception.is_empty() { eprintln!("{console_exception}"); }
        } else {
            println!("{console_message}");
            if !console_exception.is_empty() { println!("{console_exception}"); }
        }
    }

    pub fn info(&self, source: &str, message: impl Into<String>) { self.log(Level::Information, source, message, None); }
    pub fn info_detailed(&self, source: &str, message: impl Into<String>, formatted_body: impl Into<String>) {
        self.log_detailed(Level::Information, source, message, formatted_body, None);
    }
    pub fn warn(&self, source: &str, message: impl Into<String>) { self.log(Level::Warning, source, message, None); }
    pub fn warn_detailed(&self, source: &str, message: impl Into<String>, formatted_body: impl Into<String>) {
        self.log_detailed(Level::Warning, source, message, formatted_body, None);
    }
    pub fn error(&self, source: &str, message: impl Into<String>) { self.log(Level::Error, source, message, None); }
    pub fn debug(&self, source: &str, message: impl Into<String>) { self.log(Level::Debug, source, message, None); }
    pub fn error_with_exception(&self, source: &str, message: impl Into<String>, exception: &str) { self.log(Level::Error, source, message, Some(exception)); }
    pub fn fatal(&self, source: &str, message: impl Into<String>) { self.log(Level::Fatal, source, message, None); }
    pub fn fatal_with_exception(&self, source: &str, message: impl Into<String>, exception: &str) { self.log(Level::Fatal, source, message, Some(exception)); }

    pub fn entries(&self) -> Vec<ServerLogEntryDto> {
        self.entries.lock().clone()
    }

    pub fn filtered(&self, level: Option<&str>, source: Option<&str>, search: Option<&str>) -> Vec<ServerLogEntryDto> {
        self.entries.lock().iter().filter(|e| {
            if let Some(l) = level.filter(|s| !s.is_empty()) {
                if !e.level.eq_ignore_ascii_case(l) { return false; }
            }
            if let Some(s) = source.filter(|s| !s.is_empty()) {
                if !e.source.eq_ignore_ascii_case(s) { return false; }
            }
            if let Some(q) = search.filter(|s| !s.is_empty()) {
                let ql = q.to_lowercase();
                if !e.message.to_lowercase().contains(&ql) && !e.exception.to_lowercase().contains(&ql) { return false; }
            }
            true
        }).cloned().collect()
    }

    pub fn levels(&self) -> Vec<String> {
        let mut v: Vec<String> = self.entries.lock().iter().map(|e| e.level.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn sources(&self) -> Vec<String> {
        let mut v: Vec<String> = self.entries.lock().iter().map(|e| e.source.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for e in self.entries.lock().iter() {
            out.push_str(&e.formatted_message);
        }
        out
    }

    pub fn clear(&self) {
        self.entries.lock().clear();
    }
}

#[cfg(test)]
mod terminal_tests {
    use super::writes_to_console;

    #[test]
    fn only_a_reserved_terminal_is_left_alone() {
        assert!(writes_to_console(false, true));
        assert!(writes_to_console(false, false));
        assert!(writes_to_console(true, false), "redirected logs are still written");
        assert!(!writes_to_console(true, true));
    }
}
