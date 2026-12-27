#!/usr/bin/env python3
"""Headless Edge E2E proving the browser UI falls back to WebGL2 without WebGPU."""
import base64
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_gpui_attachment_e2e import Cdp, EDGE_EXE, check, failures, free_port, start_edge

ROOT = Path(__file__).resolve().parents[2]
RUST_EXE = Path(os.environ.get("RUST_EXE", str(Path(tempfile.gettempdir()) / "smtp4dev-target" / "debug" / "smtp4dev.exe")))
RUST_CWD = Path(os.environ.get("RUST_CWD", str(ROOT)))

DISABLE_WEBGPU_SCRIPT = r"""
(() => {
  try {
    Object.defineProperty(Navigator.prototype, 'gpu', {
      configurable: true,
      enumerable: false,
      get() { return undefined; }
    });
  } catch (e) {}
  try { delete Navigator.prototype.gpu; } catch (e) {}
})();
"""


def wait_http(url, proc, log_path, timeout=240):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"server exited ({proc.returncode}): {Path(log_path).read_text(errors='replace')[-3000:]}")
        try:
            with urllib.request.urlopen(url + "/api/Version", timeout=2) as response:
                if response.status == 200:
                    return
        except Exception:
            time.sleep(0.25)
    raise TimeoutError(f"server not ready: {Path(log_path).read_text(errors='replace')[-3000:]}")


def open_blank_target(debug_port):
    request = urllib.request.Request(
        f"http://127.0.0.1:{debug_port}/json/new?" + urllib.parse.quote("about:blank", safe=":/?=&"),
        method="PUT",
    )
    with urllib.request.urlopen(request, timeout=10) as response:
        target = json.loads(response.read().decode("utf-8"))
    page = Cdp(target["webSocketDebuggerUrl"], debug_port)
    page.call("Page.enable")
    page.call("Runtime.enable")
    page.call("DOM.enable")
    page.call("Network.enable")
    page.call("Emulation.setDeviceMetricsOverride", {
        "width": 1200, "height": 900, "deviceScaleFactor": 1, "mobile": False,
    })
    page.call("Page.addScriptToEvaluateOnNewDocument", {"source": DISABLE_WEBGPU_SCRIPT})
    return page


def main():
    failures.clear()
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Edge not found: {EDGE_EXE}")

    temp = Path(tempfile.mkdtemp(prefix="gpui-webgl2-fallback-e2e-"))
    data_dir = temp / "data"
    data_dir.mkdir()
    appdata = temp / "appdata"
    appdata.mkdir()
    web_port = free_port()
    log_path = temp / "rust.log"
    log = log_path.open("wb")
    env = os.environ.copy()
    env["APPDATA"] = str(appdata)
    proc = subprocess.Popen(
        [str(RUST_EXE), "--baseappdatapath", str(data_dir), f"--urls=http://127.0.0.1:{web_port}",
         "--smtpport=0", "--imapport=0", "--pop3port=0", "--allowremoteconnections-"],
        cwd=str(RUST_CWD), stdout=log, stderr=subprocess.STDOUT, env=env,
    )
    edge = None
    page = None
    try:
        base = f"http://127.0.0.1:{web_port}"
        wait_http(base, proc, log_path)
        debug_port = free_port()
        edge = start_edge(debug_port, temp / "edge-profile")
        page = open_blank_target(debug_port)
        page.call("Page.navigate", {"url": base + "/"})

        deadline = time.time() + 120
        ready = False
        last_state = None
        while time.time() < deadline:
            try:
                last_state = page.evaluate("""({
                    title: document.title,
                    gpu: typeof navigator.gpu,
                    canvasCount: document.querySelectorAll('canvas').length,
                    canvas: [...document.querySelectorAll('canvas')].some(c => c.width > 0 && c.height > 0),
                    error: document.querySelector('body > p')?.textContent || ''
                })""")
                if last_state and last_state["title"] == "smtp4dev" and last_state["canvas"]:
                    ready = True
                    break
            except Exception:
                pass
            time.sleep(0.5)
        check("WebGPU is unavailable in the fallback test page",
              bool(last_state) and last_state.get("gpu") == "undefined", repr(last_state))
        check("GPUI initializes a canvas without WebGPU", ready, repr(last_state))
        check("GPUI fallback does not show a graphics failure message",
              bool(last_state) and not last_state.get("error"), repr(last_state))

        backend = page.evaluate("""(() => {
            const canvas = document.querySelector('canvas');
            if (!canvas) return { exists: false };
            const gl = canvas.getContext('webgl2');
            return {
                exists: true,
                webgl2: !!gl,
                isWebGL2: typeof WebGL2RenderingContext !== 'undefined' && gl instanceof WebGL2RenderingContext,
                webgpu: !!canvas.getContext('webgpu'),
                width: canvas.width,
                height: canvas.height
            };
        })()""")
        check("fallback canvas uses a WebGL2 rendering context",
              bool(backend) and backend.get("exists") and backend.get("webgl2") and backend.get("isWebGL2") and not backend.get("webgpu"),
              repr(backend))

        # Verify the WebGL2-rendered UI has real content (not a blank canvas).
        screenshot = base64.b64decode(page.call("Page.captureScreenshot", {"format": "png"})["data"])
        check("WebGL2-rendered UI paints a non-trivial screenshot", len(screenshot) > 10_000, f"png_bytes={len(screenshot)}")

        ws = page.wait_event("Network.webSocketCreated", timeout=30)
        check("WebGL2 fallback UI connects to the notifications hub",
              "/hubs/notifications" in ws.get("url", ""), repr(ws.get("url")))
    finally:
        if page is not None:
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
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=8)
            except Exception:
                proc.kill()
        log.close()

    print("\nRESULT:", "ALL PASS" if not failures else f"{len(failures)} FAILURE(S): {failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
