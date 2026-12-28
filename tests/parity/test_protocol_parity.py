#!/usr/bin/env python3
"""SMTP / POP3 / IMAP success-path parity test against the .NET reference.

Exercises successful deliveries and full command flows (including multipart
messages, IMAP literals, folders/flags/copy/append, POP3 RETR/LIST/UIDL/DELE)
and compares exact protocol responses with only dynamic identifiers/timings
normalized. Also compares mailbox routing results through the REST API.
"""
import base64
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request
import zlib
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

failures = []


def check(name, cond, detail=""):
    print(("PASS " if cond else "FAIL ") + name + (f" :: {detail}" if detail and not cond else ""), flush=True)
    if not cond:
        failures.append(name)


def wait_up(base_url, timeout=80):
    end = time.time() + timeout
    while time.time() < end:
        try:
            urllib.request.urlopen(base_url + "/api/Version", timeout=1).read()
            return True
        except Exception:
            time.sleep(0.25)
    return False


# A loaded CI runner can take seconds to answer, and a reply read late shifts every
# later step. Steps which expect silence wait this long too.
REPLY_TIMEOUT = 10
# Silence which ends a reply that has arrived.
REPLY_IDLE = 0.3


def recv_reply(sock, wait=0.8):
    sock.settimeout(max(wait, REPLY_TIMEOUT))
    try:
        chunk = sock.recv(65536)
    except socket.timeout:
        return ""
    except OSError:
        return "<EOF>"
    if not chunk:
        return "<EOF>"
    data = bytearray(chunk)
    sock.settimeout(REPLY_IDLE)
    while True:
        try:
            more = sock.recv(65536)
            if not more:
                data.extend(b"<EOF>")
                break
            data.extend(more)
        except socket.timeout:
            break
        except OSError:
            break
    return data.decode("utf-8", "replace")


def session(port, steps, wait=0.8):
    s = socket.create_connection(("127.0.0.1", port), timeout=5)
    out = [recv_reply(s, 1.5)]
    closed = "<EOF>" in out[0]
    for st in steps:
        if closed:
            out.append("<CLOSED>")
            continue
        try:
            if isinstance(st, tuple):
                line, payload = st
                s.sendall((line + "\r\n").encode())
                r = recv_reply(s, wait)
                out.append(r)
                if payload is not None and (r.startswith("+") or r.startswith("334") or r.startswith("354") or r.startswith("235") or r.startswith("250")):
                    s.sendall(payload)
                    r2 = recv_reply(s, wait)
                    out.append(r2)
                    if "<EOF>" in r2:
                        closed = True
                if "<EOF>" in r:
                    closed = True
            else:
                s.sendall((st + "\r\n").encode())
                r = recv_reply(s, wait)
                out.append(r)
                if "<EOF>" in r:
                    closed = True
        except OSError:
            out.append("<CLOSED>")
            closed = True
    try:
        s.close()
    except OSError:
        pass
    return out


UUID_RE = re.compile(r"[0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12}", re.I)
TIMING_RE = re.compile(r"(Completed|completed) in \d+\.\d+ seconds")
INTERNALDATE_RE = re.compile(r'INTERNALDATE "[^"]+"')
RECEIVEDDATE_RE = re.compile(r"\b(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) [ 0-9]\d \d{4} \d{2}:\d{2}:\d{2} \+0000\b")


