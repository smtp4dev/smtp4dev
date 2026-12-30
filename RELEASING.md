# Releasing smtp4dev Rust (4.x) to the existing smtp4dev channels

This repository publishes the Rust implementation through the same distribution
channels and package identities as the .NET `smtp4dev/smtp4dev` line, so existing
users can upgrade without changing package IDs, commands, data directories,
settings files or database files.

## Channel and identity map

| Channel | Identity kept from .NET 3.x | What the Rust pipeline publishes |
| --- | --- | --- |
| GitHub Releases | Release assets `Rnwood.Smtp4dev-win-x64-<tag>.zip`, `Rnwood.Smtp4dev-win-arm64-<tag>.zip`, `Rnwood.Smtp4dev.Desktop-win-x64-<tag>.zip`, `Rnwood.Smtp4dev.Desktop-win-arm64-<tag>.zip`, `Rnwood.Smtp4dev.Desktop-linux-x64-<tag>.zip`, `Rnwood.Smtp4dev.Desktop-linux-arm64-<tag>.zip`, `Rnwood.Smtp4dev.Desktop-macos-x64-<tag>.zip`, `Rnwood.Smtp4dev.Desktop-macos-arm64-<tag>.zip`, `Rnwood.Smtp4dev-linux-x64-<tag>.zip`, `Rnwood.Smtp4dev-linux-arm64-<tag>.zip`, `Rnwood.Smtp4dev-linux-arm-<tag>.zip`, `Rnwood.Smtp4dev-linux-musl-x64-<tag>.zip`, `Rnwood.Smtp4dev-noruntime-<tag>.zip`, `Rnwood.Smtp4dev-macos-x64-<tag>.zip`, `Rnwood.Smtp4dev-macos-arm64-<tag>.zip` | Same names/contents from the Rust workspace plus native macOS and cross-platform desktop archives and `SHA256SUMS.txt`. Archives contain `smtp4dev(.exe)`, legacy `Rnwood.Smtp4dev`/`Rnwood.Smtp4dev.Desktop` shims, `appsettings.json`, `wwwroot/`, `rspamd-wasi/`, `languagetool-wasi/` and `LICENSE.md`. |
| WinGet | `Rnwood.Smtp4dev` (console/server) and `Rnwood.Smtp4dev.Desktop` (Windows x64 desktop) | `.github/workflows/winget-stable.yml` updates the existing identifiers when explicitly dispatched (or for v3 stable releases). Automatic Rust stable-release publication is intentionally disabled for now: the Rust workflow does not dispatch WinGet, and the release-event trigger ignores `4.x`/`v4.x` tags so a stable Rust release cannot silently update WinGet until that is enabled deliberately. Both zips keep `smtp4dev.exe` at the archive root (the desktop archive is assembled with the desktop binary under that name) and include the legacy `.cmd` shims. Once published, `winget upgrade` moves users from 3.x to 4.x. |
| Docker Hub | Image repository `rnwood/smtp4dev`; stable moving tags `latest`, `v<major>`, `v<major>.<minor>`; Rust branch pre-release moving tag `v4-prerelease` (kept separate from the old .NET `prerelease` tag); architecture tags `linux-amd64-<tag>`, `linux-arm64-<tag>`, `windows-ltsc2019-amd64-<tag>`, `windows-ltsc2022-amd64-<tag>` | Multi-architecture OCI manifests built from the Rust Linux/Windows binaries. Linux image keeps `/smtp4dev` as a volume with `XDG_CONFIG_HOME=/`, exposes 80/25/143/110, sets `SERVEROPTIONS__URLS=http://*:80` and `DOTNET_RUNNING_IN_CONTAINER=true` (used by UI Docker notices and container-port locking). Windows images use nanoserver ltsc2019/ltsc2022, set the same container environment flag, and use `c:\smtp4dev` volume. |
| NuGet / .NET global tool | Package `Rnwood.Smtp4dev`, command `smtp4dev` | `compat/legacy-tool` is a .NET 10 compatibility launcher packed under the same package ID and command name. It carries a compressed payload containing all native Rust runtimes plus shared web/runtime assets, extracts it to the user cache, forwards arguments/stdio/exit code and supplies `--installpath` so `wwwroot`/WASI assets are found. `dotnet tool update -g Rnwood.Smtp4dev` upgrades in place. |
| Architecture-independent `.NET` download | `Rnwood.Smtp4dev-noruntime-<tag>.zip`, runs on any platform with .NET 10+ | Same idea without extraction: the archive contains the .NET launcher, shared assets and `native/<rid>/` binaries for Windows/Linux/macOS; use `dotnet smtp4dev.dll` or the supplied `Rnwood.Smtp4dev` launcher. |
| GitHub release automation | `.github/workflows/ci.yml`, `winget-stable.yml`, `cleanup-releases.yml` | Pushes to `master` or `rust-port` and stable tag pushes build tests, archives, Docker manifests, NuGet package, GitHub release notes, SHA-256 sums and keep the last 10 `-ci` releases of 3.x and the last 10 of 4.x. Rust branch pre-releases are marked GitHub pre-releases, publish to `v4-prerelease`, and do not move stable Docker tags or trigger WinGet. |

