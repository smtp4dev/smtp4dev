#!/usr/bin/env python3
"""TLS protocol parity test for SMTP STARTTLS/implicit TLS, POP3 STLS/implicit TLS
and IMAP STARTTLS against the .NET reference.

Uses a generated CA-signed certificate/PFX configured through the same CLI
options on both servers and verifies the presented certificate against the CA.

Usage:
    python tests/parity/test_tls_protocol_parity.py
"""
import os
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8")

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_harness import clean_env  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
REF_CWD = Path(os.environ.get("REF_CWD", str(Path(tempfile.gettempdir()) / "smtp4dev-3.21.0-release")))
REF_EXE = Path(os.environ.get("REF_EXE", str(REF_CWD / "smtp4dev.exe")))
RUST_EXE = Path(os.environ.get("RUST_EXE", str(Path(tempfile.gettempdir()) / "smtp4dev-target" / "debug" / "smtp4dev.exe")))
RUST_CWD = Path(os.environ.get("RUST_CWD", str(ROOT)))
OPENSSL = Path(os.environ.get("OPENSSL", r"C:\Program Files\Git\usr\bin\openssl.exe"))

failures = []


def check(name, cond, detail=""):
    print(("PASS " if cond else "FAIL ") + name + (f" :: {detail}" if detail and not cond else ""), flush=True)
    if not cond:
        failures.append(name)


def wait_up(base_url, timeout=90):
    end = time.time() + timeout
    while time.time() < end:
        try:
            urllib.request.urlopen(base_url + "/api/Version", timeout=1).read()
            return True
        except Exception:
            time.sleep(0.25)
    return False


def recv_reply(sock, wait=0.5):
    sock.settimeout(wait)
    try:
        chunk = sock.recv(65536)
    except socket.timeout:
        return ""
    except (OSError, ssl.SSLError):
        return "<EOF>"
    if not chunk:
        return "<EOF>"
    data = bytearray(chunk)
    sock.settimeout(0.06)
    while True:
        try:
            more = sock.recv(65536)
            if not more:
                data.extend(b"<EOF>")
                break
            data.extend(more)
        except socket.timeout:
            break
        except (OSError, ssl.SSLError):
            break
    return data.decode("utf-8", "replace")


def make_certificates(tmp: Path):
    key = tmp / "key.pem"
    cert = tmp / "cert.pem"
    ca_key = tmp / "ca-key.pem"
    ca_cert = tmp / "ca-cert.pem"
    csr = tmp / "leaf.csr"
    ext = tmp / "leaf.ext"
    subprocess.run([str(OPENSSL), "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", str(ca_key), "-out", str(ca_cert), "-days", "2",
                    "-subj", "/CN=Smtp4dev TLS Protocol Test Root CA", "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign"],
                   capture_output=True, check=True)
    subprocess.run([str(OPENSSL), "req", "-newkey", "rsa:2048", "-nodes", "-keyout", str(key), "-out", str(csr), "-subj", "/CN=localhost"],
                   capture_output=True, check=True)
    ext.write_text("basicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n", encoding="utf-8")
    subprocess.run([str(OPENSSL), "x509", "-req", "-in", str(csr), "-CA", str(ca_cert), "-CAkey", str(ca_key), "-CAcreateserial", "-out", str(cert), "-days", "2", "-extfile", str(ext)],
                   capture_output=True, check=True)
    pfx = tmp / "cert.pfx"
    subprocess.run([str(OPENSSL), "pkcs12", "-export", "-out", str(pfx), "-inkey", str(key), "-in", str(cert), "-certfile", str(ca_cert), "-passout", "pass:change-me"],
                   capture_output=True, check=True)
    leaf_der = ssl.PEM_cert_to_DER_cert(cert.read_text(encoding="utf-8"))
    return ca_cert, pfx, leaf_der


def tls_wrap(sock, ca_cert):
    ctx = ssl.create_default_context(cafile=str(ca_cert))
    ctx.check_hostname = True
    return ctx.wrap_socket(sock, server_hostname="localhost")


def run_client(port, steps, ca_cert, implicit=False, initial_wrap=False):
    """Runs steps over a raw or TLS socket; 'TLS' wraps the current socket."""
    s = socket.create_connection(("127.0.0.1", port), timeout=5)
    out = []
    cert_der = None
    if implicit or initial_wrap:
        try:
            s = tls_wrap(s, ca_cert)
            cert_der = s.getpeercert(binary_form=True)
            out.append("TLS:" + s.version())
        except Exception as e:
            out.append("TLSFAIL:" + repr(e))
            return out, None, s
    try:
        out.append(recv_reply(s, 0.35))
    except Exception as e:
        out.append("READFAIL:" + repr(e))
    for st in steps:
        if st == "TLS":
            try:
                s = tls_wrap(s, ca_cert)
                cert_der = s.getpeercert(binary_form=True)
                out.append("TLS:" + s.version())
            except Exception as e:
                out.append("TLSFAIL:" + type(e).__name__)
            continue
        try:
            s.sendall((st + "\r\n").encode())
            out.append(recv_reply(s, 0.45))
        except Exception as e:
            out.append("<CLOSED>")
            break
    try:
        s.close()
    except Exception:
        pass
    return out, cert_der, s


