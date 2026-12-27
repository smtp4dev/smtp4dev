#!/usr/bin/env python3
"""Shared isolation, CDP and polling helpers for smtp4dev parity/E2E tests.

Every test that launches a server should use :func:`clean_env` and an isolated
temporary APPDATA/XDG_CONFIG_HOME directory, and should prefer :func:`wait_until`
or :func:`wait_for_js` over fixed sleeps.
"""
from __future__ import annotations

import json
import os
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Callable, Iterable, Optional

ROOT = Path(__file__).resolve().parents[2]
RUST_EXE = Path(os.environ.get("RUST_EXE", str(Path(tempfile.gettempdir()) / "smtp4dev-target" / "debug" / "smtp4dev.exe")))
RUST_CWD = Path(os.environ.get("RUST_CWD", str(ROOT)))
REF_CWD = Path(os.environ.get("REF_CWD", str(Path(tempfile.gettempdir()) / "smtp4dev-3.21.0-release")))
REF_EXE = Path(os.environ.get("REF_EXE", str(REF_CWD / "smtp4dev.exe")))
EDGE_EXE = Path(os.environ.get(
    "EDGE_EXE",
    str(Path(os.environ.get("PROGRAMFILES(X86)", r"C:\Program Files (x86)")) / "Microsoft" / "Edge" / "Application" / "msedge.exe"),
))
OPENSSL = Path(os.environ.get("OPENSSL", r"C:\Program Files\Git\usr\bin\openssl.exe"))

_ENV_PREFIXES = ("ServerOptions", "RelayOptions", "DesktopOptions", "ClientOptions", "Kestrel", "ASPNETCORE_", "DOTNET_")
failures: list[str] = []


def check(name: str, passed: bool, detail: str = "") -> None:
    print(("PASS " if passed else "FAIL ") + name + (f" :: {detail}" if detail and not passed else ""), flush=True)
    if not passed:
        failures.append(name)


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def clean_env(appdata: Path | str, extra: Optional[dict[str, str]] = None) -> dict[str, str]:
    """Return an isolated process environment without host smtp4dev overrides."""
    env = os.environ.copy()
    for key in list(env):
        if key.startswith(_ENV_PREFIXES):
            env.pop(key, None)
    appdata = Path(appdata)
    appdata.mkdir(parents=True, exist_ok=True)
    env["APPDATA"] = str(appdata)
    env["XDG_CONFIG_HOME"] = str(appdata)
    local = appdata / "local"
    local.mkdir(exist_ok=True)
    env["LOCALAPPDATA"] = str(local)
    if extra:
        env.update(extra)
    return env


def wait_until(predicate: Callable[[], object], timeout: float = 30.0, interval: float = 0.1, description: str = "condition"):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        try:
            value = predicate()
            if value:
                return value
            last = value
        except Exception as error:  # polling helpers intentionally tolerate transient failures
            last = error
        time.sleep(interval)
    raise TimeoutError(f"timed out waiting for {description}; last={last!r}")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


opener_no_redirect = urllib.request.build_opener(NoRedirect)


def request(base: str, path: str, method: str = "GET", data=None, headers=None, follow: bool = True, timeout: float = 15.0):
    req = urllib.request.Request(base + path, method=method, data=data, headers=headers or {})
    try:
        if follow:
            with urllib.request.urlopen(req, timeout=timeout) as response:
                return response.status, {k.lower(): v for k, v in response.headers.items()}, response.read()
        with opener_no_redirect.open(req, timeout=timeout) as response:
            return response.status, {k.lower(): v for k, v in response.headers.items()}, response.read()
    except urllib.error.HTTPError as error:
        return error.code, {k.lower(): v for k, v in error.headers.items()}, error.read()


def json_request(base: str, path: str, **kwargs):
    status, headers, body = request(base, path, **kwargs)
    return status, headers, (json.loads(body) if body else None)


