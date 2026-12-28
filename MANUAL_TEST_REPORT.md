# smtp4dev 4.0 Rust port — manual web/desktop test report

Date: 2026-12-27
Branch: `rust-port`
Reference compared against: smtp4dev `3.21.0` (downloaded release, local reference servers on ports 5301/5302)

## Scope and method

Manual testing was performed against both the browser UI (served by the Rust `smtp4dev`
server and opened in Edge via CDP) and the native GPUI desktop application on Windows
(Win32 window/input automation and screenshots). Protocol clients (SMTP/IMAP/POP3) and
REST/API calls were exercised directly against fresh temporary data directories and
compared logically with v3 behaviour and UI.

Covered areas:

- Message capture, SMTP sessions, folder counts/unread state, mark-all-read, delete selected, clear mailbox, pagination, page size, sorting, search, top/bottom vs left/right layouts, compact vs grid message lists, scrollbars.
- Message detail: compact metadata, View/Headers/Parts/Analysis/Source tabs, HTML preview (iframe/webview, sanitisation, dark-aware email detection, Auto/Auto-force/Light/Dark controls, viewport/zoom/rotate controls), plain-text fallback, attachments/download, part headers/source/raw, image part preview, analysis categories (spam, grammar, HTML compatibility, HTML validation), source syntax highlighting and Open action.
- Compose and Reply: validation, rich-text editor toolbar (heading, bold/italic/underline, link, lists, clear format), attachments in browser and native, Deliver-to-all/Bcc, reply/reply-all recipients and quoted body, send failure preservation, success close/toast.
- Import/export: multiple EML import, invalid EML handling, downloaded EML filename/content, attachment download links.
- Sessions and Server Log: session list/detail/log, clear ended sessions, pagination, log clear/filter/search/auto-scroll, source labels, colourised terminal/server logs.
- Settings: General, SMTP, IMAP, POP3, Message Relay, Users, Mailboxes, User Settings, Desktop (native); save/reload, validation errors, locked fields, expression editor and expression validation UI, user/mailbox routing, automatic and manual relay.
- Auth: SMTP auth required/optional, wrong password rejection, authenticated-user default mailbox routing, IMAP LOGIN/list/select/search/fetch/store flags, POP3 USER/PASS/STAT/LIST/UIDL/TOP/RETR, web/API Basic auth and `WWW-Authenticate`.
- Server lifecycle: stop/start server from the header status chip; ports closed/restarted; UI state.
- First-run and browser integration: loading screen while WASM loads, favicon, Getting Started dialog, notification permission/creation/click-to-open, localStorage settings.
- Native desktop: window launch, colourised console window, tray icon (square envelope), close-to-tray and restore by tray click, minimise-to-tray setting off means close exits, native HTML preview, native rich editor/webview IPC, native notifications, plain-text auto preview.
- Themes: explicit Light/Dark, Follow system with emulated OS dark/light and dynamic changes, preview Auto following app theme.

## Automated evidence run alongside manual testing

Automated commands run for the follow-up review round (all passing):

