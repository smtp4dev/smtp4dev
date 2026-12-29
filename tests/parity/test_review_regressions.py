#!/usr/bin/env python3
"""Regression checks for adversarial review findings (no reference binary needed).

Covers route/API compatibility, WebAuthenticationRequired protection of static
assets, Basic scheme case-insensitivity, IPv4/IPv6 localhost listeners, v3-shaped
/api/Server POSTs, configured-port DTO semantics, minimal settings overlay,
--baseappdatapath/--nousersettings/default APPDATA persistence, restart
persistence without --recreatedb, and lowercase attachment URLs.
"""
import base64
import http.client
import json
import os
import shutil
import smtplib
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUST_EXE = Path(os.environ.get("RUST_EXE", str(Path(tempfile.gettempdir()) / "smtp4dev-target" / "debug" / "smtp4dev.exe")))
RUST_CWD = Path(os.environ.get("RUST_CWD", str(ROOT)))
failures = []
_ENV_PREFIXES = ("ServerOptions", "RelayOptions", "DesktopOptions", "ClientOptions", "Kestrel")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


opener_no_redirect = urllib.request.build_opener(NoRedirect)


def check(name, ok, detail=""):
    print(("PASS " if ok else "FAIL ") + name + (f" :: {detail}" if detail and not ok else ""), flush=True)
    if not ok:
        failures.append(name)


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def clean_env(appdata):
    env = os.environ.copy()
    for key in list(env):
        if key.startswith(_ENV_PREFIXES):
            env.pop(key, None)
    env["APPDATA"] = str(appdata)
    return env


def request(base, path, method="GET", data=None, headers=None, follow=True, timeout=15):
    req = urllib.request.Request(base + path, method=method, data=data, headers=headers or {})
    try:
        if follow:
            with urllib.request.urlopen(req, timeout=timeout) as response:
                return response.status, {k.lower(): v for k, v in response.headers.items()}, response.read()
        with opener_no_redirect.open(req, timeout=timeout) as response:
            return response.status, {k.lower(): v for k, v in response.headers.items()}, response.read()
    except urllib.error.HTTPError as error:
        return error.code, {k.lower(): v for k, v in error.headers.items()}, error.read()


def wait_ready(base, proc, log_path, path="/api/Version", headers=None, timeout=180):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"server exited ({proc.returncode}): {Path(log_path).read_text(errors='replace')[-2500:]}")
        try:
            if request(base, path, headers=headers)[0] == 200:
                return
        except Exception:
            pass
        time.sleep(0.25)
    raise TimeoutError(f"server not ready: {Path(log_path).read_text(errors='replace')[-2500:]}")


def start_server(exe_cwd, data_dir, extra_args, env, log_path, path="/api/Version", headers=None):
    web_port = free_port()
    log = log_path.open("wb")
    args = [
        str(RUST_EXE), f"--urls=http://127.0.0.1:{web_port}", "--smtpport=0",
        "--imapport=0", "--pop3port=0",
    ] + extra_args
    proc = subprocess.Popen(args, cwd=str(exe_cwd), stdout=log, stderr=subprocess.STDOUT, env=env)
    base = f"http://127.0.0.1:{web_port}"
    try:
        wait_ready(base, proc, log_path, path=path, headers=headers)
    except Exception:
        stop(proc, log)
        raise
    return proc, log, base, web_port


def stop(proc, log):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=8)
    log.close()


OPENSSL = os.environ.get("OPENSSL") or shutil.which("openssl") or r"C:\Program Files\Git\usr\bin\openssl.exe"