## Seamless upgrade from .NET 3.x to Rust 4.x

1. **Versioning** - Rust release tags are `4.x` SemVer (`4.0.0`, `4.0.1`, ...).
   Every channel compares this as newer than `3.21.0`. `/api/Version` reports the
   Rust 4.x assembly version (`4.x.y.0`) and build info version; clients that
   hard-code an exact `3.21.x` version check must be updated.
2. **Data compatibility** - both implementations use the same
   `%APPDATA%\smtp4dev` / `$XDG_CONFIG_HOME/smtp4dev` directory, SQLite
   `database.db` schema and EF migration history, and
   `%APPDATA%\smtp4dev\appsettings.json` settings overlay. Rust adds an
   internal nullable `Messages.ImapFlags` column for persistent IMAP flags
   (`\Seen`, `\Deleted`, `\Flagged`, `\Answered`, `\Draft`, keywords) without
   adding an EF migration row; legacy databases are upgraded automatically and
   existing rows fall back to their `IsUnread` seen state. The database upgrade
   test (`tests/parity/test_db_upgrade.py`) proves a 3.20.1 database migrates
   through Rust and is opened again by official 3.21.0 with data intact, after
   removing the history row for the message list index migration described
   below. When a shared database is modified
   by 3.x after Rust (which writes only `IsUnread`), Rust reconciles `\Seen`
   from `IsUnread` on read. Brand-new Rust mailboxes have the extra IMAP
   special-use folders (`Drafts`, `Trash`, `Junk`, `Archive`) that 3.x will see
   if it later opens the same database; upgraded 3.x mailboxes keep their original
   folder set.
3. **Settings compatibility** — `appsettings.json` (JSONC comments supported),
   environment variables (`ServerOptions__*`, `RelayOptions__*`,
   `DesktopOptions__*`, single-underscore aliases) and all CLI options retain
   the reference names/parsing/locking rules. The exception to seamless
   behaviour: `AllowRemoteConnections` now defaults to `false` outside
   containers, so native installs that other machines send to must set it to
   `true` (see the README). Saved settings always keep an explicit `false`,
   which 3.x would otherwise read as `true`.
