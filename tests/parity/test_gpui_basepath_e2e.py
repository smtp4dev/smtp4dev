#!/usr/bin/env python3
"""Headless Edge E2E for GPUI browser routing under BasePath and index.html.

Verifies that the WASM launcher derives the API/WebSocket base correctly when
the UI is loaded from `/smtp4dev/` and `/smtp4dev/index.html`.
"""
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_harness import (  # noqa: E402
    EDGE_EXE,
    RUST_CWD,
    RUST_EXE,
    check,
    clean_env,
    failures,
    free_port,
    open_edge_target,
    start_edge,
    standard_server,
    wait_gpui,
)


def main():
    failures.clear()
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Microsoft Edge is missing: {EDGE_EXE}")

    temp = Path(tempfile.mkdtemp(prefix="gpui-basepath-e2e-"))
    web_port = free_port()
    appdata = temp / "appdata-rust"
    env = clean_env(appdata)
    # Launch with explicit SMTP args and ready path inside BasePath.
    server = standard_server(
        RUST_EXE, RUST_CWD, temp, "rust",
        extra_args=["--basepath=/smtp4dev", "--smtpport=0", "--imapport=0", "--pop3port=0"],
        env=env, web_port=web_port, appdata_dir=appdata,
        base_url_prefix="/smtp4dev", include_default_protocol_args=False,
    )
    edge = None
    pages = []
    try:
        base = server.base
        debug_port = free_port()
        edge = start_edge(debug_port, temp / "edge-profile")
        cases = [
            ("/smtp4dev/index.html", f"{base}/smtp4dev/index.html", f"ws://127.0.0.1:{web_port}/smtp4dev/hubs/notifications"),
            ("/smtp4dev/", f"{base}/smtp4dev/", f"ws://127.0.0.1:{web_port}/smtp4dev/hubs/notifications"),
        ]
        for label, url, expected_ws in cases:
            page = open_edge_target(debug_port, url)
            pages.append(page)
            ws_url = wait_gpui(page, timeout=90)
            # SignalR clients append the connection token returned by negotiate.
            connected = re.fullmatch(re.escape(expected_ws) + r"\?id=[0-9a-f]{32}", ws_url or "")
            check(f"GPUI {label} starts and connects to {expected_ws}", bool(connected), f"ws={ws_url!r}")
            if label.startswith("/smtp4dev"):
                base_uri = page.evaluate("document.baseURI")
                icon = page.evaluate("document.querySelector('link[rel=icon]')?.href || ''")
                check(f"GPUI {label} resolves assets and favicon under /smtp4dev/", base_uri == f"{base}/smtp4dev/" and icon == f"{base}/smtp4dev/favicon.ico", f"baseURI={base_uri!r} icon={icon!r}")
                status = page.evaluate("fetch('/smtp4dev/api/Version').then(r=>r.status)", await_promise=True)
                check(f"GPUI {label} API base route returns 200", status == 200, f"status={status}")
    finally:
        for page in pages:
            page.close()
        if edge is not None:
            try:
                edge.terminate()
                edge.wait(timeout=10)
            except Exception:
                try:
                    edge.kill()
                except Exception:
                    pass
        server.stop()

    if failures:
        print(f"\nRESULT: {len(failures)} FAILURE(S): {failures}")
        return 1
    print("\nRESULT: ALL PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