class ServerHandle:
    def __init__(self, process: subprocess.Popen, log, log_path: Path, base: str, port: int):
        self.process = process
        self.proc = process
        self.log = log
        self.log_path = log_path
        self.base = base
        self.url = base
        self.port = port

    @property
    def pid(self) -> int:
        return self.process.pid

    def stop(self, timeout: float = 8.0) -> None:
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.process.kill()
                try:
                    self.process.wait(timeout=timeout)
                except subprocess.TimeoutExpired:
                    pass
        try:
            self.log.flush()
            self.log.close()
        except Exception:
            pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.stop()
        return False


def wait_server_ready(base: str, handle: ServerHandle, path: str = "/api/Version", headers=None, timeout: float = 180.0) -> None:
    def ready():
        if handle.process.poll() is not None:
            tail = handle.log_path.read_text(errors="replace")[-3000:] if handle.log_path.exists() else ""
            raise RuntimeError(f"server exited ({handle.process.returncode}): {tail}")
        status, _, _ = request(base, path, headers=headers, timeout=2)
        return status == 200

    try:
        wait_until(ready, timeout=timeout, interval=0.25, description=f"server readiness at {base}{path}")
    except Exception:
        handle.stop()
        raise


def launch_server(
    exe: Path,
    cwd: Path,
    temp: Path,
    label: str,
    args: list[str],
    *,
    env: Optional[dict[str, str]] = None,
    appdata_dir: Optional[Path] = None,
    base: Optional[str] = None,
    port: Optional[int] = None,
    ready_path: Optional[str] = "/api/Version",
    ready_headers=None,
    ready_timeout: float = 180.0,
    log_mode: str = "wb",
    stdin=subprocess.DEVNULL,
    creationflags: int = 0,
    use_temp_cwd: bool = False,
) -> ServerHandle:
    temp = Path(temp)
    temp.mkdir(parents=True, exist_ok=True)
    appdata = Path(appdata_dir) if appdata_dir is not None else temp / f"appdata-{label}"
    if env is None:
        env = clean_env(appdata)
    log_path = temp / f"{label}.log"
    log = log_path.open(log_mode)
    proc = subprocess.Popen(
        [str(a) for a in args],
        cwd=str(cwd),
        stdout=log,
        stderr=subprocess.STDOUT,
        stdin=stdin,
        env=env,
        creationflags=creationflags,
    )
    if base is None:
        base = f"http://127.0.0.1:{port}" if port is not None else ""
    handle = ServerHandle(proc, log, log_path, base, port or 0)
    if ready_path is not None:
        wait_server_ready(base, handle, path=ready_path, headers=ready_headers, timeout=ready_timeout)
    return handle


def standard_server(
    exe: Path,
    cwd: Path,
    temp: Path,
    label: str,
    extra_args: Iterable[str] = (),
    *,
    env: Optional[dict[str, str]] = None,
    web_port: Optional[int] = None,
    data_dir: Optional[Path] = None,
    appdata_dir: Optional[Path] = None,
    ready_path: str = "/api/Version",
    ready_headers=None,
    ready_timeout: float = 180.0,
    restart: bool = False,
    base_url_prefix: str = "",
    urls: Optional[str] = None,
    include_default_protocol_args: bool = True,
) -> ServerHandle:
    """Launch a server with standard isolated args and wait until ready."""
    temp = Path(temp)
    port = web_port or free_port()
    data = Path(data_dir) if data_dir is not None else temp / f"data-{label}"
    data.mkdir(parents=True, exist_ok=True)
    base = f"http://127.0.0.1:{port}"
    url_arg = urls if urls is not None else f"http://127.0.0.1:{port}"
    args: list[str] = [str(exe), "--baseappdatapath", str(data)]
    if url_arg:
        args.append(f"--urls={url_arg}")
    if include_default_protocol_args:
        args.extend(["--smtpport=0", "--imapport=0", "--pop3port=0"])
    args.extend(extra_args)
    return launch_server(
        exe, cwd, temp, label, args,
        env=env, appdata_dir=appdata_dir, base=base, port=port,
        ready_path=(base_url_prefix + ready_path) if ready_path else None,
        ready_headers=ready_headers, ready_timeout=ready_timeout,
        log_mode="ab" if restart else "wb",
    )


