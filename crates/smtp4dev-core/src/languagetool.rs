//! LanguageTool grammar checking through our own compiled WASI scanner.
//!
//! The scanner is actual LanguageTool 4.5 Java source compiled to
//! `wasm32-wasi` with TeaVM's C backend and wasi-sdk. English language data is
//! bundled with smtp4dev. Every other supported language is downloaded lazily
//! on first use from the versioned packs described by `packs.json` and cached
//! by content hash, so unchanged packs are reused across smtp4dev upgrades.
use crate::model::{HarperLint, HarperScanResult};
use crate::serverlog::ServerLog;
use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use parking_lot::Mutex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use uuid::Uuid;
use wasmtime::{Engine, Linker, Module, Store};
use wasmtime_wasi::I32Exit;
use wasmtime_wasi::cli::OutputFile;
use wasmtime_wasi::p1::{self, WasiP1Ctx};
use wasmtime_wasi::{FsPerms, WasiCtxBuilder};

const SCRIPT_MAX_INPUT_CHARS: usize = 1_000_000;
const SCAN_TIMEOUT: Duration = Duration::from_secs(60);
const EPOCH_TICK: Duration = Duration::from_millis(50);

/// All LanguageTool languages supported by the WASI scanner.
pub const SUPPORTED_LANGUAGES: &[&str] = &[
    "ast", "be", "br", "ca", "da", "de", "de-DE-x-simple-language", "el",
    "en", "eo", "es", "fa", "fr", "gl", "is", "it", "ja", "km", "lt", "ml",
    "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sr", "sv", "ta", "tl", "uk",
    "zh",
];

const PACK_MANIFEST_NAME: &str = "packs.json";
const ENGLISH_PACK_NAME: &str = "languagetool-data-en.pack.gz";
const DATA_MARKER_NAME: &str = ".smtp4dev-data-complete";
const PACK_MANIFEST_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Deserialize)]
struct PackEntry {
    #[allow(dead_code)]
    file: String,
    url: String,
    sha256: String,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
struct PackManifest {
    schema: u32,
    #[allow(dead_code)]
    version: String,
    languages: BTreeMap<String, PackEntry>,
}

struct LtInner {
    /// Compiling the module takes seconds (minutes in unoptimised builds), so
    /// it happens on the first check rather than holding up server startup.
    compiled: OnceLock<std::result::Result<LtCompiled, String>>,
    assets_dir: PathBuf,
    cache_root: PathBuf,
    log: Arc<ServerLog>,
    manifest: PackManifest,
    unpack_lock: Mutex<()>,
}

struct LtCompiled {
    engine: Engine,
    module: Module,
    linker: Linker<WasiP1Ctx>,
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct LanguageToolService {
    inner: Option<Arc<LtInner>>,
    semaphore: Arc<Semaphore>,
    pub is_available: bool,
    pub languages: Vec<&'static str>,
}

/// Normalize a user-supplied language name/code to the canonical LanguageTool code.
pub fn normalize_language(raw: &str) -> String {
    let lower = raw.trim().replace('_', "-").to_ascii_lowercase();
    if lower.is_empty() {
        return "en".into();
    }
    if lower == "de-de-x-simple-language" || lower == "simple-german" || lower == "simple german" {
        return "de-DE-x-simple-language".into();
    }
    if let Some(code) = SUPPORTED_LANGUAGES.iter().find(|code| code.eq_ignore_ascii_case(&lower)) {
        return (*code).to_string();
    }
    let base = lower.split('-').next().unwrap_or("");
    let mapped = match lower.as_str() {
        "english" => "en",
        "german" | "deutsch" => "de",
        "spanish" | "espanol" | "español" => "es",
        "french" | "francais" | "français" => "fr",
        "italian" | "italiano" => "it",
        "portuguese" | "portugues" | "português" => "pt",
        "dutch" | "nederlands" => "nl",
        "polish" | "polski" => "pl",
        "russian" | "russkiy" => "ru",
        "ukrainian" | "ukrayinska" => "uk",
        "chinese" | "mandarin" => "zh",
        "japanese" => "ja",
        "korean" => "ko",
        _ => base,
    };
    SUPPORTED_LANGUAGES
        .iter()
        .find(|code| code.eq_ignore_ascii_case(mapped))
        .map(|code| (*code).to_string())
        .unwrap_or_else(|| mapped.to_string())
}

impl LanguageToolService {
    pub fn new(data_dir: &Path, log: &Arc<ServerLog>) -> Option<Self> {
        let assets_dir = Self::find_runtime()?;
        if !assets_dir.join("languagetool-wasi-scan.wasm").is_file()
            || !assets_dir.join(ENGLISH_PACK_NAME).is_file()
        {
            return None;
        }
        let manifest_text = std::fs::read_to_string(assets_dir.join(PACK_MANIFEST_NAME)).ok()?;
        let manifest: PackManifest = serde_json::from_str(&manifest_text).ok()?;
        if manifest.schema != PACK_MANIFEST_SCHEMA
            || !manifest.languages.contains_key("en")
            || !SUPPORTED_LANGUAGES.iter().all(|lang| manifest.languages.contains_key(*lang))
        {
            return None;
        }
        let inner = LtInner {
            compiled: OnceLock::new(),
            log: log.clone(),
            assets_dir,
            cache_root: data_dir.join("languagetool-wasi-cache"),
            manifest,
            unpack_lock: Mutex::new(()),
        };
        let conc = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 2) as usize;
        Some(Self {
            inner: Some(Arc::new(inner)),
            semaphore: Arc::new(Semaphore::new(conc)),
            is_available: true,
            languages: SUPPORTED_LANGUAGES.to_vec(),
        })
    }

