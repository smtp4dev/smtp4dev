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

- `python tests/parity/test_gpui_attachment_e2e.py` — `RESULT: ALL PASS`
- `python tests/parity/test_gpui_html_preview_e2e.py` — `RESULT: ALL PASS`
- `python tests/parity/test_gpui_notifications_welcome_e2e.py` — `RESULT: ALL PASS`
- `python tests/parity/test_gpui_basepath_e2e.py` — `RESULT: ALL PASS`
- `cargo test -p smtp4dev-desktop --lib` — 15 passed, 0 failed
- `cargo test -p smtp4dev-core --lib` — 10 passed, 0 failed (including POP3 GHSA regression test and HTML doctype compatibility test)
- `cargo test -p smtp4dev-core --lib model::tests` — null filter-array API compatibility test passed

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

## Remaining problems / bugs / UX issues (not yet fixed)

Prioritised for follow-up:

1. **No browser URL routing / deep links / history** (Medium): URL stays at `/` for mailbox, folder, message, session and settings views. Reload loses the current view and browser Back does not navigate inside smtp4dev, while v3 exposes hash routes (`#/messages/.../message/{id}`).
2. **`--baseappdatapath` settings persistence quirk** (Medium, shared with v3): runtime settings save to `%APPDATA%\smtp4dev\appsettings.json`, while startup with `--baseappdatapath` reads `data\appsettings.json`; users see “Settings saved” but settings reset after restart in that mode. Confirmed v3 3.21.0 behaves the same, so decide whether to fix as a v4 improvement.
3. **Rich editor is not full Quill parity** (Medium): contenteditable/`execCommand` implementation lacks Quill-style paste sanitisation, full undo/redo behaviour and drag/drop image handling. Functional formatting controls work in both browser and native.
4. **Settings validation only shows a top banner** (Low/Medium): errors such as `Required` / `Hostname is required` are not attached to the offending field and the form does not highlight/scroll to it.
5. **Reply `From` address choices incomplete** (Low): multi-delivery `deliveredTo` messages prefill the first address but do not offer a picker of all delivered-to addresses like v3.
6. **Sessions list lacks sorting** (Low): pagination and Clear were added, but compact session rows still do not expose v3-style sorting by End Date/Client Address/#Msgs.
7. **Wide/grid message list unread presentation** (Low): compact rows bold unread From/Subject, while the non-compact grid marks unread subjects with a `?` prefix instead of consistent bold/unread styling.
8. **Server log Clear has no confirmation** (Low): clicking Clear empties the log immediately; long messages still wrap into tall rows without horizontal scrolling.
9. **Theme button cannot return to Follow system** (Low): header moon/sun toggles explicit Light/Dark; returning to Follow system requires User Settings.
10. **Bulk analysis visibility** (Low): large imports leave per-row spinners for a while; no global analysis queue/progress indication or per-category completion summary.
11. **Attachment chip navigation** (Low): clicking an attachment chip opens a new browser tab to trigger the download rather than saving from the current tab; verify desired browser download UX.
12. **macOS native verification pending** (Environment limitation): Windows browser and native desktop were tested locally; macOS tray + Metal fallback paths require CI/macOS hardware validation.

## Limitations

- No macOS toolchain/hardware was available locally, so macOS native tray and Metal fallback could not be executed here.
- Mobile/touch layouts and external OAuth2 providers were not part of this manual desktop/browser pass.