def stop_process(proc: subprocess.Popen, log=None, timeout: float = 8.0) -> None:
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            proc.kill()
            try:
                proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                pass
    if log is not None:
        try:
            log.close()
        except Exception:
            pass


class Cdp:
    def __init__(self, url: str, debug_port: int, timeout: float = 10.0):
        import websocket  # lazy so non-browser parity scripts do not need the package
        self._websocket = websocket
        self.ws = websocket.create_connection(url, timeout=timeout, origin=f"http://127.0.0.1:{debug_port}")
        self.next_id = 0
        self.events: list[dict] = []

    def _receive(self, timeout: float):
        self.ws.settimeout(timeout)
        try:
            return json.loads(self.ws.recv())
        except self._websocket.WebSocketTimeoutException as error:
            raise TimeoutError("timed out waiting for a DevTools event") from error

    def call(self, method: str, params=None, timeout: float = 30.0):
        self.next_id += 1
        call_id = self.next_id
        self.ws.send(json.dumps({"id": call_id, "method": method, "params": params or {}}))
        deadline = time.time() + timeout
        while time.time() < deadline:
            message = self._receive(max(0.1, deadline - time.time()))
            if message.get("id") == call_id:
                if "error" in message:
                    raise RuntimeError(f"CDP {method} failed: {message['error']}")
                return message.get("result", {})
            self.events.append(message)
        raise TimeoutError(f"CDP command {method} timed out")

    def wait_event(self, method: str, timeout: float = 10.0):
        deadline = time.time() + timeout
        while time.time() < deadline:
            for index, event in enumerate(self.events):
                if event.get("method") == method:
                    return self.events.pop(index).get("params", {})
            message = self._receive(max(0.1, deadline - time.time()))
            if message.get("method") == method:
                return message.get("params", {})
            self.events.append(message)
        raise TimeoutError(f"CDP event {method} did not arrive")

    def evaluate(self, expression: str, await_promise: bool = False):
        result = self.call("Runtime.evaluate", {
            "expression": expression,
            "returnByValue": True,
            "awaitPromise": await_promise,
        })
        if "exceptionDetails" in result:
            raise RuntimeError(f"Browser evaluation failed: {result['exceptionDetails']}")
        return result.get("result", {}).get("value")

    def wait_for(self, expression: str, timeout: float = 40.0, interval: float = 0.15, await_promise: bool = False):
        return wait_until(
            lambda: self.evaluate(expression, await_promise=await_promise),
            timeout=timeout, interval=interval, description=expression,
        )

    def key(self, key: str, code: str, virtual_key: int, modifiers: int = 0):
        base = {
            "key": key, "code": code,
            "windowsVirtualKeyCode": virtual_key, "nativeVirtualKeyCode": virtual_key,
            "modifiers": modifiers,
        }
        self.call("Input.dispatchKeyEvent", {**base, "type": "keyDown"})
        if key == "Enter":
            self.call("Input.dispatchKeyEvent", {**base, "type": "char", "text": "\r", "unmodifiedText": "\r"})
        self.call("Input.dispatchKeyEvent", {**base, "type": "keyUp"})

    def type_text(self, text: str):
        for char in text:
            if char.isalpha() and char.isascii():
                key = char
                code = f"Key{char.upper()}"
                virtual_key = ord(char.upper())
                modifiers = 8 if char.isupper() else 0
                unmodified = char.lower()
            elif char.isdigit():
                key = char
                code = f"Digit{char}"
                virtual_key = ord(char)
                modifiers = 0
                unmodified = char
            elif char == " ":
                key, code, virtual_key, modifiers, unmodified = " ", "Space", 32, 0, " "
            elif char == ".":
                key, code, virtual_key, modifiers, unmodified = ".", "Period", 190, 0, "."
            elif char == "@":
                key, code, virtual_key, modifiers, unmodified = "@", "Digit2", 50, 8, "2"
            elif char == "-":
                key, code, virtual_key, modifiers, unmodified = "-", "Minus", 189, 0, "-"
            elif char == "*":
                key, code, virtual_key, modifiers, unmodified = "*", "Digit8", 56, 8, "8"
            else:
                raise ValueError(f"CDP test key encoder does not handle {char!r}")
            base = {
                "key": key, "code": code,
                "windowsVirtualKeyCode": virtual_key,
                "nativeVirtualKeyCode": virtual_key,
                "text": char, "unmodifiedText": unmodified,
                "modifiers": modifiers,
            }
            self.call("Input.dispatchKeyEvent", {**base, "type": "keyDown"})
            self.call("Input.dispatchKeyEvent", {**base, "type": "keyUp"})

    def click(self, x: float, y: float):
        base = {"x": x, "y": y, "button": "left", "clickCount": 1}
        self.call("Input.dispatchMouseEvent", {**base, "type": "mouseMoved", "buttons": 0})
        self.call("Input.dispatchMouseEvent", {**base, "buttons": 1, "type": "mousePressed"})
        self.call("Input.dispatchMouseEvent", {**base, "buttons": 0, "type": "mouseReleased"})

    def close(self):
        try:
            self.ws.close()
        except Exception:
            pass


