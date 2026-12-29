#!/usr/bin/env python3
"""Headless Edge E2E for GPUI browser attachment selection and relay output.

Requires Microsoft Edge, the Python `websocket-client` package, the GPUI WASM
bundle, and the pinned smtp4dev 3.21.0 reference archive.
"""
import email.policy
import base64
import json
import os
import queue
import smtplib
import socket
import socketserver
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from email.parser import BytesParser
from email.message import EmailMessage
from pathlib import Path

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_harness import (  # noqa: E402
    Cdp,
    EDGE_EXE,
    REF_CWD,
    REF_EXE,
    ROOT,
    RUST_CWD,
    RUST_EXE,
    check,
    clean_env,
    e2e_command,
    e2e_state,
    failures,
    free_port,
    open_edge_target,
    screenshot_dark_pixels,
    start_edge,
    wait_e2e,
    wait_e2e_ready,
    wait_for_js,
    wait_gpui,
    wait_server,
    wait_until,
)


class RelayHandler(socketserver.StreamRequestHandler):
    def send(self, line):
        self.wfile.write(line.encode("ascii") + b"\r\n")
        self.wfile.flush()

    def handle(self):
        self.send("220 local attachment-capture SMTP")
        while True:
            try:
                line = self.rfile.readline()
            except OSError:
                return
            if not line:
                return
            command = line.partition(b" ")[0].strip().upper()
            if command in (b"EHLO", b"HELO"):
                self.send("250-localhost")
                self.send("250-8BITMIME")
                self.send("250 SIZE 10485760")
            elif command in (b"MAIL", b"RCPT", b"RSET", b"NOOP"):
                self.send("250 OK")
            elif command == b"DATA":
                self.send("354 End data with <CR><LF>.<CR><LF>")
                chunks = []
                while True:
                    data_line = self.rfile.readline()
                    if not data_line or data_line in (b".\r\n", b".\n"):
                        break
                    if data_line.startswith(b".."):
                        data_line = data_line[1:]
                    chunks.append(data_line)
                self.server.messages.put(b"".join(chunks))
                self.send("250 queued")
            elif command == b"QUIT":
                self.send("221 Bye")
                return
            else:
                self.send("250 OK")


class CaptureSMTPServer(socketserver.ThreadingMixIn, socketserver.TCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, address):
        super().__init__(address, RelayHandler)
        self.messages = queue.Queue()


def wait_http(url, proc, log_path, timeout=240):
    wait_server(url, proc, log_path, timeout=timeout)


def get_server_settings(url):
    with urllib.request.urlopen(url + "/api/Server", timeout=10) as response:
        return json.loads(response.read().decode("utf-8"))


