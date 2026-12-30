//! On-disk cache of the compiled WASM scanners, so that only the first use after
//! an install or upgrade pays for compiling them.
//!
//! This is Wasmtime's own cache. It keys each entry on the module bytes and the
//! engine settings, under a folder named after the Wasmtime version, so a change
//! to any of them never loads an old entry. It writes each entry to a temporary
//! file and renames it, which makes concurrent instances safe, and removes the
//! oldest entries when the folder grows past [`SIZE_LIMIT`]. An entry it cannot
//! read, decompress or load is compiled again.
//!
//! **A cache entry is native code which is run as it is found.** The folder must
//! therefore be writable by nobody but the user running smtp4dev:
//!
//! | Platform | Default folder |
//! | --- | --- |
//! | Windows | `%LOCALAPPDATA%\smtp4dev\wasm-cache` |
//! | macOS | `~/Library/Caches/smtp4dev/wasm-cache` |
//! | Linux | `$XDG_CACHE_HOME` or `~/.cache`, then `smtp4dev/wasm-cache` |
//!
//! `SMTP4DEV_WASM_CACHE_DIR` chooses another folder. The cache then goes in a
//! subfolder of it, [`SUBFOLDER`], because Wasmtime tidies up its whole folder:
//! it removes every file and folder it does not recognise. Nothing else in the
//! chosen folder is touched, including the entries which earlier 4.0.0
//! prereleases saved directly in it.
//!
//! On Linux and macOS a folder is created private and is refused if another user
//! could change it or any folder above it (for example `sudo` keeping the
//! caller's `HOME`). The folder holding the cache is then made private, so that
//! others cannot change what is created inside, whatever the umask. On Windows the
//! default folder is inside the user's profile and inherits its permissions; a
//! service running as a system account uses that account's own profile. In the
//! Linux container image this is `/root/.cache/smtp4dev/wasm-cache`, which is
//! lost when the container is recreated unless it is put on a volume.

use crate::serverlog::ServerLog;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use wasmtime::{Cache, CacheConfig, Config, Engine, Module};

const SIZE_LIMIT: u64 = 256 * 1024 * 1024;
/// A temporary file older than this was abandoned by a killed process or a full disk.
const STALE_WRITE_AGE: Duration = Duration::from_secs(10 * 60);
/// The cache's own folder inside a chosen one. V3 adds `-v3` to the chosen path,
/// so neither can tidy up the other's files.
const SUBFOLDER: &str = "smtp4dev-v4-compiled-scanners";
const SOURCE: &str = "Rnwood.Smtp4dev.Service.MimeProcessingService";

/// Compiles `wasm`, or loads it from the cache. Problems with the cache are
/// logged and never stop the module being compiled.
pub(crate) fn load_module(config: Config, wasm: &Path, name: &str, log: &ServerLog) -> Result<(Engine, Module)> {
    load_module_from(cache_folder(), config, wasm, name, log)
}

enum Folder {
    /// Only ever used for this cache.
    Default(PathBuf),
    /// Set by `SMTP4DEV_WASM_CACHE_DIR`, so it may hold other files.
    Chosen(PathBuf),
}

impl Folder {
    /// The folder which Wasmtime is given, and may remove anything from.
    fn cache(&self) -> PathBuf {
        match self {
            Folder::Default(dir) => dir.clone(),
            Folder::Chosen(dir) => dir.join(SUBFOLDER),
        }
    }
}

fn load_module_from(
    folder: Option<Folder>,
    mut config: Config,
    wasm: &Path,
    name: &str,
    log: &ServerLog,
) -> Result<(Engine, Module)> {
    let dir = folder.as_ref().map(Folder::cache);
    let cache = match &folder {
        Some(folder) => open(folder)
            .map_err(|e| log.warn(SOURCE, format!("Not caching the compiled {name} in {}: {e:#}", folder.cache().display())))
            .ok(),
        None => {
            log.warn(SOURCE, format!("Not caching the compiled {name}: no cache folder for this user"));
            None
        }
    };
    config.cache(cache.clone());
    let engine = Engine::new(&config)?;
    let started = Instant::now();
    let module = Module::from_file(&engine, wasm)?;
    let seconds = started.elapsed().as_secs_f32();
    let dir = dir.unwrap_or_default();
    let dir = dir.display();
    log.info(SOURCE, match cache {
        Some(cache) if cache.cache_hits() > 0 => format!("Loaded {name} from {dir} in {seconds:.2} s"),
        Some(cache) if cache.cache_misses() > 0 => format!("Compiled {name} in {seconds:.2} s and cached it in {dir}"),
        Some(_) => format!("Compiled {name} in {seconds:.2} s; it could not be saved to {dir}"),
        None => format!("Compiled {name} in {seconds:.2} s"),
    });
    Ok((engine, module))
}