def start_edge(debug_port: int, profile: Path, timeout: float = 30.0):
    profile.mkdir(parents=True, exist_ok=True)
    args = [
        str(EDGE_EXE), "--headless=new", "--enable-unsafe-webgpu", "--ignore-gpu-blocklist",
        "--disable-gpu-sandbox", "--no-first-run", "--no-default-browser-check",
        "--remote-allow-origins=*", f"--remote-debugging-port={debug_port}",
        f"--user-data-dir={profile}", "about:blank",
    ]
    proc = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    deadline = time.time() + timeout
    while time.time() < deadline:
        if proc.poll() is not None:
            raise RuntimeError("Edge exited before its DevTools endpoint became available")
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{debug_port}/json/version", timeout=1):
                return proc
        except Exception:
            time.sleep(0.25)
    proc.terminate()
    raise TimeoutError("Edge DevTools endpoint did not start")


def open_cdp_target(debug_port: int, url: Optional[str] = None, scripts: Iterable[str] = (), timeout: float = 10.0):
    target_url = urllib.parse.quote(url or "about:blank", safe=":/?=&")
    request_obj = urllib.request.Request(f"http://127.0.0.1:{debug_port}/json/new?{target_url}", method="PUT")
    with urllib.request.urlopen(request_obj, timeout=timeout) as response:
        target = json.loads(response.read().decode("utf-8"))
    page = Cdp(target["webSocketDebuggerUrl"], debug_port)
    page.call("Page.enable")
    page.call("Runtime.enable")
    page.call("DOM.enable")
    page.call("Page.bringToFront")
    page.call("Page.setInterceptFileChooserDialog", {"enabled": True})
    page.call("Network.enable")
    page.call("Log.enable")
    page.call("Emulation.setDeviceMetricsOverride", {
        "width": 1200, "height": 900, "deviceScaleFactor": 1, "mobile": False,
    })
    for script in scripts:
        page.call("Page.addScriptToEvaluateOnNewDocument", {"source": script})
    if scripts and url:
        page.call("Page.navigate", {"url": url})
    return page


def open_edge_target(cdp: int, url: str, scripts: Iterable[str] = ()):
    return open_cdp_target(cdp, url, scripts=scripts)


