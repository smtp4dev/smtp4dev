# LanguageTool WASI scanner

This directory contains the buildable source for the bundled `languagetool-wasi-scan.wasm`.
The module is **actual LanguageTool 4.5 Java source compiled to `wasm32-wasi`** using
TeaVM 0.17.1's C backend and wasi-sdk/LLVM (clang). It is not a wrapper around another
grammar engine.

## Layout

- `src/main/java` — adapted LanguageTool 4.5 source plus the CLI entry point `lt.Main`
  and filesystem/resource bridges (`org.languagetool.wasm.LtIo`, `LtDictionary`).
- `src/main/resources` — message bundles and resource-bundle service registration used
  during TeaVM compilation.
- `sax/src` — small SAX/XML compatibility layer backed by kxml2; handles internal DTD
  entities in LanguageTool's rule XML.
- `teavm-patches/src` — TeaVM 0.17.1 classlib fixes required for WASI compatibility
  (`ArrayBlockingQueue` iterator, UTF-8 decoder max chars, `Properties.load(Reader)`
  truncation, `\p{N}` alias, state-machine boundary sizing, etc).
- `pom.xml` — Maven/TeaVM C-backend build. The TeaVM heap is fixed at 768 MiB
  (`minHeapSize == maxHeapSize`) to avoid dynamic heap resizing corruption in the
  TeaVM/WASI GC; the process still reads the 25 MiB runtime data pack from `/data`.
- `lib/kxml2.jar` — XML pull parser used by the SAX layer.
- `patch_c.py` — reference copy of the generated-C runtime patches applied by the build
  script (fiber/wasi-libc compatibility).

## Building

Requirements:

- JDK 17 (`JAVA_HOME` or `-JavaHome`; needed for the `javax.xml` stubs compiled as a
  patch to the `java.xml` module)
- Apache Maven 3.9
- wasi-sdk 29+ (`WASI_SDK_PATH` or `-WasiSdk`)
- Maven local repository populated with the TeaVM 0.17.1 and LanguageTool dependency jars

From the repository root:

```powershell
./scripts/build-languagetool-wasi.ps1 `
  -JavaHome "$env:JAVA_HOME" -Maven "mvn.cmd" -WasiSdk "$env:WASI_SDK_PATH"
```

The script compiles the SAX and TeaVM classlib patches, runs TeaVM's C backend, patches
the generated C for wasi-libc, compiles `all.c` with clang for `wasm32-wasi` using
standard exception handling (`-mllvm -wasm-enable-sjlj -mllvm -wasm-use-legacy-eh=false
-lsetjmp`), and writes `assets/languagetool-wasi/languagetool-wasi-scan.wasm`.

## Runtime data pack

`assets/languagetool-wasi/languagetool-data.pack.gz` is a gzip stream of repeated records:

```
u32-le path_length | u32-le data_length | UTF-8 relative path | file bytes
```

Paths are relative to the WASI `/data` root (`org/languagetool/...`). The pack contains
the shared core resources plus English, German and Spanish rule XML, tagger/synthesizer
dictionaries and the required Hunspell metadata/dictionaries. To regenerate it from a
LanguageTool data tree laid out as `<DataDir>/org/languagetool/...`:

```powershell
./scripts/build-languagetool-wasi.ps1 -DataDir "$env:TEMP\lt45-data" ...
```

The Rust host unpacks the pack once into `<data-dir>/languagetool-wasi-cache/data` and
mounts it read-only at `/data`; each scan mounts a temporary directory containing
`input.txt` read-only at `/work`. The CLI writes one JSON object to stdout with fields
`status`, `error`, `lints` (`message`, `kind`, `problem_text`, `suggestions`, `start`,
`end`, `code`) and `count`.