fn cache_folder() -> Option<Folder> {
    fn path(name: &str) -> Option<PathBuf> {
        std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
    }
    if let Some(dir) = path("SMTP4DEV_WASM_CACHE_DIR") {
        return Some(Folder::Chosen(dir));
    }
    #[cfg(windows)]
    let base = path("LOCALAPPDATA").or_else(|| path("USERPROFILE").map(|p| p.join("AppData").join("Local")));
    #[cfg(target_os = "macos")]
    let base = path("HOME").map(|p| p.join("Library").join("Caches"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = path("XDG_CACHE_HOME").or_else(|| path("HOME").map(|p| p.join(".cache")));
    base.map(|base| Folder::Default(base.join("smtp4dev").join("wasm-cache")))
}

fn open(folder: &Folder) -> Result<Cache> {
    // A chosen folder must pass the same checks, but its permissions are left alone.
    if let Folder::Chosen(chosen) = folder {
        create_private(chosen).context("cannot create the folder")?;
    }
    let dir = folder.cache();
    create_private(&dir).context("cannot create the folder")?;
    make_private(&dir).context("cannot make the folder private")?;
    remove_stale_writes(&dir);
    let mut config = CacheConfig::new();
    config.with_directory(&dir).with_files_total_size_soft_limit(SIZE_LIMIT);
    Ok(Cache::new(config)?)
}

#[cfg(not(unix))]
fn create_private(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    Ok(())
}

#[cfg(unix)]
fn create_private(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    // SAFETY: these calls have no preconditions and cannot fail.
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    for (depth, folder) in dir.canonicalize()?.ancestors().enumerate() {
        let meta = std::fs::metadata(folder)?;
        // The folder itself must be ours; those above it may also be root's.
        let owned = meta.uid() == uid || (depth > 0 && meta.uid() == 0);
        // Above it, a sticky folder such as /tmp is safe, as is a group which
        // is root's or the user's private one.
        let writable = if depth == 0 {
            meta.mode() & 0o022 != 0
        } else {
            let trusted_group = meta.gid() == 0 || (meta.gid() == gid && gid == uid);
            meta.mode() & 0o1000 == 0
                && (meta.mode() & 0o002 != 0 || (meta.mode() & 0o020 != 0 && !trusted_group))
        };
        if !owned || writable {
            anyhow::bail!("other users could change {}", folder.display());
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn make_private(_dir: &Path) -> Result<()> {
    Ok(())
}

/// Only for our own folder, and only once [`create_private`] has checked it.
#[cfg(unix)]
fn make_private(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Wasmtime will not write an entry while its temporary file exists.
fn remove_stale_writes(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            remove_stale_writes(&path);
        } else if path.extension().is_some_and(|e| e.to_string_lossy().starts_with("wip-atomic-write-"))
            && meta.modified().is_ok_and(|m| SystemTime::now().duration_since(m).is_ok_and(|age| age > STALE_WRITE_AGE))
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAT: &str = r#"(module (func (export "answer") (result i32) i32.const 42))"#;

    struct Fixture {
        root: PathBuf,
        wasm: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("smtp4dev-wasm-cache-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let wasm = root.join("module.wat");
            std::fs::write(&wasm, WAT).unwrap();
            Self { root, wasm }
        }

        /// The folder chosen for the cache.
        fn cache(&self) -> PathBuf {
            self.root.join("cache")
        }

        /// Loads the module, returning what was logged about it.
        fn load(&self, dir: PathBuf, config: Config) -> Vec<String> {
            let log = ServerLog::new(10);
            load_module_from(Some(Folder::Chosen(dir)), config, &self.wasm, "scanner", &log).unwrap();
            log.entries().into_iter().map(|e| e.message).collect()
        }

        /// Files holding compiled code.
        fn entries(&self) -> Vec<PathBuf> {
            fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
                for entry in std::fs::read_dir(dir).unwrap().flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        walk(&path, found);
                    } else if path.extension().is_none() && path.parent().is_some_and(|p| p != dir.join("modules")) {
                        found.push(path);
                    }
                }
            }
            let mut found = Vec::new();
            walk(&self.cache().join(SUBFOLDER).join("modules"), &mut found);
            found
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn assert_logged(messages: &[String], start: &str) {
        assert!(messages.iter().any(|m| m.starts_with(start)), "{start:?} not in {messages:?}");
    }

    #[test]
    fn compiles_once_then_loads_and_recovers_from_a_corrupt_entry() {
        let f = Fixture::new("roundtrip");
        assert_logged(&f.load(f.cache(), Config::new()), "Compiled scanner");
        assert_logged(&f.load(f.cache(), Config::new()), "Loaded scanner");
        let entries = f.entries();
        assert_eq!(entries.len(), 1, "{entries:?}");
        std::fs::write(&entries[0], b"not compiled code").unwrap();
        assert_logged(&f.load(f.cache(), Config::new()), "Compiled scanner");
        assert_logged(&f.load(f.cache(), Config::new()), "Loaded scanner");
    }

    #[test]
    fn other_engine_settings_do_not_load_an_old_entry() {
        let f = Fixture::new("settings");
        f.load(f.cache(), Config::new());
        let mut config = Config::new();
        config.consume_fuel(true);
        assert_logged(&f.load(f.cache(), config), "Compiled scanner");
    }

    #[test]
    fn an_unusable_folder_only_means_no_caching() {
        let f = Fixture::new("unusable");
        // A file where the folder's parent should be cannot be written to by anyone.
        let messages = f.load(f.wasm.join("cache"), Config::new());
        assert_logged(&messages, "Not caching the compiled scanner");
        assert_logged(&messages, "Compiled scanner");
    }

    #[test]
    fn a_failed_write_still_compiles() {
        let f = Fixture::new("readonly");
        // Stands in for a read-only or full disk: entries cannot be written
        // because a file is where their folder should be.
        std::fs::create_dir_all(f.cache().join(SUBFOLDER)).unwrap();
        std::fs::write(f.cache().join(SUBFOLDER).join("modules"), b"").unwrap();
        let messages = f.load(f.cache(), Config::new());
        assert!(messages.iter().any(|m| m.contains("could not be saved")), "{messages:?}");
    }

    #[test]
    fn an_abandoned_temporary_file_does_not_block_caching() {
        let f = Fixture::new("stale");
        f.load(f.cache(), Config::new());
        let entry = f.entries().remove(0);
        let abandoned = entry.with_extension("wip-atomic-write-mod");
        std::fs::rename(&entry, &abandoned).unwrap();
        let old = SystemTime::now() - 2 * STALE_WRITE_AGE;
        std::fs::File::options().write(true).open(&abandoned).unwrap().set_modified(old).unwrap();
        assert_logged(&f.load(f.cache(), Config::new()), "Compiled scanner in");
        assert_logged(&f.load(f.cache(), Config::new()), "Loaded scanner");
    }

    #[test]
    fn other_files_in_the_chosen_folder_survive_a_tidy_up() {
        let f = Fixture::new("others");
        let chosen = f.cache();
        // Including what an earlier prerelease saved directly in it.
        let others = [
            "notes.txt",
            "photos/holiday.jpg",
            "a/b/c/deep.dat",
            "modules/wasmtime-52.0.1/entry",
            "modules/stray.txt",
        ]
        .map(|name| chosen.join(name));
        // Shows that the tidy-up ran: it removes this from the cache's own folder.
        let stray = chosen.join(SUBFOLDER).join("stray.txt");
        for file in others.iter().chain([&stray]) {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"keep").unwrap();
        }

        assert_logged(&f.load(chosen.clone(), Config::new()), "Compiled scanner");

        // Wasmtime tidies up on a thread of its own.
        let started = Instant::now();
        while stray.exists() {
            assert!(started.elapsed() < Duration::from_secs(60), "the tidy-up did not run");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(500));
        for file in &others {
            assert!(file.exists(), "{} was removed", file.display());
        }
        assert_logged(&f.load(chosen, Config::new()), "Loaded scanner");
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_cache_folder_is_made_private() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new("existing");
        let set = |dir: &Path| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mode = |dir: &Path| std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        let own = f.cache().join(SUBFOLDER);
        std::fs::create_dir_all(&own).unwrap();
        set(&f.cache());
        set(&own);

        assert_logged(&f.load(f.cache(), Config::new()), "Compiled scanner");
        assert_eq!(mode(&own), 0o700);
        // The chosen folder is left as it was.
        assert_eq!(mode(&f.cache()), 0o755);
        assert_logged(&f.load(f.cache(), Config::new()), "Loaded scanner");
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_is_private_and_a_shared_one_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new("permissions");
        f.load(f.cache(), Config::new());
        for dir in [f.cache(), f.cache().join(SUBFOLDER)] {
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
        }
        // Either folder being open to others is refused.
        for dir in [f.cache().join(SUBFOLDER), f.cache()] {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
            assert_logged(&f.load(f.cache(), Config::new()), "Not caching the compiled scanner");
        }
    }
}
