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

12. **macOS native verification pending** (Environment limitation): Windows browser and native desktop were tested locally; macOS tray + Metal fallback paths require CI/macOS hardware validation. All items 1–11 are fixed and verified on Windows/local automated tests.

## Limitations

- No macOS toolchain/hardware was available locally, so macOS native tray and Metal fallback could not be executed here.
- Mobile/touch layouts and external OAuth2 providers were not part of this manual desktop/browser pass.
