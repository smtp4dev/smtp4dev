//! LanguageTool grammar checking through a bundled WASI scanner.
//!
//! The scanner is our own `wasm32-wasip1` wrapper around the nlprule engine and
//! LanguageTool 5.2 rule/tokenizer binaries; language data packs are bundled
//! compressed and unpacked lazily into the configured smtp4dev data directory.
//! Supported languages: en, de, es.
use crate::model::{HarperLint, HarperScanResult};
use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use uuid::Uuid;
use wasmtime::{Engine, Linker, Module, Store};
use wasmtime_wasi::I32Exit;
use wasmtime_wasi::cli::{InputFile, OutputFile};
use wasmtime_wasi::p1::{self, WasiP1Ctx};
use wasmtime_wasi::{FsPerms, WasiCtxBuilder};

const SCRIPT_MAX_INPUT_CHARS: usize = 1_000_000;
const SCAN_TIMEOUT: Duration = Duration::from_secs(60);
const SCAN_FUEL: u64 = 100_000_000_000;

/// Languages shipped in `assets/languagetool-wasi`.
pub const SUPPORTED_LANGUAGES: &[&str] = &["en", "de", "es"];

/// Artifact files inside a language pack: (unpacked name, compressed source suffix, required).
const PACK_FILES: &[(&str, &str, bool)] = &[
    ("tokenizer.bin", "tokenizer.bin.gz", true),
    ("rules.bin", "rules.bin.gz", true),
];

struct LtInner {
    engine: Engine,
    module: Module,
    linker: Linker<WasiP1Ctx>,
    assets_dir: PathBuf,
    cache_root: PathBuf,
    prepared: Mutex<HashSet<String>>,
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
        let mut languages = Vec::new();
        for lang in SUPPORTED_LANGUAGES {
            let tokenizer = assets_dir.join(format!("{lang}_tokenizer.bin.gz"));
            let rules = assets_dir.join(format!("{lang}_rules.bin.gz"));
            if tokenizer.is_file() && rules.is_file() {
                languages.push(*lang);
            }
        }
        if languages.is_empty() || !assets_dir.join("languagetool-wasi-scan.wasm").is_file() {
            return None;
        }
        let mut config = wasmtime::Config::new();
        config.wasm_exceptions(true);
        config.consume_fuel(true);
        let engine = Engine::new(&config).ok()?;
        let module = Module::from_file(&engine, assets_dir.join("languagetool-wasi-scan.wasm")).ok()?;
        let mut linker = Linker::<WasiP1Ctx>::new(&engine);
        p1::add_to_linker_sync(&mut linker, |t| t).ok()?;
        let inner = LtInner {
            engine,
            module,
            linker,
            assets_dir,
            cache_root: data_dir.join("languagetool-wasi-cache"),
            prepared: Mutex::new(HashSet::new()),
        };
        let conc = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 2) as usize;
        Some(Self {
            inner: Some(Arc::new(inner)),
            semaphore: Arc::new(Semaphore::new(conc)),
            is_available: true,
            languages,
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
    fn ensure_language(&self, lang: &str) -> Result<PathBuf> {
        let lang_dir = self.cache_root.join(lang);
        {
            let prepared = self.prepared.lock();
            if prepared.contains(lang) && lang_dir.join("tokenizer.bin").is_file() && lang_dir.join("rules.bin").is_file() {
                return Ok(lang_dir);
            }
        }
        std::fs::create_dir_all(&lang_dir).with_context(|| format!("Creating LanguageTool cache directory {}", lang_dir.display()))?;
        for (target, suffix, required) in PACK_FILES {
            let source = self.assets_dir.join(format!("{lang}_{suffix}"));
            let dest = lang_dir.join(target);
            if source.is_file() {
                unpack_gz(&source, &dest)?;
            } else if *required {
                bail!("LanguageTool data pack for '{lang}' is missing {suffix}");
            }
        }
        self.prepared.lock().insert(lang.to_string());
        Ok(lang_dir)
    }

    fn scan(&self, text: &str, lang: &str) -> Result<HarperScanResult> {
        let lang_dir = self.ensure_language(lang)?;
        let temp_dir = std::env::temp_dir().join("smtp4dev-languagetool-wasi").join(Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&temp_dir)?;
        let _guard = TempDirGuard(temp_dir.clone());
        let input = temp_dir.join("input.txt");
        let output = temp_dir.join("result.json");
        let stderr = temp_dir.join("stderr.log");
        std::fs::write(&input, text.as_bytes())?;
        let args = vec!["languagetool-wasi-scan".to_string(), "--lang".into(), lang.to_string()];
        let mut builder = WasiCtxBuilder::new();
        builder.args(&args);
        builder.stdin(InputFile::new(std::fs::File::open(&input)?));
        builder.stdout(OutputFile::new(std::fs::File::create(&output)?));
        builder.stderr(OutputFile::new(std::fs::File::create(&stderr)?));
        builder.preopened_dir(&lang_dir, "/data", FsPerms::ReadOnly)?;
        let wasi = builder.build_p1();
        let mut store = Store::new(&self.engine, wasi);
        store.set_fuel(SCAN_FUEL).map_err(|e| anyhow!("Setting LanguageTool WASI fuel failed: {e}"))?;
        let instance = self.linker.instantiate(&mut store, &self.module)?;
        let start = instance.get_typed_func::<(), ()>(&mut store, "_start").map_err(|_| anyhow!("LanguageTool WASI module exports no _start"))?;
        let call = start.call(&mut store, ());
        let exit_code = match call {
            Ok(()) => 0,
            Err(e) => match e.downcast_ref::<I32Exit>() {
                Some(code) => code.0,
                None => bail!("LanguageTool WASI scan failed: {e}\n{}", read_stderr(&stderr)),
            },
        };
        if exit_code != 0 {
            bail!("LanguageTool WASI scan failed (exit {exit_code}):\n{}", read_stderr(&stderr));
        }
        let json = std::fs::read_to_string(&output)?.trim().to_string();
        if json.is_empty() {
            bail!("LanguageTool WASI scan returned an empty result.\n{}", read_stderr(&stderr));
        }
        parse_scan_result(&json)
    }
}

fn unpack_gz(source: &Path, dest: &Path) -> Result<()> {
    if dest.is_file() && std::fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(());
    }
    let temp = dest.with_extension(format!("{}.tmp", Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let file = std::fs::File::open(source).with_context(|| format!("Opening {}", source.display()))?;
        let mut decoder = GzDecoder::new(file);
        let mut out = std::fs::File::create(&temp).with_context(|| format!("Creating {}", temp.display()))?;
        std::io::copy(&mut decoder, &mut out).with_context(|| format!("Unpacking {}", source.display()))?;
        drop(out);
        std::fs::rename(&temp, dest).with_context(|| format!("Moving unpacked file to {}", dest.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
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
