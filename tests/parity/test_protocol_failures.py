#!/usr/bin/env python3
"""SMTP / IMAP / POP3 failure-path parity test against the .NET reference.

Compares exact protocol responses (normalizing only dynamic IMAP command
timings, POP3 UID UUIDs and the SMTP CRAM-MD5 challenge timestamp) for:

  * SMTP syntax/sequence errors, SIZE parameter handling (the reference
    advertises SIZE but ignores the declared value), BODY/unknown parameters,
    STARTTLS when TLS mode is None, bad-command counter closing, DATA size limit
    (552 + connection close)
  * IMAP unauthenticated commands, unknown commands and the 31-bad-command
    limit, SEARCH empty criteria / BADCHARSET / HEADER.FIELDS, FETCH data items
    and failure wording, STORE flag responses, COPY/SELECT/CLOSE errors,
    QUOTA/ACL command responses, APPEND parse-validation errors, APPEND
    TRYCREATE and non-existent-folder stall, APPEND literal success, and the
    reference's stalled-connection behaviour after unauthenticated APPEND
  * POP3 pre-auth errors, seeded LIST/UIDL/RETR/TOP/DELE/RSET flow, argument
    edge cases, unknown commands
  * authentication-required scenarios for SMTP AUTH PLAIN/LOGIN/CRAM-MD5/
    XOAUTH2 failure flows, IMAP LOGIN failures and POP3 USER/PASS failures

Usage:
    python tests/parity/test_protocol_failures.py
"""
import base64
import os
import re
import shutil
import socket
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


def recv_reply(sock, wait=0.6):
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


def session(port, steps, wait=0.6):
    """Runs protocol steps on a fresh TCP connection.

    Steps:
      str              send str + CRLF
      "RAW:<bytes>"    send raw bytes (including any CRLF already in the string)
      (line, payload)  send line + CRLF; if a continuation/354/334/250 response
                       arrives, send payload and read its response
    """
    s = socket.create_connection(("127.0.0.1", port), timeout=5)
    # Startup can briefly load bundled analyzers / WASI modules while both
    # reference and Rust processes have many established sessions. The greeting
    # is asynchronous, so don't classify a slow reference greeting as a protocol
    # mismatch after only 300ms.
    out = [recv_reply(s, 1.2)]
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
            elif st.startswith("RAW:"):
                s.sendall(st[4:].encode())
                r = recv_reply(s, wait)
                out.append(r)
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


def normalize(lines):
    int_extra = {"SPECIAL-USE", "MOVE", "UIDPLUS", "LITERAL+", "AUTH=PLAIN", "XOAUTH2", "OAUTHBEARER"}
    smtp_extra_caps = {"PIPELINING", "CHUNKING", "DSN", "ENHANCEDSTATUSCODES"}
    pop3_extra_caps = {"SASL PLAIN XOAUTH2", "PIPELINING", "EXPIRE NEVER", "IMPLEMENTATION smtp4dev"}
    out = []
    for x in lines:
        x = x.replace("\r\n", "\n")
        x = TIMING_RE.sub(r"\1 in T.TT seconds", x)
        x = UUID_RE.sub("<UUID>", x)

        def cram(m):
            try:
                dec = base64.b64decode(m.group(1))
                if b"@" in dec:
                    return "334 <CRAM-CHALLENGE>"
            except Exception:
                pass
            return m.group(0)

        x = re.sub(r"^334 ([A-Za-z0-9+/=]+)$", cram, x, flags=re.M)
        # Documented Rust protocol improvements (see tests/parity/README.md).
        x = re.sub(r"(?m)^(\d{3}) [245]\.\d+\.\d+ ", r"\1 ", x)
        x = "\n".join(
            line for line in x.split("\n")
            if not (line.startswith("250-") and line[4:].strip() in smtp_extra_caps)
        )
        x = re.sub(r"^(\+OK smtp4dev POP3 server ready) <[^>]+>$", r"\1", x, flags=re.M)
        x = x.replace("-ERR Message already deleted", "-ERR No such message")
        x = "\n".join(line for line in x.split("\n") if line.strip() not in pop3_extra_caps)
        x = re.sub(r"^(\* CAPABILITY )(.*)$",
                   lambda m: m.group(1) + " ".join(t for t in m.group(2).split() if t not in int_extra),
                   x, flags=re.M)
        x = re.sub(r"\\Sent|\\Archive|\\Drafts|\\Trash|\\Junk", "", x)
        # The reference omits the leading backslash on some system flags.
        x = x.replace("\\Seen", "Seen").replace("\\Deleted", "Deleted")
        # Documented Rust fix: removing \Seen persists; the reference responds
        # with an empty flag list to STORE -FLAGS but reverts to Seen on the next FETCH.
        x = x.replace("FLAGS (Seen)", "FLAGS ()")
        x = re.sub(r"\\Answered|\\Flagged|\\Draft", "", x)
        x = re.sub(r"\\\*", "", x)
        x = re.sub(r"\( +", "(", x)
        x = re.sub(r" +\)", ")", x)
        x = re.sub(r"^\* OK \[(?:APPENDUID|COPYUID)[^\]]*\] .*(?:\n|$)", "", x, flags=re.M)
        x = re.sub(r"^(\w+ OK) \[(?:APPENDUID|COPYUID)[^\]]*\] ", r"\1 ", x, flags=re.M)
        out.append(x)
    return out