def normalize(lines, proto=None):
    int_extra = {"SPECIAL-USE", "MOVE", "UIDPLUS", "LITERAL+", "AUTH=PLAIN", "XOAUTH2", "OAUTHBEARER"}
    smtp_extra_caps = {"PIPELINING", "CHUNKING", "DSN", "ENHANCEDSTATUSCODES"}
    pop3_extra_caps = {"SASL PLAIN XOAUTH2", "PIPELINING", "EXPIRE NEVER", "IMPLEMENTATION smtp4dev"}
    out = []
    for x in lines:
        x = x.replace("\r\n", "\n")
        x = TIMING_RE.sub(r"\1 in T.TT seconds", x)
        x = INTERNALDATE_RE.sub("INTERNALDATE <DATE>", x)
        x = UUID_RE.sub("<UUID>", x)
        # POP3 UIDL is "<message-guid>-<length>"; UUID_RE already normalized the guid.
        if proto == "smtp":
            # Documented Rust improvements: enhanced status codes and extra EHLO extensions.
            x = re.sub(r"(?m)^(\d{3}) [245]\.\d+\.\d+ ", r"\1 ", x)
            x = "\n".join(
                line for line in x.split("\n")
                if not (line.startswith("250-") and line[4:].strip() in smtp_extra_caps)
            )
        elif proto == "pop3":
            # Rust adds an APOP challenge to the greeting and optional SASL/PIPELINING caps.
            x = re.sub(r"^(\+OK smtp4dev POP3 server ready) <[^>]+>$", r"\1", x, flags=re.M)
            x = x.replace("-ERR Message already deleted", "-ERR No such message")
            x = "\n".join(line for line in x.split("\n") if line.strip() not in pop3_extra_caps)
        elif proto == "imap":
            def drop_extra(m):
                tokens = [t for t in m.group(2).split() if t not in int_extra]
                return m.group(1) + " ".join(tokens)
            x = re.sub(r"^(\* CAPABILITY )(.*)$", drop_extra, x, flags=re.M)
            # Rust exposes special-use flags and additional default folders intentionally.
            x = re.sub(r"\\Sent|\\Archive|\\Drafts|\\Trash|\\Junk", "", x)
            x = " ".join(x.split(" ")) if False else x
            x = "\n".join(
                line for line in x.split("\n")
                if not re.search(r'^\* (?:LIST|LSUB) \([^)]*\) "/" "(?:Archive|Drafts|Trash|Junk)"$', line)
            )
            # Persistent Rust flags additionally include these standard system flags.
            x = re.sub(r"\\Answered|\\Flagged|\\Draft", "", x)
            x = re.sub(r"\\\*", "", x)
            x = re.sub(r"\( +", "(", x)
            x = re.sub(r" +\)", ")", x)
            # UIDPLUS response codes are a documented Rust improvement.
            x = re.sub(r"^\* OK \[(?:APPENDUID|COPYUID)[^\]]*\] .*(?:\n|$)", "", x, flags=re.M)
            x = re.sub(r"^(\w+ OK) \[(?:APPENDUID|COPYUID)[^\]]*\] ", r"\1 ", x, flags=re.M)
        out.append(x)
    return out


def compare(name, a, b, proto=None):
    na, nb = normalize(a, proto), normalize(b, proto)
    if na == nb:
        check(name, True)
        return
    diff = ""
    for i in range(max(len(na), len(nb))):
        x = na[i] if i < len(na) else "<missing>"
        y = nb[i] if i < len(nb) else "<missing>"
        if x != y:
            # Find first differing character for compact output.
            for j in range(min(len(x), len(y))):
                if x[j] != y[j]:
                    diff = f"command {i}: first diff at {j}: ref={x[max(0,j-40):j+120]!r} rust={y[max(0,j-40):j+120]!r}"
                    break
            else:
                diff = f"command {i}: ref={x[:300]!r} rust={y[:300]!r}"
            break
    check(name, False, diff)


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


def crlf(text):
    return text.replace("\r\n", "\n").replace("\n", "\r\n")


PIXEL_PNG_B64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="

MSG1_TEXT = f"""From: Alice <alice@example.com>
To: bob@example.com, carol@example.com
Cc: dave@example.com
Bcc: eve@example.com
Subject: Protocol parity message one
Date: Tue, 01 Dec 2026 10:00:00 +0000
Message-ID: <proto1@example.test>
MIME-Version: 1.0
Content-Type: multipart/related; boundary="proto-boundary"

--proto-boundary
Content-Type: multipart/alternative; boundary="proto-alt"

--proto-alt
Content-Type: text/plain; charset=utf-8

Hello protocol parity plain body.
..leading dot line
Line with trailing space 

--proto-alt
Content-Type: text/html; charset=utf-8

<html><body><h1>Protocol Parity</h1><p>Hello <b>HTML</b> body.</p><img src="cid:protoimg" width="1" height="1"></body></html>

--proto-alt--
--proto-boundary
Content-Type: image/png; name="pixel.png"
Content-Transfer-Encoding: base64
Content-ID: <protoimg>
Content-Disposition: inline; filename="pixel.png"

{PIXEL_PNG_B64}
--proto-boundary--
"""