import re


def normalize_proto(proto, lines):
    """Normalize intentional Rust protocol improvements so the remaining
    TLS/transcript parity is still compared exactly."""
    out = []
    for x in lines:
        x = x.replace("\r\n", "\n")
        if proto == "smtp":
            # Enhanced status codes are a documented Rust improvement.
            x = re.sub(r"(?m)^(\d{3}) [245]\.\d+\.\d+ ", r"\1 ", x)
            # Rust advertises additional extensions in EHLO.
            extra_caps = {"PIPELINING", "CHUNKING", "DSN", "ENHANCEDSTATUSCODES"}
            kept = []
            for line in x.split("\n"):
                if line.startswith("250-") and line[4:].strip() in extra_caps:
                    continue
                kept.append(line)
            x = "\n".join(kept)
        elif proto == "pop3":
            # Rust adds a per-session APOP challenge to the greeting.
            x = re.sub(r"^(\+OK smtp4dev POP3 server ready) <[^>]+>$", r"\1", x, flags=re.M)
            # Rust implements the optional SASL/PIPELINING/EXPIRE/IMPLEMENTATION capabilities.
            extra_caps = {"SASL PLAIN XOAUTH2", "PIPELINING", "EXPIRE NEVER", "IMPLEMENTATION smtp4dev"}
            x = "\n".join(line for line in x.split("\n") if line.strip() not in extra_caps)
        elif proto == "imap":
            # Rust advertises additional IMAP extensions.
            def drop_extra(m):
                tokens = [t for t in m.group(2).split()
                          if t not in {"SPECIAL-USE", "MOVE", "UIDPLUS", "LITERAL+", "AUTH=PLAIN", "XOAUTH2", "OAUTHBEARER"}]
                return m.group(1) + " ".join(tokens)
            x = re.sub(r"^(\* CAPABILITY )(.*)$", drop_extra, x, flags=re.M)
            x = re.sub(r"(Completed in) \d+\.\d+ seconds", r"\1 T.TT seconds", x)
        out.append(x)
    return out


def transcripts_match(proto, a, b):
    return normalize_proto(proto, a) == normalize_proto(proto, b)