def compare(name, a, b):
    na, nb = normalize(a), normalize(b)
    if na == nb:
        check(name, True)
        return
    diff = ""
    for i in range(max(len(na), len(nb))):
        x = na[i] if i < len(na) else "<missing>"
        y = nb[i] if i < len(nb) else "<missing>"
        if x != y:
            diff = f"step {i}: ref={x!r} rust={y!r}"
            break
    check(name, False, diff)


def seed_smtp(port, subject="Seed subject", body="hello seed"):
    raw = (
        "From: Seed <seed@example.com>\r\n"
        "To: bob@example.com\r\n"
        f"Subject: {subject}\r\n\r\n{body}\r\n"
    )
    out = session(
        port,
        [
            "EHLO seed.local",
            "MAIL FROM:<seed@example.com>",
            "RCPT TO:<bob@example.com>",
            ("DATA", raw.encode() + b".\r\n"),
            "QUIT",
        ],
        wait=0.5,
    )
    return out


class Pair:
    def __init__(self, label, ref_ports, rust_ports, extra_args):
        self.label = label
        self.ref_ports = ref_ports
        self.rust_ports = rust_ports
        self.extra_args = extra_args
        self.tmp_ref = Path(tempfile.gettempdir()) / f"proto-ref-{label}"
        self.tmp_rust = Path(tempfile.gettempdir()) / f"proto-rust-{label}"
        self.procs = []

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
        rp_proc = subprocess.Popen(ref_args, cwd=str(REF_CWD), env=ref_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        rust_proc = subprocess.Popen(rust_args, cwd=str(RUST_CWD), env=rust_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.procs = [rp_proc, rust_proc]
        check(f"{self.label}: reference server starts", wait_up(ref_url))
        check(f"{self.label}: Rust server starts", wait_up(rust_url))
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

    def both(self, steps, wait=0.6):
        return session(self.ref_ports["smtp"], steps, wait), session(self.rust_ports["smtp"], steps, wait)

    def both_proto(self, proto, steps, wait=0.6):
        return (
            session(self.ref_ports[proto], steps, wait),
            session(self.rust_ports[proto], steps, wait),
        )


def run_default():
    ref_ports = {"web": 5341, "smtp": 2641, "imap": 1241, "pop3": 1141}
    rust_ports = {"web": 5342, "smtp": 2642, "imap": 1242, "pop3": 1142}
    with Pair("default", ref_ports, rust_ports, []) as pair:
        # Seed one identical message on both servers.
        seed_smtp(ref_ports["smtp"])
        seed_smtp(rust_ports["smtp"])
        time.sleep(0.4)

        smtp_syntax = [
            "HELO", "EHLO", "NOOP extra", "RSET extra", "BOGUS", "",
            "MAIL FROM", "RCPT TO:<a@b>", "DATA", "STARTTLS", "QUIT extra",
        ]
        a, b = pair.both(smtp_syntax, 0.35)
        compare("SMTP syntax/sequence/unknown/STARTTLS errors", a, b)
        # Intentional Rust improvement: VRFY/EXPN/HELP are implemented instead of 500.
        rust_helpers = session(rust_ports["smtp"], ["VRFY foo", "EXPN foo", "HELP", "QUIT"], 0.35)
        check("Rust SMTP implements VRFY/EXPN/HELP",
              rust_helpers[1].startswith("252 ") and rust_helpers[2].startswith("502 ")
              and rust_helpers[3].startswith("214 ") and "HELO" in rust_helpers[3],
              repr(rust_helpers[1:4]))

        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> SIZE=x", "QUIT"], 0.35)
        compare("SMTP MAIL invalid SIZE ignored like reference", a, b)
        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> SIZE=0", "QUIT"], 0.35)
        compare("SMTP MAIL zero SIZE ignored like reference", a, b)
        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> SIZE=-5", "QUIT"], 0.35)
        compare("SMTP MAIL negative SIZE ignored like reference", a, b)
        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> SIZE", "QUIT"], 0.35)
        compare("SMTP MAIL SIZE without value ignored like reference", a, b)
        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> BODY=BAD", "QUIT"], 0.35)
        compare("SMTP MAIL invalid BODY parameter", a, b)
        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> BOGUS=1", "QUIT"], 0.35)
        compare("SMTP MAIL unknown parameter", a, b)
        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> AUTH=bad", "QUIT"], 0.35)
        compare("SMTP MAIL AUTH parameter accepted", a, b)
        a, b = pair.both(["HELO t", "MAIL FROM:<a@b> SMTPUTF8", "QUIT"], 0.35)
        compare("SMTP MAIL SMTPUTF8 parameter accepted", a, b)

        smtp_seq = [
            "HELO t", "MAIL FROM:<a@b>", "MAIL FROM:<a@b>", "RCPT TO:<c@d>", "RSET", "DATA",
            "MAIL FROM:<a@b>", "RCPT TO:<c@d", "RCPT TO:c@d", "RCPT TO:<>",
            "HELO twice", "QUIT",
        ]
        a, b = pair.both(smtp_seq, 0.35)
        compare("SMTP sequence errors and RCPT syntax", a, b)
        # Rust supports ESMTP RCPT parameters (DSN) and reports unsupported parameters explicitly.
        rust_rcpt_extra = session(rust_ports["smtp"], [
            "HELO t", "MAIL FROM:<a@b>", "RCPT TO:<c@d> extra", "QUIT",
        ], 0.35)
        check("Rust SMTP rejects unknown RCPT parameter with explicit 501",
              rust_rcpt_extra[3].startswith("501 ") and "Parameter EXTRA is not recognised" in rust_rcpt_extra[3],
              repr(rust_rcpt_extra[3]))

        smtp_data = [
            "HELO t", "MAIL FROM:<a@b>", "RCPT TO:<c@d>",
            ("DATA", b"Subject: x\r\n\r\nhello\r\n.\r\n"), "QUIT",
        ]
        a, b = pair.both(smtp_data, 0.35)
        compare("SMTP DATA delivery transcript", a, b)

        smtp_bad = ["HELO t"] + ["BOGUS"] * 13 + ["NOOP"]
        a, b = pair.both(smtp_bad, 0.35)
        compare("SMTP bad-command counter closes after 10", a, b)

        # IMAP unauthenticated and login syntax errors.
        imap_unauth = [
            "a NOOP", "a CAPABILITY", "a SELECT INBOX", "a FETCH 1 FLAGS", "a SEARCH ALL",
            "a STATUS INBOX (MESSAGES)", 'a LIST "" "*"', 'a LSUB "" "*"', "a CREATE X", "a DELETE X",
            "a RENAME INBOX X", "a SUBSCRIBE X", "a UNSUBSCRIBE X", "a CHECK", "a CLOSE", "a EXPUNGE",
            "a IDLE", "a LOGIN", "a LOGIN a", "a LOGIN a b c", 'a LOGIN "alice" "secret"',
            "a LOGIN alice secret", "a STARTTLS",
        ]
        a, b = pair.both_proto("imap", imap_unauth, 0.5)
        compare("IMAP unauthenticated command errors", a, b)
        # Intentional Rust improvement: AUTHENTICATE/PLAIN/XOAUTH2/OAUTHBEARER are supported.
        rust_imap_auth = session(rust_ports["imap"], [
            "a AUTHENTICATE BOGUS", "a AUTHENTICATE", "a LOGOUT",
        ], 0.4)
        check("Rust IMAP rejects unsupported/incomplete AUTHENTICATE explicitly",
              rust_imap_auth[1].startswith("a NO ") and rust_imap_auth[2].startswith("a NO "),
              repr(rust_imap_auth[1:3]))
        # Intentional Rust improvement: an IMAP STARTTLS error does not wedge the
        # connection (the reference stalls after any STARTTLS error response).
        rust_after_starttls = session(rust_ports["imap"], [
            "a LOGIN alice secret", "a STARTTLS", "a NOOP", "a LOGOUT",
        ], 0.5)
        check("Rust IMAP remains usable after STARTTLS error response",
              rust_after_starttls[2].startswith("a NO ") and rust_after_starttls[3].startswith("a OK NOOP")
              and "BYE" in rust_after_starttls[4],
              repr(rust_after_starttls[2:]))

        imap_unauth_append = ["a APPEND INBOX {3}", "RAW:abc\r\n", "a NOOP"]
        a, b = pair.both_proto("imap", imap_unauth_append, 0.5)
        compare("IMAP unauthenticated APPEND stalls like reference", a, b)

        imap_logins = ["x", "x BOGUS", "x LOGIN", "x LOGIN alice", "x LOGIN alice secret"]
        a, b = pair.both_proto("imap", imap_logins, 0.5)
        compare("IMAP login argument errors", a, b)

        # Authenticated session: SEARCH/FETCH/STORE errors.
        imap_work = [
            "a LOGIN alice secret", "a SELECT INBOX",
            "b SEARCH", "b SEARCH ALL", "b SEARCH CHARSET UTF-8 ALL", "b SEARCH CHARSET BOGUS ALL",
            "b SEARCH SEEN", "b SEARCH UNSEEN", 'b SEARCH FROM seed', 'b SEARCH SUBJECT "Seed"',
            'b SEARCH HEADER Subject ""',
            "b FETCH 1 FLAGS", "b FETCH 1 (FLAGS UID RFC822.SIZE)",
            "b FETCH 1 BODY[HEADER.FIELDS (SUBJECT)]", "b FETCH 1 BODY.PEEK[HEADER.FIELDS (SUBJECT)]",
            "b FETCH 1 BODY[HEADER.FIELDS (FROM TO)]", "b FETCH 1 BODY[HEADER]", "b FETCH 1 BODY[TEXT]",
            "b FETCH 1 RFC822", "b FETCH 1 RFC822.HEADER", "b FETCH 1 RFC822.TEXT",
            "b FETCH 1 BODY[]", "b FETCH 1 BODY[1]", "b FETCH 1 BODY[1.MIME]", "b FETCH 1 BODY[2]",
            "b FETCH 1 BOGUS", "b FETCH abc FLAGS", "b FETCH 999 FLAGS", "b UID FETCH 999 FLAGS",
            "b UID FETCH 1 (UID FLAGS)", "b UID FETCH x FLAGS",
            "b STORE 1 +FLAGS (\\Seen)", "b FETCH 1 FLAGS", "b STORE 1 -FLAGS (\\Seen)",
            "b FETCH 1 FLAGS", "b STORE 1 FLAGS (\\Seen)", "b STORE 999 +FLAGS (\\Seen)",
            "b STORE abc +FLAGS (\\Seen)", "b STORE 1 BOGUS (\\Seen)", "b STORE 1 +FLAGS BAD",
            "b SEARCH SEEN", "b FETCH 1 FLAGS",
            "b COPY 1 NoSuch", "b COPY 999 INBOX", "b COPY abc INBOX", "b COPY 1 Sent",
            "b SELECT Sent", "b FETCH 1 FLAGS", "b EXPUNGE", "b CLOSE", "b FETCH 1 FLAGS",
            "b STARTTLS",
        ]
        a, b = pair.both_proto("imap", imap_work, 0.5)
        compare("IMAP SEARCH/FETCH/STORE/COPY/SELECT errors and formats", a, b)

        imap_quota_acl = [
            "a LOGIN alice secret", 'GETQUOTA ""', "GETQUOTA", "GETQUOTAROOT INBOX", "NAMESPACE",
            "GETACL INBOX", "SETACL INBOX alice rw", "SETACL INBOX alice", "DELETEACL INBOX alice",
            "DELETEACL INBOX", "MYRIGHTS INBOX", "LISTRIGHTS INBOX alice", "LISTRIGHTS INBOX", "a NOOP",
        ]
        a, b = pair.both_proto("imap", imap_quota_acl, 0.5)
        compare("IMAP QUOTA and ACL command responses", a, b)

        append_cmds = [
            ("a APPEND", None), ("a APPEND INBOX", None), ("a APPEND INBOX (\\Seen)", None),
            ("a APPEND INBOX (BADFLAG)", None), ('a APPEND INBOX "01-Jan-2020 10:00:00 +0000"', None),
            ('a APPEND INBOX "bad-date"', None), ("a APPEND INBOX extra", None),
            ("a APPEND INBOX extra {5}", None), ("a APPEND INBOX {abc}", None),
            ('a APPEND INBOX "bad-date" {5}', None), ("a APPEND INBOX (BADFLAG) {5}", b"abcde\r\n"),
            ('a APPEND INBOX "01-Jan-2020 10:00:00 +0000" {5} extra', None),
            ("a APPEND INBOX {5} extra", None), ('a APPEND "INBOX" {5}', b"abcde\r\n"),
            ('a APPEND INBOX (\\Seen) "01-Jan-2020 10:00:00 +0000" {5}', b"abcde\r\n"),
            ("a APPEND NoSuch {5}", b"abcde\r\n"), ("a APPEND INBOX {0}", b"\r\n"),
        ]
        for idx, (cmd, payload) in enumerate(append_cmds):
            def one(port):
                return session(port, ["a LOGIN alice secret", (cmd, payload)], 0.6)
            a, b = one(ref_ports["imap"]), one(rust_ports["imap"])
            compare(f"IMAP APPEND variant {idx} ({cmd})", a, b)
        # Intentional Rust improvement: LITERAL+ non-synchronizing literals are supported
        # (the reference rejects `{5+}` with an internal-error BAD).
        rust_literal_plus = session(rust_ports["imap"], [
            "a LOGIN alice secret", "RAW:a APPEND Sent {5+}\r\nabcde\r\n",
        ], 1.0)
        check("Rust IMAP APPEND accepts LITERAL+ without continuation",
              len(rust_literal_plus) >= 3 and "APPEND completed" in rust_literal_plus[2],
              repr(rust_literal_plus))
        a, b = pair.both_proto("imap", ["a LOGIN alice secret", "a APPEND NoSuch {5}", "a NOOP"], 0.5)
        compare("IMAP APPEND TRYCREATE then connection stalls like reference", a, b)
        a, b = pair.both_proto("imap", ["a LOGIN alice secret", "a APPEND INBOX {5} extra", "a NOOP"], 0.5)
        compare("IMAP APPEND trailing-token BAD then stalls like reference", a, b)
        imap_bad = ["a BOGUS"] + ["a BOGUS"] * 31 + ["a NOOP"]
        a, b = pair.both_proto("imap", imap_bad, 0.4)
        compare("IMAP bad-command counter closes after 31", a, b)

        # POP3 default flows.
        pop_flow = [
            "USER alice", "PASS secret", "STAT", "LIST", "UIDL", "LIST 1", "UIDL 1", "RETR 1",
            "RETR 2", "UIDL 2", "LIST 2", "DELE 1",
            "STAT", "LIST", "UIDL", "RETR 1", "DELE 2", "RSET", "STAT", "LIST", "RETR 1", "NOOP", "QUIT",
        ]
        a, b = pair.both_proto("pop3", pop_flow, 0.35)
        compare("POP3 seeded LIST/UIDL/RETR/DELE flow before deletion", a[:14], b[:14])
        # Intentional Rust RFC-compliance improvement: message numbers stay fixed
        # for the whole session after DELE; the reference renumbers/hides the
        # remaining messages (old 2 becomes 1).
        check("Rust POP3 keeps stable message numbers after DELE",
              b[13].startswith("+OK 4 ")
              and b[14].startswith("+OK 4 messages:")
              and "\n1 " not in b[14] and "\n2 " in b[14]
              and b[15].startswith("+OK") and "\n1 " not in b[15]
              and b[16].startswith("-ERR"),
              f"stat={b[13]!r} list={b[14]!r} uidl={b[15]!r} retr1={b[16]!r}")
        # Intentional Rust improvement: RSET reliably restores all messages marked
        # with DELE and their original numbering/contents.
        check("Rust POP3 RSET restores deleted messages and original numbering",
              b[18].startswith("+OK Reset state") and b[19] == b[3] and b[20] == b[4]
              and b[21] == b[8] and b[22].startswith("+OK") and b[23].startswith("+OK Goodbye"),
              f"rset={b[18:24]!r}")
        pop_errors = [
            "USER", "PASS x", "STAT", "LIST", "UIDL", "RETR 1", "DELE 1", "NOOP",
            "CAPA", "STLS", "BOGUS", "QUIT",
        ]
        a, b = pair.both_proto("pop3", pop_errors, 0.35)
        compare("POP3 pre-auth and unknown command errors", a, b)
        # Rust requires authentication before RSET (RFC transaction state); the
        # reference accepts RSET in AUTHORIZATION state.
        rust_rset_preauth = session(rust_ports["pop3"], ["RSET", "QUIT"], 0.35)
        check("Rust POP3 RSET requires authentication (RFC transaction state)",
              rust_rset_preauth[1].startswith("-ERR Not authenticated"), repr(rust_rset_preauth[1]))
        # Intentional deviation from 3.21.0: Rust implements POP3 TOP (reference
        # advertises TOP in CAPA but returns -ERR Unknown command).
        rust_top_pre = session(rust_ports["pop3"], ["TOP 1 0", "QUIT"], 0.35)
        check(
            "Rust POP3 TOP requires authentication",
            rust_top_pre[1].startswith("-ERR Not authenticated"),
            repr(rust_top_pre[1]),
        )
        rust_top = session(rust_ports["pop3"], [
            "USER alice", "PASS secret", "TOP 1 5", "TOP 1 0", "TOP 0 0", "TOP 999 0",
            "TOP", "TOP 1", "TOP 1 abc", "TOP 1 -1", "TOP 1 0 extra", "QUIT",
        ], 0.35)
        check(
            "Rust POP3 TOP returns headers and requested body lines",
            rust_top[3].startswith("+OK") and "Subject: Seed subject" in rust_top[3] and "hello seed" in rust_top[3]
            and rust_top[4].startswith("+OK") and "Subject: Seed subject" in rust_top[4] and "hello seed" not in rust_top[4],
            f"top5={rust_top[3]!r} top0={rust_top[4]!r}",
        )
        check(
            "Rust POP3 TOP validation errors",
            rust_top[5].startswith("-ERR No such message")
            and rust_top[6].startswith("-ERR No such message")
            and rust_top[7].startswith("-ERR Invalid arguments")
            and rust_top[8].startswith("-ERR Invalid arguments")
            and rust_top[9].startswith("-ERR Invalid line count")
            and rust_top[10].startswith("-ERR Invalid line count")
            and rust_top[11].startswith("-ERR Invalid arguments"),
            repr(rust_top[5:12]),
        )
        pop_missing = [
            "USER alice", "PASS", "STAT extra", "LIST abc", "UIDL abc", "RETR", "RETR abc", "DELE",
            "DELE abc", "CAPA extra", "NOOP extra", "QUIT extra",
        ]
        a, b = pair.both_proto("pop3", pop_missing, 0.35)
        compare("POP3 missing arguments and extra tokens", a, b)
        pop_bad = ["BOGUS"] * 12 + ["NOOP"]
        a, b = pair.both_proto("pop3", pop_bad, 0.35)
        compare("POP3 repeated unknown commands remain open", a, b)


def run_auth():
    ref_ports = {"web": 5441, "smtp": 2741, "imap": 1341, "pop3": 1151}
    rust_ports = {"web": 5442, "smtp": 2742, "imap": 1342, "pop3": 1152}
    auth_args = ["--authenticationrequired", "--smtpallowanycredentials-", "--user=alice@example.com=secret"]
    with Pair("auth", ref_ports, rust_ports, auth_args) as pair:
        smtp_pre = ["EHLO t", "MAIL FROM:<a@b>", "RCPT TO:<c@d>", "DATA", "HELO x", "NOOP", "RSET", "QUIT"]
        a, b = pair.both(smtp_pre, 0.35)
        compare("SMTP authentication-required pre-AUTH errors", a, b)

        auth_cases = {
            "AUTH empty/unknown": ["EHLO t", "AUTH", "AUTH BOGUS", "AUTH PLAIN !!!!", "AUTH CRAM-MD5", "AUTH XOAUTH2", "QUIT"],
            "AUTH PLAIN no initial": ["EHLO t", "AUTH PLAIN", "RAW:\x00alice@example.com\x00secret\r\n".replace("\x00", "A"), "QUIT"],
            "AUTH PLAIN implicit ok": ["EHLO t", ("AUTH PLAIN " + base64.b64encode(b"\x00alice@example.com\x00secret").decode(), None), "QUIT"],
            "AUTH PLAIN wrong password": ["EHLO t", ("AUTH PLAIN " + base64.b64encode(b"\x00alice@example.com\x00wrong").decode(), None), "QUIT"],
            "AUTH PLAIN unknown user": ["EHLO t", ("AUTH PLAIN " + base64.b64encode(b"\x00nobody\x00secret").decode(), None), "QUIT"],
            "AUTH PLAIN bad base64": ["EHLO t", "AUTH PLAIN !!!!", "QUIT"],
            "AUTH PLAIN bad payload then NOOP": ["EHLO t", "AUTH PLAIN", "RAW:abc\r\n", "NOOP", "QUIT"],
            "AUTH PLAIN cancel star": ["EHLO t", "AUTH PLAIN", "RAW:*\r\n", "NOOP", "QUIT"],
            "AUTH LOGIN ok": ["EHLO t", "AUTH LOGIN", "RAW:YWxpY2VAZXhhbXBsZS5jb20=\r\n", "RAW:c2VjcmV0\r\n", "MAIL FROM:<a@b>", "QUIT"],
            "AUTH LOGIN wrong password": ["EHLO t", "AUTH LOGIN", "RAW:YWxpY2VAZXhhbXBsZS5jb20=\r\n", "RAW:d3Jvbmc=\r\n", "NOOP", "QUIT"],
            "AUTH LOGIN with initial": ["EHLO t", "AUTH LOGIN YWxpY2VAZXhhbXBsZS5jb20=", "RAW:c2VjcmV0\r\n", "QUIT"],
            "AUTH LOGIN bad base64": ["EHLO t", "AUTH LOGIN", "RAW:!!!\r\n", "NOOP", "QUIT"],
            "AUTH LOGIN cancel star": ["EHLO t", "AUTH LOGIN", "RAW:*\r\n", "NOOP", "QUIT"],
            "AUTH CRAM-MD5 bad payload": ["EHLO t", "AUTH CRAM-MD5", "RAW:!!!\r\n", "NOOP", "QUIT"],
            "AUTH CRAM-MD5 cancel star": ["EHLO t", "AUTH CRAM-MD5", "RAW:*\r\n", "NOOP", "QUIT"],
            "AUTH XOAUTH2 bad payload": ["EHLO t", "AUTH XOAUTH2", "RAW:!!!\r\n", "NOOP", "QUIT"],
            "AUTH XOAUTH2 cancel star": ["EHLO t", "AUTH XOAUTH2", "RAW:*\r\n", "NOOP", "QUIT"],
        }
        # Correct the AUTH PLAIN no initial script: send explicit base64 payload line.
        auth_cases["AUTH PLAIN no initial"] = [
            "EHLO t", "AUTH PLAIN", "RAW:" + base64.b64encode(b"\x00alice@example.com\x00secret").decode() + "\r\n", "QUIT"
        ]
        # For fresh-session auth flows we do not want session() to auto-send
        # payloads; use plain string/RAW steps, which still gives every wire line.
        for name, steps in auth_cases.items():
            a, b = pair.both(steps, 0.4)
            compare("SMTP " + name, a, b)

        def post_auth(port):
            steps = [
                "EHLO t",
                "AUTH PLAIN " + base64.b64encode(b"\x00alice@example.com\x00secret").decode(),
                "MAIL FROM:<a@b>", "RCPT TO:<c@d>",
                ("DATA", b"Subject: x\r\n\r\nhi\r\n.\r\n"), "QUIT",
            ]
            # The reference's SMTP host hook and async message persistence can
            # take longer under load after DATA; allow the 250/221 replies to
            # arrive separately instead of mistaking the next command's response
            # for the preceding DATA response.
            return session(port, steps, 1.2)
        compare("SMTP authenticated DATA delivery", post_auth(ref_ports["smtp"]), post_auth(rust_ports["smtp"]))

        imap_auth = [
            "a NOOP", "a LOGIN", "a LOGIN alice@example.com wrong", "a LOGIN nobody secret",
            "a LOGIN alice@example.com secret", "a NOOP", "a SELECT INBOX", "a LOGOUT",
        ]
        a, b = pair.both_proto("imap", imap_auth, 0.5)
        compare("IMAP LOGIN failures and success with authentication required", a, b)

        pop_auth = [
            "USER", "USER nobody", "PASS", "PASS secret", "USER alice@example.com", "PASS wrong",
            "PASS secret", "STAT", "QUIT",
        ]
        # Intentional Rust security fix: both username and password are validated
        # against configured users (the reference accepts 'PASS secret' after USER nobody).
        b = session(rust_ports["pop3"], pop_auth, 0.35)
        check("Rust POP3 validates username+password with authentication required",
              b[1].startswith("-ERR Missing username")
              and b[2].startswith("+OK user nobody accepted")
              and b[3].startswith("-ERR Authentication failed")
              and b[4].startswith("-ERR Authentication failed")
              and b[5].startswith("+OK user alice@example.com accepted")
              and b[6].startswith("-ERR Authentication failed")
              and b[7].startswith("+OK Authentication successful")
              and b[8].startswith("+OK "),
              repr(b))


def run_maxsize():
    ref_ports = {"web": 5541, "smtp": 2841, "imap": 1441, "pop3": 1161}
    rust_ports = {"web": 5542, "smtp": 2842, "imap": 1442, "pop3": 1162}
    with Pair("maxsize", ref_ports, rust_ports, ["--maxmessagesize=100"]) as pair:
        def maxflow(port, include_declared=False):
            s = socket.create_connection(("127.0.0.1", port), timeout=5)
            out = [recv_reply(s, 0.3)]
            lines = ["EHLO t"]
            if include_declared:
                lines.append("MAIL FROM:<a@b> SIZE=500")
            lines += ["MAIL FROM:<a@b> SIZE=x", "MAIL FROM:<a@b>", "RCPT TO:<c@d>", "DATA"]
            for line in lines:
                s.sendall((line + "\r\n").encode())
                out.append(recv_reply(s, 0.4))
            s.sendall(("x" * 120 + "\r\n.\r\n").encode())
            out.append(recv_reply(s, 0.8))
            try:
                s.sendall(b"QUIT\r\n")
                out.append(recv_reply(s, 0.4))
            except OSError:
                out.append("<CLOSED>")
            s.close()
            return out
        compare("SMTP max message size 552 response and connection close",
                maxflow(ref_ports["smtp"]), maxflow(rust_ports["smtp"]))
        # Intentional Rust improvement: declared MAIL SIZE is enforced early
        # (the reference advertises SIZE but ignores the declared size).
        ref_declared = maxflow(ref_ports["smtp"], include_declared=True)
        rust_declared = maxflow(rust_ports["smtp"], include_declared=True)
        check("Rust rejects oversized declared MAIL SIZE early with 552",
              rust_declared[2].startswith("552 ") and ref_declared[2].startswith("250 "),
              f"ref={ref_declared[2]!r} rust={rust_declared[2]!r}")


def main():
    if not REF_EXE.exists():
        print(f"Reference binary not found: {REF_EXE}")
        sys.exit(2)
    if not RUST_EXE.exists():
        print(f"Rust binary not found: {RUST_EXE}")
        sys.exit(2)
    run_default()
    run_auth()
    run_maxsize()
    print(f"RESULT: {'ALL PASS' if not failures else 'FAILURES: ' + ', '.join(failures)}")
    if failures:
        sys.exit(1)


if __name__ == "__main__":
    main()
