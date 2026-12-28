#!/usr/bin/env python3
"""Headless Edge E2E for the real-browser HTML preview surface.

Verifies the browser/WASM build renders message HTML in an actual iframe
(`srcdoc`): ammonia-backed sanitisation, relative/CID and data-URL images,
CSS flex layout/gradients executed by Edge, and forced-dark CSS filtering.
It also asserts the iframe is hidden for the plain-text tab.
"""
import base64
import json
import smtplib
import struct
import sys
import tempfile
import urllib.request
import zlib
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
    start_edge,
    standard_server,
    wait_e2e,
    wait_e2e_ready,
    wait_for_js,
    wait_gpui,
    wait_until,
)


def make_png(w, h, rgb):
    raw = b"".join(b"\x00" + bytes(rgb) * w for _ in range(h))

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


def build_message():
    logo = make_png(40, 20, (200, 40, 40))
    dot = make_png(10, 10, (190, 30, 190))
    dot_url = "data:image/png;base64," + base64.b64encode(dot).decode()
    html = f"""<html><head><style>
body {{ margin: 0; padding: 0; background: #f4f4f4; font-family: Arial, sans-serif; }}
.card {{ width: 300px; margin: 12px; padding: 12px; border: 3px solid #3366cc; border-radius: 8px; background: #ffffff; }}
h1 {{ color: #cc0000; font-size: 22px; margin: 0 0 8px 0; }}
.bar {{ display: flex; gap: 10px; margin-top: 8px; }}
.one {{ flex: 1; height: 30px; background: #009933; color: #ffffff; }}
.two {{ flex: 1; height: 30px; background: #ff9900; color: #ffffff; }}
.grad {{ width: 120px; height: 20px; margin-top: 8px; background: linear-gradient(to right, #ff00ff, #00ffff); }}
</style></head><body>
<div class="card" id="card"><h1 id="heading">Browser Preview</h1>
<p>Hello <b>world</b> <a id="link" href="https://example.com">link</a></p>
<div class="bar"><div class="one" id="one">One</div><div class="two" id="two">Two</div></div>
<img id="cidimg" src="cid:logo" width="40" height="20" alt="logo">
<img id="dataimg" src="{dot_url}" width="10" height="10" alt="dot">
<div class="grad" id="grad"></div>
<script>window.__ran = (window.__ran || 0) + 1;</script>
<div id="handler" onclick="window.__clicked = 1">No handler</div>
</div></body></html>"""
    rel = "===============BROWSERPREVIEW0001=="
    raw = (
        "From: Alice <alice@example.com>\r\n"
        "To: bob@example.com\r\n"
        "Subject: Real browser HTML preview E2E\r\n"
        "MIME-Version: 1.0\r\n"
        f'Content-Type: multipart/related; boundary="{rel}"\r\n\r\n'
        f"--{rel}\r\nContent-Type: text/html; charset=\"utf-8\"\r\n\r\n{html}\r\n"
        f"--{rel}\r\nContent-Type: image/png; name=\"logo.png\"\r\n"
        "Content-Transfer-Encoding: base64\r\nContent-ID: <logo>\r\n\r\n"
        f"{base64.b64encode(logo).decode()}\r\n"
        f"--{rel}--\r\n"
    )
    return raw.encode("utf-8")