def change_settings_elsewhere(url, page, settings=None):
    """Saves settings (by default the current ones) as another client would, and
    returns once the UI has fetched them again."""
    fetches = "performance.getEntriesByType('resource').filter(e=>e.name.endsWith('/api/Server')).length"
    before = page.evaluate(fetches)
    request = urllib.request.Request(
        url + "/api/Server",
        data=json.dumps(settings or get_server_settings(url)).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        response.read()
    wait_until(lambda: page.evaluate(fetches) > before, timeout=30, description="UI refetching settings")
    time.sleep(1)


def logged_smtp_ports(log_path):
    """The port of every SMTP listener the server has started, oldest first."""
    import re
    text = Path(log_path).read_text(encoding="utf-8", errors="replace")
    return [int(port) for port in re.findall(r"SMTP Server is listening on port (\d+)", text)]


def actual_smtp_port(log_path):
    """Configured port is 0 in /api/Server parity mode; read the bound port from the log."""
    ports = logged_smtp_ports(log_path)
    if not ports:
        text = Path(log_path).read_text(encoding="utf-8", errors="replace")
        raise RuntimeError(f"Could not find bound SMTP port in {log_path}: {text[-1000:]}")
    return ports[-1]


def start_server(exe, cwd, label, temp, relay_port, web_port=None):
    restart = web_port is not None
    web_port = web_port or free_port()
    data_dir = temp / f"data-{label}"
    data_dir.mkdir(exist_ok=restart)
    log_path = temp / f"{label}.log"
    log = log_path.open("ab" if restart else "wb")
    args = [
        str(exe), "--baseappdatapath", str(data_dir),
        f"--urls=http://127.0.0.1:{web_port}",
        "--smtpport=0", "--imapport=0", "--pop3port=0",
        "--relaysmtpserver=127.0.0.1", f"--relaysmtpport={relay_port}", "--relaytlsmode=None",
    ]
    appdata = temp / f"appdata-{label}"
    env = clean_env(appdata)
    process = subprocess.Popen(args, cwd=str(cwd), stdout=log, stderr=subprocess.STDOUT, env=env)
    wait_http(f"http://127.0.0.1:{web_port}", process, log_path)
    return process, log, f"http://127.0.0.1:{web_port}", log_path


def select_files_through_gpui(page, file_paths):
    e2e_command(page, {"cmd": "open_compose"})
    wait_e2e(page, lambda s: s.get("composeOpen") is True, timeout=20, description="compose dialog")
    wait_for_js(page, "(() => { const f=document.querySelector('#smtp4dev-compose-editor iframe'); const d=f&&f.contentDocument; return !!(d&&d.getElementById('editor')); })()", timeout=20)
    e2e_command(page, {"cmd": "set_compose_field", "field": "from", "value": "sender@example.test"})
    e2e_command(page, {"cmd": "set_compose_field", "field": "to", "value": "recipient@example.test"})
    e2e_command(page, {"cmd": "set_compose_field", "field": "subject", "value": "GPUI browser attachment E2E"})
    e2e_command(page, {"cmd": "choose_attachments"})
    try:
        chooser = page.wait_event("Page.fileChooserOpened", timeout=10)
        node = {"backendNodeId": chooser["backendNodeId"]}
    except Exception:
        # Headless Edge may suppress the native chooser event, but the GPUI
        # button still creates its real file input. Resolve that element via
        # CDP and set the file directly on the browser input.
        document = page.call("DOM.getDocument", {"depth": 1})
        node_id = page.call("DOM.querySelector", {
            "nodeId": document["root"]["nodeId"],
            "selector": "input[type=file]",
        }).get("nodeId", 0)
        if not node_id:
            screenshot = page.call("Page.captureScreenshot", {"format": "png"})["data"]
            debug_png = Path(tempfile.gettempdir()) / "gpui-file-picker-failure.png"
            debug_png.write_bytes(base64.b64decode(screenshot))
            state = page.evaluate("({title:document.title, fileInputs:document.querySelectorAll('input[type=file]').length, text:document.body.innerText, events:window.__gpuiE2EEvents||[]})")
            raise RuntimeError(f"GPUI did not open a file input: {state}; screenshot={debug_png}")
        node = {"nodeId": node_id}
    page.call("DOM.setFileInputFiles", {**node, "files": [str(path) for path in file_paths]})
    time.sleep(0.5)
    e2e_command(page, {"cmd": "choose_attachments"})
    wait_until(lambda: page.evaluate("document.querySelectorAll('input[type=file]').length") > 0, timeout=10, description="second file picker input")
    page.evaluate("document.querySelector('input[type=file]').dispatchEvent(new Event('cancel'))")
    wait_until(lambda: page.evaluate("document.querySelectorAll('input[type=file]').length") == 0, timeout=10, description="cancelled picker input removed")
    check(
        "Cancelling a second browser file picker removes its temporary input",
        page.evaluate("document.querySelectorAll('input[type=file]').length") == 0,
    )
    page.evaluate("""(() => {
        const doc = document.querySelector('#smtp4dev-compose-editor iframe').contentDocument;
        const editor = doc.getElementById('editor');
        editor.focus();
        doc.execCommand('insertText', false, 'Selected from browser file picker attachment.');
    })()""")
    wait_until(lambda: "Selected from browser file picker attachment." in (page.evaluate("document.querySelector('#smtp4dev-compose-editor iframe').contentDocument.getElementById('editor').innerHTML") or ""), timeout=10, description="compose editor body")
    e2e_command(page, {"cmd": "send_compose"})


def capture_fields(raw):
    message = BytesParser(policy=email.policy.default).parsebytes(raw)
    attachments = [part for part in message.iter_attachments() if part.get_filename()]
    if not attachments:
        raise AssertionError("relayed message did not contain a file attachment")
    body = message.get_body(preferencelist=("html",))
    return {
        "from": str(message["From"]),
        "to": str(message["To"]),
        "subject": str(message["Subject"]),
        "html": body.get_content() if body else "",
        "attachments": sorted(
            [
                (part.get_filename(), part.get_content_type(), part.get_payload(decode=True))
                for part in attachments
            ],
            key=lambda attachment: attachment[0],
        ),
    }


def multipart_payload(attachments, body_html):
    boundary = "----smtp4dev-e2e-attachment-boundary"
    body = bytearray()
    body.extend(f"--{boundary}\r\nContent-Disposition: form-data; name=\"bodyHtml\"\r\n\r\n{body_html}\r\n".encode())
    for filename, content_type, file_bytes in attachments:
        body.extend(f"--{boundary}\r\nContent-Disposition: form-data; name=\"attachments\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n".encode())
        body.extend(file_bytes)
        body.extend(b"\r\n")
    body.extend(f"--{boundary}--\r\n".encode())
    return f"multipart/form-data; boundary={boundary}", bytes(body)


def main():
    failures.clear()
    if not REF_EXE.is_file():
        raise FileNotFoundError(f"pinned 3.21.0 reference is missing: {REF_EXE}")
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust server is missing: {RUST_EXE}")
    if not EDGE_EXE.is_file():
        raise FileNotFoundError(f"Edge not found; set EDGE_EXE: {EDGE_EXE}")

    relay = CaptureSMTPServer(("127.0.0.1", 0))
    relay_thread = threading.Thread(target=relay.serve_forever, daemon=True)
    relay_thread.start()
    processes = []
    logs = []
    pages = []
    edge = None

    with tempfile.TemporaryDirectory(prefix="smtp4dev-gpui-attachment-") as temp_name:
        temp = Path(temp_name)
        try:
            rust_proc, rust_log, rust_url, rust_log_path = start_server(RUST_EXE, RUST_CWD, "rust", temp, relay.server_address[1])
            processes.append(rust_proc); logs.append(rust_log)
            ref_proc, ref_log, ref_url, ref_log_path = start_server(REF_EXE, REF_CWD, "ref", temp, relay.server_address[1])
            processes.append(ref_proc); logs.append(ref_log)

            root_page = urllib.request.urlopen(rust_url + "/", timeout=10).read().decode("utf-8")
            check("Rust root serves the GPUI WASM shell", "./assets/gpui-web/smtp4dev_gpui_web.js" in root_page)
            try:
                urllib.request.urlopen(rust_url + "/gpui", timeout=10)
                gpui_status = 200
            except urllib.error.HTTPError as error:
                gpui_status = error.code
            check("Temporary /gpui route is removed (404 parity with reference)", gpui_status == 404, f"status={gpui_status}")

            # Create one SMTP session so the fresh-install getting started
            # dialog is not shown for this established server.
            rust_settings = get_server_settings(rust_url)
            check("Rust /api/Server reports configured port 0 like reference", rust_settings.get("port") == 0, repr(rust_settings.get("port")))
            with smtplib.SMTP("127.0.0.1", actual_smtp_port(rust_log_path), timeout=10) as smtp:
                smtp.quit()

            debug_port = free_port()
            edge = start_edge(debug_port, temp / "edge-profile")
            page = open_edge_target(debug_port, rust_url + "/?e2e=1")
            pages.append(page)
            wait_gpui(page)
            wait_e2e_ready(page)
            e2e_command(page, {"cmd": "dismiss_getting_started"})
            check("GPUI WASM canvas starts in headless Edge", True)

            selected_attachments = [
                ("browser-e2e.bin", "application/octet-stream", b"\x00GPUI attachment\xff\r\n"),
                ("notes.txt", "text/plain", b"Second selected file.\r\n"),
            ]
            file_paths = []
            for name, _, data in selected_attachments:
                path = temp / name
                path.write_bytes(data)
                file_paths.append(path)
            select_files_through_gpui(page, file_paths)
            try:
                rust_raw = relay.messages.get(timeout=30)
            except queue.Empty:
                state = page.evaluate("({title:document.title, fileInputs:document.querySelectorAll('input[type=file]').length, resources:performance.getEntriesByType('resource').map(e=>e.name)})")
                screenshot = page.call("Page.captureScreenshot", {"format": "png"})["data"]
                debug_png = Path(tempfile.gettempdir()) / "gpui-attachment-e2e-failure.png"
                debug_png.write_bytes(base64.b64decode(screenshot))
                print("GPUI browser diagnostics:", state, flush=True)
                print("Rust server log tail:", rust_log_path.read_text(errors="replace")[-4000:], flush=True)
                print("Debug screenshot:", debug_png, flush=True)
                raise
            rust_fields = capture_fields(rust_raw)
            check("GPUI browser selection relays both files", len(rust_fields["attachments"]) == 2, repr(rust_fields["attachments"]))
            check("GPUI browser selection preserves filenames, MIME types and exact bytes", rust_fields["attachments"] == selected_attachments, repr(rust_fields["attachments"]))
            check("GPUI browser selection preserves the sender and recipient", rust_fields["from"] == "sender@example.test" and rust_fields["to"] == "recipient@example.test")
            check(
                "GPUI browser selection preserves the body",
                "Selected from browser file picker attachment." in rust_fields["html"],
                repr(rust_fields["html"]),
            )

            body_html = "Selected from browser file picker attachment."
            mime_type, form = multipart_payload(selected_attachments, body_html)
            query = urllib.parse.urlencode({
                "to": "recipient@example.test", "cc": "", "bcc": "",
                "from": "sender@example.test", "deliverToAll": "false",
                "subject": "GPUI browser attachment E2E",
            })
            request = urllib.request.Request(
                ref_url + "/api/Messages/send?" + query,
                data=form,
                headers={"Content-Type": mime_type},
                method="POST",
            )
            with urllib.request.urlopen(request, timeout=20) as response:
                check("3.21.0 reference accepts equivalent multipart attachment", response.status == 200)
            ref_raw = relay.messages.get(timeout=30)
            ref_fields = capture_fields(ref_raw)
            for key in ("attachments", "html"):
                check(f"GPUI attachment output matches 3.21.0 API for {key}", rust_fields[key] == ref_fields[key])

            expected_host = "gpui-settings-test"
            ref_settings = get_server_settings(ref_url)
            check(
                "3.21.0 Server DTO exposes hostName",
                isinstance(ref_settings.get("hostName"), str),
            )
            e2e_command(page, {"cmd": "go", "nav": "settings"})
            wait_e2e(page, lambda s: s.get("nav") == "settings" and s.get("settingsFetching") is False and bool(s.get("hostNameValue")), timeout=20, description="settings loaded")
            e2e_command(page, {"cmd": "set_settings_field", "key": "hostName", "value": expected_host})
            wait_e2e(page, lambda s: s.get("hostNameValue") == expected_host and s.get("settingsDirty") is True, timeout=10, description="hostname edited")
            listeners_before_save = len(logged_smtp_ports(rust_log_path))
            e2e_command(page, {"cmd": "save_settings"})
            deadline = time.time() + 15
            rust_updated = {}
            while time.time() < deadline:
                try:
                    rust_updated = get_server_settings(rust_url)
                    if rust_updated.get("hostName") == expected_host:
                        break
                except Exception:
                    pass
                time.sleep(0.25)
            # The save also restarts the listeners, after the new value is visible.
            wait_e2e(page, lambda s: s.get("settingsSaving") is False, timeout=60, description="settings save finished")
            check(
                "GPUI settings save persists the host name to the running server",
                rust_updated.get("hostName") == expected_host,
                str(rust_updated.get("hostName")),
            )
            saved_settings = temp / "data-rust" / "appsettings.json"
            try:
                saved_settings_json = json.loads(saved_settings.read_text(encoding="utf-8"))
            except Exception:
                saved_settings_json = {}
            check(
                "GPUI settings save writes the user settings path inside --baseappdatapath",
                saved_settings_json.get("ServerOptions", {}).get("HostName") == expected_host,
                f"{saved_settings}: {saved_settings_json.get('ServerOptions', {}).get('HostName')!r}",
            )

            # With --smtpport=0 the restarted listener has a new port: wait for it to be logged.
            wait_until(
                lambda: len(logged_smtp_ports(rust_log_path)) > listeners_before_save,
                timeout=60, description="SMTP listener restarted after the settings save",
            )

            detail_subject = "GPUI browser detail E2E"
            detail_message = EmailMessage()
            detail_message["From"] = "detail-sender@example.test"
            detail_message["To"] = "detail-recipient@example.test"
            detail_message["Subject"] = detail_subject
            detail_message.set_content("The plain text message detail.")
            detail_message.add_alternative("<p>The HTML message detail.</p>", subtype="html")
            with smtplib.SMTP("127.0.0.1", actual_smtp_port(rust_log_path), timeout=10) as smtp:
                smtp.send_message(detail_message)

            list_query = urllib.parse.urlencode({
                "page": 1, "pageSize": 10, "mailboxName": "Default",
                "folderName": "INBOX", "sortColumn": "subject",
                "sortIsDescending": "false",
            })
            detail_summary = None
            deadline = time.time() + 15
            while time.time() < deadline:
                with urllib.request.urlopen(rust_url + "/api/Messages?" + list_query, timeout=5) as response:
                    summaries = json.loads(response.read().decode("utf-8"))
                detail_summary = next(
                    (item for item in summaries.get("results", []) if item.get("subject") == detail_subject),
                    None,
                )
                if detail_summary:
                    break
                time.sleep(0.25)
            check("Local SMTP message appears in the browser's message list", detail_summary is not None)
            def inbox_unread_count():
                with urllib.request.urlopen(rust_url + "/api/Messages?" + list_query, timeout=10) as response:
                    payload = json.loads(response.read().decode("utf-8"))
                return sum(1 for item in payload.get("results", []) if item.get("isUnread"))

            unread_before = inbox_unread_count()
            check(
                "Message list reports the unread folder message",
                unread_before == 1,
                repr(unread_before),
            )

            e2e_command(page, {"cmd": "go", "nav": "messages"})
            wait_e2e(page, lambda s: s.get("nav") == "messages", timeout=15, description="message list")
            if detail_summary:
                e2e_command(page, {"cmd": "open_message", "id": detail_summary["id"]})
                wait_e2e(page, lambda s: s.get("selectedMessage") == detail_summary["id"] and s.get("detailLoaded") is True, timeout=30, description="detail loaded")
                deadline = time.time() + 15
                message_path = f"/api/Messages/{detail_summary['id']}"
                expected_detail_paths = {
                    message_path,
                    f"{message_path}/html",
                    f"{message_path}/plaintext",
                    f"{message_path}/source",
                    f"{message_path}/analysis",
                    f"{message_path}/markRead",
                }
                detail_request_ids = {}
                while time.time() < deadline and set(detail_request_ids) != expected_detail_paths:
                    event = page.wait_event("Network.requestWillBeSent", timeout=deadline - time.time())
                    request_path = urllib.parse.urlparse(event.get("request", {}).get("url", "")).path
                    if request_path in expected_detail_paths:
                        detail_request_ids[request_path] = event["requestId"]
                response_statuses = {}
                while time.time() < deadline and set(response_statuses) != set(detail_request_ids.values()):
                    event = page.wait_event("Network.responseReceived", timeout=deadline - time.time())
                    request_id = event.get("requestId")
                    if request_id in detail_request_ids.values():
                        response_statuses[request_id] = event.get("response", {}).get("status")
                finished_requests = set()
                while time.time() < deadline and finished_requests != set(detail_request_ids.values()):
                    event = page.wait_event("Network.loadingFinished", timeout=deadline - time.time())
                    request_id = event.get("requestId")
                    if request_id in detail_request_ids.values():
                        finished_requests.add(request_id)
                detail_response = page.call(
                    "Network.getResponseBody",
                    {"requestId": detail_request_ids.get(message_path, "")},
                )
                detail_body = detail_response.get("body", "")
                if detail_response.get("base64Encoded"):
                    detail_body = base64.b64decode(detail_body).decode("utf-8", errors="replace")
                detail_dto = json.loads(detail_body) if detail_body else {}
                check(
                    "Activating a browser message row loads its detail, body, source and analysis",
                    set(detail_request_ids) == expected_detail_paths
                    and finished_requests == set(detail_request_ids.values())
                    and all(status == 200 for status in response_statuses.values()),
                    f"paths={sorted(detail_request_ids)}, statuses={response_statuses}",
                )
                check(
                    "GPUI message detail shows the selected message DTO",
                    detail_dto.get("subject") == detail_subject,
                    repr(detail_dto.get("subject")),
                )
                unread_after = None
                unread_deadline = time.time() + 10
                while time.time() < unread_deadline:
                    try:
                        unread_after = inbox_unread_count()
                        if unread_after == 0:
                            break
                    except Exception:
                        pass
                    time.sleep(0.2)
                check(
                    "Opening a message clears its folder unread count",
                    unread_after == 0,
                    repr(unread_after),
                )
                plain_response = page.call(
                    "Network.getResponseBody",
                    {"requestId": detail_request_ids[f"{message_path}/plaintext"]},
                )
                plain_body = plain_response.get("body", "")
                if plain_response.get("base64Encoded"):
                    plain_body = base64.b64decode(plain_body).decode("utf-8", errors="replace")
                check(
                    "GPUI detail plain-text body matches the captured message",
                    "The plain text message detail." in plain_body,
                    plain_body,
                )
                preview_text = wait_for_js(page, "(() => { const f=document.querySelector('#smtp4dev-browser-preview iframe'); const d=f&&f.contentDocument; return d&&d.body&&d.body.textContent.includes('The HTML message detail.') ? d.body.textContent : ''; })()", timeout=20)
                check(
                    "GPUI HTML preview renders the message body",
                    "The HTML message detail." in (preview_text or "")
                    and (e2e_state(page).get("htmlBodyLength") or 0) > 0,
                    repr((preview_text or "")[:120]),
                )
                e2e_command(page, {"cmd": "preview_tab", "tab": "plain"})
                wait_e2e(page, lambda s: s.get("previewTab") == "plain" and (s.get("plainBodyLength") or 0) > 0, timeout=15, description="plain preview tab")
                wait_for_js(page, "document.querySelector('#smtp4dev-browser-preview')?.style.display === 'none' ? 'none' : ''", timeout=15)
                check(
                    "GPUI plain-text preview renders the message body",
                    "The plain text message detail." in (page.evaluate("(async()=>{const r=await fetch('/api/Messages/'+window.location.hash.split('/message/')[1]+'/plaintext'); return await r.text();})()", await_promise=True) or ""),
                )
                e2e_command(page, {"cmd": "detail_tab", "tab": "parts"})
                e2e_command(page, {"cmd": "select_part", "id": "1"})
                wait_e2e(page, lambda s: s.get("partSourceLoaded") is True, timeout=15, description="part source loaded")
                part_resources = page.evaluate(
                    "performance.getEntriesByType('resource').map(e=>e.name).filter(u=>u.includes('/part/1/'))"
                ) or []
                check(
                    "GPUI parts selection loads part source and encoded source",
                    any(r.endswith("/part/1/source") for r in part_resources)
                    and any(r.endswith("/part/1/raw") for r in part_resources),
                    repr(part_resources),
                )
                (Path(tempfile.gettempdir()) / "gpui-message-part-selected.png").write_bytes(
                    base64.b64decode(page.call("Page.captureScreenshot", {"format": "png"})["data"])
                )
                render_errors = [
                    event for event in page.events
                    if event.get("method") == "Runtime.exceptionThrown"
                    or (
                        event.get("method") == "Runtime.consoleAPICalled"
                        and event.get("params", {}).get("type") == "error"
                    )
                    or (
                        event.get("method") == "Log.entryAdded"
                        and event.get("params", {}).get("entry", {}).get("level") == "error"
                    )
                ]
                render_error_text = json.dumps(render_errors)
                check(
                    "GPUI detail rendering avoids App-borrow and font-resolution panics",
                    "RefCell already borrowed" not in render_error_text
                    and "failed to resolve font" not in render_error_text
                    and "panicked at" not in render_error_text,
                    render_error_text[-1200:],
                )
                if render_errors:
                    print("GPUI browser console errors:", repr(render_errors[-8:]), flush=True)

            # User Settings page: local client preferences persisted like the
            # reference ClientSettingsManager localStorage key.
            page.click(90, 472)  # Settings in app sidebar.
            time.sleep(0.5)
            page.click(250, 486)  # User Settings in the settings navigation.
            time.sleep(0.5)
            page.click(1030, 330)  # Messages per page
            page.key("a", "KeyA", 65, modifiers=2)
            page.type_text("7")
            page.click(1130, 410)  # Auto view new messages
            page.click(1040, 503)  # Appearance: Dark radio
            time.sleep(0.4)
            page.click(1146, 84)  # Save preferences
            time.sleep(0.7)
            client_prefs_raw = page.evaluate("localStorage.getItem('smtp4dev-client-settings')")
            try:
                client_prefs = json.loads(client_prefs_raw or "{}")
            except Exception:
                client_prefs = {}
            check(
                "GPUI User Settings save persists the reference-compatible client settings",
                client_prefs.get("pageSize") == 7
                and client_prefs.get("autoViewNewMessages") is True
                and client_prefs.get("darkMode") == "dark",
                repr(client_prefs),
            )
            dark_state = wait_e2e(page, lambda s: s.get("themeMode") == "dark" and s.get("effectiveDark") is True, timeout=15, description="dark theme applied")
            check(
                "GPUI User Settings dark mode applies the Fluent dark appearance",
                dark_state.get("themeMode") == "dark" and dark_state.get("effectiveDark") is True,
                repr((dark_state.get("themeMode"), dark_state.get("effectiveDark"))),
            )
            message_requests = page.evaluate(
                "performance.getEntriesByType('resource').map(e=>e.name).filter(u=>u.includes('/api/Messages?'))"
            ) or []
            check(
                "GPUI User Settings save applies the page size to the message list",
                any("pageSize=7" in request for request in message_requests),
                repr(message_requests[-4:]),
            )
            page.click(1144, 835)  # Dismiss the User Settings toast.
            time.sleep(0.25)

            # Users page: add a structured user row and persist it through the API.
            page.click(250, 389)
            time.sleep(0.4)
            page.click(1120, 307)  # New user
            time.sleep(0.5)
            (Path(tempfile.gettempdir()) / "gpui-settings-users-e2e.png").write_bytes(
                base64.b64decode(page.call("Page.captureScreenshot", {"format": "png"})["data"])
            )
            page.click(580, 458)  # Username
            page.type_text("alice")
            page.click(840, 458)  # Password
            page.type_text("secret")
            page.click(1146, 84)  # Save changes
            deadline = time.time() + 15
            saved_users = []
            while time.time() < deadline:
                try:
                    saved_users = get_server_settings(rust_url).get("users") or []
                    if any(u.get("username") == "alice" for u in saved_users):
                        break
                except Exception:
                    pass
                time.sleep(0.25)
            wait_e2e(page, lambda s: s.get("settingsSaving") is False, timeout=60, description="users save finished")
            alice = next((u for u in saved_users if u.get("username") == "alice"), None)
            check(
                "GPUI Users tab saves the structured user row",
                alice is not None
                and alice.get("password") == "secret"
                and alice.get("defaultMailbox") == "Default",
                repr(alice),
            )
            try:
                saved_settings_json = json.loads(saved_settings.read_text(encoding="utf-8"))
            except Exception:
                saved_settings_json = {}
            saved_file_users = saved_settings_json.get("ServerOptions", {}).get("Users") or []
            check(
                "GPUI saved user is written to the --baseappdatapath appsettings file",
                any(u.get("username") == "alice" and u.get("password") == "secret" for u in saved_file_users),
                f"{saved_settings}: {saved_file_users!r}",
            )
            page.click(1144, 835)
            time.sleep(0.25)

            # Mailboxes page: validation blocks an incomplete mailbox, then a
            # completed structured mailbox including filters persists.
            page.click(250, 426)
            time.sleep(0.4)
            page.click(1122, 392)  # New mailbox
            time.sleep(0.5)
            page.click(1146, 84)  # Save with empty required fields
            time.sleep(0.5)
            try:
                rejected_mailboxes = get_server_settings(rust_url).get("mailboxes") or []
            except Exception:
                rejected_mailboxes = []
            check(
                "GPUI Mailboxes page validation rejects an incomplete mailbox",
                len(rejected_mailboxes) == 0,
                repr(rejected_mailboxes),
            )
            page.click(250, 181)  # Switch to General to clear the validation banner.
            time.sleep(0.4)
            page.click(250, 426)  # Mailboxes
            time.sleep(0.4)
            page.click(580, 544)  # Mailbox Name
            page.type_text("Support")
            page.click(850, 544)  # Recipients
            page.type_text("*@support.test")
            page.click(1080, 642)  # Add header filter
            time.sleep(0.4)
            page.click(580, 696)  # Header filter Header field
            page.type_text("X-Support")
            page.click(900, 696)  # Header filter Pattern field
            page.type_text("*ticket*")
            # What has been typed but not saved must survive this.
            change_settings_elsewhere(rust_url, page)
            (Path(tempfile.gettempdir()) / "gpui-settings-mailboxes-e2e.png").write_bytes(
                base64.b64decode(page.call("Page.captureScreenshot", {"format": "png"})["data"])
            )
            page.click(1146, 84)  # Save
            deadline = time.time() + 15
            saved_mailboxes = []
            while time.time() < deadline:
                try:
                    saved_mailboxes = get_server_settings(rust_url).get("mailboxes") or []
                    if any(m.get("name") == "Support" for m in saved_mailboxes):
                        break
                except Exception:
                    pass
                time.sleep(0.25)
            support = next((m for m in saved_mailboxes if m.get("name") == "Support"), None)
            check(
                "GPUI Mailboxes tab saves mailbox fields and header filters",
                support is not None
                and support.get("recipients") == "*@support.test"
                and support.get("headerFilters") == [{"header": "X-Support", "pattern": "*ticket*"}],
                repr(support),
            )

            # A form with nothing unsaved still follows changes made elsewhere.
            wait_e2e(page, lambda s: s.get("settingsSaving") is False, timeout=60, description="mailbox save finished")
            changed = dict(get_server_settings(rust_url), numberOfMessagesToKeep=123)
            change_settings_elsewhere(rust_url, page, changed)
            try:
                wait_e2e(page, lambda s: str(s.get("numberOfMessagesToKeepValue")) == "123", timeout=20, description="untouched form refreshed")
                refreshed = True
            except TimeoutError:
                refreshed = False
            check("GPUI settings form without edits follows a change made elsewhere", refreshed, repr(e2e_state(page).get("numberOfMessagesToKeepValue")))

            rust_web_port = urllib.parse.urlparse(rust_url).port
            rust_proc.terminate()
            rust_proc.wait(timeout=10)
            rust_log.close()
            try:
                page.wait_event("Network.webSocketClosed", timeout=15)
                socket_closed = True
            except TimeoutError:
                socket_closed = False
            check("GPUI detects the dropped SignalR socket", socket_closed)

            restarted_proc, restarted_log, _, _ = start_server(
                RUST_EXE, RUST_CWD, "rust", temp, relay.server_address[1], rust_web_port,
            )
            processes.append(restarted_proc)
            logs.append(restarted_log)
            try:
                reconnected = page.wait_event("Network.webSocketCreated", timeout=30)
                check("GPUI reconnects its SignalR socket after server restart", bool(reconnected.get("requestId")))
            except TimeoutError:
                check("GPUI reconnects its SignalR socket after server restart", False)
            try:
                restarted_settings = get_server_settings(rust_url)
            except Exception:
                restarted_settings = {}
            persisted_users = restarted_settings.get("users") or []
            persisted_mailboxes = restarted_settings.get("mailboxes") or []
            check(
                "GPUI settings saved under --baseappdatapath survive a server restart",
                restarted_settings.get("hostName") == expected_host
                and any(u.get("username") == "alice" for u in persisted_users)
                and any(m.get("name") == "Support" for m in persisted_mailboxes),
                f"host={restarted_settings.get('hostName')!r} users={persisted_users!r} mailboxes={persisted_mailboxes!r}",
            )
        finally:
            for page in pages:
                page.close()
            if edge and edge.poll() is None:
                edge.terminate()
                try:
                    edge.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    edge.kill()
                    edge.wait(timeout=5)
            for process in processes:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=5)
            for log in logs:
                log.close()
    relay.shutdown()
    relay.server_close()
    relay_thread.join(timeout=3)
    print("\nRESULT:", "ALL PASS" if not failures else f"{len(failures)} FAILURE(S): {failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