def test_https_origin_checks():
    """The CSRF guard must see the https scheme of a native TLS listener."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        key, cert, pfx = tmp / "key.pem", tmp / "cert.pem", tmp / "cert.pfx"
        subprocess.run([OPENSSL, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", str(key),
                        "-out", str(cert), "-days", "2", "-subj", "/CN=localhost",
                        "-addext", "subjectAltName=IP:127.0.0.1"], capture_output=True, check=True)
        subprocess.run([OPENSSL, "pkcs12", "-export", "-out", str(pfx), "-inkey", str(key), "-in", str(cert),
                        "-passout", "pass:change-me"], capture_output=True, check=True)
        data_dir = tmp / "data"
        data_dir.mkdir()
        (data_dir / "appsettings.json").write_text(json.dumps(
            {"Kestrel": {"Certificates": {"Default": {"Path": str(pfx), "Password": "change-me"}}}}), encoding="utf-8")
        web_port = free_port()
        base = f"https://127.0.0.1:{web_port}"
        context = ssl.create_default_context(cafile=str(cert))
        # The throwaway certificate is its own CA, which strict mode refuses.
        context.verify_flags &= ~getattr(ssl, "VERIFY_X509_STRICT", 0)

        def delete_log(headers):
            req = urllib.request.Request(base + "/api/ServerLog", method="DELETE", headers=headers)
            try:
                with urllib.request.urlopen(req, timeout=15, context=context) as response:
                    return response.status
            except urllib.error.HTTPError as error:
                return error.code

        log_path = tmp / "https.log"
        with log_path.open("wb") as log:
            proc = subprocess.Popen(
                [str(RUST_EXE), f"--urls={base}", "--smtpport=0", "--imapport=0", "--pop3port=0",
                 "--baseappdatapath", str(data_dir)],
                cwd=str(RUST_CWD), stdout=log, stderr=subprocess.STDOUT, env=clean_env(tmp))
            try:
                deadline = time.time() + 180
                while True:
                    try:
                        with urllib.request.urlopen(base + "/api/Version", timeout=15, context=context):
                            break
                    except OSError:
                        if proc.poll() is not None or time.time() > deadline:
                            raise RuntimeError(f"HTTPS server not ready: {log_path.read_text(errors='replace')[-2500:]}")
                        time.sleep(0.25)
                check("same-origin https unsafe request is allowed", delete_log({"Origin": base}) == 200)
                check("http origin is rejected by an https listener",
                      delete_log({"Origin": f"http://127.0.0.1:{web_port}"}) == 403)
                check("foreign origin is rejected by an https listener",
                      delete_log({"Origin": "https://evil.example"}) == 403)
            finally:
                stop(proc, log)


def websocket_status(web_port, path, headers, host=None):
    lines = "".join(f"{k}: {v}\r\n" for k, v in headers.items())
    with socket.create_connection(("127.0.0.1", web_port), timeout=5) as sock:
        sock.sendall((
            f"GET {path} HTTP/1.1\r\nHost: {host or f'127.0.0.1:{web_port}'}\r\n"
            "Upgrade: websocket\r\nConnection: Upgrade\r\n"
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
            f"{lines}\r\n").encode())
        return sock.recv(64).split(b" ")[1]


def test_csrf_every_endpoint():
    """No browser page from another origin may change state (#2163, #2219)."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        data_dir = tmp / "data"
        data_dir.mkdir()
        (data_dir / "appsettings.json").write_text(json.dumps({"ServerOptions": {
            "WebAuthenticationRequired": True,
            "Users": [{"Username": "alice", "Password": "secret"}],
        }}), encoding="utf-8")
        # Credentials a browser would attach to a cross-origin request by itself.
        auth = {"Authorization": "Basic " + base64.b64encode(b"alice:secret").decode()}
        proc, log, base, web_port = start_server(
            RUST_CWD, data_dir, ["--baseappdatapath", str(data_dir), "--basepath=/smtp4dev"],
            clean_env(tmp), tmp / "csrf.log", path="/smtp4dev/api/Version", headers=auth)
        base += "/smtp4dev"
        try:
            def call(method, path, headers, data=None):
                return request(base, path, method=method, data=data, headers=dict(auth, **headers))[0]

            def messages():
                body = request(base, "/api/Messages?pageSize=50", headers=auth)[2]
                return [(m["id"], m["isUnread"]) for m in json.loads(body)["results"]]

            eml = b"From: a@example.test\r\nTo: b@example.test\r\nSubject: csrf\r\n\r\nbody\r\n"
            call("PUT", "/api/Messages", {"Content-Type": "message/rfc822"}, eml)
            before = messages()
            check("CSRF fixture message is stored and unread", len(before) == 1 and before[0][1], repr(before))
            message_id = before[0][0] if before else "00000000-0000-0000-0000-000000000000"

            spec = json.loads(request(base, "/api/v1/swagger.json")[2])
            operations = {(method.upper(), path) for path, item in spec["paths"].items()
                          for method in item if method in ("post", "put", "patch", "delete")}
            # Reads that change state, and the hub, which is not in the OpenAPI document.
            operations |= {("GET", "/api/Messages/{id}/analysis"), ("HEAD", "/api/Messages/{id}/analysis"),
                           ("POST", "/hubs/notifications/negotiate"), ("GET", "/hubs/notifications")}
            expected = {("POST", "/api/Messages/send"), ("POST", "/api/Messages/{id}/reply"),
                        ("POST", "/api/Messages/{id}/relay"), ("POST", "/api/Messages/{id}/markRead"),
                        ("POST", "/api/Messages/markAllRead"), ("POST", "/api/Messages/{id}/analysis"),
                        ("PUT", "/api/Messages"), ("DELETE", "/api/Messages/{id}"), ("DELETE", "/api/Messages/*"),
                        ("DELETE", "/api/Sessions/{id}"), ("DELETE", "/api/Sessions/*"),
                        ("DELETE", "/api/ServerLog"), ("POST", "/api/Server")}
            check("CSRF sweep covers every known state-changing endpoint", expected <= operations,
                  repr(expected - operations))

            cross_origin = {
                "foreign Origin": {"Origin": "http://evil.example"},
                "other port": {"Origin": f"http://127.0.0.1:{web_port + 1}"},
                "opaque Origin": {"Origin": "null"},
                "foreign Referer": {"Referer": "http://evil.example/page"},
                "cross-site fetch metadata": {"Sec-Fetch-Site": "cross-site"},
                "cross-site despite own Origin": {"Sec-Fetch-Site": "cross-site", "Origin": f"http://127.0.0.1:{web_port}"},
                "same-site despite own Origin": {"Sec-Fetch-Site": "same-site", "Origin": f"http://127.0.0.1:{web_port}"},
                "none with a foreign Origin": {"Sec-Fetch-Site": "none", "Origin": "http://evil.example"},
            }
            ordered = sorted(operations)
            for label, headers in cross_origin.items():
                allowed = [(m, p, s) for m, p in ordered
                           for s in [call(m, p.replace("{id}", message_id), headers)] if s != 403]
                check(f"every state-changing endpoint rejects: {label}", not allowed, repr(allowed))
            check("rejected requests changed nothing", messages() == before, repr(messages()))

            # The UI (same Origin) and CLI/SDK clients (no headers) must get past the guard.
            # Deletes run last so that the other calls still have a message to act on.
            ordered = sorted(operations, key=lambda op: op[0] == "DELETE")
            own = f"http://127.0.0.1:{web_port}"
            # The server sees http and its own Host, as behind an HTTPS proxy that rewrites Host.
            proxied = {"Origin": "https://mail.example", "Sec-Fetch-Site": "same-origin"}
            for label, headers in (("same origin", {"Origin": own}), ("no Origin or Referer", {}),
                                   ("same-origin via a proxy, no PublicOrigin", proxied),
                                   ("user-initiated (none)", {"Sec-Fetch-Site": "none"})):
                blocked = [(m, p, s) for m, p in ordered
                           for s in [call(m, p.replace("{id}", message_id), headers)] if s in (401, 403)]
                check(f"every state-changing endpoint accepts: {label}", not blocked, repr(blocked))

            for label, headers, status in (
                    ("foreign origin is refused", {"Origin": "http://evil.example"}, b"403"),
                    ("same origin is accepted", {"Origin": own}, b"101"),
                    ("client without Origin is accepted", {}, b"101"),
                    ("same-origin via a proxy is accepted", proxied, b"101"),
                    ("cross-site is refused", {"Origin": own, "Sec-Fetch-Site": "cross-site"}, b"403"),
                    ("same-site is refused", {"Origin": own, "Sec-Fetch-Site": "same-site"}, b"403"),
                    # Chromium sends no fetch metadata here: host and port must match, whatever the scheme.
                    ("https proxy preserving Host is accepted", {"Origin": own.replace("http:", "https:")}, b"101"),
                    ("rewritten Host without PublicOrigin is refused", {"Origin": "https://mail.example"}, b"403")):
                actual = websocket_status(web_port, "/smtp4dev/HUBS/Notifications/", dict(auth, **headers))
                check(f"notifications WebSocket: {label}", actual == status, repr(actual))
        finally:
            stop(proc, log)


def test_public_origin():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        data_dir = tmp / "data"
        data_dir.mkdir()
        public = "https://mail.example"
        env = dict(clean_env(tmp), ServerOptions__PublicOrigin=public)
        proc, log, base, web_port = start_server(
            RUST_CWD, data_dir, ["--baseappdatapath", str(data_dir)], env, tmp / "public.log")
        try:
            def delete_log(headers):
                return request(base, "/api/ServerLog", method="DELETE", headers=headers)[0]

            for site in (None, "same-site", "cross-site"):
                metadata = {"Sec-Fetch-Site": site} if site else {}
                check(f"PublicOrigin is accepted (Sec-Fetch-Site: {site})",
                      delete_log(dict(metadata, Origin=public)) == 200)
                check(f"another origin is rejected despite PublicOrigin (Sec-Fetch-Site: {site})",
                      delete_log(dict(metadata, Origin="https://evil.example")) == 403)
            for origin, status in ((public, b"101"), ("https://evil.example", b"403")):
                actual = websocket_status(web_port, "/hubs/notifications", {"Origin": origin}, host="smtp4dev:5000")
                check(f"WebSocket with rewritten Host and PublicOrigin: {origin}", actual == status, repr(actual))
        finally:
            stop(proc, log)


def test_hub_event_stream():
    """The Server-Sent Events transport has the WebSocket's authentication and origin rules."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        data_dir = tmp / "data"
        data_dir.mkdir()
        (data_dir / "appsettings.json").write_text(json.dumps({"ServerOptions": {
            "WebAuthenticationRequired": True,
            "Users": [{"Username": "alice", "Password": "secret"}],
        }}), encoding="utf-8")
        auth = {"Authorization": "Basic " + base64.b64encode(b"alice:secret").decode()}
        proc, log, base, web_port = start_server(
            RUST_CWD, data_dir, ["--baseappdatapath", str(data_dir)], clean_env(tmp), tmp / "sse.log",
            headers=auth)
        connections = []
        evil = {"Sec-Fetch-Site": "cross-site", "Origin": "https://evil.example"}
        hub = "/hubs/notifications"

        def call(method, path, headers=None, data=None):
            return request(base, path, method=method, data=data, headers=dict(auth, **(headers or {})))

        def negotiate():
            return json.loads(call("POST", hub + "/negotiate", data=b"")[2])

        def open_stream(connection_id, headers):
            connection = http.client.HTTPConnection("127.0.0.1", web_port, timeout=20)
            connections.append(connection)
            connection.request("GET", f"{hub}?id={connection_id}",
                               headers=dict(headers, Accept="text/event-stream"))
            return connection.getresponse()

        def next_record(stream):
            while True:
                line = stream.readline()
                if not line:
                    return None
                if line.startswith(b"data: "):
                    return json.loads(line[6:].decode().rstrip("\r\n").rstrip("\x1e"))

        try:
            negotiated = negotiate()
            offered = [t["transport"] for t in negotiated["availableTransports"]]
            check("negotiate offers WebSockets first, then Server-Sent Events",
                  offered == ["WebSockets", "ServerSentEvents"], repr(offered))
            connection_id = negotiated["connectionToken"]

            stream = open_stream(connection_id, dict(auth, **evil))
            check("cross-site event stream is rejected", stream.status == 403, str(stream.status))
            stream = open_stream(connection_id, {})
            check("event stream with the ticket opens", stream.status == 200, str(stream.status))
            headers = {k.lower(): v for k, v in stream.getheaders()}
            check("event stream headers stop caching and proxy buffering",
                  headers.get("content-type") == "text/event-stream"
                  and "no-cache" in headers.get("cache-control", "")
                  and headers.get("x-accel-buffering") == "no", repr(headers))
            check("no other site may read the event stream", "access-control-allow-origin" not in headers, repr(headers))

            post_path = f"{hub}?id={connection_id}"
            status = request(base, post_path, method="POST", data=b"{}\x1e", headers=evil)[0]
            check("cross-site event stream message is rejected", status == 403, str(status))
            # The connection id alone authorizes the messages that go with the stream.
            status = request(base, post_path, method="POST", data=b'{"protocol":"json","version":1}\x1e')[0]
            check("event stream handshake is accepted", status == 200, str(status))
            check("event stream handshake is answered", next_record(stream) == {})

            eml = b"From: a@example.test\r\nTo: b@example.test\r\nSubject: sse\r\n\r\nbody\r\n"
            call("PUT", "/api/Messages", {"Content-Type": "message/rfc822"}, eml)
            event = next_record(stream)
            check("new mail is pushed over the event stream",
                  bool(event) and event.get("type") == 1 and bool(event.get("target")), repr(event))

            status = open_stream(connection_id, auth).status
            check("a used ticket cannot open a second stream", status == 404, str(status))
            status = open_stream("not-a-ticket", auth).status
            check("credentials without a ticket cannot open a stream", status == 404, str(status))
            status = open_stream("not-a-ticket", {}).status
            check("an anonymous event stream is rejected", status == 401, str(status))
            status = request(base, hub + "?id=not-a-ticket", method="POST", data=b"x")[0]
            check("a message for an unknown connection is rejected", status == 401, str(status))

            connections[1].close()
            stream.close()
            status = 200
            for _ in range(100):
                status = request(base, post_path, method="POST", data=b'{"type":6}\x1e')[0]
                if status != 200:
                    break
                # The server notices a closed stream when it next writes to it.
                call("PUT", "/api/Messages", {"Content-Type": "message/rfc822"}, eml)
                time.sleep(0.2)
            check("the connection is removed once the client goes away", status == 401, str(status))
        finally:
            for connection in connections:
                connection.close()
            stop(proc, log)


def test_settings_save_keeps_listening():
    """Saving settings restarts the mail servers, which must get their ports back."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        data_dir = tmp / "data"
        data_dir.mkdir()
        ports = {name: free_port() for name in ("smtp", "imap", "pop3")}
        # Not start_server, which gives every mail port as 0.
        web_port = free_port()
        base = f"http://127.0.0.1:{web_port}"
        log_path = tmp / "rebind.log"
        log = log_path.open("wb")
        proc = subprocess.Popen(
            [str(RUST_EXE), f"--urls={base}", "--baseappdatapath", str(data_dir)]
            + [f"--{name}port={port}" for name, port in ports.items()],
            cwd=str(RUST_CWD), stdout=log, stderr=subprocess.STDOUT, env=clean_env(tmp))
        try:
            wait_ready(base, proc, log_path)
            refused = []
            for attempt in range(60):
                # Mail between saves makes a listener that is slow to close likely.
                with smtplib.SMTP("127.0.0.1", ports["smtp"], timeout=10) as client:
                    client.sendmail("a@example.test", ["b@example.test"], "Subject: rebind\r\n\r\nbody\r\n")
                dto = json.loads(request(base, "/api/Server")[2])
                status = post_server(base, dto)[0]
                for name, port in ports.items():
                    try:
                        socket.create_connection(("127.0.0.1", port), timeout=5).close()
                    except OSError:
                        refused.append((attempt, name, status))
                if refused:
                    break
            check("mail servers listen again as soon as settings are saved", not refused, repr(refused))
        finally:
            stop(proc, log)


def post_server(base, dto):
    return request(base, "/api/Server", method="POST", data=json.dumps(dto).encode(), headers={"Content-Type": "application/json"})


def strip_rust_extensions(dto):
    out = dict(dto)
    for key in ("imapTlsMode", "maxMessageSize", "tlsCertificateStoreThumbprint", "tlsCertificate",
                "tlsCertificatePrivateKey", "tlsCertificatePassword", "sslProtocols", "tlsCipherSuites",
                "grammarChecker", "grammarLanguage"):
        out.pop(key, None)
    return out


EML = (
    b"From: Sender <sender@example.test>\r\n"
    b"To: Recipient <recipient@example.test>\r\n"
    b"Subject: Review regression lowercase URL\r\n"
    b"MIME-Version: 1.0\r\n"
    b"Content-Type: multipart/mixed; boundary=\"review-boundary\"\r\n"
    b"\r\n"
    b"--review-boundary\r\n"
    b"Content-Type: text/plain; charset=utf-8\r\n"
    b"\r\n"
    b"Regression body.\r\n"
    b"--review-boundary\r\n"
    b"Content-Type: application/octet-stream; name=\"payload.bin\"\r\n"
    b"Content-Disposition: attachment; filename=\"payload.bin\"\r\n"
    b"Content-Transfer-Encoding: base64\r\n"
    b"\r\n"
    b"AAECAwQ=\r\n"
    b"--review-boundary--\r\n"
)


def find_attachment(parts):
    for part in parts:
        if part.get("attachments"):
            return part["attachments"][0]
        nested = find_attachment(part.get("childParts") or [])
        if nested:
            return nested
    return None


def test_api_contract_and_persistence(sqlite_free=True):
    with tempfile.TemporaryDirectory(prefix="smtp4dev-review-contract-") as temp_name:
        temp = Path(temp_name)
        data = temp / "data"
        data.mkdir()
        env = clean_env(temp / "appdata")
        (temp / "appdata").mkdir()
        log_path = temp / "rust.log"
        proc, log, base, _ = start_server(
            RUST_CWD, data,
            ["--baseappdatapath", str(data), "--recreatedb"],
            env, log_path,
        )
        try:
            for path in ("/api/messages", "/api/server", "/api/version", "/api/Version/", "/api/Server/", "/api/Messages/"):
                check(f"case-insensitive/trailing-slash route {path}", request(base, path)[0] == 200)
            st, _, body = request(base, "/api/Server")
            server = json.loads(body)
            check("configured port 0 is returned (not ephemeral bound port)", (server.get("port"), server.get("imapPort"), server.get("pop3Port")) == (0, 0, 0), repr((server.get("port"), server.get("imapPort"), server.get("pop3Port"))))
            check("missing extension TLS fields default to None in GET DTO", server.get("imapTlsMode") == "None", repr(server.get("imapTlsMode")))

            st, _, body = request(base, "/api/Messages", method="PUT", data=EML, headers={"Content-Type": "message/rfc822"})
            check("EML import succeeds", st == 200, f"status={st} body={body[:200]!r}")
            message_id = json.loads(body)
            st, _, detail_body = request(base, f"/api/messages/{message_id}")
            check("lowercase message detail URL resolves", st == 200)
            detail = json.loads(detail_body)
            attachment = find_attachment(detail.get("parts", []))
            check("message DTO exposes v3-shaped lowercase attachment URL", attachment is not None and attachment.get("url", "").startswith("api/messages/"), repr(attachment))
            if attachment:
                st, _, payload = request(base, "/" + attachment["url"])
                check("lowercase attachment URL resolves with exact bytes", st == 200 and payload == b"\x00\x01\x02\x03\x04", f"status={st} bytes={payload!r}")

            # The first check after startup also prepares the scanner (compile,
            # plus a language pack download), which takes a while in debug builds.
            for lang in ("en", "de", "es"):
                st, _, grammar_body = request(base, f"/api/Messages/{message_id}/grammar?engine=LanguageTool&language={lang}", timeout=120)
                grammar = json.loads(grammar_body) if grammar_body else {}
                check(f"LanguageTool WASI grammar endpoint works for {lang}",
                      st == 200 and grammar.get("status") == "complete" and isinstance(grammar.get("lints"), list) and isinstance(grammar.get("count"), int),
                      f"status={st} body={grammar_body[:200]!r}")
            st, _, grammar_body = request(base, f"/api/Messages/{message_id}/grammar?engine=LanguageTool&language=xx")
            grammar = json.loads(grammar_body) if grammar_body else {}
            check("unsupported LanguageTool language reports unavailable",
                  st == 200 and grammar.get("status") == "unavailable" and "not available" in (grammar.get("error") or ""),
                  f"status={st} body={grammar_body[:200]!r}")

            v3_dto = strip_rust_extensions(server)
            v3_dto["hostName"] = "review-contract-host"
            st, _, body = post_server(base, v3_dto)
            check("v3-shaped POST /api/Server without imapTlsMode succeeds", st == 200, f"status={st} body={body[:300]!r}")
            st, _, body = request(base, "/api/Server")
            updated_server = json.loads(body)
            check("updated host name is active", updated_server.get("hostName") == "review-contract-host")
            updated_server["grammarChecker"] = "LanguageTool"
            updated_server["grammarLanguage"] = "de"
            st, _, body = post_server(base, updated_server)
            check("grammar checker settings save succeeds", st == 200, f"status={st} body={body[:200]!r}")
            st, _, body = request(base, "/api/Server")
            saved_grammar = json.loads(body) if st == 200 else {}
            check("grammar checker settings round-trip",
                  saved_grammar.get("grammarChecker") == "LanguageTool" and saved_grammar.get("grammarLanguage") == "de",
                  repr((saved_grammar.get("grammarChecker"), saved_grammar.get("grammarLanguage"))))

            settings_path = data / "appsettings.json"
            overlay = json.loads(settings_path.read_text(encoding="utf-8")) if settings_path.is_file() else {}
            server_section = overlay.get("ServerOptions", {})
            check("saved overlay contains the edited host", server_section.get("HostName") == "review-contract-host", repr(overlay))
            check("saved overlay is not a full defaults dump", "Serilog" not in overlay and "ClientOptions" not in overlay and "RelayOptions" not in overlay, repr(overlay.keys()))
            check("CLI --recreatedb is not persisted into appsettings.json", "RecreateDb" not in server_section, repr(server_section))
        finally:
            stop(proc, log)

        # Restart without --recreatedb: DB must survive and settings must reload.
        proc2, log2, base2, _ = start_server(RUST_CWD, data, ["--baseappdatapath", str(data)], env, temp / "rust2.log")
        try:
            st, _, body = request(base2, "/api/Messages?page=1&pageSize=10&mailboxName=Default&folderName=INBOX")
            check("database survives restart after settings save (no persisted RecreateDb)", st == 200 and json.loads(body).get("rowCount") == 1, body[:200])
            st, _, body = request(base2, "/api/Server")
            restarted_server = json.loads(body)
            check("edited host persists across restart", restarted_server.get("hostName") == "review-contract-host")
            check("grammar checker settings persist across restart",
                  restarted_server.get("grammarChecker") == "LanguageTool" and restarted_server.get("grammarLanguage") == "de")
            st, _, _ = request(base2, f"/api/Messages/{message_id}/analysis", method="POST")
            analyzed = None
            deadline = time.time() + 60
            while time.time() < deadline:
                st_detail, _, detail_body = request(base2, f"/api/Messages/{message_id}/analysis")
                detail_json = json.loads(detail_body) if st_detail == 200 and detail_body else {}
                if detail_json.get("status") in ("complete", "partial", "failed"):
                    analyzed = detail_json
                    break
                time.sleep(0.25)
            grammar_check = ((analyzed or {}).get("checks") or {}).get("grammar") or {}
            check("background analysis uses selected LanguageTool grammar engine",
                  st in (200, 202) and analyzed is not None and analyzed.get("status") in ("complete", "partial")
                  and grammar_check.get("status") == "complete",
                  f"post={st} detail={analyzed and analyzed.get('status')} grammar={grammar_check}")
        finally:
            stop(proc2, log2)


def test_settings_paths():
    # Unlike 3.21.0, --nousersettings saves nowhere: the settings are locked.
    with tempfile.TemporaryDirectory(prefix="smtp4dev-review-nouser-") as temp_name:
        temp = Path(temp_name)
        data = temp / "data"; data.mkdir()
        appdata = temp / "appdata"; appdata.mkdir()
        env = clean_env(appdata)
        proc, log, base, _ = start_server(
            RUST_CWD, data,
            ["--baseappdatapath", str(data), "--nousersettings"], env, temp / "rust.log",
        )
        try:
            server = json.loads(request(base, "/api/Server")[2])
            server["hostName"] = "nousersettings-host"
            check("--nousersettings reports settings not editable", server.get("settingsAreEditable") is False)
            check("--nousersettings save is rejected", post_server(base, server)[0] == 401)
            check("--nousersettings does not write --baseappdatapath appsettings", not (data / "appsettings.json").exists())
            default_file = appdata / "smtp4dev" / "appsettings.json"
            check("--nousersettings does not write default APPDATA appsettings", not default_file.exists(), str(default_file))
        finally:
            stop(proc, log)

    # Default data/settings path without --baseappdatapath.
    with tempfile.TemporaryDirectory(prefix="smtp4dev-review-default-path-") as temp_name:
        temp = Path(temp_name)
        appdata = temp / "appdata"; appdata.mkdir()
        env = clean_env(appdata)
        proc, log, base, _ = start_server(
            RUST_CWD, temp, ["--recreatedb"], env, temp / "rust.log", path="/api/Version",
        )
        try:
            server = json.loads(request(base, "/api/Server")[2])
            server["hostName"] = "default-path-host"
            check("default path save succeeds", post_server(base, server)[0] == 200)
            default_file = appdata / "smtp4dev" / "appsettings.json"
            saved = json.loads(default_file.read_text(encoding="utf-8")) if default_file.is_file() else {}
            check("default APPDATA appsettings.json path persists", saved.get("ServerOptions", {}).get("HostName") == "default-path-host", str(default_file))
        finally:
            stop(proc, log)


def test_api_compatibility_edges():
    with tempfile.TemporaryDirectory(prefix="smtp4dev-review-edges-") as temp_name:
        temp = Path(temp_name)
        data = temp / "data"; data.mkdir()
        appdata = temp / "appdata"; appdata.mkdir()
        env = clean_env(appdata)
        proc, log, base, _ = start_server(RUST_CWD, data, ["--baseappdatapath", str(data)], env, temp / "rust.log")
        try:
            missing = "00000000-0000-0000-0000-000000000001"
            st, headers, body = request(base, "/api/Version", method="HEAD")
            check("HEAD /api/Version matches MVC 405 with Allow: GET",
                  st == 405 and headers.get("allow") == "GET" and body == b"",
                  f"status={st} allow={headers.get('allow')!r} body={body[:80]!r}")
            st, headers, body = request(base, "/api/Messages/send")
            problem = json.loads(body) if body else {}
            check("GET /api/Messages/send falls through to {id} validation problem",
                  st == 400 and "application/problem+json" in headers.get("content-type", "")
                  and problem.get("status") == 400
                  and problem.get("errors", {}).get("id") == ["The value 'send' is not valid."],
                  f"status={st} ct={headers.get('content-type')!r} body={body[:200]!r}")
            for path in (f"/api/Sessions/{missing}", f"/api/Sessions/{missing}/log"):
                st, headers, body = request(base, path)
                problem = json.loads(body) if body else {}
                check(f"{path} returns ProblemDetails 404",
                      st == 404 and "application/problem+json" in headers.get("content-type", "")
                      and problem.get("status") == 404 and problem.get("title") == "Not Found"
                      and problem.get("type") == "https://tools.ietf.org/html/rfc9110#section-15.5.5",
                      f"status={st} ct={headers.get('content-type')!r} body={body[:200]!r}")
            for suffix in ("plaintext", "html"):
                st, headers, body = request(base, f"/api/Messages/{missing}/{suffix}")
                check(f"/api/Messages/{{id}}/{suffix} 404 carries no-store cache headers",
                      st == 404
                      and headers.get("cache-control") == "no-store,no-cache"
                      and headers.get("pragma") == "no-cache"
                      and b"was not found" in body,
                      f"status={st} cache={headers.get('cache-control')!r} pragma={headers.get('pragma')!r} body={body[:120]!r}")
            st, headers, body = request(base, "/hubs/notifications/negotiate")
            check("GET /hubs/notifications/negotiate matches MVC 405", st == 405 and body == b"",
                  f"status={st} ct={headers.get('content-type')!r} body={body[:120]!r}")
        finally:
            stop(proc, log)


def test_auth_basepath_and_ipv6():
    with tempfile.TemporaryDirectory(prefix="smtp4dev-review-auth-") as temp_name:
        temp = Path(temp_name)
        data = temp / "data"; data.mkdir()
        appdata = temp / "appdata"; appdata.mkdir()
        env = clean_env(appdata)
        web_port = free_port()
        log_path = temp / "rust.log"
        log = log_path.open("wb")
        args = [
            str(RUST_EXE), "--baseappdatapath", str(data),
            f"--urls=http://localhost:{web_port}", "--basepath=/smtp4dev",
            "--smtpport=0", "--imapport=0", "--pop3port=0",
            "--webauthenticationrequired", "--user=alice=secret",
        ]
        proc = subprocess.Popen(args, cwd=str(RUST_CWD), stdout=log, stderr=subprocess.STDOUT, env=env)
        base = f"http://127.0.0.1:{web_port}"
        try:
            wait_ready(base, proc, log_path, path="/smtp4dev/api/v1/swagger.json")
            st, headers, body = request(base, "/smtp4dev/")
            check("unauthenticated base UI root is protected", st == 401, f"status={st}")
            check("protected 401 has empty body and reference realm header",
                  body == b"" and "charset=\"UTF-8\"" in headers.get("www-authenticate", "") and "content-type" not in headers,
                  f"headers={headers} body={body[:80]!r}")
            for path in ("/smtp4dev/index.html", "/smtp4dev/favicon.ico", "/smtp4dev/assets/gpui-web/smtp4dev_gpui_web.js"):
                check(f"unauthenticated static asset {path} is protected", request(base, path)[0] == 401)

            st, _, spec_body = request(base, "/smtp4dev/api/v1/swagger.json")
            check("swagger OpenAPI stays public", st == 200)
            spec = json.loads(spec_body) if st == 200 else {}
            check("OpenAPI document is 3.0.0 with reference info and relative BasePath server URL",
                  spec.get("openapi") == "3.0.0"
                  and spec.get("info", {}).get("title") == "smtp4dev"
                  and spec.get("info", {}).get("version") == "v1"
                  and [server.get("url") for server in spec.get("servers", [])] == ["/smtp4dev"],
                  repr((spec.get("openapi"), spec.get("info"), spec.get("servers"))))
            expected_paths = {
                "/api/ClientSettings", "/api/Mailboxes", "/api/Messages", "/api/Messages/*",
                "/api/Messages/folders", "/api/Messages/markAllRead", "/api/Messages/new",
                "/api/Messages/send", "/api/Messages/{id}", "/api/Messages/{id}/analysis",
                "/api/Messages/{id}/download", "/api/Messages/{id}/grammar", "/api/Messages/{id}/html",
                "/api/Messages/{id}/html-compatibility", "/api/Messages/{id}/html-validation",
                "/api/Messages/{id}/markRead", "/api/Messages/{id}/part/{partid}/content",
                "/api/Messages/{id}/part/{partid}/raw", "/api/Messages/{id}/part/{partid}/source",
                "/api/Messages/{id}/plaintext", "/api/Messages/{id}/raw", "/api/Messages/{id}/relay",
                "/api/Messages/{id}/reply", "/api/Messages/{id}/source", "/api/Server",
                "/api/ServerLog", "/api/ServerLog/entries", "/api/ServerLog/levels",
                "/api/ServerLog/sources", "/api/Sessions", "/api/Sessions/*",
                "/api/Sessions/{id}", "/api/Sessions/{id}/log", "/api/Version",
            }
            check("OpenAPI documents all 34 reference paths and methods",
                  set(spec.get("paths", {}).keys()) == expected_paths
                  and "delete" in spec.get("paths", {}).get("/api/Messages/*", {})
                  and set(spec.get("paths", {}).get("/api/Messages", {}).keys()) >= {"get", "put"},
                  f"paths={sorted(set(spec.get('paths', {}).keys()) ^ expected_paths)}")
            schemas = (spec.get("components") or {}).get("schemas", {})
            required_schemas = {
                "MessageSummary", "Message2", "MessageAnalysisDetails", "Server", "Session2",
                "SessionSummary", "Mailbox", "MailboxOptions", "LogEntry", "VersionInfo",
                "ClientSettings", "PagedResultOfMessageSummary", "PagedResultOfSessionSummary",
                "ProblemDetails", "MessageRelayOptions",
            }
            check("OpenAPI exposes typed component schemas", required_schemas <= set(schemas.keys()),
                  f"missing={sorted(required_schemas - set(schemas.keys()))}")
            check("OpenAPI uses reference detail and paged-result schema names and refs",
                  spec.get("paths", {}).get("/api/Messages", {}).get("get", {}).get("responses", {}).get("200", {}).get("content", {}).get("application/json", {}).get("schema", {}).get("$ref") == "#/components/schemas/PagedResultOfMessageSummary"
                  and spec.get("paths", {}).get("/api/Messages/{id}", {}).get("get", {}).get("responses", {}).get("200", {}).get("content", {}).get("application/json", {}).get("schema", {}).get("$ref") == "#/components/schemas/Message2"
                  and spec.get("paths", {}).get("/api/Sessions/{id}", {}).get("get", {}).get("responses", {}).get("200", {}).get("content", {}).get("application/json", {}).get("schema", {}).get("$ref") == "#/components/schemas/Session2")
            check("OpenAPI schemas use field properties and OpenAPI 3.0 nullability",
                  {"id", "subject", "analysis", "spamSymbols"} <= set(schemas.get("MessageSummary", {}).get("properties", {}).keys())
                  and schemas.get("MessageSummary", {}).get("properties", {}).get("from", {}).get("nullable") is True,
                  repr(schemas.get("MessageSummary", {}).get("properties", {}).get("from")))
            check("OpenAPI uses reference-compatible operation IDs",
                  spec.get("paths", {}).get("/api/Messages", {}).get("get", {}).get("operationId") == "Messages_GetSummaries"
                  and spec.get("paths", {}).get("/api/Messages/send", {}).get("post", {}).get("operationId") == "Messages_Send"
                  and spec.get("paths", {}).get("/api/ServerLog", {}).get("delete", {}).get("operationId") == "ServerLog_ClearLogs")
            check("OpenAPI includes Basic auth security scheme",
                  ((spec.get("components") or {}).get("securitySchemes") or {}).get("basicAuth", {}).get("scheme") == "basic")
            send_body = spec.get("paths", {}).get("/api/Messages/send", {}).get("post", {}).get("requestBody", {})
            check("OpenAPI documents both text/html and multipart send bodies",
                  {"text/html", "multipart/form-data"} <= set((send_body.get("content") or {}).keys()), repr(send_body))
            messages_get = spec.get("paths", {}).get("/api/Messages", {}).get("get", {})
            query_names = {p.get("name") for p in messages_get.get("parameters", []) if p.get("in") == "query"}
            check("OpenAPI documents Messages query parameters",
                  {"mailboxName", "folderName", "sortColumn", "sortIsDescending", "page", "pageSize", "searchTerms"} <= query_names,
                  repr(query_names))
            message_get = spec.get("paths", {}).get("/api/Messages/{id}", {}).get("get", {})
            id_param = next((p for p in message_get.get("parameters", []) if p.get("name") == "id"), {})
            check("OpenAPI path id is documented as UUID",
                  id_param.get("in") == "path" and id_param.get("schema", {}).get("format") == "uuid", repr(id_param))
            check("swagger route is case-insensitive", request(base, "/smtp4dev/API/V1/Swagger.JSON")[0] == 200)
            st, headers, _ = request(base, "/smtp4dev/api", follow=False)
            check("BasePath /api redirects to BasePath Swagger UI", st == 302 and headers.get("location") == "/smtp4dev/api/index.html", f"status={st} loc={headers.get('location')!r}")
            st, headers, _ = request(base, "/smtp4dev/api/", follow=False)
            check("BasePath /api/ redirects to BasePath Swagger UI", st == 302 and headers.get("location") == "/smtp4dev/api/index.html", f"status={st} loc={headers.get('location')!r}")
            st, _, ui_body = request(base, "/smtp4dev/api/index.html")
            check("Swagger UI is embedded offline HTML",
                  st == 200 and b"unpkg.com" not in ui_body and b"swagger-ui/swagger-ui-bundle.js" in ui_body and b"swagger-ui/swagger-ui.css" in ui_body,
                  ui_body[:200].decode("utf-8", "replace"))
            check("Swagger UI index only rewrites asset attributes",
                  b"./swagger-ui/./" not in ui_body and b"href=\"./swagger-ui/" in ui_body,
                  ui_body[:300].decode("utf-8", "replace"))
            st, _, initializer = request(base, "/smtp4dev/api/swagger-ui/swagger-initializer.js")
            check("Swagger UI loads the BasePath OpenAPI URL",
                  st == 200 and b"/smtp4dev/api/v1/swagger.json" in initializer and b"tryItOutEnabled" in initializer,
                  initializer[:300].decode("utf-8", "replace"))
            st, headers, css = request(base, "/smtp4dev/api/swagger-ui/swagger-ui.css")
            check("Swagger UI assets are served offline", st == 200 and b".swagger-ui" in css and "text/css" in headers.get("content-type", ""),
                  f"status={st} ct={headers.get('content-type')}")

            token = base64.b64encode(b"alice:secret").decode()
            uppercase_scheme = {"Authorization": "BASIC " + token}
            lowercase_scheme = {"Authorization": "basic " + token}
            check("uppercase BASIC auth scheme is accepted", request(base, "/smtp4dev/API/Version", headers=uppercase_scheme)[0] == 200)
            check("authenticated UI root and asset load", request(base, "/smtp4dev/", headers=lowercase_scheme)[0] == 200 and request(base, "/smtp4dev/assets/gpui-web/smtp4dev_gpui_web.js", headers=lowercase_scheme)[0] == 200)
            check("API paths remain case-insensitive under BasePath", request(base, "/smtp4dev/api/messages", headers=lowercase_scheme)[0] == 200)

            st, headers, _ = request(base, "/smtp4dev/api/Version", headers=lowercase_scheme)
            check("security headers are present on API responses",
                  st == 200 and headers.get("x-content-type-options") == "nosniff"
                  and headers.get("x-frame-options") == "SAMEORIGIN"
                  and headers.get("referrer-policy") == "no-referrer"
                  and "camera=()" in headers.get("permissions-policy", ""),
                  repr({k: v for k, v in headers.items() if k in ("x-content-type-options", "x-frame-options", "referrer-policy", "permissions-policy")}))
            evil_headers = dict(lowercase_scheme, Origin="http://evil.example")
            check("cross-origin unsafe request is rejected by CSRF guard",
                  request(base, "/smtp4dev/api/ServerLog", method="DELETE", headers=evil_headers)[0] == 403)
            check("Sec-Fetch-Site cross-site unsafe request is rejected",
                  request(base, "/smtp4dev/api/ServerLog", method="DELETE", headers=dict(lowercase_scheme, **{"Sec-Fetch-Site": "cross-site"}))[0] == 403)
            same_origin = dict(lowercase_scheme, Origin=f"http://127.0.0.1:{web_port}")
            check("same-origin unsafe request is allowed",
                  request(base, "/smtp4dev/api/ServerLog", method="DELETE", headers=same_origin)[0] == 200)
            same_origin_referer = dict(same_origin, Referer=f"http://127.0.0.1:{web_port}/messages")
            check("matching Origin and Referer unsafe request is allowed",
                  request(base, "/smtp4dev/api/ServerLog", method="DELETE", headers=same_origin_referer)[0] == 200)
            conflicting_referer = dict(same_origin, Referer="http://evil.example/messages")
            check("conflicting Origin and Referer unsafe request is rejected",
                  request(base, "/smtp4dev/api/ServerLog", method="DELETE", headers=conflicting_referer)[0] == 403)

            st, _, _ = request(base, "/smtp4dev/hubs/notifications/negotiate", method="POST")
            check("hub negotiate requires authentication", st == 401, f"status={st}")
            st, _, negotiate_body = request(base, "/smtp4dev/hubs/notifications/negotiate", method="POST", headers=lowercase_scheme)
            connection_token = json.loads(negotiate_body).get("connectionToken") if st == 200 else None
            check("authenticated hub negotiate issues a connection token",
                  st == 200 and isinstance(connection_token, str) and len(connection_token) >= 16,
                  f"status={st} body={negotiate_body[:160]!r}")
            if connection_token:
                ws_key = base64.b64encode(os.urandom(16)).decode()
                with socket.create_connection(("127.0.0.1", web_port), timeout=5) as ws_sock:
                    ws_sock.sendall((
                        f"GET /smtp4dev/hubs/notifications?id={connection_token} HTTP/1.1\r\n"
                        f"Host: 127.0.0.1:{web_port}\r\n"
                        "Upgrade: websocket\r\nConnection: Upgrade\r\n"
                        f"Sec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
                    ).encode())
                    ws_response = ws_sock.recv(512)
                check("hub WebSocket accepts negotiate connection token without Authorization header",
                      ws_response.startswith(b"HTTP/1.1 101"), repr(ws_response[:80]))
                with socket.create_connection(("127.0.0.1", web_port), timeout=5) as ws_sock:
                    ws_sock.sendall((
                        f"GET /smtp4dev/hubs/notifications?id={connection_token} HTTP/1.1\r\n"
                        f"Host: 127.0.0.1:{web_port}\r\n"
                        "Upgrade: websocket\r\nConnection: Upgrade\r\n"
                        f"Sec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
                    ).encode())
                    replay_response = ws_sock.recv(128)
                check("hub connection token cannot be replayed", replay_response.startswith(b"HTTP/1.1 401"), repr(replay_response[:80]))

            if socket.has_ipv6:
                try:
                    socket.getaddrinfo("::1", web_port, socket.AF_INET6, socket.SOCK_STREAM)
                    with socket.create_connection(("::1", web_port), timeout=3) as raw:
                        raw.sendall(
                            ("GET /smtp4dev/api/Version HTTP/1.1\r\nHost: localhost\r\nAuthorization: Basic " + token + "\r\nConnection: close\r\n\r\n").encode()
                        )
                        response = raw.recv(128)
                    check("localhost listener also accepts IPv6 ::1", response.startswith(b"HTTP/1.1 200"), repr(response[:80]))
                except OSError as error:
                    check("localhost listener also accepts IPv6 ::1", False, str(error))
            else:
                print("SKIP IPv6 loopback check (socket.has_ipv6 is false)", flush=True)
        finally:
            stop(proc, log)


def main():
    if not RUST_EXE.is_file():
        raise SystemExit(f"Rust server binary not found: {RUST_EXE}")
    server_crates = [ROOT / "crates" / name for name in ("smtp4dev-cli", "smtp4dev-web", "smtp4dev-core")]
    newest_source = max(path.stat().st_mtime for crate in server_crates for path in crate.rglob("*.rs"))
    check(
        "Rust server binary is not stale relative to Rust sources",
        RUST_EXE.stat().st_mtime + 1 >= newest_source,
        f"exe={RUST_EXE} mtime={RUST_EXE.stat().st_mtime} newest_source={newest_source}",
    )
    test_api_contract_and_persistence()
    test_settings_paths()
    test_auth_basepath_and_ipv6()
    test_https_origin_checks()
    test_csrf_every_endpoint()
    test_public_origin()
    test_hub_event_stream()
    test_settings_save_keeps_listening()
    test_api_compatibility_edges()
    print("\nRESULT:", "ALL PASS" if not failures else f"{len(failures)} FAILURE(S): {failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
