#!/usr/bin/env python3
"""Headless Edge E2E for GPUI browser UI regressions.

Uses the opt-in `?e2e=1` state/command bridge for deterministic navigation and
state assertions instead of coordinate clicks, fixed sleeps and pixel thresholds.
Covers the rich compose editor (undo/redo, paste sanitisation, image drop),
inline settings validation/focus/scroll, browser Back/Forward history,
log search/clear-safety, session sorting, theme cycling, analysis progress and
in-place attachment downloads.
"""
import base64
import json
import smtplib
import sys
import tempfile
import time
import urllib.parse
import urllib.request
from email.message import EmailMessage
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_harness import (  # noqa: E402
    EDGE_EXE,
    RUST_CWD,
    RUST_EXE,
    check,
    clean_env,
    e2e_command,
    e2e_state,
    failures,
    free_port,
    json_request,
    open_edge_target,
    request,
    start_edge,
    standard_server,
    wait_e2e,
    wait_e2e_ready,
    wait_for_js,
    wait_gpui,
    wait_until,
)

PIXEL_PNG = base64.b64encode(
    b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89"
    b"\x00\x00\x00\rIDATx\x9cc\xf8\xcf\xc0\xf0\x1f\x00\x05\x00\x01\xff\x89\x99=\x1d\x00\x00\x00\x00IEND\xaeB`\x82"
).decode()


def build_message():
    message = EmailMessage()
    message["From"] = "alice@example.test"
    message["To"] = "bob@example.test"
    message["Subject"] = "GPUI UI regression E2E"
    message.set_content("Plain text body for UI regression checks.")
    message.add_alternative("<p>HTML body for <b>UI regression</b> checks.</p>", subtype="html")
    message.add_attachment(b"attachment-bytes\r\n", maintype="application", subtype="octet-stream", filename="report.bin")
    return message


def find_attachment(detail):
    def walk(part):
        for attachment in part.get("attachments") or []:
            if attachment.get("url"):
                return attachment
        for child in part.get("parts") or []:
            found = walk(child)
            if found:
                return found
        return None

    return walk(detail)