- `python tests/parity/test_review_regressions.py` - `RESULT: ALL PASS` (routes/case/trailing slashes/lowercase attachment URL, configured-port DTO, v3-shaped Server POST, compact overlay/no `--recreatedb` leakage, restart persistence, baseappdatapath/nousersettings/default APPDATA paths, static-UI auth/Basic scheme/401 shape, offline Swagger under BasePath, IPv6 localhost)
- `python tests/parity/test_gpui_attachment_e2e.py` - `RESULT: ALL PASS` (bridge-driven compose/detail/settings flows, port 0 parity, restart-surviving settings, no dark-pixel thresholds)
- `python tests/parity/test_gpui_ui_regressions_e2e.py` - `RESULT: ALL PASS` (rich editor undo/redo/paste/image-drop, inline validation focus/scroll, Back/Forward unsaved edits and log search, log clear cancel/confirm, sessions sorting, theme cycling, analysis progress, in-place attachment download exact bytes/no popup)
- `python tests/parity/test_gpui_webgl2_fallback_e2e.py` - `RESULT: ALL PASS` (with `navigator.gpu` removed, UI initializes on WebGL2, paints and connects to hub)
- `python tests/parity/test_gpui_html_preview_e2e.py` - `RESULT: ALL PASS`
- `python tests/parity/test_gpui_notifications_welcome_e2e.py` - `RESULT: ALL PASS`
- `python tests/parity/test_gpui_basepath_e2e.py` - `RESULT: ALL PASS`
- `python tests/parity/test_basepath_parity.py` - `RESULT: ALL PASS`
- `python tests/parity/test_settings_parity.py` - `RESULT: ALL PASS` (backs up/restores the real `%APPDATA%\\smtp4dev\\appsettings.json` around reference POSTs)
- `python tests/parity/test_api_operations_parity.py` - `RESULT: ALL PASS`
- `python tests/parity/test_protocol_parity.py` - `RESULT: ALL PASS`
- `python tests/parity/test_protocol_failures.py` - `RESULT: ALL PASS` (persistent `-FLAGS (\Seen)` fix normalized)
- `python tests/parity/test_scripting_parity.py` - `RESULT: ALL PASS` (documented SMTP extensions normalized)
- `python tests/parity/test_serverlog_parity.py` - `RESULT: ALL PASS` (documented `ImapTlsMode` log field normalized)
- `python tests/parity/test_cli_parity.py` - `RESULT: ALL PASS`
- `python tests/parity/test_websocket_notifications.py` - `RESULT: ALL PASS`
- `python tests/parity/test_api_parity.py` (seeded isolated ref+Rust pair) - `RESULT: ALL PASS` (session log-size difference from documented SMTP extensions normalized)
- `python tests/parity/test_db_upgrade.py` - `RESULT: ALL PASS` (updated for documented nullable `ImapFlags` extension)
- `cargo test -p smtp4dev-desktop --lib` - 24 passed, 0 failed (route/reply dedup, rich-editor XSS/CSP/allowlist, download filename/filename*/collision, analysis failed/partial summary)
- `cargo test -p smtp4dev-core --lib` - 13 passed, 0 failed (including POP3 GHSA regression, overlay diff, null filter-array and HTML doctype tests)
- `cargo test -p smtp4dev-core --test review_fixes` - 12 passed, 0 failed (v3 Server DTO defaults, global sessions sort, IMAP flag reconciliation, DB upgrade/summary tests)
- `cargo test -p smtp4dev-web --lib` - 4 passed, 0 failed (OpenAPI path/schema/parameter/body/security coverage, OpenAPI 3.0 nullable conversion, API/BasePath case-insensitive path normalization)
- `cargo check --workspace --all-targets --offline --locked` - passed

The manual browser/native checks below were performed through Edge CDP / Win32 automation and screenshots; only the listed automated suites are formal regression coverage. The GPUI browser E2E suites share `tests/parity/parity_harness.py` (isolated environment/APPDATA, free ports, polling helpers and CDP cleanup). Most recent interaction coverage uses the opt-in `?e2e=1` browser state/control bridge instead of canvas coordinates or dark-pixel thresholds; the attachment E2E still uses a few fixed coordinates for structured Users/Mailboxes controls.

## Adversarial review round (implementation and validation process)

An isolated code review, drop-in parity audit and testing-process audit challenged the implementation and the earlier validation claims. Confirmed issues were fixed:

- **Critical stored XSS in reply quotes:** reply HTML is sanitised with `ammonia` before entering the rich editor, the editor sanitises `initialHtml` before `innerHTML` assignment, and the editor document now has a nonce-based CSP blocking inline event handlers. Compose HTML also rejects non-image `data:` URLs and strips `font`/`big` consistently with the send-time sanitiser.
- **Settings persistence safety/shape:** saves start from the pre-CLI/environment configuration and persist only a compact non-default overlay, so one-shot flags such as `--recreatedb` and runtime/locked ports cannot become sticky and wipe/restart effects are avoided. `--baseappdatapath` persists into its own appsettings file subject to `--nousersettings`; default APPDATA path persists as before.
- **Sessions sorting:** sorted server-side before paging with a whitelist and active-session ordering for the Ended column; compact and grid sort controls re-query page 1.
- **Route/API compatibility:** API/BasePath matching is case-insensitive with optional trailing slashes; lowercase v3 attachment URLs resolve directly; route-supplied message/session IDs are validated and percent-encoded before API calls; settings Back/Forward no longer refetches/overwrites unsaved edits and resets to General, log search uses replace-history and single-event routing; sessions `?page=N` deep links work.
- **Auth/parity:** `WebAuthenticationRequired` now protects the UI shell, index, favicon and assets as well as API/hub (Swagger remains public); Basic scheme matching is case-insensitive; 401 shape matches the reference realm/charset with empty body. v3-shaped `POST /api/Server` without Rust-only TLS extension fields succeeds. `/api/Server` returns configured ports (including 0) like the reference. `localhost`/wildcard web listeners bind IPv4+IPv6. Swagger redirect is BasePath-aware and the Swagger UI is self-contained offline HTML (OpenAPI JSON includes `servers`).
- **Editor/UI details:** theme changes update the editor in place without discarding typed content; Undo enables immediately during snapshot debounce; paste/send allowlists align; number fields validate i32 bounds, failed server saves keep "Unsaved changes", and the top-level `users` error renders inline; server-log Clear refreshes after DELETE completes and horizontal width uses Unicode display width; analysis summary treats `failed`/`partial` as terminal and toolbar progress is labelled page-local.
- **Downloads:** native attachment filenames reject Windows reserved device names, use create-new unique writes (no TOCTOU overwrite), parse RFC 5987 `filename*`, resolve the Windows Downloads known folder/XDG user dir, and the message `.eml` Download uses the same in-place download path.
- **OpenAPI/Swagger:** replaced the hand-authored JSON summary with code-first `utoipa` + `utoipa-axum` generation: all 34 reference paths/methods and operation IDs, 39 typed component schemas (including recursive MIME parts and DTOs, with reference names `Message2`, `Session2`, `PagedResultOfMessageSummary`/`PagedResultOfSessionSummary`), query/path parameters, request bodies (text/html + multipart, EML, JSON Server/Relay), response content types and Basic auth security scheme. The document is normalized to OpenAPI 3.0.0 (nullable fields) and served with embedded `utoipa-swagger-ui` assets offline under the configured BasePath, while preserving `/api` -> `/api/index.html` redirects.
- **Low-severity API parity edges:** `HEAD /api/Version` now returns MVC-style 405 + `Allow: GET`; `GET /api/Messages/send` falls through to `{id}` validation ProblemDetails 400; missing session detail/log return ProblemDetails 404; plaintext/html 404s carry reference no-store cache headers; GET `/hubs/notifications/negotiate` returns 405. Verified against the reference in `test_api_operations_parity.py` and without the reference in `test_review_regressions.py`.
- **Browser rendering fallback:** browser/WASM UI uses `WebBackendPreference::Auto` (WebGPU preferred, automatic canvas recreation on WebGL2 when WebGPU/navigator.gpu or adapter initialization is unavailable), documented accordingly and covered by `test_gpui_webgl2_fallback_e2e.py`; existing GPUI E2E wait helpers accept either backend.
- **Database/version/packaging/docs:** invalid legacy IMAP UIDs are repaired on startup; `\Seen` is reconciled from `IsUnread` after 3.x writes; parity tests document special-use folders and the `ImapFlags` extension; CI builds/uploads WASM and packaging jobs download that artifact; CI now runs parity/browser E2E suites; `build.rs` rebuilds dev versions on git HEAD/index changes; README/RELEASING/parity README document the 4.x version reporting and intentional differences.
- **Process fixes:** added `test_review_regressions.py` with freshness check; added shared `parity_harness.py` with isolated APPDATA/XDG config/config-env stripping/free ports/polling/CDP cleanup used by all parity scripts; isolated `test_settings_parity.py` from the real APPDATA file; added `test_gpui_ui_regressions_e2e.py` with an opt-in browser E2E bridge and deterministic state/command assertions, refactored the HTML preview, BasePath, WebGL2 fallback, notifications and attachment E2E tests to use the shared harness/polling (removing dark-pixel thresholds and most fixed sleeps); added `test_api_parity_auto.py`; CI now runs the full parity suite list and a macOS Metal/tray startup check; corrected overstated automated-evidence wording in this report and documented remaining limitations.
## Bugs found during manual testing and fixed