def main():
    failures.clear()
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Microsoft Edge is missing: {EDGE_EXE}")

    temp = Path(tempfile.mkdtemp(prefix="gpui-html-preview-e2e-"))
    web_port = free_port()
    smtp_port = free_port()
    appdata = temp / "appdata"
    env = clean_env(appdata)
    server = standard_server(
        RUST_EXE, RUST_CWD, temp, "rust",
        extra_args=[f"--smtpport={smtp_port}", "--imapport=0", "--pop3port=0", "--allowremoteconnections-"],
        env=env, web_port=web_port, appdata_dir=appdata, include_default_protocol_args=False,
    )
    edge = None
    pages = []
    try:
        base = server.base
        with smtplib.SMTP("127.0.0.1", smtp_port, timeout=20) as smtp:
            smtp.sendmail("alice@example.com", ["bob@example.com"], build_message())

        def find_message():
            status, _, payload = json_request(base, "/api/Messages?page=1&pageSize=10")
            if status != 200 or not payload.get("results"):
                return None
            return next((m for m in payload["results"] if m.get("subject") == "Real browser HTML preview E2E"), None)

        message = wait_until(find_message, timeout=20, interval=0.15, description="preview message in API")
        message_id = message["id"]

        debug_port = free_port()
        edge = start_edge(debug_port, temp / "edge-profile")
        page = open_edge_target(debug_port, base + "/", scripts=["localStorage.setItem('smtp4dev-e2e-mode','1')"])
        pages.append(page)
        wait_gpui(page)
        wait_e2e_ready(page)
        e2e_command(page, {"cmd": "dismiss_getting_started"})
        wait_e2e(page, lambda s: s.get("messagesCount", 0) >= 1, timeout=20, description="preview message list")

        def open_preview():
            e2e_command(page, {"cmd": "open_message", "id": message_id})
            wait_e2e(page, lambda s: s.get("selectedMessage") == message_id and s.get("detailLoaded") is True, timeout=30, description="preview detail loaded")
            e2e_command(page, {"cmd": "preview_tab", "tab": "html"})
            wait_for_js(
                page,
                "(() => { const w=document.querySelector('#smtp4dev-browser-preview'); const f=w&&w.querySelector('iframe'); return !!(f&&f.contentDocument&&f.contentDocument.getElementById('heading')); })()",
                timeout=45,
            )

        def surface_state():
            return page.evaluate(
                """(() => {
                    const wrap = document.querySelector('#smtp4dev-browser-preview');
                    const frame = wrap && wrap.querySelector('iframe');
                    if (!frame) return { exists: false };
                    const doc = frame.contentDocument;
                    const cs = frame.style;
                    const rect = frame.getBoundingClientRect();
                    return {
                        exists: true,
                        display: wrap.style.display,
                        srcdoc: !!frame.getAttribute('srcdoc'),
                        sandbox: frame.getAttribute('sandbox') || '',
                        srcdocHasScript: (frame.getAttribute('srcdoc') || '').includes('<script'),
                        srcdocHasOnclick: (frame.getAttribute('srcdoc') || '').includes('onclick'),
                        srcdocHasBaseTarget: (frame.getAttribute('srcdoc') || '').includes('target="_blank"'),
                        heading: doc ? (doc.getElementById('heading')?.textContent || '') : '',
                        scriptRan: doc ? !!doc.defaultView.__ran : null,
                        handlerAttr: doc ? !!doc.getElementById('handler')?.getAttribute('onclick') : null,
                        headingColor: doc ? doc.defaultView.getComputedStyle(doc.getElementById('heading')).color : '',
                        cardBorder: doc ? doc.defaultView.getComputedStyle(doc.getElementById('card')).borderTopColor : '',
                        flexGap: doc ? doc.defaultView.getComputedStyle(doc.querySelector('.bar')).columnGap : '',
                        oneRect: doc ? (() => { const r = doc.getElementById('one').getBoundingClientRect(); return {x:r.x,y:r.y,w:r.width,h:r.height}; })() : null,
                        twoRect: doc ? (() => { const r = doc.getElementById('two').getBoundingClientRect(); return {x:r.x,y:r.y,w:r.width,h:r.height}; })() : null,
                        gradient: doc ? doc.defaultView.getComputedStyle(doc.getElementById('grad')).backgroundImage : '',
                        cidSrc: doc ? doc.getElementById('cidimg').getAttribute('src') : '',
                        cidLoaded: doc ? doc.getElementById('cidimg').naturalWidth : 0,
                        dataLoaded: doc ? doc.getElementById('dataimg').naturalWidth : 0,
                        transform: cs.transform,
                        filter: cs.filter,
                        iframeRect: {x: rect.x, y: rect.y, w: rect.width, h: rect.height},
                        wrapRect: (() => { const r = wrap.getBoundingClientRect(); return {x:r.x,y:r.y,w:r.width,h:r.height}; })(),
                    };
                })()"""
            )

        open_preview()
        state = surface_state()
        check("Browser UI uses a real iframe browser preview surface", state.get("exists") and state.get("srcdoc"), repr(state))
        check("Browser preview document keeps sanitized markup and base target", state.get("srcdocHasBaseTarget") and not state.get("srcdocHasScript") and not state.get("srcdocHasOnclick"), repr(state))
        check("Browser preview iframe is sandboxed without script execution", "allow-scripts" not in (state.get("sandbox") or "") and "allow-same-origin" in (state.get("sandbox") or ""), repr(state))
        check("Browser preview sanitizes script execution and event handlers", state.get("scriptRan") is False and state.get("handlerAttr") is False, repr(state))
        check("Browser preview renders DOM text and CSS in Edge", state.get("heading") == "Browser Preview" and state.get("headingColor") == "rgb(204, 0, 0)" and state.get("cardBorder") == "rgb(51, 102, 204)", repr(state))
        one, two = state.get("oneRect") or {}, state.get("twoRect") or {}
        check(
            "Browser preview executes flexbox layout in Edge",
            state.get("flexGap") == "10px" and abs(one.get("w", 0) - two.get("w", 0)) <= 1 and abs(one.get("y", 0) - two.get("y", 0)) <= 1 and two.get("x", 0) > one.get("x", 0) + one.get("w", 0) - 1,
            f"one={one} two={two} gap={state.get('flexGap')}",
        )
        check("Browser preview renders CSS gradients", "linear-gradient" in (state.get("gradient") or ""), repr(state.get("gradient")))
        check("Browser preview resolves CID and data images", state.get("cidLoaded") == 40 and state.get("dataLoaded") == 10 and "api/Messages/" in (state.get("cidSrc") or ""), repr((state.get("cidSrc"), state.get("cidLoaded"), state.get("dataLoaded"))))
        wrap = state.get("wrapRect") or {}
        frame = state.get("iframeRect") or {}
        check("Browser preview iframe is positioned over the GPUI preview pane", wrap.get("w", 0) > 100 and frame.get("w", 0) > 100 and abs(frame.get("x", 0) - wrap.get("x", 0)) <= 1 and abs(frame.get("y", 0) - wrap.get("y", 0)) <= 1, f"wrap={wrap} frame={frame}")

        # Switching to the plain-text tab must hide the browser iframe.
        e2e_command(page, {"cmd": "preview_tab", "tab": "plain"})
        hidden_display = wait_for_js(page, "document.querySelector('#smtp4dev-browser-preview')?.style.display === 'none' ? 'none' : ''", timeout=15)
        check("Browser preview iframe hides on the plain-text tab", hidden_display == "none", repr(hidden_display))

        # Force dark mode via the persisted preview colour-scheme preference.
        page.evaluate("localStorage.setItem('smtp4dev-preview-color-scheme','dark')")
        page.call("Page.reload")
        wait_gpui(page)
        wait_e2e_ready(page)
        e2e_command(page, {"cmd": "dismiss_getting_started"})
        wait_e2e(page, lambda s: s.get("messagesCount", 0) >= 1, timeout=25, description="reloaded message list")
        open_preview()
        dark_state = surface_state()
        check("Forced dark mode inverts the real browser iframe", "invert(1)" in (dark_state.get("filter") or ""), repr(dark_state.get("filter")))
        check("Forced dark mode document still renders", dark_state.get("heading") == "Browser Preview", repr(dark_state.get("heading")))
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
