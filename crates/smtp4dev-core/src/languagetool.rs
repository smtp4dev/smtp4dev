//! LanguageTool grammar checking through our own compiled WASI scanner.
//!
//! The scanner is actual LanguageTool 4.5 Java source compiled to
//! `wasm32-wasi` with TeaVM's C backend and wasi-sdk. The compressed data pack
//! contains the shared core resources plus English, German and Spanish
//! LanguageTool rules/dictionaries and is unpacked once into the configured
//! smtp4dev data directory.
//! Supported languages: en, de, es.
use crate::model::{HarperLint, HarperScanResult};
use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use parking_lot::Mutex;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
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

/// Languages shipped in `assets/languagetool-wasi`.
pub const SUPPORTED_LANGUAGES: &[&str] = &["en", "de", "es"];

const DATA_PACK_NAME: &str = "languagetool-data.pack.gz";
const DATA_MARKER_NAME: &str = ".smtp4dev-data-complete";

struct LtInner {
    engine: Engine,
    module: Module,
    linker: Linker<WasiP1Ctx>,
    assets_dir: PathBuf,
    cache_root: PathBuf,
    unpack_lock: Mutex<()>,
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

pub fn normalize_language(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase().replace('_', "-");
    let base = lower.split('-').next().unwrap_or("");
    match base {
        "en" | "english" => "en".into(),
        "de" | "german" | "deutsch" => "de".into(),
        "es" | "spanish" | "espanol" | "español" => "es".into(),
        _ => base.to_string(),
    }
}

impl LanguageToolService {
    pub fn new(data_dir: &Path) -> Option<Self> {
        let assets_dir = Self::find_runtime()?;
        if !assets_dir.join("languagetool-wasi-scan.wasm").is_file()
            || !assets_dir.join(DATA_PACK_NAME).is_file()
        {
            return None;
        }
        let mut config = wasmtime::Config::new();
        config.wasm_exceptions(true);
        config.epoch_interruption(true);
        let engine = Engine::new(&config).ok()?;
        let module = Module::from_file(&engine, assets_dir.join("languagetool-wasi-scan.wasm")).ok()?;
        let ticker_engine = engine.clone();
        std::thread::Builder::new()
            .name("languagetool-epoch".into())
            .spawn(move || loop {
                std::thread::sleep(EPOCH_TICK);
                ticker_engine.increment_epoch();
            })
            .ok()?;
        let mut linker = Linker::<WasiP1Ctx>::new(&engine);
        p1::add_to_linker_sync(&mut linker, |t| t).ok()?;
        let inner = LtInner {
            engine,
            module,
            linker,
            assets_dir,
            cache_root: data_dir.join("languagetool-wasi-cache"),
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
        let result = tokio::time::timeout(SCAN_TIMEOUT, tokio::task::spawn_blocking(move || {
            let _permit = permit;
            inner.scan(&text, &lang)
        })).await.map_err(|_| anyhow!("LanguageTool grammar check timed out"))???;
        Ok(result)
    }
}

impl LtInner {
    fn ensure_data(&self) -> Result<PathBuf> {
        let data_dir = self.cache_root.join("data");
        let marker = data_dir.join(DATA_MARKER_NAME);
        if marker.is_file() {
            return Ok(data_dir);
        }
        let _guard = self.unpack_lock.lock();
        if marker.is_file() {
            return Ok(data_dir);
        }
        std::fs::create_dir_all(&self.cache_root)
            .with_context(|| format!("Creating LanguageTool cache directory {}", self.cache_root.display()))?;
        let source = self.assets_dir.join(DATA_PACK_NAME);
        let staging = self
            .cache_root
            .join(format!("data-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&staging)?;
        let result = (|| -> Result<()> {
            unpack_data_pack(&source, &staging)?;
            std::fs::write(staging.join(DATA_MARKER_NAME), b"ok")?;
            Ok(())
        })();
        if let Err(err) = result {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(err);
        }
        if data_dir.exists() {
            std::fs::remove_dir_all(&data_dir)
                .with_context(|| format!("Replacing LanguageTool cache directory {}", data_dir.display()))?;
        }
        std::fs::rename(&staging, &data_dir)
            .with_context(|| format!("Moving unpacked LanguageTool data to {}", data_dir.display()))?;
        Ok(data_dir)
    }

    fn scan(&self, text: &str, lang: &str) -> Result<HarperScanResult> {
        let data_dir = self.ensure_data()?;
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
        let mut store = Store::new(&self.engine, wasi);
        let tick_ms = EPOCH_TICK.as_millis() as u64;
        let ms = SCAN_TIMEOUT.as_millis() as u64;
        store.set_epoch_deadline((ms + tick_ms - 1) / tick_ms);
        let instance = self.linker.instantiate(&mut store, &self.module)?;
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
        let json = std::fs::read_to_string(&output)?.trim().to_string();
        if json.is_empty() {
            bail!(
                "LanguageTool WASI scan returned an empty result.\n{}",
                read_stderr(&stderr)
            );
        }
        parse_scan_result(&json)
    }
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