1. **Clear mailbox returned HTTP 405** — browser UI deleted `/api/Messages?mailboxName=Default` instead of the v3-compatible `/api/Messages/*?mailboxName=Default`. Fixed and verified count clears to 0.
2. **Compose/Relay failures closed dialogs and discarded input** — relay refusal closed the compose dialog and lost fields, rich body and attachments. Now results are handled asynchronously: dialog stays open on failure with fields/body/attachments intact and inline error; success closes and shows toast. Verified with mock relay stopped and restarted.
3. **Follow system theme ignored OS/browser preference** — app always resolved to Light. Now uses GPUI window appearance (`prefers-color-scheme` on web, OS appearance natively), reacts to runtime appearance changes, and preview `Auto` follows the effective app theme. Verified with CDP emulation dark→light.
4. **Top/bottom (and wide) message grid overflowed its pane** — rows painted outside the constrained list area under the footer/into the detail pane when the grid was taller than the pane. Added flex sizing/clipping; internal grid scrolling and visible scrollbar verified with 29 rows in top/bottom layout.
5. **Plain-text-only messages opened on an empty HTML preview** — detail now defaults to Plain text when there is no HTML body, while still allowing manual HTML/Plain tabs.
6. **Attachments rendered as full-width stacked blue bars** — changed to compact wrapping pill chips matching v3 layout.
7. **Compact message list hid all sort controls** — added a Sort bar (Received/From/To/Subject with direction indicator and click-to-sort) so sorting works at default 1440/1280 widths. Verified sort API requests and ordering.
8. **Sessions view lacked clear-all and pagination** — added Clear ended (verified DELETE `/api/Sessions/*` and empty list), pagination footer, client address display (v3 parity), and client address in detail.
9. **Server log source column wrapped badly** — shortened `Rnwood.Smtp4dev.` prefix, ellipsised fixed-width source column, added Auto-scroll checkbox (default on) matching v3.
10. **Clean messages showed a `0` warning badge in grid mode** — removed zero-warning badge; compact/grid verification.
11. **`/api/Server` GET→POST round-trip rejected for mailboxes** — GET emits `headerFilters: null`/`sourceFilters: null`/`authenticatedUsers: null` for unconfigured filters (matching v3 DTO), but Rust update deserialization rejected null arrays with HTTP 400. `MailboxOptions` now accepts null/missing arrays; verified POST null → 200, mailbox persisted, GET→POST round-trip → 200, plus unit test.
12. **Receive-server stop/start status chip** — verified stopping closes SMTP listener and changes status to “SMTP server stopped”, restart reopens the listener.
13. **Protocol/auth verification** — verified SMTP requires auth when configured (530/535), wrong credentials rejected, authenticated user's default mailbox routing (Sales), IMAP LOGIN/LIST/SELECT/SEARCH/FETCH/STORE, POP3 USER/PASS/STAT/LIST/UIDL/TOP/RETR, web/API Basic auth 401 without/wrong credentials and 200 with valid credentials.

Earlier fixes already in the same branch/commit and re-verified logically during this sweep:

- Rich-text compose editor (web iframe + native WebView2), reply/reply-all quoting and recipients, Deliver-to-all/Bcc, settings layout fixes, colourised logs, visible console, favicon/loading screen, macOS Metal fallback, HTML `substr` compatibility polyfill, POP3 password validation, tray icon packaging, real release/dev version reporting.

## Follow-up fixes applied for previously reported items 1–11