def wait_gpui(page: Cdp, timeout: float = 90.0, wait_websocket: bool = True):
    def ready():
        state = page.evaluate("({title:document.title, canvas:[...document.querySelectorAll('canvas')].some(c=>c.width>0&&c.height>0), error:document.querySelector('body > p')?.textContent||''})")
        if state and state.get("title") == "smtp4dev" and state.get("canvas"):
            return state
        if state and state.get("error"):
            raise RuntimeError(f"GPUI failed to initialize: {state['error']}")
        return False

    wait_until(ready, timeout=timeout, interval=0.25, description="GPUI WASM canvas initialization")
    if not wait_websocket:
        return ""
    event = page.wait_event("Network.webSocketCreated", timeout=max(1.0, min(30.0, timeout)))
    return event.get("url", "")


def wait_for_js(page: Cdp, expression: str, timeout: float = 40.0, interval: float = 0.15, await_promise: bool = False):
    return page.wait_for(expression, timeout=timeout, interval=interval, await_promise=await_promise)


def wait_server(base: str, process, log_path, timeout: float = 240.0) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"server exited ({process.returncode}): {Path(log_path).read_text(errors='replace')[-3000:]}")
        try:
            status, _, _ = request(base, "/api/Version", timeout=2)
            if status == 200:
                return
        except Exception:
            pass
        time.sleep(0.25)
    raise TimeoutError(f"server not ready: {Path(log_path).read_text(errors='replace')[-3000:]}")


def screenshot_dark_pixels(page: Cdp, x: int, y: int, width: int, height: int) -> int:
    data = page.call("Page.captureScreenshot", {"format": "png"})["data"]
    expression = f"""
        (async () => {{
            const img = new Image();
            img.src = 'data:image/png;base64,' + {json.dumps(data)};
            await img.decode();
            const canvas = document.createElement('canvas');
            canvas.width = img.width;
            canvas.height = img.height;
            const ctx = canvas.getContext('2d');
            ctx.drawImage(img, 0, 0);
            const pixels = ctx.getImageData({x}, {y}, {width}, {height}).data;
            let dark = 0;
            for (let i = 0; i < pixels.length; i += 4) {{
                if (pixels[i] < 128 && pixels[i + 1] < 128 && pixels[i + 2] < 128) dark++;
            }}
            return dark;
        }})()
    """
    return page.evaluate(expression, await_promise=True)



def wait_for_network_request(page: Cdp, predicate: Callable[[str], bool], timeout: float = 15.0) -> dict:
    """Wait for a Network.requestWillBeSent whose URL satisfies predicate."""
    deadline = time.time() + timeout
    seen = []
    while time.time() < deadline:
        for index, event in enumerate(page.events):
            if event.get("method") == "Network.requestWillBeSent":
                url = event.get("params", {}).get("request", {}).get("url", "")
                if predicate(url):
                    return page.events.pop(index).get("params", {})
        message = page._receive(max(0.1, deadline - time.time()))
        if message.get("method") == "Network.requestWillBeSent":
            url = message.get("params", {}).get("request", {}).get("url", "")
            if predicate(url):
                return message.get("params", {})
            seen.append(url)
        page.events.append(message)
    raise TimeoutError(f"network request matching predicate did not arrive; recent={seen[-10:]}")


def e2e_state(page: Cdp) -> dict:
    raw = page.evaluate("window.__smtp4devE2EStateJSON || '{}'")
    try:
        return json.loads(raw) if isinstance(raw, str) else (raw or {})
    except Exception:
        return {}


def e2e_command(page: Cdp, command: dict) -> None:
    payload = json.dumps(command)
    page.evaluate(f"window.__smtp4devE2ECommand && window.__smtp4devE2ECommand({payload})")


def wait_e2e_ready(page: Cdp, timeout: float = 60.0) -> dict:
    state = wait_until(
        lambda: e2e_state(page) if page.evaluate("typeof window.__smtp4devE2ECommand === 'function' && !!window.__smtp4devE2EStateJSON") else False,
        timeout=timeout, interval=0.15, description="browser E2E bridge",
    )
    return state


def wait_e2e(page: Cdp, predicate: Callable[[dict], object], timeout: float = 30.0, description: str = "E2E state"):
    return wait_until(lambda: predicate(e2e_state(page)) and e2e_state(page), timeout=timeout, interval=0.15, description=description)
