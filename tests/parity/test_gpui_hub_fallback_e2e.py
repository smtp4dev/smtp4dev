#!/usr/bin/env python3
"""Headless Edge E2E: live updates when the notifications WebSocket is refused.

A reverse proxy rewrites Host and PublicOrigin is unset, so the server refuses
the WebSocket. New mail must still appear without reloading the page: over
Server-Sent Events, or by refreshing periodically if those fail too.
"""
import json
import shutil
import smtplib
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from hub_proxy import RewritingProxy
from parity_harness import (
    EDGE_EXE,
    RUST_CWD,
    RUST_EXE,
    check,
    clean_env,
    e2e_command,
    failures,
    free_port,
    open_cdp_target,
    start_edge,
    standard_server,
    wait_e2e,
    wait_e2e_ready,
    wait_gpui,
    wait_until,
)


def main():
    failures.clear()
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Edge not found: {EDGE_EXE}")

    temp = Path(tempfile.mkdtemp(prefix="gpui-hub-fallback-e2e-"))
    appdata = temp / "appdata"
    smtp_port = free_port()
    server = standard_server(
        RUST_EXE, RUST_CWD, temp, "rust",
        extra_args=[f"--smtpport={smtp_port}", "--imapport=0", "--pop3port=0", "--allowremoteconnections-"],
        env=clean_env(appdata), appdata_dir=appdata, include_default_protocol_args=False,
    )
    proxy = None
    edge = None
    page = None

    def send(subject):
        with smtplib.SMTP("127.0.0.1", smtp_port, timeout=20) as smtp:
            smtp.sendmail("alice@example.com", ["bob@example.com"],
                          f"From: alice@example.com\r\nTo: bob@example.com\r\nSubject: {subject}\r\n\r\nbody\r\n")

    def expect(name, predicate, timeout=30):
        try:
            state = wait_e2e(page, predicate, timeout=timeout, description=name)
        except TimeoutError as error:
            check(name, False, str(error)[-600:])
            raise
        check(name, True)
        return state

    def list_requests():
        return len(proxy.seen("GET", "/api/Messages?"))

    try:
        proxy = RewritingProxy(int(server.base.rsplit(":", 1)[1].strip("/")))
        proxy.rewrite = False
        debug_port = free_port()
        edge = start_edge(debug_port, temp / "edge-profile")
        page = open_cdp_target(debug_port, proxy.base + "/?e2e=1")
        wait_gpui(page)
        wait_e2e_ready(page)
        e2e_command(page, {"cmd": "dismiss_getting_started"})
        wait_until(lambda: proxy.seen("GET", "/hubs/notifications"), timeout=30, description="WebSocket attempt")
        time.sleep(3)
        check("A normal connection uses the WebSocket",
              [status for _, _, status in proxy.seen("GET", "/hubs/notifications")] == [101]
              and not proxy.event_streams(), repr(proxy.requests[-10:]))
        page.evaluate("window.__notReloaded = true")

        # The WebSocket is now refused: the client falls back to Server-Sent Events.
        proxy.rewrite = True
        proxy.drop_live()
        wait_until(lambda: 200 in proxy.event_streams(), timeout=45, description="event stream")
        check("The rewritten Host gets the WebSocket refused",
              any(status == 403 for _, _, status in proxy.seen("GET", "/hubs/notifications")),
              repr(proxy.seen("GET", "/hubs/notifications")))
        time.sleep(8)
        before = list_requests()
        time.sleep(12)
        check("No periodic requests over Server-Sent Events", list_requests() == before,
              f"{before} -> {list_requests()}")
        send("zeroth")
        expect("New mail appears over Server-Sent Events", lambda s: s.get("messagesCount") == 1)

        # Neither transport connects: periodic refresh is the last resort.
        proxy.block_events = True
        proxy.drop_live()
        wait_until(lambda: 502 in proxy.event_streams(), timeout=45, description="event stream refused")
        send("first")
        expect("New mail appears while the WebSocket is refused", lambda s: s.get("messagesCount") == 2)
        with urllib.request.urlopen(server.base.rstrip("/") + "/api/Messages", timeout=15) as response:
            first_id = json.load(response)["results"][0]["id"]
        e2e_command(page, {"cmd": "open_message", "id": first_id})
        expect("A message can be opened", lambda s: s.get("selectedMessage") == first_id and s.get("detailLoaded"))

        send("second")
        state = expect("Later mail appears too", lambda s: s.get("messagesCount") == 3)
        check("The selection is kept across a refresh", state.get("selectedMessage") == first_id, repr(state.get("selectedMessage")))

        e2e_command(page, {"cmd": "go", "nav": "sessions"})
        expect("Sessions view loads", lambda s: s.get("nav") == "sessions" and s.get("sessionsCount") == 3)
        send("third")
        expect("New sessions appear while the WebSocket is refused", lambda s: s.get("sessionsCount") == 4)
        check("The page was never reloaded", page.evaluate("window.__notReloaded === true"))

        # The WebSocket connects again: polling must stop.
        upgrades = lambda: sum(status == 101 for _, _, status in proxy.seen("GET", "/hubs/notifications"))
        connected_before = upgrades()
        proxy.rewrite = False
        proxy.block_events = False
        wait_until(lambda: upgrades() > connected_before, timeout=90, description="WebSocket connected")
        e2e_command(page, {"cmd": "go", "nav": "messages"})
        time.sleep(8)
        before = list_requests()
        time.sleep(15)
        check("No periodic requests while the hub is connected", list_requests() == before,
              f"{before} -> {list_requests()}")
        send("fourth")
        expect("Mail still arrives over the hub", lambda s: s.get("messagesCount") == 5)
    except TimeoutError as error:
        check("Scenario completed", False, str(error)[-600:])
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
        if proxy:
            proxy.close()
        server.stop()
        shutil.rmtree(temp, ignore_errors=True)
    if failures:
        print(f"\nRESULT: {len(failures)} FAILURE(S): {failures}")
        sys.exit(1)
    print("\nRESULT: ALL PASS")


if __name__ == "__main__":
    main()
