#!/usr/bin/env python3
"""Headless Edge E2E for the first-run getting started dialog and browser notifications."""
import json
import smtplib
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_gpui_html_preview_e2e as preview
from parity_harness import (
    EDGE_EXE,
    RUST_CWD,
    RUST_EXE,
    check,
    clean_env,
    failures,
    free_port,
    open_cdp_target,
    start_edge,
    standard_server,
    wait_gpui,
    wait_until,
)

MOCK_NOTIFICATION = r"""
window.__notifications = [];
window.__notificationRequests = 0;
window.__permission = 'default';
class MockNotification {
  static get permission() { return window.__permission; }
  static requestPermission() {
    window.__notificationRequests++;
    window.__permission = 'granted';
    return Promise.resolve('granted');
  }
  constructor(title, options = {}) {
    this.title = title;
    this.options = options;
    this.onclick = null;
    this.onclose = null;
    window.__notifications.push(this);
    window.__lastNotification = this;
  }
  close() {
    window.__closedNotifications = (window.__closedNotifications || 0) + 1;
    if (this.onclose) this.onclose(new Event('close'));
  }
}
window.Notification = MockNotification;
"""


def main():
    failures.clear()
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Edge not found: {EDGE_EXE}")

    temp = Path(tempfile.mkdtemp(prefix="gpui-notifications-e2e-"))
    appdata = temp / "appdata"
    env = clean_env(appdata)
    smtp_port = free_port()
    server = standard_server(
        RUST_EXE, RUST_CWD, temp, "rust",
        extra_args=[f"--smtpport={smtp_port}", "--imapport=0", "--pop3port=0", "--allowremoteconnections-"],
        env=env, appdata_dir=appdata, include_default_protocol_args=False,
    )
    edge = None
    page = None
    try:
        base = server.base
        debug_port = free_port()
        edge = start_edge(debug_port, temp / "edge-profile")
        page = open_cdp_target(debug_port, base + "/", scripts=[MOCK_NOTIFICATION])
        wait_gpui(page)
        wait_until(lambda: page.evaluate("window.__notificationRequests > 0"), timeout=10, interval=0.1, description="notification permission request")
        check("First-run page requests browser notification permission", page.evaluate("window.__notificationRequests") >= 1,
              repr(page.evaluate("window.__notificationRequests")))
        check("First-run dialog has not been marked seen before any session", page.evaluate("localStorage.getItem('getting-started-seen')") is None,
              repr(page.evaluate("localStorage.getItem('getting-started-seen')")))

        with smtplib.SMTP("127.0.0.1", smtp_port, timeout=20) as smtp:
            smtp.sendmail("alice@example.com", ["bob@example.com"], preview.build_message())
        wait_until(lambda: page.evaluate("window.__notifications && window.__notifications.length > 0"), timeout=20, interval=0.15, description="browser notification")
        notifications = json.loads(page.evaluate("JSON.stringify(window.__notifications.map(n=>({title:n.title, options:n.options, click: typeof n.onclick === 'function', close: typeof n.onclose === 'function'})))"))
        check("New message creates a browser notification", len(notifications) == 1, repr(notifications))
        if notifications:
            n = notifications[0]
            check("Browser notification has the expected title", n["title"] == "smtp4dev: 1 new message(s) received.", repr(n["title"]))
            check("Browser notification body lists the sender and subject", "From: alice@example.com - Real browser HTML preview E2E" in n["options"].get("body", ""), repr(n["options"]))
            check("Browser notification uses the reference tag and handlers", n["options"].get("tag") == "newmessages" and n["options"].get("silent") is False and n["click"] and n["close"], repr(n))
        wait_until(lambda: page.evaluate("localStorage.getItem('getting-started-seen')") == "1", timeout=10, interval=0.1, description="getting started seen")
        check("Getting started dialog is marked seen when the session starts", page.evaluate("localStorage.getItem('getting-started-seen')") == "1",
              repr(page.evaluate("localStorage.getItem('getting-started-seen')")))
        # The modal dialog must be gone after the session starts; activate the notification.
        page.evaluate("window.__lastNotification.onclick(new Event('click'))")
        clicked_open = wait_until(
            lambda: page.evaluate("performance.getEntriesByType('resource').some(e=>e.name.includes('/api/Messages/')&&e.name.includes('/markRead'))"),
            timeout=20, interval=0.15, description="notification opens message",
        )
        check("Clicking the browser notification opens the new message", bool(clicked_open))
    finally:
        try:
            if page:
                page.close()
        except Exception:
            pass
        if edge is not None and edge.poll() is None:
            edge.terminate()
            try:
                edge.wait(timeout=10)
            except Exception:
                edge.kill()
        server.stop()
    if failures:
        print(f"\nRESULT: {len(failures)} FAILURE(S): {failures}")
        sys.exit(1)
    print("\nRESULT: ALL PASS")


if __name__ == "__main__":
    main()
