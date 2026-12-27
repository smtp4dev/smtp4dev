#!/usr/bin/env python3
"""Headless Edge E2E proving the browser UI falls back to WebGL2 without WebGPU."""
import base64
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
    open_cdp_target,
    start_edge,
    standard_server,
    wait_for_js,
    wait_until,
)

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


def main():
    failures.clear()
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Edge not found: {EDGE_EXE}")

    temp = Path(tempfile.mkdtemp(prefix="gpui-webgl2-fallback-e2e-"))
    appdata = temp / "appdata"
    env = clean_env(appdata)
    server = standard_server(
        RUST_EXE, RUST_CWD, temp, "rust",
        extra_args=["--allowremoteconnections-"], env=env, appdata_dir=appdata,
    )
    edge = None
    page = None
    try:
        base = server.base
        debug_port = free_port()
        edge = start_edge(debug_port, temp / "edge-profile")
        page = open_cdp_target(debug_port, base + "/", scripts=[DISABLE_WEBGPU_SCRIPT])
        last_state = wait_for_js(page, """(() => {
            const s = {
                title: document.title,
                gpu: typeof navigator.gpu,
                canvasCount: document.querySelectorAll('canvas').length,
                canvas: [...document.querySelectorAll('canvas')].some(c => c.width > 0 && c.height > 0),
                error: document.querySelector('body > p')?.textContent || ''
            };
            if (s.title === 'smtp4dev' && s.canvas) return s;
            if (s.error) return s;
            return false;
        })()""", timeout=120, interval=0.25)
        check("WebGPU is unavailable in the fallback test page",
              bool(last_state) and last_state.get("gpu") == "undefined", repr(last_state))
        check("GPUI initializes a canvas without WebGPU", bool(last_state and last_state.get("canvas")), repr(last_state))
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

        # Wait for the network websocket event explicitly (Network was enabled before navigation).
        try:
            ws_event = page.wait_event("Network.webSocketCreated", timeout=30)
            ws_url = ws_event.get("url", "")
        except TimeoutError:
            ws_url = ""
        check("WebGL2 fallback UI connects to the notifications hub",
              "/hubs/notifications" in ws_url, repr(ws_url))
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
        server.stop()

    print("\nRESULT:", "ALL PASS" if not failures else f"{len(failures)} FAILURE(S): {failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
