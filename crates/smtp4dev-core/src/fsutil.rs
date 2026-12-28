//! Small filesystem helpers for security-sensitive writes.
use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;

/// Writes `bytes` to a temporary sibling file and renames it into place. On
/// Unix the file is created with 0600 permissions so settings/certificate
/// secrets are not world-readable. The parent directory is created if needed.
pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Creating directory {}", parent.display()))?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_result = (|| -> Result<()> {
        let mut file = opts.open(&temp)
            .with_context(|| format!("Creating temporary file {}", temp.display()))?;
        file.write_all(bytes)
            .with_context(|| format!("Writing temporary file {}", temp.display()))?;
        file.sync_all()
            .with_context(|| format!("Syncing temporary file {}", temp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
        }
        drop(file);
        std::fs::rename(&temp, path)
            .with_context(|| format!("Atomically replacing {}", path.display()))?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    write_result
}