    fn find_runtime() -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Ok(dir) = std::env::var("SMTP4DEV_LANGUAGETOOL_WASI_DIR") {
            if !dir.trim().is_empty() { candidates.push(PathBuf::from(dir)); }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() { candidates.push(parent.join("languagetool-wasi")); }
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("languagetool-wasi"));
            candidates.push(cwd.join("assets").join("languagetool-wasi"));
        }
        #[cfg(debug_assertions)]
        candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/languagetool-wasi"));
        candidates.into_iter().find(|dir| dir.join("languagetool-wasi-scan.wasm").is_file())
    }

    /// True once the scanner module has been compiled.
    pub fn is_loaded(&self) -> bool {
        self.inner.as_ref().is_some_and(|inner| inner.compiled.get().is_some())
    }

    pub fn supports_language(&self, language: &str) -> bool {
        let lang = normalize_language(language);
        self.languages.iter().any(|l| *l == lang)
    }

    pub async fn check(&self, text: &str, language: &str) -> Result<HarperScanResult> {
        if text.trim().is_empty() {
            return Ok(HarperScanResult { status: "complete".into(), error: None, lints: Vec::new(), count: 0 });
        }
        let Some(inner) = self.inner.clone() else {
            bail!("LanguageTool WASI scanner is not available");
        };
        let lang = normalize_language(language);
        if !self.supports_language(&lang) {
            bail!("LanguageTool language '{language}' is not available (supported: {})", self.languages.join(", "));
        }
        let mut text = text.to_string();
        if text.chars().count() > SCRIPT_MAX_INPUT_CHARS {
            text = text.chars().take(SCRIPT_MAX_INPUT_CHARS).collect();
        }
        let permit = self.semaphore.clone().acquire_owned().await?;
        // Compile outside the scan timeout: it is a one-off cost.
        let loader = inner.clone();
        tokio::task::spawn_blocking(move || loader.compiled().map(|_| ())).await??;
        let result = tokio::time::timeout(SCAN_TIMEOUT, tokio::task::spawn_blocking(move || {
            let _permit = permit;
            inner.scan(&text, &lang)
        })).await.map_err(|_| anyhow!("LanguageTool grammar check timed out"))???;
        Ok(result)
    }
}

impl LtInner {
    fn compiled(&self) -> Result<&LtCompiled> {
        self.compiled
            .get_or_init(|| self.compile().map_err(|e| format!("{e:#}")))
            .as_ref()
            .map_err(|e| anyhow!("Failed to initialise bundled LanguageTool WASI scanner: {e}"))
    }

    fn compile(&self) -> Result<LtCompiled> {
        let mut config = wasmtime::Config::new();
        config.wasm_exceptions(true);
        config.epoch_interruption(true);
        let wasm = self.assets_dir.join("languagetool-wasi-scan.wasm");
        let (engine, module) = crate::wasm_cache::load_module(config, &wasm, "LanguageTool scanner", &self.log)?;
        let ticker_engine = engine.clone();
        std::thread::Builder::new()
            .name("languagetool-epoch".into())
            .spawn(move || loop {
                std::thread::sleep(EPOCH_TICK);
                ticker_engine.increment_epoch();
            })?;
        let mut linker = Linker::<WasiP1Ctx>::new(&engine);
        p1::add_to_linker_sync(&mut linker, |t| t)?;
        Ok(LtCompiled { engine, module, linker })
    }