def main():
    failures.clear()
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Edge not found: {EDGE_EXE}")

    temp = Path(tempfile.mkdtemp(prefix="gpui-ui-regressions-e2e-"))
    web_port = free_port()
    smtp_port = free_port()
    appdata = temp / "appdata"
    env = clean_env(appdata, {"SMTP4DEV_ANALYSIS_DELAY_MS": "8000"})
    server = standard_server(
        RUST_EXE, RUST_CWD, temp, "rust",
        extra_args=[f"--smtpport={smtp_port}", "--imapport=0", "--pop3port=0", "--allowremoteconnections-"],
        env=env, web_port=web_port, appdata_dir=appdata,
        include_default_protocol_args=False,
    )
    edge = None
    page = None
    try:
        base = server.base
        with smtplib.SMTP("127.0.0.1", smtp_port, timeout=20) as smtp:
            smtp.send_message(build_message())
        # Start a second (empty) SMTP session for session-sorting coverage.
        with smtplib.SMTP("127.0.0.1", smtp_port, timeout=10) as smtp:
            smtp.quit()

        def message_summary():
            status, _, payload = json_request(base, "/api/Messages?page=1&pageSize=10")
            if status != 200 or not payload.get("results"):
                return None
            return next((m for m in payload["results"] if m.get("subject") == "GPUI UI regression E2E"), None)

        summary = wait_until(message_summary, timeout=20, interval=0.15, description="captured message in API")
        message_id = summary["id"]

        debug_port = free_port()
        edge = start_edge(debug_port, temp / "edge-profile")
        page = open_edge_target(debug_port, base + "/?e2e=1")
        wait_gpui(page)
        wait_e2e_ready(page)
        e2e_command(page, {"cmd": "dismiss_getting_started"})
        wait_e2e(page, lambda s: s.get("nav") == "messages" and s.get("messagesCount", 0) >= 1, timeout=30, description="initial message list")

        # Analysis progress spinner is driven by the pending-analysis state.
        pending_state = wait_e2e(page, lambda s: s.get("pendingAnalysis", 0) >= 1, timeout=20, description="pending analysis progress")
        check("Message list exposes pending analysis for the progress spinner", pending_state.get("pendingAnalysis") == 1, repr(pending_state.get("pendingAnalysis")))
        check("Unread captured message is exposed for grid styling", pending_state.get("unreadMessages") == 1, repr(pending_state.get("unreadMessages")))
        completed_state = wait_e2e(page, lambda s: s.get("pendingAnalysis") == 0, timeout=120, description="analysis completion")
        check("Analysis progress clears when unified analysis completes", completed_state.get("pendingAnalysis") == 0, repr(completed_state.get("pendingAnalysis")))

        # ------------------------------------------------------------------
        # Rich compose editor: undo/redo, paste sanitisation, image drop
        # ------------------------------------------------------------------
        e2e_command(page, {"cmd": "open_compose"})
        wait_e2e(page, lambda s: s.get("composeOpen") is True, timeout=20, description="compose dialog")
        frame_ready = "(() => { const f=document.querySelector('#smtp4dev-compose-editor iframe'); const d=f&&f.contentDocument; return !!(d&&d.getElementById('editor')); })()"
        wait_for_js(page, frame_ready, timeout=20)
        editor_js = """(() => {
            const frame = document.querySelector('#smtp4dev-compose-editor iframe');
            const doc = frame.contentDocument;
            const editor = doc.getElementById('editor');
            editor.focus();
            doc.execCommand('insertText', false, 'First line');
            return editor.innerHTML;
        })()"""
        page.evaluate(editor_js)
        wait_until(lambda: "First line" in (page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML") or ""), timeout=5, description="first editor line")
        time.sleep(0.4)  # allow the editor's 300ms debounce to snapshot history
        page.evaluate("""(() => {
            const doc = document.querySelector('#smtp4dev-compose-editor iframe').contentDocument;
            const editor = doc.getElementById('editor');
            editor.focus();
            doc.execCommand('insertText', false, ' second line');
        })()""")
        wait_until(lambda: "second line" in (page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML") or ""), timeout=5, description="second editor line")
        time.sleep(0.4)
        page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('undobtn').click()")
        undone = wait_for_js(page, "document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML.includes('second line') ? '' : document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML", timeout=5)
        check("Rich editor undo restores the previous history snapshot", "First line" in undone and "second line" not in undone, repr(undone))
        page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('redobtn').click()")
        redone = wait_for_js(page, "document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML.includes('second line') && document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML", timeout=5)
        check("Rich editor redo restores the next history snapshot", "First line" in redone and "second line" in redone, repr(redone))

        pasted = page.evaluate("""(() => {
            const doc = document.querySelector('#smtp4dev-compose-editor iframe').contentDocument;
            const editor = doc.getElementById('editor');
            const dt = new DataTransfer();
            dt.setData('text/html', '<p onclick="window.__evil=1">Paste <b>safe</b><script>window.__evil=2</script><a href="javascript:window.__evil=3">bad</a><img src="data:image/svg+xml;base64,AA==" onerror="window.__evil=4"></p>');
            const event = new Event('paste', { bubbles: true, cancelable: true });
            Object.defineProperty(event, 'clipboardData', { value: dt });
            editor.dispatchEvent(event);
            return editor.innerHTML;
        })()""")
        wait_until(lambda: "Paste" in (page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML") or ""), timeout=5, description="sanitised paste")
        pasted = page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML")
        pasted_lower = pasted.lower()
        check("Rich editor paste sanitises scripts, handlers and unsafe URLs",
              "Paste" in pasted and "<b>safe</b>" in pasted_lower
              and "script" not in pasted_lower and "onclick" not in pasted_lower and "javascript:" not in pasted_lower
              and "onerror" not in pasted_lower and "data:image/svg+xml" not in pasted_lower,
              repr(pasted))
        check("Rich editor paste did not execute sanitised script/handlers", page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.defaultView.__evil === undefined"))

        page.evaluate(f"""(() => {{
            const frame = document.querySelector('#smtp4dev-compose-editor iframe');
            const doc = frame.contentDocument;
            const editor = doc.getElementById('editor');
            const binary = atob({json.dumps(PIXEL_PNG)});
            const bytes = Uint8Array.from(binary, c => c.charCodeAt(0));
            const file = new File([bytes], 'pixel.png', {{ type: 'image/png' }});
            const dt = new DataTransfer();
            dt.items.add(file);
            const rect = editor.getBoundingClientRect();
            const event = new DragEvent('drop', {{
                bubbles: true, cancelable: true, dataTransfer: dt,
                clientX: rect.left + 12, clientY: rect.top + 12,
            }});
            editor.dispatchEvent(event);
        }})()""")
        dropped = wait_for_js(page, "document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.querySelector('#editor img[alt=\"pixel.png\"]')?.getAttribute('src') || ''", timeout=10)
        check("Rich editor image drag/drop inserts a data-URL image", dropped.startswith("data:image/png;base64,"), repr(dropped[:80]))
        e2e_command(page, {"cmd": "close_compose"})
        wait_e2e(page, lambda s: s.get("composeOpen") is False, timeout=10, description="compose closed")

        # ------------------------------------------------------------------
        # Open the captured message: unread clears, detail loads, download
        # ------------------------------------------------------------------
        e2e_command(page, {"cmd": "open_message", "id": message_id})
        detail_state = wait_e2e(page, lambda s: s.get("selectedMessage") == message_id and s.get("detailLoaded") is True, timeout=30, description="message detail loaded")
        wait_e2e(page, lambda s: s.get("unreadMessages") == 0, timeout=15, description="unread cleared after opening")
        check("Opening a message clears its unread state for grid styling", e2e_state(page).get("unreadMessages") == 0)
        status, _, detail = json_request(base, f"/api/Messages/{message_id}")
        attachment = find_attachment(detail or {})
        check("Captured message exposes an attachment URL", status == 200 and attachment is not None, repr(attachment))

        if attachment:
            url = attachment["url"]
            name = attachment.get("fileName") or "attachment.bin"
            downloads = temp / "downloads"
            downloads.mkdir(exist_ok=True)
            for stale in downloads.iterdir():
                stale.unlink()
            page.call("Page.setDownloadBehavior", {"behavior": "allow", "downloadPath": str(downloads)})
            def app_targets():
                targets = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{debug_port}/json/list", timeout=5).read().decode())
                return [t.get("url", "") for t in targets if t.get("url", "").startswith(base)]
            before_targets = len(app_targets())
            page.evaluate("window.__downloadOpened=0; window.open=()=>{window.__downloadOpened++; return null;}; window.__anchorClicks=[]; const origClick=HTMLAnchorElement.prototype.click; HTMLAnchorElement.prototype.click=function(){ window.__anchorClicks.push({href:this.href, download:this.download}); return origClick.call(this); };")
            href_before = page.evaluate("location.href")
            e2e_command(page, {"cmd": "open_attachment", "url": url, "name": name})
            downloaded = downloads / name
            wait_until(lambda: downloaded.is_file() and downloaded.stat().st_size > 0, timeout=15, interval=0.15, description="browser attachment download")
            after_targets = len(app_targets())
            clicks = page.evaluate("window.__anchorClicks") or []
            check("Attachment click downloads in place without creating a popup or navigating",
                  page.evaluate("window.__downloadOpened") == 0
                  and after_targets == before_targets
                  and page.evaluate("location.href") == href_before
                  and page.evaluate("document.querySelectorAll('a[download]').length") == 0
                  and len(clicks) == 1 and clicks[0].get("download") == name
                  and "/api/Messages/" in clicks[0].get("href", "")
                  and "/part/" in clicks[0].get("href", ""),
                  f"opened={page.evaluate('window.__downloadOpened')} targets={before_targets}->{after_targets} clicks={clicks} href={page.evaluate('location.href')} href_before={href_before}")
            check("Browser attachment download preserves the exact attachment bytes",
                  downloaded.read_bytes() == b"attachment-bytes\r\n",
                  repr(downloaded.read_bytes()[:80]))

        # ------------------------------------------------------------------
        # Settings inline validation, focus/scroll and Back/Forward state
        # ------------------------------------------------------------------
        e2e_command(page, {"cmd": "go", "nav": "settings"})
        settings_state = wait_e2e(page, lambda s: s.get("nav") == "settings" and s.get("settingsFetching") is False and bool(s.get("hostNameValue")), timeout=20, description="settings loaded")
        original_host = settings_state.get("hostNameValue")
        original_num_messages = settings_state.get("numberOfMessagesToKeepValue")
        e2e_command(page, {"cmd": "set_settings_field", "key": "hostName", "value": ""})
        wait_e2e(page, lambda s: s.get("hostNameValue") == "" and s.get("settingsDirty") is True, timeout=10, description="hostName edited")
        e2e_command(page, {"cmd": "save_settings"})
        host_error = wait_e2e(page, lambda s: (s.get("settingsFieldErrors") or {}).get("hostName") == "Hostname is required", timeout=10, description="hostname inline validation")
        check("Inline hostname validation reports the exact error and focuses the field",
              host_error.get("settingsError") == "Hostname is required"
              and host_error.get("focusedSettingsField") == "hostName"
              and host_error.get("settingsTab") == "general",
              repr({k: host_error.get(k) for k in ("settingsError", "settingsFieldErrors", "focusedSettingsField", "settingsScrollOffset")}))
        _, _, server_settings = json_request(base, "/api/Server")
        check("Invalid settings were not saved to the server", (server_settings or {}).get("hostName") == original_host, repr((server_settings or {}).get("hostName")))

        e2e_command(page, {"cmd": "set_settings_field", "key": "hostName", "value": original_host})
        e2e_command(page, {"cmd": "set_settings_field", "key": "numberOfMessagesToKeep", "value": ""})
        wait_e2e(page, lambda s: s.get("hostNameValue") == original_host and s.get("numberOfMessagesToKeepValue") == "", timeout=10, description="message limit edited")
        e2e_command(page, {"cmd": "save_settings"})
        num_error = wait_e2e(page, lambda s: (s.get("settingsFieldErrors") or {}).get("numberOfMessagesToKeep") == "# of Messages to Keep is required", timeout=10, description="message limit validation")
        check("Inline field validation scrolls and focuses the offending field",
              num_error.get("focusedSettingsField") == "numberOfMessagesToKeep"
              and abs((num_error.get("settingsScrollOffset") or 0) - 250.0) < 0.01,
              repr({k: num_error.get(k) for k in ("settingsFieldErrors", "focusedSettingsField", "settingsScrollOffset")}))

        unsaved_host = "unsaved-settings.example"
        e2e_command(page, {"cmd": "set_settings_field", "key": "hostName", "value": unsaved_host})
        e2e_command(page, {"cmd": "set_settings_field", "key": "numberOfMessagesToKeep", "value": original_num_messages or "100"})
        wait_e2e(page, lambda s: s.get("hostNameValue") == unsaved_host and s.get("settingsDirty") is True, timeout=10, description="unsaved settings edit")
        e2e_command(page, {"cmd": "go", "nav": "messages"})
        wait_e2e(page, lambda s: s.get("nav") == "messages", timeout=15, description="navigated away from settings")
        page.evaluate("history.back()")
        back_state = wait_e2e(page, lambda s: s.get("nav") == "settings" and s.get("hostNameValue") == unsaved_host, timeout=15, description="Back restores settings route with unsaved edit")
        check("Browser Back returns to Settings without overwriting unsaved edits",
              back_state.get("hostNameValue") == unsaved_host and back_state.get("settingsDirty") is True,
              repr((back_state.get("hostNameValue"), back_state.get("settingsDirty"))))
        page.evaluate("history.forward()")
        wait_e2e(page, lambda s: s.get("nav") == "messages", timeout=15, description="Forward returns to messages")
        page.evaluate("history.back()")
        wait_e2e(page, lambda s: s.get("nav") == "settings" and s.get("hostNameValue") == unsaved_host, timeout=15, description="Back again preserves edit")
        _, _, server_settings = json_request(base, "/api/Server")
        check("Unsaved settings edit remains local during history navigation", (server_settings or {}).get("hostName") == original_host)
        e2e_command(page, {"cmd": "reload_settings"})
        wait_e2e(page, lambda s: s.get("settingsFetching") is False and s.get("hostNameValue") == original_host and s.get("settingsDirty") is False, timeout=15, description="settings reloaded")

        # ------------------------------------------------------------------
        # Log search history and clear cancel/confirm
        # ------------------------------------------------------------------
        e2e_command(page, {"cmd": "go", "nav": "messages"})
        wait_e2e(page, lambda s: s.get("nav") == "messages", timeout=15, description="messages before log")
        e2e_command(page, {"cmd": "go", "nav": "log"})
        log_state = wait_e2e(page, lambda s: s.get("nav") == "log" and s.get("logsLoading") is False and s.get("logsCount", 0) > 0, timeout=20, description="server log loaded")
        history_before_search = page.evaluate("history.length")
        e2e_command(page, {"cmd": "set_log_search", "value": "NoSuchNeedleXYZ"})
        searched = wait_e2e(page, lambda s: s.get("logSearchText") == "NoSuchNeedleXYZ" and s.get("logsLoading") is False, timeout=15, description="log search applied")
        wait_e2e(page, lambda s: "NoSuchNeedleXYZ" in (s.get("hash") or ""), timeout=10, description="log search hash updated")
        check("Log search updates the route using replace-state history semantics",
              page.evaluate("history.length") == history_before_search and searched.get("logSearchText") == "NoSuchNeedleXYZ",
              f"length {history_before_search}->{page.evaluate('history.length')} hash={searched.get('hash')!r}")
        e2e_command(page, {"cmd": "go", "nav": "settings"})
        wait_e2e(page, lambda s: s.get("nav") == "settings", timeout=15, description="left log page")
        page.evaluate("history.back()")
        restored_log = wait_e2e(page, lambda s: s.get("nav") == "log" and s.get("logSearchText") == "NoSuchNeedleXYZ", timeout=20, description="Back restores log search")
        check("Browser Back restores the log route and its search filter", restored_log.get("logSearchText") == "NoSuchNeedleXYZ" and "search=NoSuchNeedleXYZ" in (restored_log.get("hash") or ""), repr(restored_log.get("hash")))

        e2e_command(page, {"cmd": "set_log_search", "value": ""})
        wait_e2e(page, lambda s: s.get("logSearchText") == "" and s.get("logsLoading") is False and s.get("logsCount", 0) > 0, timeout=15, description="unfiltered logs")
        status, _, before_entries = json_request(base, "/api/ServerLog/entries")
        before_count = len(before_entries or [])
        before_keys = {(e.get("timestamp"), e.get("message")) for e in (before_entries or [])}
        check("Server log has entries before clear", status == 200 and before_count > 0, repr(before_count))
        e2e_command(page, {"cmd": "log_clear_open"})
        wait_e2e(page, lambda s: s.get("logClearDialogOpen") is True, timeout=10, description="log clear dialog open")
        e2e_command(page, {"cmd": "log_clear_cancel"})
        wait_e2e(page, lambda s: s.get("logClearDialogOpen") is False, timeout=10, description="log clear dialog cancelled")
        status, _, after_cancel = json_request(base, "/api/ServerLog/entries")
        check("Cancelling Clear log keeps existing server log entries",
              status == 200 and len(after_cancel or []) >= before_count,
              f"before={before_count} after={len(after_cancel or [])}")
        e2e_command(page, {"cmd": "log_clear_open"})
        wait_e2e(page, lambda s: s.get("logClearDialogOpen") is True, timeout=10, description="log clear dialog reopened")
        e2e_command(page, {"cmd": "log_clear_confirm"})
        wait_e2e(page, lambda s: s.get("logClearDialogOpen") is False, timeout=10, description="log clear dialog confirmed")

        def remaining_old_entries():
            status, _, entries = json_request(base, "/api/ServerLog/entries")
            if status != 200:
                return False
            return not any((e.get("timestamp"), e.get("message")) in before_keys for e in entries)

        wait_until(remaining_old_entries, timeout=15, interval=0.2, description="server log cleared")
        check("Confirming Clear log removes existing entries", remaining_old_entries())

        # ------------------------------------------------------------------
        # Sessions sorting
        # ------------------------------------------------------------------
        e2e_command(page, {"cmd": "go", "nav": "sessions"})
        sessions_state = wait_e2e(page, lambda s: s.get("nav") == "sessions" and s.get("sessionsLoading") is False and s.get("sessionsRowCount", 0) >= 1, timeout=20, description="sessions loaded")
        e2e_command(page, {"cmd": "sessions_sort", "col": 2, "desc": False})
        sorted_state = wait_e2e(page, lambda s: s.get("sessionsSortCol") == 2 and s.get("sessionsSortDesc") is False and s.get("sessionsPage") == 1 and s.get("sessionsLoading") is False, timeout=20, description="sessions sorted by messages")
        sessions_requests = page.evaluate("performance.getEntriesByType('resource').map(e=>e.name).filter(u=>u.includes('/api/Sessions?'))") or []
        check("Sessions sort updates sort state and requests server-side ordering",
              sorted_state.get("sessionsSortCol") == 2 and sorted_state.get("sessionsSortDesc") is False
              and any("sortColumn=messages" in u and "sortIsDescending=false" in u and "page=1" in u for u in sessions_requests),
              repr(sessions_requests[-4:]))

        # ------------------------------------------------------------------
        # Title-bar theme cycling
        # ------------------------------------------------------------------
        initial_theme = e2e_state(page).get("themeMode")
        seen_modes = {initial_theme}
        for _ in range(3):
            previous = e2e_state(page).get("themeMode")
            e2e_command(page, {"cmd": "cycle_theme"})
            next_state = wait_e2e(page, lambda s: s.get("themeMode") != previous, timeout=10, description="theme mode changed")
            seen_modes.add(next_state.get("themeMode"))
            stored = json.loads(page.evaluate("localStorage.getItem('smtp4dev-client-settings') || '{}'"))
            expected_dark = next_state.get("themeMode") == "dark" or (next_state.get("themeMode") == "follow" and next_state.get("systemDark"))
            check(f"Theme cycle to {next_state.get('themeMode')} persists preference and applies effective appearance",
                  stored.get("darkMode") == next_state.get("themeMode") and next_state.get("effectiveDark") == expected_dark,
                  repr((stored, next_state.get("themeMode"), next_state.get("effectiveDark"), next_state.get("systemDark"))))
        check("Title-bar theme control cycles through all three modes", seen_modes == {"follow", "dark", "light"}, repr(seen_modes))
    finally:
        if page is not None:
            page.close()
        if edge is not None and edge.poll() is None:
            edge.terminate()
            try:
                edge.wait(timeout=10)
            except Exception:
                edge.kill()
        server.stop()

    print("\nRESULT:", "ALL PASS" if not failures else f"{len(failures)} FAILURE(S): {failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