4. **Going back to 3.x** - Rust applies the
   `20261210072101_AddMessageListIndexes` migration, which 3.21.0 does not have.
   **Once this version has opened a database, 3.x releases without
   [#2179](https://github.com/smtp4dev/smtp4dev/pull/2179) will refuse to open
   it**, as will earlier 4.x builds. Back up the database before upgrading if you
   may want to go back.
5. **Channel upgrade commands** — users run the existing commands:
   `winget upgrade Rnwood.Smtp4dev`, `winget upgrade Rnwood.Smtp4dev.Desktop`,
   `dotnet tool update -g Rnwood.Smtp4dev`, `docker pull rnwood/smtp4dev:latest`
   (or change a pinned `:v3` compose file to `:v4` while keeping the same
   `smtp4dev-data:/smtp4dev` volume), or download the new GitHub asset.
5. **Desktop archives** - the Rust desktop binary is staged as
   `smtp4dev.exe` inside `Rnwood.Smtp4dev.Desktop-win-x64-<tag>.zip` (and the
   Windows ARM64 archive), exactly as WinGet's existing `NestedInstallerFiles`
   manifest expects. The old `Rnwood.Smtp4dev.Desktop.cmd` entry point is
   included. Linux and macOS desktop archives (`desktop-linux-x64`,
   `desktop-linux-arm64`, `desktop-macos-x64`, `desktop-macos-arm64`) stage the
   binary as `smtp4dev` at the archive root plus an executable
   `Rnwood.Smtp4dev.Desktop` shim, matching the server archives' entrypoint
   layout.

## Version/tag rules

- Stable tags: `X.Y.Z` (or `vX.Y.Z`; package versions strip the leading `v`).
- `V3` is the stable .NET 3.x line for now until we receive feedback on v4. It
  remains the stable release line while v4 is being validated.
- `master` is the v4 Rust implementation. Pushes to `master` or `rust-port` (and
  manual `workflow_dispatch`) publish Rust `4.0.0-ciYYYYMMDDNNN` pre-releases
  derived from the workspace `Cargo.toml` version. They upload assets to `-ci`
  GitHub pre-releases, push NuGet pre-release packages, and move the isolated
  Docker `v4-prerelease` tag, but never move `latest`/`v4`/`v4.0` or trigger
  WinGet. Do not push a Rust stable tag until intentional v4 cutover after
  feedback.
- For now every feature and bug fix must consider both implementations: update
  and test both `V3` (.NET) and `master` (v4 Rust), or link the companion change
  on the other branch when a platform-specific difference applies.
- WinGet publication from the Rust workflow is disabled for now. `winget-stable.yml` ignores automatic release events for `4.x`/`v4.x` tags; dispatch `winget-stable` manually (with the intended version) only when WinGet publication for Rust stable releases is ready.
- `cleanup-releases.yml` removes old `-ci` pre-releases, keeping the latest 10 of 3.x
  and the latest 10 of 4.x. The copy on `master` is the one that runs.

## Required GitHub configuration

On `smtp4dev/smtp4dev-rust` (or the repository hosting the release):

- repository variable `DOCKERHUB_USERNAME` (the `rnwood` Docker Hub account)
- repository variable `NUGET_USER` (or default `rnwood`)
- secret `DOCKERHUB_TOKEN` (Docker Hub access token with push rights to `rnwood/smtp4dev`)
- secret `WINGET_TOKEN` (token with write access to the `rnwood/winget-pkgs` fork; not required while Rust WinGet publication is disabled)
- NuGet Trusted Publishing policy referencing owner `smtp4dev`, repository
  `smtp4dev-rust` (change to `smtp4dev` when the release repository moves),
  workflow `ci.yml` and user `rnwood` (or adjust `NUGET_USER`).

Without these repository variables/secrets, the workflow can still run the
build-only PR dry-run (WASM, tests, all server/desktop archives and smoke tests,
NuGet/noruntime packaging, Docker image builds), but the Docker Hub login/push,
NuGet push and WinGet publication steps cannot succeed.
- `winget-stable.yml` keeps using `rnwood/winget-pkgs` / `microsoft/winget-pkgs`;
  change the fork path if the release repository moves organizations. The
  generated WinGet installer URLs point at the release repository that emits the
  GitHub release, while the package identifiers stay `Rnwood.Smtp4dev` and
  `Rnwood.Smtp4dev.Desktop`, which is what makes upgrades continuous.

## Publishing prereleases from `master` / `rust-port`

Push a commit to `master` or `rust-port` (or run `workflow_dispatch`). The
workflow builds and publishes a `4.0.0-ciYYYYMMDDNNN` GitHub pre-release, NuGet
pre-release package and Docker `v4-prerelease` image without moving stable
Docker tags or touching WinGet.

## Creating a stable release (tag procedure)

1. Ensure `master` is green and the version in `Cargo.toml` is the
   intended `4.x` version.
2. Choose a SemVer tag strictly greater than upstream `3.21.0`, for example
   `4.0.0` (both `4.0.0` and `v4.0.0` are accepted; the leading `v` is stripped
   for NuGet/WinGet package versions while assets keep the exact tag).
3. Push the tag: `git tag 4.0.0 && git push origin 4.0.0`.
4. The `Build and Release` workflow then runs workspace tests, builds the GPUI
   WASM bundle, builds and smoke-tests every standalone archive, builds the
   desktop archive, packs the NuGet tool and `noruntime` archive, builds and
   verifies Docker images, and publishes:
   - the GitHub release with all upstream asset names plus `SHA256SUMS.txt`;
   - the NuGet package `Rnwood.Smtp4dev` version `4.0.0`;
   - multi-architecture Docker tags `4.0.0` and moving tags `latest`, `v4`, `v4.0`.
   WinGet is not updated automatically by the Rust workflow (the release-event
   trigger ignores `4.x` tags); after verifying the release, dispatch the
   `Publish to WinGet - stable builds` workflow manually with `version=4.0.0`
   when WinGet publication is ready.
5. Verify on each channel (`dotnet tool update -g`, `docker pull
   rnwood/smtp4dev:latest`, the GitHub release download, and `winget upgrade`
   after a manual WinGet dispatch) before announcing. Branch pushes publish only
   `-ci` pre-releases and the isolated `v4-prerelease` Docker tag; they never
   move `latest`/`v4`/`v4.0`.

Before upgrading an existing 3.x installation, take a backup: stop
smtp4dev, copy `%APPDATA%\smtp4dev` (Windows), `$XDG_CONFIG_HOME/smtp4dev`
(Linux/macOS, plus any custom `--baseappdatapath`), or snapshot the Docker
`smtp4dev-data` volume. Restoring that directory/volume is the rollback path:
3.x releases without #2179 cannot open the upgraded `database.db`. Note that saved Rust settings live in
`<baseappdatapath>/appsettings.json` when that option is used, and settings
files are compact non-default overlays.

## CI validation gates

Nothing is published unless the parity and browser E2E job succeeds. This
covers `-ci` pre-release builds and stable tag builds alike: every job that
pushes to Docker Hub (per-architecture images, manifests and moving tags),
GitHub Releases or NuGet needs that job. Pull request builds publish nothing and
still build and verify the Docker images when parity fails. If parity fails on a
tag build, fix the cause (or re-run the failed jobs if the failure was
transient) and publish from a passing run.

`ci.yml` runs `cargo test --workspace --locked` and a Windows parity/browser
E2E job (all parity suites: review regressions, settings/BasePath/API operations/API parity, protocol success+failure, scripting, server log, WebSocket notifications, CLI, HTTPS/OAuth2/TLS, database upgrade, TUI and GPUI browser regressions; the macOS desktop build also verifies the native Metal/tray startup or browser-fallback path)
attachment and BasePath flows) before building release artifacts. Packaging jobs
download the GPUI WASM bundle built by the `build_wasm` job instead of trusting
an older checked-in bundle. Every standalone archive is then extracted and
smoke-tested by `scripts/smoke-test-archive.ps1`, which checks the required
layout (`smtp4dev(.exe)`, legacy shim, `appsettings.json`,
`wwwroot/assets/gpui-web`, Rspamd and LanguageTool WASI assets), starts the archived
binary against a temporary data directory, verifies `/api/Version`, `/`, the
JS/WASM bundles, and delivers a message over SMTP and reads it back from
`/api/Messages`. The Docker Linux job builds the Rust `Dockerfile.linux`, starts
the container, verifies `/api/Version`, the GPUI index/JS/WASM bundle and the
bundled WASI assets. Multi-architecture manifests and moving tags use
`docker buildx imagetools create` (validated locally against a registry because
buildx produces OCI manifests that legacy `docker manifest create` rejects);
Windows image retagging runs on a Windows runner like upstream.