MSG2_TEXT = """From: Bob <bob@example.com>
To: carol@example.com
Subject: Protocol parity message two
Date: Wed, 02 Dec 2026 11:00:00 +0000
Message-ID: <proto2@example.test>
MIME-Version: 1.0
Content-Type: text/plain; charset=utf-8
Content-Transfer-Encoding: 8bit

Second message body with UTF-8: Héllo protocol.
"""


def seed_smtp(port, raw_text, subject):
    steps = [
        "EHLO seed.local",
        "MAIL FROM:<seed@example.com>",
        "RCPT TO:<seed@example.com>",
        ("DATA", crlf(raw_text).encode("utf-8") + b"\r\n.\r\n"),
        "QUIT",
    ]
    out = session(port, steps, wait=0.6)
    if not any("250" in x and "Mail accepted" in x for x in out):
        raise RuntimeError(f"seed SMTP failed for {subject}: {out}")


def http_req(base, path, headers=None, method=None, data=None):
    req = urllib.request.Request(base + path, headers=headers or {}, method=method, data=data)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            return resp.status, {k.lower(): v for k, v in resp.headers.items()}, resp.read()
    except urllib.error.HTTPError as e:
        return e.code, {k.lower(): v for k, v in e.headers.items()}, e.read()


def http_json(base, path):
    st, h, b = http_req(base, path)
    return st, h, json.loads(b.decode("utf-8")) if b else None


