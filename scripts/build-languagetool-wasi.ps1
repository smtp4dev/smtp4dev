param(
    [string]$OutputDir = "",
    [string]$DataDir = "",
    [string]$WasiSdk = $env:WASI_SDK_PATH,
    [string]$JavaHome = $env:JAVA_HOME,
    [string]$Maven = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$toolDir = Join-Path $root "tools/languagetool-wasi"
if (-not $OutputDir) { $OutputDir = Join-Path $root "assets/languagetool-wasi" }
New-Item -ItemType Directory -Force $OutputDir | Out-Null

if (-not $JavaHome) { throw "Set JAVA_HOME or pass -JavaHome (JDK 17 is required for the patched xml:sax stubs)." }
if (-not $Maven) {
    $mvn = Get-Command mvn -ErrorAction SilentlyContinue
    if (-not $mvn) { throw "Set PATH to Maven or pass -Maven to mvn.cmd." }
    $Maven = $mvn.Source
}
if (-not $WasiSdk) { throw "Set WASI_SDK_PATH or pass -WasiSdk pointing to wasi-sdk 29+." }
$env:JAVA_HOME = $JavaHome
$env:PATH = (Join-Path $JavaHome "bin") + ";" + $env:PATH
$javac = Join-Path $JavaHome "bin/javac.exe"
$jar = Join-Path $JavaHome "bin/jar.exe"
$lib = Join-Path $toolDir "lib"
$kxml = Join-Path $lib "kxml2.jar"
$buildRoot = Join-Path $toolDir "target/patched-libs"
if (Test-Path -LiteralPath $buildRoot) { Remove-Item -Recurse -Force $buildRoot }
New-Item -ItemType Directory -Force $buildRoot, $lib | Out-Null

Write-Host "Building patched SAX/XML stubs..."
$saxSrc = Join-Path $toolDir "sax/src"
$saxOut = Join-Path $buildRoot "sax"
New-Item -ItemType Directory -Force $saxOut | Out-Null
$saxFiles = @(Get-ChildItem $saxSrc -Recurse -Filter *.java | ForEach-Object { $_.FullName })
& $javac --patch-module "java.xml=$saxSrc" --add-reads "java.xml=ALL-UNNAMED" -cp $kxml -d $saxOut @saxFiles
if ($LASTEXITCODE -ne 0) { throw "Compiling SAX/XML stubs failed" }
& $jar cf (Join-Path $lib "lt-sax.jar") -C $saxOut .
if ($LASTEXITCODE -ne 0) { throw "Packaging lt-sax.jar failed" }

Write-Host "Building TeaVM classlib patches..."
$m2 = Join-Path $env:USERPROFILE ".m2/repository/org/teavm"
$teavmJars = @(
    (Join-Path $m2 "teavm-classlib/0.17.1/teavm-classlib-0.17.1.jar"),
    (Join-Path $m2 "teavm-core/0.17.1/teavm-core-0.17.1.jar"),
    (Join-Path $m2 "teavm-interop/0.17.1/teavm-interop-0.17.1.jar"),
    (Join-Path $m2 "teavm-extension-apis/0.17.1/teavm-extension-apis-0.17.1.jar")
)
foreach ($j in $teavmJars) {
    if (-not (Test-Path -LiteralPath $j)) { throw "Missing TeaVM dependency $j (run Maven once to populate the local repository)." }
}
$teavmOut = Join-Path $buildRoot "teavm"
New-Item -ItemType Directory -Force $teavmOut | Out-Null
$teavmFiles = @(Get-ChildItem (Join-Path $toolDir "teavm-patches/src") -Recurse -Filter *.java | ForEach-Object { $_.FullName })
& $javac -cp ($teavmJars -join ";") -d $teavmOut @teavmFiles
if ($LASTEXITCODE -ne 0) { throw "Compiling TeaVM classlib patches failed" }
& $jar cf (Join-Path $lib "teavm-patch.jar") -C $teavmOut .
if ($LASTEXITCODE -ne 0) { throw "Packaging teavm-patch.jar failed" }

Write-Host "Running TeaVM C backend..."
$log = Join-Path $buildRoot "teavm.log"
& $Maven -q -f (Join-Path $toolDir "pom.xml") process-classes *> $log
if ($LASTEXITCODE -ne 0) {
    Get-Content $log -Tail 80 | Write-Host
    throw "TeaVM Maven build failed (log: $log)"
}
$cDir = Join-Path $toolDir "target/c"
if (-not (Test-Path -LiteralPath (Join-Path $cDir "all.c"))) { throw "TeaVM did not produce target/c/all.c" }

function Set-TextNoBom([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, [System.Text.UTF8Encoding]::new($false))
}
function Replace-Required([string]$Path, [string]$Old, [string]$New) {
    $text = [System.IO.File]::ReadAllText($Path)
    if (-not $text.Contains($Old)) { throw "Expected patch target not found in $Path" }
    Set-TextNoBom $Path ($text.Replace($Old, $New))
}

Write-Host "Patching generated TeaVM C runtime for wasi-libc..."
$fiber = Join-Path $cDir "fiber.c"
$text = [System.IO.File]::ReadAllText($fiber).Replace("`r`n", "`n")
$text = $text.Replace("#if TEAVM_UNIX`n    #include <signal.h>", "#if 0`n    #include <signal.h>")
$text = $text.Replace("#if TEAVM_UNIX && !TEAVM_APPLE && !defined(__EMSCRIPTEN__)", "#if 0")
$text = $text.Replace("#elif !defined(__EMSCRIPTEN__)", "#elif 0")
$text = $text.Replace("#ifdef __EMSCRIPTEN__", "#if 1")
Set-TextNoBom $fiber $text

$memory = Join-Path $cDir "memory.c"
$text = [System.IO.File]::ReadAllText($memory).Replace("`r`n", "`n")
$text = $text.Replace("    #include <unistd.h>`n    #include <sys/mman.h>`n", "")
$text = $text.Replace("#if defined(__EMSCRIPTEN__)", "#if 1")
$text = $text.Replace("        mprotect(address, size, PROT_NONE);`n", "        (void) address; (void) size;`n")
Set-TextNoBom $memory $text

$file = Join-Path $cDir "file.c"
$text = [System.IO.File]::ReadAllText($file).Replace("`r`n", "`n")
$text = $text.Replace("#include <pwd.h>`n", "")
$oldHome = @"
int32_t teavm_file_homeDirectory(char16_t** result) {
    struct passwd *pw = getpwuid(getuid());
    int32_t length;
    *result = teavm_mbToChar16(pw->pw_dir, &length);
    return length;
}
"@
$newHome = @"
int32_t teavm_file_homeDirectory(char16_t** result) {
    static const char16_t string[] = u"/";
    char16_t* copy = malloc(sizeof(string));
    *result = copy;
    int32_t i = 0;
    while (string[i] != 0) { copy[i] = string[i]; i++; }
    return i;
}
"@
$text = $text.Replace($oldHome.Replace("`r`n", "`n"), $newHome.Replace("`r`n", "`n"))
Set-TextNoBom $file $text

Write-Host "Compiling wasm32-wasi scanner..."
$clang = Join-Path $WasiSdk "bin/clang.exe"
if (-not (Test-Path -LiteralPath $clang)) { $clang = Join-Path $WasiSdk "bin/clang" }
$wasmOut = Join-Path $OutputDir "languagetool-wasi-scan.wasm"
$sysroot = Join-Path $WasiSdk "share/wasi-sysroot"
Push-Location $cDir
try {
    & $clang --target=wasm32-wasi "--sysroot=$sysroot" `
        -mllvm -wasm-enable-sjlj -mllvm -wasm-use-legacy-eh=false `
        -O2 -Wno-everything -o $wasmOut all.c -lm -lsetjmp
    if ($LASTEXITCODE -ne 0) { throw "clang wasm32-wasi build failed" }
} finally {
    Pop-Location
}

if ($DataDir) {
    if (-not (Test-Path -LiteralPath $DataDir)) { throw "DataDir not found: $DataDir" }
    Write-Host "Packing LanguageTool runtime data..."
    Add-Type -AssemblyName System.IO.Compression
    $packPath = Join-Path $OutputDir "languagetool-data.pack.gz"
    $files = @(Get-ChildItem $DataDir -Recurse -File | Where-Object {
        $rel = $_.FullName.Substring($DataDir.Length + 1).Replace('\', '/')
        if (-not $rel.StartsWith("org/")) { return $false }
        if ($rel.StartsWith("org/languagetool/resource/speller_rule/") -or
            $rel.StartsWith("org/languagetool/resource/org/") -or
            $rel.StartsWith("org/languagetool/resource/en/en-token") -or
            $rel.StartsWith("org/languagetool/resource/en/en-pos-maxent") -or
            $rel.StartsWith("org/languagetool/resource/en/en-chunker")) { return $false }
        if ($rel -match '/hunspell/') {
            $base = $_.Name.ToLowerInvariant()
            if (-not ($base.StartsWith("de_de.") -or $base.StartsWith("en_us.") -or $base.StartsWith("es_es.") -or $base.StartsWith("copying"))) { return $false }
        }
        return $true
    } | Sort-Object FullName)
    if ($files.Count -eq 0) { throw "No LanguageTool data files found under $DataDir/org" }
    $fs = [System.IO.File]::Create($packPath)
    try {
        $gz = New-Object System.IO.Compression.GZipStream($fs, [System.IO.Compression.CompressionLevel]::Optimal)
        try {
            foreach ($f in $files) {
                $rel = $f.FullName.Substring($DataDir.Length + 1).Replace('\', '/')
                $pathBytes = [System.Text.Encoding]::UTF8.GetBytes($rel)
                $data = [System.IO.File]::ReadAllBytes($f.FullName)
                $header = New-Object byte[] 8
                [BitConverter]::GetBytes([uint32]$pathBytes.Length).CopyTo($header, 0)
                [BitConverter]::GetBytes([uint32]$data.Length).CopyTo($header, 4)
                $gz.Write($header, 0, 8)
                $gz.Write($pathBytes, 0, $pathBytes.Length)
                $gz.Write($data, 0, $data.Length)
            }
        } finally {
            $gz.Dispose()
        }
    } finally {
        $fs.Dispose()
    }
    Write-Host "Wrote $packPath ($($files.Count) files)"
}

Write-Host "LanguageTool WASI scanner written to $OutputDir"