1. **Browser routing/deep links/history** — added v3-compatible hash routes: `#/messages/mailbox/{mailbox}/folder/{folder}[/message/{id}]`, `#/sessions[/session/{id}]`, `#/serverlog?level=&source=&search=`, and `#/settings[/{tab}]`. Initial deep links, reload restore, pushState history, Back/Forward, hashchange/popstate handling and route state sync were implemented and tested in Edge.
2. **`--baseappdatapath` persistence** — when `--baseappdatapath` is supplied, editable settings now save to `<baseappdatapath>/appsettings.json`, the same user settings file startup reads. Verified host name changes survive a full server restart; default non-baseappdatapath behaviour remains `%APPDATA%\smtp4dev\appsettings.json`.
3. **Rich editor parity** — added full undo/redo stack with toolbar buttons and Ctrl+Z/Ctrl+Y/Ctrl+Shift+Z, paste HTML/file sanitisation, image paste and drag/drop (data URLs), and Rust-side final HTML sanitisation using the existing `ammonia` crate. Verified paste strips scripts/event handlers/javascript URLs, undo/redo restores snapshots, and dropped images embed successfully.
4. **Inline settings validation** — validation errors now carry a field key, switch to the relevant settings tab, scroll/focus the field, highlight its card in red and render the message inline (verified for Hostname and Users rows; mailbox/user fields wired similarly).
5. **Reply From choices** — Reply now captures all distinct `deliveredTo` addresses (falling back to From) and renders selectable “Send from delivered-to address” buttons in the compose dialog. Verified with a message delivered to three recipients.
6. **Sessions sorting** — compact sessions now has a Sort bar (Started/Client/Messages/Size/Ended/Status) and the non-compact grid has sortable column headers; verified clicking Messages reorders sessions correctly.
7. **Grid unread styling** — non-compact grid rows now use semibold From/Subject for unread messages (no `?`/bullet prefix), matching compact rows.
8. **Server log Clear + horizontal scrolling** — Clear now opens a confirmation dialog with Cancel/Clear all and toast; long log messages use `nowrap` rows inside a horizontal scroll area with visible horizontal scrollbar. Verified clearing empties `/api/ServerLog` and the scrollbar renders/scrolls.
9. **Theme cycling back to Follow system** — the title-bar theme button now shows the current mode label (System/Dark/Light) and cycles Follow system ↔ explicit Dark/Light; verified localStorage transitions `dark → light → follow` with OS-aware ordering.
10. **Bulk analysis visibility** — message toolbar shows a spinner progress badge (“Analysing N messages”) that updates live as analysis completes, and the Analysis tab now shows an overall progress summary plus per-category complete/skipped/issue badges. Verified during a 20-message bulk capture.
11. **Attachment downloads** — attachment chips now trigger an in-place browser download (no new tab), and normalise the DTO’s lower-case `api/messages/` URL to the Rust router’s `/api/Messages/` before downloading; native desktop downloads to the user’s Downloads folder and reports via toast. Verified `red.png` downloads with exact 70-byte content and no popup/new tab.

## Remaining problems / bugs / UX issues

12. **macOS native verification pending locally** (Environment limitation): Windows browser and native desktop were tested locally; a macOS CI step in `build_desktop` now launches the macOS desktop binary and verifies either the native Fluent Metal window opens or the documented no-Metal browser fallback path triggers while the web API serves `/api/Version`. Actual tray-icon interaction still requires a macOS hardware/UI session. All items 1–11 are fixed and verified on Windows/local automated tests.

## Limitations

- No macOS toolchain/hardware was available locally, so macOS native tray/menu-bar interaction and real Metal window verification could not be executed here; the added macOS CI step covers startup/Metal-or-fallback paths and requires a macOS run to confirm. The attachment E2E still uses a few fixed coordinates for structured Users/Mailboxes controls; the new UI regression suite and refactored preview/BasePath/WebGL2/notifications tests use the opt-in E2E bridge and state/DOM assertions.
- Pre-3.20 database startup repairs invalid IMAP UIDs, but the reference's MIME metadata/body-text backfill for empty legacy rows is not ported; very old databases may need message re-analysis for full-text/attachment-metadata search.
- The .NET reference ignores `APPDATA` overrides on Windows for its known-folder settings path; all scripts strip conflicting config environment variables and isolate Rust paths via `parity_harness.clean_env`, and `test_settings_parity.py` backs up/restores the developer reference appsettings file.
- Mobile/touch layouts and external OAuth2 providers were not part of this manual desktop/browser pass.