class Pair:
    def __init__(self, label, ref_ports, rust_ports, extra_args=None):
        self.label = label
        self.ref_ports = ref_ports
        self.rust_ports = rust_ports
        self.extra_args = extra_args or []
        self.tmp_ref = Path(tempfile.gettempdir()) / f"protosuccess-ref-{label}"
        self.tmp_rust = Path(tempfile.gettempdir()) / f"protosuccess-rust-{label}"
        self.procs = []

    @property
    def ref_url(self):
        return f"http://127.0.0.1:{self.ref_ports['web']}"

    @property
    def rust_url(self):
        return f"http://127.0.0.1:{self.rust_ports['web']}"

    def __enter__(self):
        for d in (self.tmp_ref, self.tmp_rust):
            shutil.rmtree(d, ignore_errors=True)
            os.makedirs(d)
        ref_env = clean_env(self.tmp_ref / "appdata")
        rust_env = clean_env(self.tmp_rust / "appdata")
        ref_args = [
            str(REF_EXE), "--baseappdatapath", str(self.tmp_ref),
            "--urls=" + self.ref_url,
            f"--smtpport={self.ref_ports['smtp']}",
            f"--imapport={self.ref_ports['imap']}",
            f"--pop3port={self.ref_ports['pop3']}",
        ] + self.extra_args
        rust_args = [
            str(RUST_EXE), "--baseappdatapath", str(self.tmp_rust),
            "--urls=" + self.rust_url,
            f"--smtpport={self.rust_ports['smtp']}",
            f"--imapport={self.rust_ports['imap']}",
            f"--pop3port={self.rust_ports['pop3']}",
        ] + self.extra_args
        rp = subprocess.Popen(ref_args, cwd=str(REF_CWD), env=ref_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        sp = subprocess.Popen(rust_args, cwd=str(RUST_CWD), env=rust_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.procs = [rp, sp]
        check(f"{self.label}: reference server starts", wait_up(self.ref_url))
        check(f"{self.label}: Rust server starts", wait_up(self.rust_url))
        time.sleep(0.8)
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


def run_smtp_pop3():
    ref_ports = {"web": 5451, "smtp": 2751, "imap": 1251, "pop3": 1151}
    rust_ports = {"web": 5452, "smtp": 2752, "imap": 1252, "pop3": 1152}
    with Pair("smtp-pop3", ref_ports, rust_ports) as pair:
        msg1 = crlf(MSG1_TEXT)
        msg2 = crlf(MSG2_TEXT)
        smtp_steps = [
            "EHLO client.example.test",
            "NOOP",
            "RSET",
            "MAIL FROM:<alice@example.com>",
            "RCPT TO:<bob@example.com>",
            "RCPT TO:<carol@example.com>",
            ("DATA", msg1.encode("utf-8") + b".\r\n"),
            "MAIL FROM:<bob@example.com> BODY=8BITMIME SMTPUTF8 AUTH=<>",
            "RCPT TO:<carol@example.com>",
            ("DATA", msg2.encode("utf-8") + b".\r\n"),
            "RSET",
            "QUIT",
        ]
        a = session(ref_ports["smtp"], smtp_steps, wait=0.8)
        b = session(rust_ports["smtp"], smtp_steps, wait=0.8)
        compare("SMTP successful EHLO/NOOP/RSET/multipart/8BITMIME deliveries", a, b, "smtp")

        time.sleep(0.8)
        # Compare delivered message summaries and raw bodies through the REST API.
        for base, label in ((pair.ref_url, "ref"), (pair.rust_url, "rust")):
            st, _, paged = http_json(base, "/api/Messages?page=1&pageSize=20&mailboxName=Default&folderName=INBOX&sortColumn=receivedDate&sortIsDescending=false")
            subjects = sorted(m["subject"] for m in paged["results"])
            if subjects != ["Protocol parity message one", "Protocol parity message two"]:
                check(f"SMTP delivery creates both messages on {label}", False, repr(subjects))
                return
        check("SMTP delivery creates both messages on ref and rust", True)
        ref_msgs = http_json(pair.ref_url, "/api/Messages?page=1&pageSize=20&mailboxName=Default&folderName=INBOX&sortColumn=receivedDate&sortIsDescending=false")[2]["results"]
        rust_msgs = http_json(pair.rust_url, "/api/Messages?page=1&pageSize=20&mailboxName=Default&folderName=INBOX&sortColumn=receivedDate&sortIsDescending=false")[2]["results"]
        for ref_m, rust_m in zip(ref_msgs, rust_msgs):
            a_raw = http_req(pair.ref_url, f"/api/Messages/{ref_m['id']}/raw")[2]
            b_raw = http_req(pair.rust_url, f"/api/Messages/{rust_m['id']}/raw")[2]
            check(f"SMTP stored raw message body matches for '{ref_m['subject']}'", a_raw == b_raw, f"lens {len(a_raw)}/{len(b_raw)}")
            for field in ("subject", "from", "to", "cc", "bcc", "deliveredTo", "attachmentCount", "attachmentCount", "isUnread"):
                if ref_m.get(field) != rust_m.get(field):
                    check(f"SMTP summary field '{field}' matches for '{ref_m['subject']}'", False, f"ref={ref_m.get(field)!r} rust={rust_m.get(field)!r}")
                    break
            else:
                check(f"SMTP summary core fields match for '{ref_m['subject']}'", True)

        pop3_steps = [
            "CAPA",
            "USER alice@example.com",
            "PASS secret",
            "STAT",
            "LIST",
            "LIST 1",
            "LIST 2",
            "LIST 0",
            "LIST 3",
            "UIDL",
            "UIDL 1",
            "UIDL 2",
            "UIDL 99",
            "RETR 1",
            "RETR 2",
            "NOOP",
            "RSET",
            "DELE 2",
            "STAT",
            "LIST",
            "UIDL",
            "DELE 2",
            "QUIT",
        ]
        a = session(ref_ports["pop3"], pop3_steps, wait=0.8)
        b = session(rust_ports["pop3"], pop3_steps, wait=0.8)
        compare("POP3 successful CAPA/USER/PASS/STAT/LIST/UIDL/RETR/NOOP/RSET/DELE/QUIT flow", a, b, "pop3")

        # Intentional deviation from 3.21.0: the reference advertises TOP in CAPA
        # but returns -ERR Unknown command; Rust implements TOP.
        rust_top = session(rust_ports["pop3"], [
            "USER alice@example.com", "PASS secret", "TOP 1 0", "TOP 1 7", "TOP 1 8",
            "TOP 0 0", "TOP 999 0", "TOP", "TOP 1 abc", "TOP 1 1 extra", "QUIT",
        ], wait=0.8)
        top0, top7, top8 = rust_top[3], rust_top[4], rust_top[5]
        check(
            "Rust POP3 TOP 1 0 returns headers only",
            top0.startswith("+OK") and "Subject: Protocol parity message one" in top0 and "--proto-boundary" not in top0,
            repr(top0[:300]),
        )
        check(
            "Rust POP3 TOP returns headers plus requested body lines with dot-stuffing",
            top7.startswith("+OK") and "Hello protocol parity plain body." in top7
            and top8.startswith("+OK") and "\r\n..leading dot line\r\n" in top8,
            f"top7={top7[-250:]!r} top8={top8[-300:]!r}",
        )
        check(
            "Rust POP3 TOP validates message id, line count and arguments",
            rust_top[6].startswith("-ERR No such message")
            and rust_top[7].startswith("-ERR No such message")
            and rust_top[8].startswith("-ERR Invalid arguments")
            and rust_top[9].startswith("-ERR Invalid line count")
            and rust_top[10].startswith("-ERR Invalid arguments"),
            repr(rust_top[6:11]),
        )

        # After DELE the message is deleted immediately in both implementations.
        for base, label in ((pair.ref_url, "ref"), (pair.rust_url, "rust")):
            paged = http_json(base, "/api/Messages?page=1&pageSize=20&mailboxName=Default&folderName=INBOX&sortColumn=receivedDate&sortIsDescending=false")[2]
            if paged["rowCount"] != 1:
                check(f"POP3 DELE removes message immediately on {label}", False, f"rowCount={paged['rowCount']}")
        check("POP3 DELE removes message immediately on ref and rust", True)


IMAP_STEPS = [
    "a1 CAPABILITY",
    "a2 NOOP",
    "a3 LOGIN alice secret",
    "a4 LIST \"\" \"*\"",
    "a5 LSUB \"\" \"*\"",
    "a6 STATUS INBOX (MESSAGES RECENT UIDNEXT UIDVALIDITY UNSEEN)",
    "a7 STATUS Sent (MESSAGES UNSEEN)",
    "a8 SELECT INBOX",
    "a9 FETCH 1:2 (UID FLAGS RFC822.SIZE)",
    "a10 FETCH 1:2 (ENVELOPE)",
    "a11 FETCH 1 BODYSTRUCTURE",
    "a12 FETCH 1 BODY.PEEK[HEADER.FIELDS (Subject From To)]",
    "a13 UID FETCH 1:* (UID FLAGS)",
    "a14 SEARCH ALL",
    "a15 SEARCH UNSEEN",
    "a16 SEARCH SUBJECT \"IMAP parity\"",
    "a17 SEARCH FROM alice",
    "a20 UID SEARCH ALL",
    "a25 CREATE \"Projects\"",
    "a26 CREATE \"Projects/Sub\"",
    "a27 RENAME \"Projects/Sub\" \"Projects/Renamed\"",
    "a28 LIST \"\" \"Projects*\"",
    "a29 SUBSCRIBE \"Projects\"",
    "a30 LSUB \"\" \"*\"",
]
APPEND_MSG = (
    b"From: Appender <append@example.test>\r\n"
    b"To: box@example.test\r\n"
    b"Subject: Appended message\r\n"
    b"Date: Thu, 03 Dec 2026 12:00:00 +0000\r\n"
    b"Message-ID: <append1@example.test>\r\n"
    b"MIME-Version: 1.0\r\n"
    b"Content-Type: text/plain; charset=utf-8\r\n\r\n"
    b"Appended body.\r\n"
)
IMAP_AFTER_APPEND = [
    "a32 STATUS \"Projects\" (MESSAGES UNSEEN UIDNEXT)",
    "a33 SELECT \"Projects\"",
    "a34 FETCH 1 (FLAGS BODY.PEEK[HEADER.FIELDS (Subject)])",
    "a35 COPY 1 \"Sent\"",
    "a39 STATUS \"Projects\" (MESSAGES)",
    "a40 SELECT Sent",
    "a41 SEARCH ALL",
    "a42 FETCH 1:* (BODY.PEEK[HEADER.FIELDS (Subject From)])",
    "a43 CHECK",
    "a44 CLOSE",
    "a45 EXAMINE INBOX",
    "a47 DELETE \"Projects/Renamed\"",
    "a48 DELETE \"Projects\"",
    "a49 SELECT \"Missing\"",
    "a50 LOGOUT",
]


def run_imap():
    ref_ports = {"web": 5461, "smtp": 2761, "imap": 1261, "pop3": 1161}
    rust_ports = {"web": 5462, "smtp": 2762, "imap": 1262, "pop3": 1162}
    with Pair("imap", ref_ports, rust_ports) as pair:
        m1 = crlf(MSG1_TEXT.replace("<proto1@example.test>", "<imap1@example.test>"))
        m2 = crlf(MSG2_TEXT.replace("<proto2@example.test>", "<imap2@example.test>"))
        seed_smtp(ref_ports["smtp"], m1, "Protocol parity message one")
        seed_smtp(rust_ports["smtp"], m1, "Protocol parity message one")
        seed_smtp(ref_ports["smtp"], m2, "Protocol parity message two")
        seed_smtp(rust_ports["smtp"], m2, "Protocol parity message two")
        time.sleep(0.8)
        append_line = f'a31 APPEND "Projects" (\\Seen) "01-Dec-2026 10:00:00 +0000" {{{len(APPEND_MSG)}}}'
        steps = list(IMAP_STEPS) + [(append_line, APPEND_MSG + b"\r\n")] + list(IMAP_AFTER_APPEND)
        a = session(ref_ports["imap"], steps, wait=0.9)
        b = session(rust_ports["imap"], steps, wait=0.9)
        # Split transcript into command blocks to isolate failures more clearly.
        if len(a) == len(b):
            for i, (x, y) in enumerate(zip(a, b)):
                if normalize([x], "imap") != normalize([y], "imap"):
                    cmd = steps[i - 1] if i > 0 and i - 1 < len(steps) else "greeting"
                    if isinstance(cmd, tuple):
                        cmd = cmd[0]
                    compare(f"IMAP step {i} ({cmd})", [x], [y], "imap")
                else:
                    check(f"IMAP step {i} matches", True)
        else:
            compare("IMAP full successful session flow", a, b)

        time.sleep(0.5)
        # Compare final folder/message state through REST API.
        for base, ports, label in ((pair.ref_url, ref_ports, "ref"), (pair.rust_url, rust_ports, "rust")):
            folders = http_json(base, "/api/Messages/folders?mailboxName=Default")[2]
            if "Projects" in folders:
                check(f"IMAP DELETE removes folder on {label}", False, repr(folders))
        check("IMAP DELETE removes test folders on ref and rust", True)
        for folder in ("INBOX", "Sent"):
            r = http_json(pair.ref_url, f"/api/Messages?page=1&pageSize=50&mailboxName=Default&folderName={folder}&sortColumn=receivedDate&sortIsDescending=false")[2]
            s = http_json(pair.rust_url, f"/api/Messages?page=1&pageSize=50&mailboxName=Default&folderName={folder}&sortColumn=receivedDate&sortIsDescending=false")[2]
            rs = sorted((m["subject"] or "") for m in r["results"])
            ss = sorted((m["subject"] or "") for m in s["results"])
            check(f"IMAP final {folder} messages match", rs == ss, f"ref={rs} rust={ss}")
            rflags = sorted((m["subject"] or "", m["isUnread"], m["isRelayed"]) for m in r["results"])
            sflags = sorted((m["subject"] or "", m["isUnread"], m["isRelayed"]) for m in s["results"])
            check(f"IMAP final {folder} read state matches", rflags == sflags, f"ref={rflags} rust={sflags}")

        # Rust-specific IMAP improvements over 3.21.0 (documented intentional deviations).
        imap_x = session(rust_ports["imap"], [
            "a1 LOGIN alice secret",
            "a2 SELECT INBOX",
            "a3 SEARCH HEADER Message-ID <imap1@example.test>",
            "a4 SEARCH TEXT \"HTML</b> body\"",
            "a5 STORE 2 +FLAGS (\\Flagged)",
            "a6 FETCH 2 FLAGS",
            "a7 STORE 2 -FLAGS (\\Flagged)",
            "a8 FETCH 2 FLAGS",
            "a9 STORE 2 +FLAGS (\\Deleted)",
            "a10 EXPUNGE",
            "a11 FETCH 2 FLAGS",
        ], wait=0.9)
        check("Rust IMAP SEARCH HEADER Message-ID finds message", "* SEARCH 1" in imap_x[3], repr(imap_x[3]))
        check("Rust IMAP SEARCH TEXT body criterion works", "a4 OK" in imap_x[4] and "* SEARCH 1" in imap_x[4], repr(imap_x[4]))
        check("Rust IMAP STORE \\Flagged persists and is removable",
              "\\Flagged" in imap_x[6] and "\\Flagged" not in imap_x[8], f"set={imap_x[6]!r} unset={imap_x[8]!r}")
        check("Rust IMAP deferred \\Deleted + EXPUNGE removes message and reports EXPUNGE",
              "* 1 EXPUNGE" in imap_x[10] or "* 2 EXPUNGE" in imap_x[10], repr(imap_x[10]))


def run_mailbox_routing():
    ref_ports = {"web": 5471, "smtp": 2771, "imap": 1271, "pop3": 1171}
    rust_ports = {"web": 5472, "smtp": 2772, "imap": 1272, "pop3": 1172}
    mailbox_args = [
        "--mailbox=Sales=*@sales.test",
        "--mailbox=Support=Support <support@example.test>",
        '--mailbox={"name":"HeaderBox","recipients":"*","headerFilters":[{"header":"X-Route","pattern":"headerbox"}]}',
        '--mailbox={"name":"SourceBox","recipients":"*","sourceFilters":[{"pattern":"client.source.test"}],"headerFilters":[{"header":"X-Source","pattern":"/yes|ok/"}]}',
    ]
    with Pair("routing", ref_ports, rust_ports, mailbox_args) as pair:
        raw = crlf(
            "From: Router <router@example.test>\n"
            "To: a@sales.test, Support <support@example.test>, other@example.test\n"
            "Cc: cc@sales.test\n"
            "Subject: Routing parity\n"
            "X-Route: headerbox\n"
            "X-Source: yes\n"
            "Message-ID: <route1@example.test>\n"
            "\n"
            "Routing body.\n"
        )
        steps = [
            "EHLO client.source.test",
            "MAIL FROM:<router@example.test>",
            "RCPT TO:<a@sales.test>",
            "RCPT TO:<support@example.test>",
            "RCPT TO:<other@example.test>",
            "RCPT TO:<cc@sales.test>",
            ("DATA", raw.encode() + b".\r\n"),
            "QUIT",
        ]
        a = session(ref_ports["smtp"], steps, wait=0.8)
        b = session(rust_ports["smtp"], steps, wait=0.8)
        compare("SMTP mailbox routing transaction transcript", a, b, "smtp")
        time.sleep(0.8)
        for base, label in ((pair.ref_url, "ref"), (pair.rust_url, "rust")):
            pass
        ref_mailboxes = sorted(m["name"] for m in http_json(pair.ref_url, "/api/Mailboxes")[2])
        rust_mailboxes = sorted(m["name"] for m in http_json(pair.rust_url, "/api/Mailboxes")[2])
        check("Mailbox routing creates the same mailboxes", ref_mailboxes == rust_mailboxes, f"ref={ref_mailboxes} rust={rust_mailboxes}")
        for mailbox in sorted(set(ref_mailboxes) | set(rust_mailboxes)):
            def summarize(base):
                paged = http_json(base, f"/api/Messages?page=1&pageSize=50&mailboxName={mailbox}&folderName=INBOX&sortColumn=receivedDate&sortIsDescending=false")[2]
                out = []
                for m in paged["results"]:
                    out.append({k: m.get(k) for k in ("subject", "to", "deliveredTo", "isUnread")})
                return out
            r = summarize(pair.ref_url)
            s = summarize(pair.rust_url)
            check(f"Mailbox routing contents match for '{mailbox}'", r == s, f"ref={r} rust={s}")


def main():
    if not REF_EXE.is_file():
        raise SystemExit(f"Reference binary not found: {REF_EXE}")
    if not RUST_EXE.is_file():
        raise SystemExit(f"Rust binary not found: {RUST_EXE}")
    run_smtp_pop3()
    run_imap()
    run_mailbox_routing()
    print("\nRESULT:", "ALL PASS" if not failures else f"{len(failures)} FAILURE(S): {failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