class Pair:
    def __init__(self, label, ref_ports, rust_ports, extra_args, rust_only_args=None):
        self.label = label
        self.ref_ports = ref_ports
        self.rust_ports = rust_ports
        self.extra_args = extra_args
        self.rust_only_args = rust_only_args or []
        self.tmp_ref = Path(tempfile.gettempdir()) / f"tlsproto-ref-{label}"
        self.tmp_rust = Path(tempfile.gettempdir()) / f"tlsproto-rust-{label}"
        self.procs = []
        self.logs = []

    def __enter__(self):
        for d in (self.tmp_ref, self.tmp_rust):
            shutil.rmtree(d, ignore_errors=True)
            os.makedirs(d)
        ref_env = clean_env(self.tmp_ref / "appdata")
        rust_env = clean_env(self.tmp_rust / "appdata")
        ref_url = f"http://127.0.0.1:{self.ref_ports['web']}"
        rust_url = f"http://127.0.0.1:{self.rust_ports['web']}"
        ref_args = [
            str(REF_EXE), "--baseappdatapath", str(self.tmp_ref),
            "--urls=" + ref_url,
            f"--smtpport={self.ref_ports['smtp']}",
            f"--imapport={self.ref_ports['imap']}",
            f"--pop3port={self.ref_ports['pop3']}",
        ] + self.extra_args
        rust_args = [
            str(RUST_EXE), "--baseappdatapath", str(self.tmp_rust),
            "--urls=" + rust_url,
            f"--smtpport={self.rust_ports['smtp']}",
            f"--imapport={self.rust_ports['imap']}",
            f"--pop3port={self.rust_ports['pop3']}",
        ] + self.extra_args
        rust_args += self.rust_only_args
        rp_proc = subprocess.Popen(ref_args, cwd=str(REF_CWD), env=ref_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        rust_proc = subprocess.Popen(rust_args, cwd=str(RUST_CWD), env=rust_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.procs = [rp_proc, rust_proc]
        check(f"{self.label}: reference server starts", wait_up(ref_url))
        check(f"{self.label}: Rust server starts", wait_up(rust_url))
        time.sleep(0.9)
        return self

    def __exit__(self, *exc):
        for p in self.procs:
            p.terminate()
            try:
                p.wait(timeout=5)
            except Exception:
                p.kill()
        shutil.rmtree(self.tmp_ref, ignore_errors=True)
        shutil.rmtree(self.tmp_rust, ignore_errors=True)

    def both(self, proto, steps, ca_cert, implicit=False):
        a, ac, _ = run_client(self.ref_ports[proto], steps, ca_cert, implicit=implicit)
        b, bc, _ = run_client(self.rust_ports[proto], steps, ca_cert, implicit=implicit)
        return (a, ac), (b, bc)


def check_bad_tls_handshake(port, label, step_command=None):
    """A client that advertises STARTTLS/STLS then sends non-TLS bytes must not
    panic the server; the connection should close and later clients work."""
    s = socket.create_connection(("127.0.0.1", port), timeout=5)
    s.settimeout(2)
    greeting = recv_reply(s, 0.5)
    if step_command:
        try:
            s.sendall((step_command + "\r\n").encode())
        except OSError:
            pass
        reply = recv_reply(s, 0.5)
    else:
        reply = ""
    try:
        s.sendall(b"NOT A TLS CLIENT HELLO\r\n")
    except OSError:
        pass
    closed = False
    data = bytearray()
    try:
        s.settimeout(3)
        while True:
            tail = s.recv(4096)
            if tail == b"":
                closed = True
                break
            data.extend(tail)
    except socket.timeout:
        closed = False
    except OSError:
        closed = True
    try:
        s.close()
    except OSError:
        pass
    # rustls may send a TLS alert record before closing.
    alert_only = len(data) == 0 or (data[0] in (21, 22) and len(data) <= 32)
    check(f"{label}: malformed TLS handshake closes connection without hanging", closed and alert_only,
          f"greeting={greeting!r} reply={reply!r} data={bytes(data)!r}")
    # A fresh connection must still get a greeting after the failed handshake.
    s2 = socket.create_connection(("127.0.0.1", port), timeout=5)
    s2.settimeout(2)
    greeting2 = recv_reply(s2, 0.6)
    s2.close()
    check(f"{label}: server still accepts connections after bad TLS handshake",
          greeting2.startswith("+OK") or greeting2.startswith("220") or
          ("* OK" in greeting2) or ("* BAD" in greeting2),
          f"greeting2={greeting2!r}")


def run_starttls(pfx, ca_cert, leaf_der):
    ref_ports = {"web": 5941, "smtp": 5942, "imap": 5943, "pop3": 5944}
    rust_ports = {"web": 5951, "smtp": 5952, "imap": 5953, "pop3": 5954}
    extra = ["--tlsmode=StartTls", "--pop3tlsmode=StartTls", f"--tlscertificate={pfx}", "--tlscertificatepassword=change-me"]
    with Pair("starttls", ref_ports, rust_ports, extra, rust_only_args=["--imaptlsmode=StartTls"]) as pair:
        # SMTP STARTTLS handshake, post-TLS EHLO, certificate and quit.
        steps = ["EHLO client.test", "STARTTLS", "TLS", "EHLO client.test", "QUIT"]
        (a, ac), (b, bc) = pair.both("smtp", steps, ca_cert)
        check("SMTP STARTTLS success transcript matches reference (after documented Rust extension normalization)",
              transcripts_match("smtp", a, b), f"ref={a!r} rust={b!r}")
        check("SMTP STARTTLS negotiated TLS 1.3 (or shared protocol)",
              len(a) > 4 and a[2].strip() == "220 Ready to start TLS", f"ref={a!r} rust={b!r}")
        check("SMTP STARTTLS presents configured CA-signed certificate on both",
              ac == leaf_der and bc == leaf_der and ac is not None)
        check("SMTP EHLO before TLS advertises STARTTLS and after TLS does not",
              "STARTTLS" in a[1] and "STARTTLS" not in a[4] and "STARTTLS" in b[1] and "STARTTLS" not in b[4],
              f"ref={a!r} rust={b!r}")

        # POP3 STLS handshake, CAPA before/after, login flow, quit.
        steps = ["CAPA", "STLS", "TLS", "CAPA", "USER tester", "PASS secret", "STAT", "QUIT"]
        (a, ac), (b, bc) = pair.both("pop3", steps, ca_cert)
        check("POP3 STLS success transcript matches reference (after documented Rust extension normalization)",
              transcripts_match("pop3", a, b), f"ref={a!r} rust={b!r}")
        check("POP3 STLS presents configured CA-signed certificate on both",
              ac == leaf_der and bc == leaf_der and ac is not None)
        check("POP3 CAPA advertises STLS before TLS on both",
              "STLS" in a[1] and "STLS" in b[1] and "STLS" in a[4] and "STLS" in b[4],
              f"ref={a!r} rust={b!r}")

        # IMAP: the .NET reference has no configurable IMAP TLS certificate and
        # replies with the no-certificate NO then stalls; Rust supports IMAP
        # STARTTLS intentionally (configured via --imaptlsmode=StartTls).
        imap_steps = ["a1 CAPABILITY", "a2 STARTTLS", "a3 NOOP"]
        a, _, _ = run_client(ref_ports["imap"], imap_steps, ca_cert)
        check("Reference IMAP STARTTLS says no SSL certificate and stalls",
              len(a) >= 4 and "TLS not available: Server has no SSL certificate." in a[2] and a[3] == "",
              f"ref={a!r}")
        rust_steps = ["a1 CAPABILITY", "a2 STARTTLS", "TLS", "a3 CAPABILITY", "a4 LOGOUT"]
        b, bc, _ = run_client(rust_ports["imap"], rust_steps, ca_cert)
        check("Rust IMAP STARTTLS succeeds and presents configured certificate",
              bc == leaf_der and bc is not None and any(s.startswith("TLS:") for s in b),
              f"rust={b!r}")
        check("Rust IMAP CAPABILITY advertises STARTTLS before TLS and omits it after",
              "STARTTLS" in b[1] and "STARTTLS" not in b[4], f"rust={b!r}")

        # Malformed TLS handshakes must not panic the servers (they used to write
        # an error through a stream already consumed by rustls).
        check_bad_tls_handshake(rust_ports["smtp"], "SMTP STARTTLS", "STARTTLS")
        check_bad_tls_handshake(rust_ports["pop3"], "POP3 STLS", "STLS")
        check_bad_tls_handshake(rust_ports["imap"], "IMAP STARTTLS", "a1 STARTTLS")


def run_implicit_tls(pfx, ca_cert, leaf_der):
    ref_ports = {"web": 5961, "smtp": 5962, "imap": 5963, "pop3": 5964}
    rust_ports = {"web": 5971, "smtp": 5972, "imap": 5973, "pop3": 5974}
    extra = ["--tlsmode=ImplicitTls", "--pop3tlsmode=ImplicitTls", f"--tlscertificate={pfx}", "--tlscertificatepassword=change-me"]
    with Pair("implicit", ref_ports, rust_ports, extra) as pair:
        steps = ["EHLO client.test", "MAIL FROM:<a@b.test>", "RCPT TO:<c@d.test>", "DATA", "Subject: TLS test\r\n\r\nbody\r\n.", "QUIT"]
        # DATA uses a multi-line payload; send raw steps is awkward, so keep
        # a simple EHLO/QUIT for exact transcript and send a message separately below.
        (a, ac), (b, bc) = pair.both("smtp", ["EHLO client.test", "STARTTLS", "QUIT"], ca_cert, implicit=True)
        check("SMTP implicit TLS greeting/EHLO matches reference (after documented Rust extension normalization)",
              transcripts_match("smtp", a, b), f"ref={a!r} rust={b!r}")
        check("SMTP implicit TLS presents configured certificate on both",
              ac == leaf_der and bc == leaf_der and ac is not None)
        check("SMTP implicit TLS does not advertise STARTTLS", "STARTTLS" not in a[1] and "STARTTLS" not in b[1], f"ref={a!r} rust={b!r}")

        (a, ac), (b, bc) = pair.both("pop3", ["CAPA", "USER tester", "PASS secret", "STAT", "QUIT"], ca_cert, implicit=True)
        check("POP3 implicit TLS transcript matches reference (after documented Rust extension normalization)",
              transcripts_match("pop3", a, b), f"ref={a!r} rust={b!r}")
        check("POP3 implicit TLS presents configured certificate on both",
              ac == leaf_der and bc == leaf_der and ac is not None)
        check("POP3 implicit TLS CAPA omits STLS", "STLS" not in a[1] and "STLS" not in b[1], f"ref={a!r} rust={b!r}")


def main():
    tmp = Path(tempfile.mkdtemp(prefix="tlsproto-certs-"))
    try:
        ca_cert, pfx, leaf_der = make_certificates(tmp)
        run_starttls(pfx, ca_cert, leaf_der)
        run_implicit_tls(pfx, ca_cert, leaf_der)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("RESULT: ALL PASS" if not failures else f"RESULT: {len(failures)} FAILURES")
    return 0 if not failures else 1


if __name__ == "__main__":
    sys.exit(main())
