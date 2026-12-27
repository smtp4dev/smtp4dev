param(
    [string]$OutputDir = ""
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root "tools/languagetool-wasi-scan/Cargo.toml"
if (-not $OutputDir) { $OutputDir = Join-Path $root "assets/languagetool-wasi" }
New-Item -ItemType Directory -Force $OutputDir | Out-Null

# Requires rustup target: rustup target add wasm32-wasip1
& cargo build --manifest-path $manifest --target wasm32-wasip1 --release --locked
if ($LASTEXITCODE -ne 0) { throw "Rust WASI scanner build failed" }
$wasm = Join-Path $root "tools/languagetool-wasi-scan/target/wasm32-wasip1/release/languagetool-wasi-scan.wasm"
Copy-Item -LiteralPath $wasm -Destination (Join-Path $OutputDir "languagetool-wasi-scan.wasm") -Force

# LanguageTool 5.2 rule/tokenizer binaries from nlprule 0.6.4 (LGPL-2.1 data).
$base = "https://github.com/bminixhofer/nlprule/releases/download/0.6.4/"
foreach ($lang in @("en", "de", "es")) {
    foreach ($kind in @("tokenizer", "rules")) {
        $name = "${lang}_${kind}.bin.gz"
        $dest = Join-Path $OutputDir $name
        if (-not (Test-Path -LiteralPath $dest)) {
            Write-Host "Downloading $name"
            Invoke-WebRequest -Uri ($base + $name) -OutFile $dest
        }
    }
}
Write-Host "LanguageTool WASI scanner and data packs written to $OutputDir"