Known CI-fix notes: the ARM/AArch64 cross jobs install
`libc6-dev-armhf-cross`/`libc6-dev-arm64-cross` together with the cross GCC
toolchain (without the libc headers `zstd-sys` fails); the workspace no longer
pulls `aws-lc-sys` into cross builds by selecting the `ring` provider for
`tokio-rustls`; the musl x64 job compiles C crates with `CC=musl-gcc` but links
through the host `cc` driver instead of Ubuntu's `musl-gcc` specs wrapper,
because that wrapper mishandles rustc's default static-pie CRT invocation (the
binary segfaults with exit 139 at startup).

Local Docker validation (Docker Engine 29.9.2, Linux amd64 daemon inside WSL):

- Built `Dockerfile.linux` from the `Rnwood.Smtp4dev-linux-x64-<tag>.zip`
  layout: `/api/Version` returned a Rust 4.x version, `/` referenced the GPUI bundle,
  the JS (162,828 bytes) and WASM (22,083,363 bytes) assets returned HTTP 200,
  and the Rspamd and LanguageTool WASI files were present at `/app`.
- Mounted a database created and populated by the official .NET 3.21.0 binary
  (`LegacyDockerVolumeMessage`) at `/smtp4dev`: the Rust image returned the
  legacy message unchanged, accepted and stored a new SMTP message
  (`RustDockerVolumeMessage`), and both messages survived a container restart.