    fn ensure_data(&self, lang: &str) -> Result<PathBuf> {
        let entry = self
            .manifest
            .languages
            .get(lang)
            .with_context(|| format!("LanguageTool language '{lang}' has no data pack in {PACK_MANIFEST_NAME}"))?;
        let sha = entry.sha256.trim().to_ascii_lowercase();
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("LanguageTool data pack for '{lang}' has an invalid sha256 in {PACK_MANIFEST_NAME}");
        }
        let lang_cache = self.cache_root.join("packs").join(lang);
        let version_dir = lang_cache.join(&sha);
        let data_dir = version_dir.join("data");
        let marker = data_dir.join(DATA_MARKER_NAME);
        if marker.is_file() {
            return Ok(data_dir);
        }
        let _guard = self.unpack_lock.lock();
        if marker.is_file() {
            return Ok(data_dir);
        }
        std::fs::create_dir_all(&lang_cache)
            .with_context(|| format!("Creating LanguageTool cache directory {}", lang_cache.display()))?;
        let staging = lang_cache.join(format!(".staging-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&staging)?;
        let result = (|| -> Result<()> {
            let staging_data = staging.join("data");
            std::fs::create_dir_all(&staging_data)?;
            let pack_path = if lang == "en" {
                let bundled = self.assets_dir.join(ENGLISH_PACK_NAME);
                verify_file_hash_and_size(&bundled, entry)
                    .with_context(|| format!("Verifying bundled LanguageTool data pack {}", bundled.display()))?;
                bundled
            } else {
                let downloaded = staging.join("pack.gz");
                download_pack(entry, &downloaded)
                    .with_context(|| format!("Downloading LanguageTool language pack '{lang}' from {}", entry.url))?;
                downloaded
            };
            unpack_data_pack(&pack_path, &staging_data)?;
            if pack_path.starts_with(&staging) {
                let _ = std::fs::remove_file(&pack_path);
            }
            std::fs::write(staging_data.join(DATA_MARKER_NAME), b"ok")?;
            if version_dir.exists() {
                std::fs::remove_dir_all(&version_dir)
                    .with_context(|| format!("Replacing incomplete LanguageTool cache directory {}", version_dir.display()))?;
            }
            std::fs::rename(&staging, &version_dir)
                .with_context(|| format!("Moving unpacked LanguageTool data to {}", version_dir.display()))?;
            Ok(())
        })();
        if let Err(err) = result {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(err);
        }
        Ok(data_dir)
    }

    fn scan(&self, text: &str, lang: &str) -> Result<HarperScanResult> {
        let compiled = self.compiled()?;
        let data_dir = self.ensure_data(lang)?;
        let temp_dir = std::env::temp_dir()
            .join("smtp4dev-languagetool-wasi")
            .join(Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&temp_dir)?;
        let _guard = TempDirGuard(temp_dir.clone());
        let input = temp_dir.join("input.txt");
        let output = temp_dir.join("result.json");
        let stderr = temp_dir.join("stderr.log");
        std::fs::write(&input, text.as_bytes())?;
        let args = vec![
            "languagetool-wasi-scan".to_string(),
            "--lang".into(),
            lang.to_string(),
            "--input".into(),
            "/work/input.txt".into(),
        ];
        let mut builder = WasiCtxBuilder::new();
        builder.args(&args);
        builder.stdout(OutputFile::new(std::fs::File::create(&output)?));
        builder.stderr(OutputFile::new(std::fs::File::create(&stderr)?));
        builder.preopened_dir(&data_dir, "/data", FsPerms::ReadOnly)?;
        builder.preopened_dir(&temp_dir, "/work", FsPerms::ReadOnly)?;
        let wasi = builder.build_p1();
        let mut store = Store::new(&compiled.engine, wasi);
        let tick_ms = EPOCH_TICK.as_millis() as u64;
        let ms = SCAN_TIMEOUT.as_millis() as u64;
        store.set_epoch_deadline((ms + tick_ms - 1) / tick_ms);
        let instance = compiled.linker.instantiate(&mut store, &compiled.module)?;
        let start = instance
            .get_typed_func::<(), ()>(&mut store, "_start")
            .map_err(|_| anyhow!("LanguageTool WASI module exports no _start"))?;
        let call = start.call(&mut store, ());
        let exit_code = match call {
            Ok(()) => 0,
            Err(e) => match e.downcast_ref::<I32Exit>() {
                Some(code) => code.0,
                None => bail!(
                    "LanguageTool WASI scan failed: {e:?}\nstderr:\n{}",
                    read_stderr(&stderr)
                ),
            },
        };
        if exit_code != 0 {
            bail!("LanguageTool WASI scan failed (exit {exit_code}):\n{}", read_stderr(&stderr));
        }
        let raw_output = std::fs::read_to_string(&output)?;
        let json = extract_scan_json(&raw_output).ok_or_else(|| {
            anyhow!(
                "LanguageTool WASI scan returned an empty result.\n{}",
                read_stderr(&stderr)
            )
        })?;
        parse_scan_result(&json)
    }
}

fn hash_file(path: &Path) -> Result<(String, u64)> {
    let mut file = std::fs::File::open(path).with_context(|| format!("Opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buffer[..n]);
    }
    Ok((format!("{:x}", hasher.finalize()), total))
}

fn verify_file_hash_and_size(path: &Path, entry: &PackEntry) -> Result<()> {
    let (actual_sha, actual_size) = hash_file(path)?;
    if let Some(expected_size) = entry.size {
        if actual_size != expected_size {
            bail!(
                "expected {expected_size} bytes but found {actual_size} bytes for {}",
                path.display()
            );
        }
    }
    if !actual_sha.eq_ignore_ascii_case(entry.sha256.trim()) {
        bail!(
            "sha256 mismatch for {} (expected {}, got {})",
            path.display(),
            entry.sha256.trim(),
            actual_sha
        );
    }
    Ok(())
}

fn download_pack(entry: &PackEntry, dest: &Path) -> Result<()> {
    let url = entry.url.trim();
    if !url.to_ascii_lowercase().starts_with("https://") {
        bail!("Language pack URL must use https: {url}");
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(120))
        .timeout_write(Duration::from_secs(30))
        .build();
    let response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => anyhow!("HTTP {code} fetching {url}"),
        ureq::Error::Transport(t) => anyhow!("fetching {url}: {t}"),
    })?;
    let mut reader = response.into_reader();
    let mut file = std::fs::File::create(dest)
        .with_context(|| format!("Creating {}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if let Some(expected_size) = entry.size {
            if total > expected_size {
                bail!("download exceeded expected size of {expected_size} bytes");
            }
        }
        hasher.update(&buffer[..n]);
        file.write_all(&buffer[..n])?;
    }
    file.flush()?;
    drop(file);
    if let Some(expected_size) = entry.size {
        if total != expected_size {
            bail!("download was {total} bytes, expected {expected_size} bytes");
        }
    }
    let actual_sha = format!("{:x}", hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(entry.sha256.trim()) {
        bail!("sha256 mismatch (expected {}, got {})", entry.sha256.trim(), actual_sha);
    }
    Ok(())
}

fn read_exact_or_eof(reader: &mut impl std::io::Read, buf: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// Unpack the simple language-data stream produced by the `languagetool-wasi` build script:
/// repeated `[u32 little-endian path length][u32 little-endian data length][path][data]`.
fn unpack_data_pack(source: &Path, dest: &Path) -> Result<()> {
    let file = std::fs::File::open(source).with_context(|| format!("Opening {}", source.display()))?;
    let mut decoder = GzDecoder::new(file);
    loop {
        let mut header = [0u8; 8];
        let read = read_exact_or_eof(&mut decoder, &mut header)
            .with_context(|| format!("Reading {}", source.display()))?;
        if read == 0 {
            break;
        }
        if read != header.len() {
            bail!("LanguageTool data pack {} has a truncated header", source.display());
        }
        let path_len = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
        let data_len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        if path_len == 0 || path_len > 4096 {
            bail!("LanguageTool data pack {} has an invalid path length", source.display());
        }
        let mut path_bytes = vec![0u8; path_len];
        if read_exact_or_eof(&mut decoder, &mut path_bytes)? != path_len {
            bail!("LanguageTool data pack {} has a truncated path", source.display());
        }
        let rel = String::from_utf8(path_bytes).context("LanguageTool data pack contains a non-UTF-8 path")?;
        let rel_path = Path::new(&rel);
        if rel_path.components().any(|c| !matches!(c, Component::Normal(_))) {
            bail!("LanguageTool data pack contains an unsafe path: {rel}");
        }
        let target = dest.join(rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&target)
            .with_context(|| format!("Creating {}", target.display()))?;
        let mut remaining = data_len;
        let mut buffer = [0u8; 64 * 1024];
        while remaining > 0 {
            let want = remaining.min(buffer.len());
            let n = decoder.read(&mut buffer[..want])?;
            if n == 0 {
                bail!(
                    "LanguageTool data pack {} is truncated while reading {}",
                    source.display(),
                    rel
                );
            }
            out.write_all(&buffer[..n])?;
            remaining -= n;
        }
    }
    Ok(())
}

fn read_stderr(path: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(path) else { return String::new() };
    let text = text.trim().to_string();
    if text.chars().count() > 4000 {
        text.chars().skip(text.chars().count() - 4000).collect()
    } else {
        text
    }
}

fn extract_scan_json(output: &str) -> Option<String> {
    // The scanner emits its JSON result on a line of its own; on failure it may
    // follow that line with a Java stack trace on stdout.
    output
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with('{') && line.contains("\"lints\""))
        .map(str::to_string)
        .or_else(|| {
            let trimmed = output.trim();
            (!trimmed.is_empty() && trimmed.starts_with('{')).then(|| trimmed.to_string())
        })
}

#[derive(Debug, serde::Deserialize)]
struct ScanLint {
    #[serde(default)]
    message: String,
    #[serde(default)]
    kind: String,
    #[serde(default, alias = "problemText")]
    problem_text: String,
    #[serde(default)]
    suggestions: Vec<String>,
    #[serde(default)]
    start: i32,
    #[serde(default)]
    end: i32,
}

#[derive(Debug, serde::Deserialize)]
struct ScanOutput {
    #[serde(default)]
    lints: Vec<ScanLint>,
    #[serde(default)]
    count: Option<i32>,
    #[serde(default)]
    error: Option<String>,
}

pub fn parse_scan_result(json: &str) -> Result<HarperScanResult> {
    let parsed: ScanOutput = serde_json::from_str(json).context("LanguageTool scanner returned invalid JSON")?;
    if let Some(error) = parsed.error.filter(|e| !e.trim().is_empty()) {
        bail!("LanguageTool grammar check failed: {error}");
    }
    let lints: Vec<HarperLint> = parsed.lints.into_iter().map(|l| HarperLint {
        message: l.message,
        kind: l.kind,
        problem_text: l.problem_text,
        suggestions: l.suggestions,
        start: l.start,
        end: l.end,
    }).collect();
    let count = parsed.count.unwrap_or(lints.len() as i32);
    Ok(HarperScanResult { status: "complete".into(), error: None, lints, count })
}

pub fn grammar_to_harper_dialect(language: &str) -> &'static str {
    let lower = language.trim().to_ascii_lowercase().replace('_', "-");
    match lower.as_str() {
        "en-gb" | "gb" | "british" | "uk" => "british",
        "en-au" | "australian" => "australian",
        "en-ca" | "canadian" => "canadian",
        "en-in" | "indian" => "indian",
        _ => "american",
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_language_aliases_and_variants() {
        assert_eq!(normalize_language("English"), "en");
        assert_eq!(normalize_language("de_DE"), "de");
        assert_eq!(normalize_language("de-DE-x-simple-language"), "de-DE-x-simple-language");
        assert_eq!(normalize_language("simple german"), "de-DE-x-simple-language");
        assert_eq!(normalize_language("Français"), "fr");
        assert_eq!(normalize_language("pt-BR"), "pt");
        assert_eq!(normalize_language("zh-CN"), "zh");
        assert_eq!(normalize_language(" unknown "), "unknown");
    }

    #[test]
    fn extracts_scan_json_before_java_stack_trace() {
        let out = "{\"status\":\"failed\",\"error\":\"boom\",\"lints\":[],\"count\":0}\njava.lang.RuntimeException: boom\n\tat foo\n";
        let json = extract_scan_json(out).expect("json line");
        assert!(json.starts_with("{\"status\":\"failed\""));
        assert!(!json.contains("RuntimeException"));
    }
}
