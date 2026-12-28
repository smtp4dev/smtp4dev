//! Kept in its own test binary because it points the process at a broken
//! Rspamd runtime through an environment variable.
use smtp4dev_core::analysis::RspamdService;
use smtp4dev_core::serverlog::ServerLog;
use std::sync::Arc;

/// Some platforms cannot compile the scanner (32-bit ARM has no wasm threads).
/// Scoring is then skipped, with one warning, rather than failing every message.
#[tokio::test]
async fn a_scanner_that_cannot_be_compiled_skips_scoring_and_warns_once() {
    let dir = std::env::temp_dir().join(format!("smtp4dev-rspamd-broken-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("runtime")).unwrap();
    std::fs::write(dir.join("rspamd-wasi-scan.wasm"), b"not a wasm module").unwrap();
    // SAFETY: this is the only test in the binary, so nothing reads the
    // environment concurrently.
    unsafe { std::env::set_var("SMTP4DEV_RSPAMD_WASI_DIR", &dir) };

    let log = Arc::new(ServerLog::new(10));
    let rspamd = RspamdService::new("", &log);
    for _ in 0..2 {
        assert!(rspamd.check(b"Subject: hi\r\n\r\nbody\r\n").await.unwrap().is_none());
    }
    let warnings = log.entries().iter().filter(|e| e.level == "Warning").count();
    assert_eq!(warnings, 1, "{:?}", log.entries());
    let _ = std::fs::remove_dir_all(&dir);
}