- `/smtp4dev` is owned by `1654:1654` (matching upstream's `app` uid); the
  Linux image sets `XDG_CONFIG_HOME=/`, `ASPNETCORE_HTTP_PORTS=80` and
  `SERVEROPTIONS__URLS=http://*:80`.
- The Windows images run as `ContainerUser`. The ltsc2022 image creates
  `c:\smtp4dev` with Full Control for `ContainerUser` during the image build,
  sets `APPDATA=C:/` so the app's `<APPDATA>/smtp4dev` data path resolves to the
  declared volume `c:\smtp4dev` (storing the database and user settings there),
  and keeps the upstream `c:\smtp4dev` volume declaration.
  The ltsc2019 image keeps the upstream Dockerfile layout (no build-time `RUN`)
  because GitHub's `windows-2022` runner cannot execute nanoserver ltsc2019
  containers (OS-version mismatch). The `DockerBuild - Windows` CI job starts
  the ltsc2022 image, waits for `/api/Version`, checks the GPUI index, and
  verifies `c:\smtp4dev\database.db` was written by `ContainerUser` (local
  validation of Windows containers is unavailable on the WSL/Linux Docker
  daemon used for development).
- `docker buildx imagetools create` successfully created and pushed a
  four-platform index and moving tags (`latest`, `v4`, `v4.0`, `prerelease`)
  to a local registry, exercising the same command shape used by the release
  workflow. `docker compose config` parsed `docker-compose.yml` successfully.

## IIS hosting compatibility

Windows server archives include a `web.config` that runs `smtp4dev.exe` through
the ASP.NET Core Module V2 (`OutOfProcess`) and `noruntime` uses
`dotnet .\smtp4dev.dll`. The binary honors `ASPNETCORE_PORT` and
`ASPNETCORE_APPL_PATH` from ANCM and keeps IIS data under `<site>/smtp4dev`
(matching upstream in-process hosting) unless `--baseappdatapath` is supplied.

## Local verification without publishing

```powershell
# Build release server + stage and smoke-test a Windows archive
cargo build --locked --release -p smtp4dev-cli --bin smtp4dev
.\scripts\package-release.ps1 -Tag 4.0.0-test -Platform win-x64 -OutputDir out/win-x64 -Smtp4devExe target/release/smtp4dev.exe
.\scripts\smoke-test-archive.ps1 -ArchivePath out/win-x64/Rnwood.Smtp4dev-win-x64-4.0.0-test.zip -Platform win-x64

# Build/package the NuGet tool payload locally (stage all platform binaries under
# out/native/<rid>, using win-x64/win-arm64/linux-x64/linux-arm64/linux-arm/
# linux-musl-x64/osx-x64/osx-arm64; the payload is ~145 MB and stays below the
# NuGet package size limit)
.\scripts\package-release.ps1 -Tag 4.0.0-test -Platform tool-payload -OutputDir out/tool -NativeRootDir out/native
dotnet pack compat/legacy-tool/Smtp4dev.LegacyLauncher.csproj -c Release -p:Version=4.0.0-test "-p:PayloadZip=$PWD/out/tool/payload.zip" -o out/nuget
dotnet tool install --tool-path out/tool-install --add-source out/nuget Rnwood.Smtp4dev --version 4.0.0-test
out/tool-install/smtp4dev.exe --help
```

The CI workflow builds all server RIDs, the WASM bundle, all desktop archives
(Windows x64/ARM64, Linux x64/ARM64, macOS Intel/Apple Silicon), the
NuGet/noruntime payloads and Docker images, then publishes the GitHub release,
WinGet updates (currently disabled in the Rust workflow), NuGet package and
Docker moving tags.
