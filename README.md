# <img src='assets/logo.png' alt='logo'/>
**smtp4dev - the fake SMTP email server for development and testing.**

[Website](https://smtp4dev.github.io/) · [Documentation](https://smtp4dev.github.io/docs/) · [Email testing guides](https://smtp4dev.github.io/guides/)

A dummy SMTP server for Windows, Linux, macOS and Docker. Lets you test your application without spamming your real customers.

## v4: Rust rewrite

smtp4dev v4 is a feature-matched, drop-in Rust rewrite of the original .NET implementation. It keeps the same APIs, CLI options, environment variables, `appsettings.json` settings, SQLite database schema/migrations and SMTP/IMAP/POP3 behaviour plus a set of intentional protocol/UI improvements documented below, so existing v3 installations can upgrade without changing their data or configuration, except that [remote access is now off by default](#remote-access-is-off-by-default-read-this-before-upgrading-from-3x). The original .NET implementation is preserved on the [`V3` branch](https://github.com/smtp4dev/smtp4dev/tree/V3). **`V3` is the stable line for now until we get feedback on v4**, and for now every feature and bug fix must consider both `V3` (.NET) and `master` (v4 Rust); see [CONTRIBUTING.md](CONTRIBUTING.md).

Why the move to Rust:
- **Fast and lightweight:** native binaries start quickly and use less memory, with no .NET runtime needed for standalone downloads.
- **One UI for desktop and browser:** the shared Fluent 2 interface is written once in Rust and runs both as a native desktop app (Windows, Linux and macOS) and in the browser via WebAssembly.
- **Same behaviour, fewer moving parts:** SMTP, IMAP, POP3, TLS, scripting, spam/grammar/HTML analysis and the REST/SignalR APIs live in one self-contained Rust workspace, released through the same WinGet, Docker Hub, GitHub Releases and NuGet channels.

See [RELEASING.md](RELEASING.md) for release channels and upgrade details, and [tests/parity/README.md](tests/parity/README.md) for parity coverage and known limitations.

## Remote access is off by default (read this before upgrading from 3.x)

> [!IMPORTANT]
> **Outside containers, the SMTP, IMAP and POP3 servers now accept connections from this computer only.**
>
> **Who is affected:** anyone whose native install (command line, desktop app, Windows service or IIS) receives mail from, or is read by, **another machine**. That includes a shared team server, applications in VMs, WSL or containers sending to smtp4dev on the host, and **most users upgrading from 3.x**, because 3.x did not write its old default to the settings file.
>
> **To restore remote access, set `AllowRemoteConnections` to `true`** in any one of these ways:
> - command line: `--allowremoteconnections`
> - environment: `ServerOptions__AllowRemoteConnections=true`
> - `appsettings.json`: `{ "ServerOptions": { "AllowRemoteConnections": true } }`
> - Settings page: **Allow remote connections** (from the computer running smtp4dev)
>
> Captured mail needs no authentication by default, so when allowing remote access also set `AuthenticationRequired` and add users unless you trust the network.

What does not change:

- **Containers** (the official images and others that smtp4dev detects) still listen on all interfaces, so published ports keep working.
- **The web interface and API** already listen on `localhost` only for native installs, and on all interfaces in the official images.
- An `AllowRemoteConnections` or `BindAddress` value you have set yourself keeps its meaning.

With Docker, what is exposed is decided by how you publish ports. `-p 25:25` or `--network host` still makes unauthenticated mail reachable from your network; use `-p 127.0.0.1:25:25` to keep it on your computer. The sample [docker-compose.yml](docker-compose.yml) does this. If you use your own image and runtime that smtp4dev does not detect as a container, set `ServerOptions__AllowRemoteConnections=true`.

smtp4dev logs a warning at startup when mail or the web interface is reachable from other machines without authentication.

## Prerequisites

### Standalone Desktop and Server downloads
The GitHub release archives for Desktop and Server are self-contained: no .NET runtime, Rust toolchain, Docker or external database server is required. They still rely on the operating system components below.

- **Windows x64 / ARM64:** Windows 10 or 11 (64-bit). The Desktop edition requires a Direct3D 11-capable graphics driver and the Microsoft Edge WebView2 Runtime for HTML message preview (included with Windows 11 and current Windows 10; install it separately if missing). The Server edition runs from a terminal and needs no graphical libraries; use the browser UI or the terminal UI (`--tui`).
- **Linux x64 / ARM64 / ARM 32-bit (glibc builds):** glibc 2.35+ (for example Ubuntu 22.04+ or Debian 12+). The Linux ARM64 Desktop build requires glibc 2.39+ (Ubuntu 24.04+). The **Linux MUSL x64** Server build is the portable option for older or non-glibc distributions such as Alpine. The Desktop edition additionally requires a desktop environment with GTK 3, WebKitGTK 4.1 (`libwebkit2gtk-4.1`, not 4.0), libsoup 3, Vulkan/EGL/OpenGL, and Wayland or X11 libraries (`libwayland-client`, `libwayland-egl`, `libxcb`, `libX11`, `libxkbcommon`, `libxkbcommon-x11`); these libraries are not bundled with the archive. The Server edition has no GUI library requirements.
- **macOS:** Intel x64 builds target macOS 10.12+ and Apple Silicon ARM64 builds target macOS 11.0+; use a current macOS release. The Desktop edition uses the built-in WKWebView and Metal; no extra webview package is needed.

### Browser web interface
The browser/WASM UI prefers **WebGPU** and automatically falls back to **WebGL2** when WebGPU is unavailable (for example no `navigator.gpu`, no adapter, or WebGPU initialization failure). Use a current browser with WebGL2 enabled (current Microsoft Edge or Google Chrome recommended). The SMTP, IMAP and POP3 servers, REST API and terminal UI (`--tui`) do not require a browser or GPU. A browser without either WebGPU or WebGL2 cannot start the GPUI web canvas.

### Compatibility downloads and package managers
- **No runtime (`Rnwood.Smtp4dev-noruntime-<tag>.zip`):** requires the **.NET 10 Runtime** (or .NET 10 SDK) on Windows, Linux or macOS. The archive includes the native smtp4dev binaries for supported platforms, but uses the installed .NET runtime to launch them via `dotnet smtp4dev.dll`.
- **.NET tool (`Rnwood.Smtp4dev`):** requires the **.NET 10 SDK** to install or update (`dotnet tool install -g Rnwood.Smtp4dev` / `dotnet tool update -g Rnwood.Smtp4dev`) and the .NET 10 runtime to run.
- **WinGet (`Rnwood.Smtp4dev` and `Rnwood.Smtp4dev.Desktop`):** requires Windows 10 or 11 with WinGet (App Installer) available.
- **Docker:** requires Docker Engine or Docker Desktop. The Linux images run under Linux containers on amd64 or arm64; the Windows images require Windows containers on a compatible host using the `windows-ltsc2019-amd64` or `windows-ltsc2022-amd64` image. No host .NET runtime is needed.

### Building from source
Requires a current stable Rust toolchain (edition 2024), plus:

- **Windows:** MSVC C++ Build Tools and the Windows SDK, including `fxc.exe` for GPUI shaders.
- **Linux Desktop:** `pkg-config libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev libx11-dev libx11-xcb-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig1-dev libfreetype6-dev libvulkan-dev libegl1-mesa-dev libgl1-mesa-dev libxdo-dev` (Ubuntu 22.04 package names).
- **macOS:** Xcode Command Line Tools.
- **Web UI bundle:** the `wasm32-unknown-unknown` Rust target and matching `wasm-bindgen-cli` 0.2.131.
- **Compatibility launcher / `noruntime` packaging:** .NET 10 SDK.
- CI/test scripts also use Python 3, PowerShell 7 and Docker for container validation.

smtp4dev supports many advanced features:
- OpenAPI/Swagger API and SignalR notifications
- SMTP with TLS (`StartTls`/`ImplicitTls`), `AUTH PLAIN`/`LOGIN`/`CRAM-MD5`/`XOAUTH2`/`SCRAM-SHA-256`/`SCRAM-SHA-1`/`ANONYMOUS`, `8BITMIME`, `SMTPUTF8`, early `SIZE` enforcement, `PIPELINING`, `CHUNKING`/`BDAT`, `DSN`, `ENHANCEDSTATUSCODES`, and `VRFY`/`EXPN`/`HELP`
- IMAP4rev1 with configurable TLS (`None`/`StartTls`/`ImplicitTls`), persistent message flags, deferred `\Deleted`/`EXPUNGE`, full `SEARCH` criteria, `IDLE` live updates, special-use folders, `MOVE`/`UID MOVE`, `UIDPLUS` (`COPYUID`/`APPENDUID`/`UID EXPUNGE`), `LITERAL+`, `AUTHENTICATE PLAIN`/`XOAUTH2`/`OAUTHBEARER`, and `NAMESPACE`/`GETQUOTA`/`GETQUOTAROOT`
- POP3 with TLS (`StartTls`/`ImplicitTls`), `USER`/`PASS`, `APOP`, SASL `AUTH PLAIN`/`XOAUTH2`, `TOP`, transactional `DELE` (committed on `QUIT`), working `RSET`, `UIDL`, `LIST`, `RETR`, `NOOP`, and extended `CAPA`
- SMTP, IMAP, POP3 and web session logging
- Terminal User Interface (TUI) mode for terminal and SSH environments
- UTF8 support
- Viewport size switcher to simulate mobile etc, dark-mode preview, zoom and rotation
- Multipart MIME inspector
- HTML compatibility report and HTML validation
- TLS/SSL with implicit and STARTTLS modes and auto self-signed cert generation
- Authentication for SMTP, IMAP, POP3, web and API
- Multiple mailboxes along with rules to control what message goes where
- Reply, compose and relay messages (requires a configured relay SMTP server), including automatic-relay rules
- Scripting expressions including error simulation
- Background message analysis (spam, grammar, HTML compatibility and HTML validation) with rolled-up warnings in the message list and Analysis tab, exposed through the REST API
- Shared Fluent 2 UI for native desktop and browser/WASM with resizable split panes, compact 3-row lists, browser/native new-message notifications, first-run Getting Started dialog, API/Help/Issues links, and Docker-aware port guidance
- Docker support with container port detection, welcome/settings guidance, published-port hiding and configuration for exposed ports

## Protocol features and extensions (Rust 4.x)

### SMTP

- **Transport security:** `--tlsmode=None|StartTls|ImplicitTls` with user-supplied certificates, certificate store thumbprints or auto-generated self-signed certificates.
- **Authentication:** configurable per transport security through `--SmtpAuthTypesNotSecure` / `--SmtpAuthTypesSecure` (also `ServerOptions__SmtpEnabledAuthTypesWhenNotSecureConnection` / `WhenSecureConnection`). Supported mechanisms: `PLAIN`, `LOGIN`, `CRAM-MD5`, `XOAUTH2`, `SCRAM-SHA-256`, `SCRAM-SHA-1` and `ANONYMOUS`. `XOAUTH2` uses `OAuth2Authority`/`OAuth2Audience`/`OAuth2Issuer`.
- **EHLO extensions:** `8BITMIME`, `SIZE`/`SIZE=<limit>`, `SMTPUTF8`, `PIPELINING`, `CHUNKING`, `DSN`, `ENHANCEDSTATUSCODES`, `STARTTLS` when enabled, and `AUTH=...`/`AUTH ...` for enabled mechanisms.
- **Early size checks:** `MAIL FROM:... SIZE=<n>` is rejected with `552` before `DATA` when it exceeds `--maxmessagesize`; actual message size is also enforced during `DATA` and `BDAT`.
- **Extended message transfers:** `BDAT <n> [LAST]` chunked message delivery with `CHUNKING`; pipelined `MAIL`/`RCPT`/`DATA` commands with `PIPELINING`.
- **Delivery status notifications:** `MAIL FROM` accepts `RET=FULL|HDRS` and `ENVID=...`; `RCPT TO` accepts `NOTIFY=SUCCESS,FAILURE,DELAY,NEVER` and `ORCPT=...`.
- **Enhanced replies:** single-line command replies include enhanced status codes (for example `250 2.0.0`, `552 5.3.4`) when `ENHANCEDSTATUSCODES` is advertised.
- **Utility verbs:** `HELP` (`214`), `VRFY` (`252`), `EXPN` (`502`).
- **Standard commands:** `HELO`, `EHLO`, `MAIL`, `RCPT`, `DATA`, `BDAT`, `RSET`, `NOOP`, `STARTTLS`, `AUTH`, `QUIT`.

### IMAP

- **TLS:** new `--imaptlsmode=None|StartTls|ImplicitTls` option (also `ServerOptions__ImapTlsMode`, `ServerOptions:ImapTlsMode`, `/api/Server` `imapTlsMode`, and Settings → IMAP Server → TLS mode). IMAP shares the SMTP TLS certificate/protocol/cipher configuration (`TlsCertificateStoreThumbprint`, `TlsCertificate`, `TlsCertificatePrivateKey`, `TlsCertificatePassword`, `SslProtocols`, `TlsCipherSuites`), all editable from Settings → SMTP Server and `/api/Server` as well as CLI/environment/`appsettings.json`. `STARTTLS` is advertised only in plain mode when enabled and omitted after TLS is established; implicit TLS negotiates before the greeting.
- **Authentication:** `LOGIN`, plus `AUTHENTICATE PLAIN`, `AUTHENTICATE XOAUTH2` and `AUTHENTICATE OAUTHBEARER` (OAuth mechanisms use the same `OAuth2*` options as SMTP). `CAPABILITY` advertises `AUTH=PLAIN XOAUTH2 OAUTHBEARER`, `SASL-IR` and `STARTTLS` when applicable.
- **Session/state:** `CAPABILITY`, `NOOP`, `IDLE`, `ENABLE UTF8=ACCEPT`, `LOGOUT`, `LOGIN`, `AUTHENTICATE`, `STARTTLS`.
- **Mailboxes/folders:** `LIST`, `LSUB`, `STATUS`, `SELECT`, `EXAMINE`, `CREATE`, `RENAME`, `DELETE`, `SUBSCRIBE`, `UNSUBSCRIBE`, `NAMESPACE`, `GETQUOTA`, `GETQUOTAROOT`. Defaults include `INBOX`, `Sent`, `Drafts`, `Trash`, `Junk` and `Archive`; `LIST` reports `\Sent`, `\Drafts`, `\Trash`, `\Junk`, `\Archive` and `SPECIAL-USE` is advertised.
- **Live updates:** `IDLE` subscribes to server change events and pushes `EXISTS` / `EXPUNGE` updates while idling, in addition to `NOOP`/`CHECK` synchronisation.
- **Messages/flags:** `SELECT`, `FETCH`, `UID FETCH`, `STORE`, `UID STORE`, `SEARCH`, `UID SEARCH`, `COPY`, `UID COPY`, `MOVE`, `UID MOVE`, `UID EXPUNGE`, `EXPUNGE`, `CLOSE`, `CHECK`.
  - Persistent flags stored per message: `\Seen`, `\Deleted`, `\Flagged`, `\Answered`, `\Draft` and keywords.
  - `STORE \Deleted` marks messages until `EXPUNGE` or `CLOSE` (commits on expunge/close), and `UID EXPUNGE` expunges only matching UIDs.
  - `MOVE`/`UID MOVE` copies and removes source messages in one operation, with `COPYUID` responses.
- **FETCH data items:** `FLAGS`, `UID`, `INTERNALDATE`, `RFC822.SIZE`, `ENVELOPE`, `BODY`, `BODYSTRUCTURE`, `RFC822`, `RFC822.HEADER`, `RFC822.TEXT`, `BODY[...]`/`BODY.PEEK[...]` (including `HEADER`, `TEXT`, `MIME`, `HEADER.FIELDS`/`HEADER.FIELDS.NOT` and partial `<offset.count>` ranges).
- **SEARCH:** `ALL`, `SEEN`, `UNSEEN`, `ANSWERED`, `UNANSWERED`, `FLAGGED`, `UNFLAGGED`, `DELETED`, `UNDELETED`, `DRAFT`, `UNDRAFT`, `NEW`, `OLD`, `RECENT`, `FROM`, `TO`, `CC`, `BCC`, `SUBJECT`, `BODY`, `TEXT`, `HEADER`, `KEYWORD`, `UNKEYWORD`, `BEFORE`, `ON`, `SINCE`, `SENTBEFORE`, `SENTON`, `SENTSINCE`, `LARGER`, `SMALLER`, `YOUNGER`, `OLDER`, `UID`, `NOT`, `OR`, and parenthesized groups, with `CHARSET US-ASCII|UTF-8`.
- **APPEND/literals:** synchronizing literals `{n}` and `LITERAL+` non-synchronizing literals `{n+}`, with `APPENDUID` responses and persistent flags from the `APPEND` flags list.
- **UIDPLUS/MOVE:** capabilities `UIDPLUS`, `MOVE`, `LITERAL+`; `COPYUID` and `APPENDUID` responses; `UID EXPUNGE` and message moves.

### POP3

- **Transport security:** `--pop3tlsmode=None|StartTls|ImplicitTls` with `STLS` advertised in `CAPA` when `StartTls` is enabled. POP3 shares the TLS certificate/protocol/cipher configuration with SMTP and IMAP. `Pop3SecureConnectionRequired` / `--pop3secureconnectionrequired` rejects `USER`, `PASS`, `APOP` and `AUTH` on plain connections until `STLS`/implicit TLS is established.
- **Authentication:** `USER`/`PASS`, `APOP` (challenge in greeting), SASL `AUTH PLAIN` and `AUTH XOAUTH2`. When authentication is not required, any credentials are accepted as before; when `--authenticationrequired` is set, configured users are validated (and OAuth tokens when an authority is configured).
- **Transactions:** `STAT`, `LIST [msg]`, `UIDL [msg]`, `RETR <msg>`, `TOP <msg> <lines>`, `DELE <msg>`, `RSET`, `NOOP`, `QUIT`, `CAPA`.
  - `DELE` marks messages deleted in the current session; `STAT`/`LIST`/`UIDL` hide marked messages, `RSET` restores them, and the deletion commits to the database only on `QUIT`.
  - `TOP` returns headers plus the requested number of body lines with dot-stuffing and all validation errors (`Not authenticated`, `Invalid arguments`, `Invalid message id`, `Invalid line count`, `No such message`).
- **CAPA:** advertises `USER`, `TOP`, `UIDL`, `SASL PLAIN XOAUTH2`, `PIPELINING`, `EXPIRE NEVER`, `IMPLEMENTATION smtp4dev`, and `STLS` when configured.

### REST API and scripting

- All `/api/*` endpoints remain compatible; invalid `/api/Messages` `sortColumn` values now return `400 Bad Request` with the accepted column list instead of the old `500`. `/api/Server` additionally exposes the new IMAP TLS mode (`imapTlsMode`), `maxMessageSize`, and the shared TLS certificate/protocol/cipher settings (`tlsCertificateStoreThumbprint`, `tlsCertificate`, `tlsCertificatePrivateKey`, `tlsCertificatePassword`, `sslProtocols`, `tlsCipherSuites`) so they are editable from the shared Settings UI and persist to `appsettings.json`.
- `PUT /api/Messages` (EML import) takes an optional `folderName` query parameter (default `INBOX`), and the web and desktop UIs import into the folder being viewed. A folder the mailbox does not have returns `404` and nothing is created or stored; `INBOX` and `Sent` belong to every mailbox. An unknown mailbox is still created.
- Session/flag/port/Docker behavior is exposed through the existing REST DTOs; new IMAP TLS setting is exposed as `imapTlsMode` in `/api/Server` and persists in `appsettings.json` as `ImapTlsMode`.

## Configuration additions

| Setting | CLI | Environment | `appsettings.json` | Notes |
| --- | --- | --- | --- | --- |
| IMAP TLS mode | `--imaptlsmode=StartTls` | `ServerOptions__ImapTlsMode=StartTls` | `ServerOptions.ImapTlsMode` | `None` (default), `StartTls`, `ImplicitTls`; also editable from Settings UI / `/api/Server` |
| SMTP auth mechanism lists | `--SmtpAuthTypesNotSecure=...`, `--SmtpAuthTypesSecure=...` | `ServerOptions__SmtpEnabledAuthTypesWhenNotSecureConnection`, `...WhenSecureConnection` | same keys under `ServerOptions` | Adds `SCRAM-SHA-256`, `SCRAM-SHA-1`, `ANONYMOUS` alongside existing mechanisms; Settings UI provides checkbox groups for all supported mechanisms |
| Message size limit | `--maxmessagesize=<bytes>` | `ServerOptions__MaxMessageSize` | `ServerOptions.MaxMessageSize` | Now enforced against declared `MAIL FROM SIZE`, actual `DATA` and `BDAT` size; exposed as `maxMessageSize` in `/api/Server` and Settings → SMTP Server |
| TLS certificate and protocol settings | `--tlscertificatestorethumbprint=...`, `--tlscertificate=...`, `--tlscertificateprivatekey=...`, `--tlscertificatepassword=...`, `--sslprotocols=...`, `--tlsciphersuites=...` | `ServerOptions__TlsCertificate*`, `ServerOptions__SslProtocols`, `ServerOptions__TlsCipherSuites` | same keys under `ServerOptions` | Shared by SMTP, IMAP and POP3; exposed in `/api/Server` and Settings → SMTP Server (certificate password masked) |
| POP3 secure connection requirement | `--pop3secureconnectionrequired` | `ServerOptions__Pop3SecureConnectionRequired` | `ServerOptions.Pop3SecureConnectionRequired` | Rejects POP3 `USER`/`PASS`/`APOP`/`AUTH` until TLS is established; configurable in Settings → POP3 Server |
| POP3 TLS mode | `--pop3tlsmode=StartTls` | `ServerOptions__Pop3TlsMode=StartTls` | `ServerOptions.Pop3TlsMode` | `None`, `StartTls` (`STLS`), `ImplicitTls`; shares TLS certificate settings with SMTP/IMAP |
| OAuth2 token validation | `--oauth2authority=...`, `--oauth2audience=...`, `--oauth2issuer=...` | `ServerOptions__OAuth2*` | `ServerOptions.OAuth2*` | Applies to SMTP `XOAUTH2`, IMAP `XOAUTH2`/`OAUTHBEARER` and POP3 `XOAUTH2`; editable in Settings → SMTP Server |
| Docker detection | — | `DOTNET_RUNNING_IN_CONTAINER=true` | — | All shipped Dockerfiles set this; Linux also auto-detects `/.dockerenv`, `/run/.containerenv` and container cgroups |
| Compiled scanner cache | — | `SMTP4DEV_WASM_CACHE_DIR=<folder>` | — | The spam and grammar scanners are compiled on first use after an install or upgrade and then loaded from here. Defaults to `%LOCALAPPDATA%\smtp4dev\wasm-cache` (Windows), `~/Library/Caches/smtp4dev/wasm-cache` (macOS) or `~/.cache/smtp4dev/wasm-cache` (Linux). `SMTP4DEV_WASM_CACHE_DIR` chooses another folder, and the scanners go in its `smtp4dev-v4-compiled-scanners` subfolder; other files in the chosen folder are left alone. The folder holds native code, so only the user running smtp4dev may be able to write to it. In the Linux container it is `/root/.cache/smtp4dev/wasm-cache`, which is lost when the container is recreated unless you mount a volume there |

## User interface features

- **Shared Fluent 2 UI:** the same GPUI Fluent interface runs natively on Windows, Linux and macOS and in the browser via WebAssembly.
- **Resizable split layout:** message list/details and sessions list/details can be resized and switched between side-by-side (left/right) and stacked (top/bottom). Percentages are saved under `messagelist-panelsize` and `sessionlist-panelsize`; orientation is saved under `listdetail-orientation` and both orientations share the saved sizes.
- **Compact narrow lists:** message and session lists use compact 3-row entries in narrow panes, with 3-line ellipsis behavior; wider layouts use full table columns.
- **New-message notifications:** browser builds use the Web Notifications API (permission requested on first use) and native builds use GPUI `SystemNotification`; new messages are tracked through `/api/Messages/new`, with sender/subject details, click-to-open behavior and notification close handling.
- **Getting Started dialog:** shown only on a fresh local installation with `getting-started-seen` unset and an empty server (zero sessions/messages). It:
  - shows SMTP host/port/TLS/auth, Web interface address/encryption/auth, optional IMAP/POP3 host/port/TLS/auth;
  - hides container ports and displays a Docker notice advising users to check container configuration for exposed ports when running in Docker;
  - provides a single **Configure your application** CTA linking to the applications guides index, a **Documentation** link, **API information** link in the Web interface tile, **Settings** action (closes the dialog and opens Settings), and **Get started** primary action;
  - marks itself seen on dismissal or automatically when the first SMTP session starts.
- **Docker-aware Settings:** when running in Docker, SMTP, IMAP and POP3 port settings show a container-port warning near each port setting; container ports are locked against edits because they must be changed through container port mappings.
- **Navigation:** Mailboxes, Server (Sessions, Server Log), Settings, API, Help and Issues links.
- **Settings:** redesigned Windows 11-style two-pane layout with a vertical section sidebar (General, SMTP/IMAP/POP3, Message Relay, Users, Mailboxes, User Settings and Desktop), grouped setting cards with plain-language descriptions, inline lock/context info, and live dirty/read-only badges. Comma-separated lists were replaced with friendlier controls: radio groups for TLS/transport modes and appearance, checkbox groups for SMTP auth mechanisms and SSL/TLS protocols, removable tag chips plus an add field for TLS cipher suites, and masked secret inputs. Saving updates the running servers immediately and shuts down previous listeners cleanly so new ports, TLS, auth and size limits apply without restarting the process.

## Intentional differences from .NET 3.21.0

The Rust implementation fixes several compatibility quirks deliberately. See `tests/parity/README.md` for the full list and coverage; highlights:
- POP3 `TOP` is implemented (reference advertised it but returned `-ERR Unknown command`), `DELE` is deferred until `QUIT`, `RSET` restores deleted messages, `APOP`/SASL are available, `Pop3SecureConnectionRequired` is enforced for plain connections, and `USER`/`PASS` credentials are validated against configured users when authentication is required (fixing GHSA-v26h-mjqm-x6cc; v3 accepted any password after `USER <name>`).
- IMAP has TLS (`ImapTlsMode`), live IDLE updates, persistent flags, deferred `\Deleted`/`EXPUNGE`, complete SEARCH criteria, special-use folders, MOVE/UIDPLUS/LITERAL+, AUTHENTICATE mechanisms and NAMESPACE/quota replies. Brand-new mailboxes get `INBOX`, `Sent`, `Drafts`, `Trash`, `Junk` and `Archive`, so `/api/Messages/folders` returns those extra folders for new mailboxes; existing/upgraded 3.x mailboxes keep their original folder set.
- SMTP adds early SIZE checks, PIPELINING/CHUNKING/BDAT/DSN/ENHANCEDSTATUSCODES, SCRAM-SHA-256/SHA-1/ANONYMOUS auth, and VRFY/EXPN/HELP.
- Invalid `/api/Messages` `sortColumn` returns `400` instead of `500`.
- `/api/Server` and the Settings UI additionally expose `imapTlsMode`, `maxMessageSize` and the shared TLS certificate/protocol/cipher fields; the TUI preserves a non-default `ImapTlsMode` when saving settings.
- `/api/Version` reports the Rust 4.x build version instead of pretending to be the 3.21.0 baseline.
- With `--baseappdatapath` (and without `--nousersettings`), settings saved through the UI/API are persisted to `<baseappdatapath>/appsettings.json`, the file startup reads, so changes survive restart; the reference writes to `%APPDATA%\smtp4dev\appsettings.json` and loses changes in that mode. Saved files are compact non-default overlays like the reference, excluding CLI/environment-only overrides such as `--recreatedb`.
- With `--nousersettings`, the user settings file is neither loaded nor written: settings are read-only and the SMTP server cannot be started or stopped from the UI/API. The reference saves to the default user settings file in that case.
- The database keeps the reference schema and 26 migrations, adds the message-list index migration described below, and adds a nullable `Messages.ImapFlags` extension column for persistent IMAP flags (no extra migration row). The RSS `\Seen` flag is reconciled with `IsUnread` when a shared database was last modified by 3.x.
- **Back up your database before upgrading if you may want to go back to 3.x.** Faster message lists add the `20261210072101_AddMessageListIndexes` migration, and once this version has opened a database, 3.x releases without [#2179](https://github.com/smtp4dev/smtp4dev/pull/2179) will refuse to open it.
- Docker files set `DOTNET_RUNNING_IN_CONTAINER=true`; container ports show guidance and lock consistently (including `pop3Port`).
- `/api/v1/swagger.json` is generated code-first with `utoipa` (paths, operation IDs, parameters, typed component schemas including reference schema names `Message2`/`Session2`/`PagedResultOf*`, request bodies, responses and Basic auth scheme) and normalized to OpenAPI 3.0.0 to match the reference document; `/api` serves embedded Swagger UI assets offline (no CDN).

*If you're looking for the older v2 Windows only GUI version. [Grab it here](https://github.com/smtp4dev/smtp4dev/releases/tag/v2.0.10).*

## How smtp4dev Compares

There are several fake SMTP servers available for development and testing. Here's how smtp4dev stacks up against other popular options:

| Feature | smtp4dev | MailHog¹ | MailCatcher² | MailDev³ | FakeSMTP⁴ |
|---------|----------|----------|-------------|---------|-----------|
| **Web Interface** | ✅ Advanced | ✅ Basic | ✅ Basic | ✅ Basic | ❌ Desktop GUI |
| **Terminal UI (TUI)** | ✅ Messages and sessions | ❌ | ❌ | ❌ | ❌ |
| **SMTP Server** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **IMAP Server** | ✅ | ❌ | ❌ | ❌ | ❌ |
| **API (REST/OpenAPI)** | ✅ Swagger docs | ✅ Basic⁵ | ✅ RESTful⁶ | ✅ Basic⁷ | ❌ |
| **HTML Email Rendering** | ✅ Advanced | ✅ Basic | ✅ Basic | ✅ Basic | ❌ |
| **HTML Compatibility Reports** | ✅ | ❌ | ❌ | ❌ | ❌ |
| **Responsive Email Testing** | ✅ Viewport switcher | ❌ | ❌ | ✅ Resizable⁸ | ❌ |
| **MIME Parts Inspector** | ✅ | ❌ | ❌ | ❌ | ❌ |
| **SMTP Session Logging** | ✅ Detailed | ❌ | ❌ | ❌ | ❌ |
| **TLS/SSL Support** | ✅ Auto-cert generation | ❌ | ❌ | ✅ Basic⁹ | ❌ |
| **Authentication** | ✅ | ✅ Basic¹⁰ | ❌ | ✅ Basic¹¹ | ❌ |
| **Multiple Mailboxes** | ✅ With rules | ❌ | ❌ | ❌ | ❌ |
| **Message Relay** | ✅ With rules | ✅ Basic¹² | ❌ | ✅ Basic¹³ | ❌ |
| **Message Composition** | ✅ | ❌ | ❌ | ❌ | ❌ |
| **Scripting & Error Simulation** | ✅ | ✅ Limited¹⁴ | ❌ | ❌ | ❌ |
| **Dark Mode** | ✅ | ❌ | ❌ | ❌ | ❌ |
| **Cross-Platform** | ✅ Rust native | ✅ Go | ✅ Ruby | ✅ Node.js | ✅ Java |
| **Docker Support** | ✅ | ✅ | ✅ | ✅ | ❌ |

### Sources

1. [MailHog GitHub Repository](https://github.com/mailhog/MailHog) - Features verified from official documentation
2. [MailCatcher GitHub Repository](https://github.com/sj26/mailcatcher) - Features verified from official documentation  
3. [MailDev GitHub Repository](https://github.com/maildev/maildev) - Features verified from official documentation
4. [FakeSMTP GitHub Repository](https://github.com/Nilhcem/FakeSMTP) - Features verified from official documentation
5. MailHog API: [APIv1](https://github.com/mailhog/MailHog/blob/master/docs/APIv1.md) and [APIv2](https://github.com/mailhog/MailHog/blob/master/docs/APIv2.md) documentation
6. MailCatcher API: RESTful URLs documented in [README](https://github.com/sj26/mailcatcher#api) but no formal API documentation
7. MailDev API: [REST API documentation](https://github.com/maildev/maildev/blob/master/docs/rest.md)
8. MailDev responsive testing: ["Test responsive emails with resizable preview pane"](https://github.com/maildev/maildev#features)
9. MailDev TLS/SSL: [SSL options documented](https://github.com/maildev/maildev#usage) (`--incoming-secure`, `--incoming-cert`, `--incoming-key`)
10. MailHog authentication: [HTTP basic authentication](https://github.com/mailhog/MailHog/blob/master/docs/Auth.md) for UI and API
11. MailDev authentication: [Authentication options](https://github.com/maildev/maildev#usage) (`--incoming-user/pass`, `--web-user/pass`)
12. MailHog relay: ["Release messages to real SMTP servers"](https://github.com/mailhog/MailHog#features)
13. MailDev relay: ["Ability to relay email to an upstream SMTP server"](https://github.com/maildev/maildev#features) with auto-relay mode
14. MailHog scripting: [Chaos Monkey for failure testing](https://github.com/mailhog/MailHog/blob/master/docs/JIM.md)

### Why Choose smtp4dev?

**For Advanced Development & Testing**: If you need comprehensive email testing capabilities, smtp4dev offers features not found in other tools like HTML compatibility analysis, responsive design testing, and detailed SMTP session logging.

**For Production-Like Testing**: With IMAP support, TLS/SSL, authentication, and multiple mailboxes, smtp4dev can simulate real email server behavior more accurately.

**For Team Workflows**: The advanced web interface, API documentation, and message relay capabilities make smtp4dev ideal for development teams and CI/CD pipelines.

**For Modern Email Development**: Responsive email testing, HTML validation, and compatibility reports help ensure your emails work across all clients and devices.

> <a style="float: right" href="https://www.patreon.com/bePatron?u=38204828" data-patreon-widget-type="become-patron-button"><img alt='Become a Patron' src='https://c5.patreon.com/external/logo/become_a_patron_button.png' height="30px"></a> <a  style="float: right" href='https://www.paypal.me/rnwood'><img alt='Donate' src='https://www.paypalobjects.com/webstatic/en_US/btn/btn_donate_pp_142x27.png'/></a> *If you find smtp4dev useful, please consider supporting further development by making a donation*
> .


## Getting Started
[Installation Instructions](https://smtp4dev.github.io/docs/installation/)

[Configuration](https://smtp4dev.github.io/docs/configuration/)

[Configuring your programs to send mails to smtp4dev](https://smtp4dev.github.io/docs/configuring-clients/)

[API](https://smtp4dev.github.io/docs/api/)

[📚 **View Full Documentation**](https://smtp4dev.github.io/docs/)

[🧭 **Email Testing Guides** — step-by-step setup for popular frameworks, apps and tools](https://smtp4dev.github.io/guides/)

## Security
**⚠️ Docker Users**: Please read [Docker Security Guidelines](https://smtp4dev.github.io/docs/docker-security/) to prevent accidental public exposure of your smtp4dev instance to the world!


## Keeping users out of each other's mailboxes

By default every user can read every mailbox. To give each user only their own:

1. Turn on web authentication (`WebAuthenticationRequired`) and protocol authentication (`AuthenticationRequired`).
2. Define the users, each with a `DefaultMailbox`, and mark at least one as an admin with `IsAdmin`.
3. Turn on `RestrictUsersToOwnMailbox` (`--restrictuserstoownmailbox`, `ServerOptions__RestrictUsersToOwnMailbox=true`, `appsettings.json` or Settings > General).

```json
{
  "ServerOptions": {
    "WebAuthenticationRequired": true,
    "AuthenticationRequired": true,
    "RestrictUsersToOwnMailbox": true,
    "Users": [
      { "Username": "admin", "Password": "change-me", "DefaultMailbox": "Default", "IsAdmin": true },
      { "Username": "shop", "Password": "change-me-too", "DefaultMailbox": "Shop" }
    ],
    "Mailboxes": [ { "Name": "Shop", "Recipients": "*@shop.example" } ]
  }
}
```

What this covers:

- **Web UI, REST API and live notifications:** users who are not admins can read, mark as read, analyse and delete only the messages in their default mailbox. Sessions, the server log, settings, sending, importing, replying and relaying are for admins. Admins see everything. Nothing is restricted unless web authentication is on. `--user` cannot set `IsAdmin`, so use `appsettings.json`, the environment or Settings > Users.
- **IMAP and POP3:** every user, admins included, gets their own default mailbox. Turn on `AuthenticationRequired`: without it IMAP and POP3 do not check passwords. Sessions already open keep the settings they started with until they reconnect.
- **Duplicate usernames** (ignoring case): only the first entry can log in.
- **SMTP** gives no access to stored messages. The **terminal UI** and anyone with access to the machine or its files are not restricted.

A message delivered to several mailboxes is copied to each, and every copy lists all of its recipients, **Bcc recipients included**. The restriction does not change this.

## Screenshots

### Main Message Interface
The main interface showing received emails with sender, recipient, subject, and timestamps.
![Message List Interface](screenshots/fluent-messages.png)

### HTML Email Rendering & Viewport Simulation
View HTML emails with rich formatting, including viewport size simulation for testing responsive email designs.
![Message Detail View](screenshots/fluent-message-view.png)

### HTML Compatibility Analysis
Comprehensive email client compatibility reports showing which HTML/CSS features are supported across different email clients.
![HTML Analysis View](screenshots/fluent-analysis-compatibility.png)

### Message Source
Inspect the decoded HTML or plain-text message body with syntax highlighting and line numbers for debugging.
![Message Source View](screenshots/fluent-message-source.png)

### SMTP Session Logging
View detailed SMTP session logs to debug email delivery issues and protocol interactions.
![SMTP Sessions View](screenshots/fluent-sessions.png)

### MIME Parts Inspector
Analyze multipart emails with attachments using the built-in MIME inspector.
![MIME Parts Inspector](screenshots/fluent-mime-parts.png)

### Dark Mode Support
Full dark mode support for comfortable viewing in low-light environments.
![Dark Mode Interface](screenshots/fluent-preview-dark-force.png)

### Background Message Analysis
Messages appear in the list immediately and are analysed in the background with the bundled Rspamd WebAssembly runtime, server-side HTML checks and grammar checking via the bundled multilingual LanguageTool WASI engine by default (actual LanguageTool 4.5 compiled to WebAssembly; 33 languages, English bundled, other language packs downloaded lazily on first use), with the native Harper crate (English dialects) or Off as alternatives selectable in Analysis settings (source at https://github.com/smtp4dev/languagetool-wasi). The unified **Warnings** column shows the rolled-up warning count with details on hover and updates live when analysis completes. The **Analysis** tab contains Spam, Grammar, HTML Compatibility and HTML Validation results; clicking a grammar issue highlights it in the message preview. No message content leaves the machine, and all results are available through `GET /api/Messages/{id}/analysis`. See the Analysis settings for spam scoring and grammar configuration.
![Message List with Warnings](screenshots/fluent-messages.png)
![Analysis Tab](screenshots/fluent-analysis.png)
![Grammar Analysis](screenshots/fluent-analysis-grammar.png)
![LanguageTool French Grammar Analysis](screenshots/languagetool-french-analysis.png)
![LanguageTool French Language Setting](screenshots/languagetool-french-settings.png)
![Rspamd WebAssembly Setting](screenshots/fluent-settings-analysis.png)
[![FOSSA Status](https://app.fossa.com/api/projects/git%2Bgithub.com%2Fsmtp4dev%2Fsmtp4dev.svg?type=shield)](https://app.fossa.com/projects/git%2Bgithub.com%2Fsmtp4dev%2Fsmtp4dev?ref=badge_shield)

## Contributing

We welcome contributions! Before submitting a pull request, please:

1. Read our [Contributing Guide](CONTRIBUTING.md)
2. Sign the [Contributor License Agreement](CLA.md)

## License
[![FOSSA Status](https://app.fossa.com/api/projects/git%2Bgithub.com%2Fsmtp4dev%2Fsmtp4dev.svg?type=large)](https://app.fossa.com/projects/git%2Bgithub.com%2Fsmtp4dev%2Fsmtp4dev?ref=badge_large)
