#!/usr/bin/env python3
"""End-to-end checks of RestrictUsersToOwnMailbox on every channel (Rust binary only).

The restriction is checked on (web API, notifications hub, IMAP, POP3, settings
save) and off, where every user must keep full web access.
"""
from __future__ import annotations

import base64
import http.client
import imaplib
import json
import poplib
import re
import smtplib
import sys
import tempfile
import time
from email.message import EmailMessage
from pathlib import Path

import websocket

sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_harness import (  # noqa: E402
    RUST_CWD,
    RUST_EXE,
    check,
    clean_env,
    failures,
    free_port,
    launch_server,
    request,
    wait_until,
)

RS = "\x1e"
UNKNOWN_ID = "00000000-0000-0000-0000-000000000001"

# Operations a user restricted to one mailbox may call. Every other operation in
# the OpenAPI document must answer 403, so new routes stay closed by default.
ALLOWED = {
    ("GET", "/api/Version"),
    ("GET", "/api/ClientSettings"),
    ("GET", "/api/Server"),
    ("GET", "/api/Mailboxes"),
    ("GET", "/api/Messages"),
    ("GET", "/api/Messages/new"),
    ("GET", "/api/Messages/folders"),
    ("POST", "/api/Messages/markAllRead"),
    ("DELETE", "/api/Messages/*"),
    ("GET", "/api/Messages/{id}"),
    ("DELETE", "/api/Messages/{id}"),
    ("POST", "/api/Messages/{id}/markRead"),
    ("GET", "/api/Messages/{id}/analysis"),
    ("POST", "/api/Messages/{id}/analysis"),
    *(
        ("GET", f"/api/Messages/{{id}}/{leaf}")
        for leaf in (
            "raw", "source", "plaintext", "html", "download", "grammar",
            "html-compatibility", "html-validation",
            "part/{partid}/content", "part/{partid}/source", "part/{partid}/raw",
        )
    ),
}

USERS = [
    {"Username": "boss", "Password": "pw-boss", "DefaultMailbox": "Default", "IsAdmin": True},
    {"Username": "plain", "Password": "pw-plain", "DefaultMailbox": "Default"},
    {"Username": "shop", "Password": "pw-shop", "DefaultMailbox": "Shop"},
    {"Username": "other", "Password": "pw-other", "DefaultMailbox": "Other"},
    # A case duplicate must not lend "shop" its role or mailbox.
    {"Username": "SHOP", "Password": "pw-duplicate", "DefaultMailbox": "Other", "IsAdmin": True},
]


def auth(user: str, password: str | None = None) -> dict[str, str]:
    token = base64.b64encode(f"{user}:{password or 'pw-' + user}".encode()).decode()
    return {"Authorization": f"Basic {token}"}


class Server:
    def __init__(self, temp: Path, label: str, restrict: bool | None, extra_args=(), extra_env=None):
        data = temp / f"data-{label}"
        data.mkdir()
        options = {
            "WebAuthenticationRequired": True,
            "AuthenticationRequired": True,
            "SmtpAllowAnyCredentials": False,
            "DeliverMessagesToUsersDefaultMailbox": False,
            # Grammar routes are only checked for access here. The default checker prepares
            # its scanner on first use, which can outlast the request timeout.
            "GrammarChecker": "Harper",
            "Users": USERS,
            "Mailboxes": [
                {"Name": "Shop", "Recipients": "*@shop.test"},
                {"Name": "Other", "Recipients": "*@other.test"},
            ],
        }
        if restrict is not None:
            options["RestrictUsersToOwnMailbox"] = restrict
        (data / "appsettings.json").write_text(json.dumps({"ServerOptions": options}), encoding="utf-8")
        web, self.smtp, self.imap, self.pop3 = (free_port() for _ in range(4))
        args = [
            str(RUST_EXE), "--baseappdatapath", str(data), f"--urls=http://127.0.0.1:{web}",
            f"--smtpport={self.smtp}", f"--imapport={self.imap}", f"--pop3port={self.pop3}",
            *extra_args,
        ]
        env = clean_env(temp / f"appdata-{label}", extra_env)
        self.handle = launch_server(
            RUST_EXE, RUST_CWD, temp, label, args, env=env, port=web, ready_headers=auth("boss"),
        )
        self.web = web
        self.base = self.handle.base

    def call(self, user, path, method="GET", data=None, headers=None, password=None):
        all_headers = {**auth(user, password), **(headers or {})}
        status, _, body = request(self.base, path, method=method, data=data, headers=all_headers)
        return status, body

    def get_json(self, user, path):
        status, body = self.call(user, path)
        assert status == 200, f"{user} GET {path}: {status} {body[:200]!r}"
        return json.loads(body)

    def send(self, recipient: str, subject: str):
        message = EmailMessage()
        message["From"] = "sender@example.com"
        message["To"] = recipient
        message["Subject"] = subject
        message.set_content("hello")
        with smtplib.SMTP("127.0.0.1", self.smtp, timeout=15) as smtp:
            smtp.ehlo()
            smtp.login("boss", "pw-boss")
            smtp.send_message(message)

    def seed(self):
        """One message in each mailbox; returns their ids."""
        ids = {}
        for mailbox, recipient in (("Default", "a@default.test"), ("Shop", "a@shop.test"), ("Other", "a@other.test")):
            self.send(recipient, f"to {mailbox}")
            path = f"/api/Messages?mailboxName={mailbox}&pageSize=10"
            rows = wait_until(lambda: self.get_json("boss", path)["results"], description=f"mail in {mailbox}")
            ids[mailbox] = rows[0]["id"]
        return ids

    def operations(self):
        document = self.get_json("boss", "/api/v1/swagger.json")
        return [
            (method.upper(), path)
            for path, item in document["paths"].items()
            for method in item
        ]

    def stop(self):
        self.handle.stop()


def operation_status(server: Server, user: str, method: str, path: str) -> int:
    """Calls an operation with harmless arguments and returns its status."""
    url = path.replace("{id}", UNKNOWN_ID).replace("{partid}", "1")
    data, headers = None, {}
    if method in ("POST", "PUT"):
        data, headers = b"{}", {"Content-Type": "application/json"}
    if (method, path) == ("POST", "/api/Server"):
        data = b"not json"
    return server.call(user, url, method=method, data=data, headers=headers)[0]


class Hub:
    def __init__(self, server: Server, user: str):
        status, body = server.call(user, "/hubs/notifications/negotiate", method="POST", data=b"")
        assert status == 200, status
        token = json.loads(body)["connectionToken"]
        self.socket = websocket.create_connection(
            f"ws://127.0.0.1:{server.web}/hubs/notifications?id={token}", timeout=10
        )
        self.socket.send(json.dumps({"protocol": "json", "version": 1}) + RS)
        self.socket.recv()

    def events(self, seconds: float = 3.0):
        received, deadline = [], time.time() + seconds
        self.socket.settimeout(0.25)
        while time.time() < deadline:
            try:
                frames = self.socket.recv()
            except websocket.WebSocketTimeoutException:
                continue
            for frame in filter(None, frames.split(RS)):
                value = json.loads(frame)
                if value.get("type") == 1:
                    received.append((value["target"], value.get("arguments", [])))
        return received

    def close(self):
        self.socket.close()


class EventStreamHub:
    """The same conversation over Server-Sent Events."""

    def __init__(self, server: Server, user: str):
        status, body = server.call(user, "/hubs/notifications/negotiate", method="POST", data=b"")
        assert status == 200, status
        self.path = f"/hubs/notifications?id={json.loads(body)['connectionToken']}"
        self.connection = http.client.HTTPConnection("127.0.0.1", server.web, timeout=10)
        # Like a browser's EventSource: the ticket is the only credential.
        self.connection.request("GET", self.path, headers={"Accept": "text/event-stream"})
        sock = self.connection.sock
        self.stream = self.connection.getresponse()
        assert self.stream.status == 200, self.stream.status
        self.socket = sock
        status = request(server.base, self.path, method="POST", data=('{"protocol":"json","version":1}' + RS).encode())[0]
        assert status == 200, status

    def events(self, seconds: float = 3.0):
        received, deadline, buffered = [], time.time() + seconds, b""
        while (remaining := deadline - time.time()) > 0:
            self.socket.settimeout(remaining)
            try:
                chunk = self.stream.read1(65536)
            except TimeoutError:
                break
            if not chunk:
                break
            *lines, buffered = (buffered + chunk).split(b"\n")
            for line in lines:
                if not line.startswith(b"data: "):
                    continue
                for frame in filter(None, line[6:].decode().rstrip("\r").split(RS)):
                    value = json.loads(frame)
                    if value.get("type") == 1:
                        received.append((value["target"], value.get("arguments", [])))
        return received

    def close(self):
        self.connection.close()


def mailboxes_in(events):
    names = set()
    for target, args in events:
        if target in ("messageschanged", "folderschanged"):
            names.add(args[0])
        elif target == "messageanalysischanged":
            names.add(args[0]["mailbox"])
    return names


def hub_events(server: Server, transport=Hub):
    shop, boss = transport(server, "shop"), transport(server, "boss")
    try:
        for recipient in ("b@default.test", "b@shop.test", "b@other.test"):
            server.send(recipient, "live")
        return shop.events(), boss.events(1.0)
    finally:
        shop.close()
        boss.close()


def imap_subjects(server: Server, user: str) -> set[str]:
    client = imaplib.IMAP4("127.0.0.1", server.imap, timeout=15)
    try:
        client.login(user, "pw-" + user)
        client.select("INBOX")
        _, data = client.search(None, "ALL")
        subjects = set()
        for number in data[0].split():
            _, parts = client.fetch(number, "(BODY.PEEK[HEADER])")
            subjects.add(re.search(rb"Subject: ([^\r\n]+)", parts[0][1]).group(1).decode())
        return subjects
    finally:
        client.logout()


def check_mail_protocols(server: Server, label: str):
    """IMAP and POP3 have no admin view, with or without the restriction."""
    for user, mailbox in (("shop", "Shop"), ("boss", "Default")):
        subjects = imap_subjects(server, user)
        check(f"[{label}] IMAP {user} reads only {mailbox}", f"to {mailbox}" in subjects and len({s for s in subjects if s.startswith("to ")}) == 1, str(subjects))
    client = poplib.POP3("127.0.0.1", server.pop3, timeout=15)
    try:
        client.user("shop")
        client.pass_("pw-shop")
        before = client.stat()
        try:
            client.user("other")
            switched = True
        except poplib.error_proto:
            switched = False
        check(f"[{label}] POP3 rejects USER after login", not switched)
        check(f"[{label}] POP3 mailbox is unchanged after the rejected USER", client.stat() == before)
    finally:
        client.quit()


def mail_logins(server: Server, user: str, password: str) -> tuple[bool, bool]:
    """Whether IMAP and POP3 accept the password."""
    imap = imaplib.IMAP4("127.0.0.1", server.imap, timeout=15)
    try:
        imap.login(user, password)
        imap_ok = True
    except imaplib.IMAP4.error:
        imap_ok = False
    finally:
        imap.shutdown()
    pop = poplib.POP3("127.0.0.1", server.pop3, timeout=15)
    try:
        pop.user(user)
        pop.pass_(password)
        pop_ok = True
    except poplib.error_proto:
        pop_ok = False
    finally:
        pop.close()
    return imap_ok, pop_ok


def check_recipient_visibility(server: Server):
    """Unchanged: a mailbox's copy lists every recipient of the message, Bcc ones included."""
    with smtplib.SMTP("127.0.0.1", server.smtp, timeout=15) as smtp:
        smtp.ehlo()
        smtp.login("boss", "pw-boss")
        smtp.sendmail("sender@example.com", ["a@shop.test", "hidden@other.test"], "Subject: bcc\r\nTo: a@shop.test\r\n\r\nhello\r\n")

    def copy():
        return [r for r in server.get_json("shop", "/api/Messages")["results"] if r["subject"] == "bcc"]

    rows = wait_until(copy, description="Bcc mail in Shop")
    check("a restricted user's copy still lists Bcc recipients", "hidden@other.test" in str(rows[0]["to"]), str(rows[0]["to"]))


def check_restricted(server: Server):
    ids = server.seed()
    operations = server.operations()
    check("OpenAPI lists every operation", len(operations) >= 37, str(len(operations)))

    for method, path in operations:
        status = operation_status(server, "shop", method, path)
        allowed = (method, path) in ALLOWED
        check(f"restricted user: {method} {path} is {'open' if allowed else 'forbidden'}", (status != 403) == allowed, str(status))
    for method, path in operations:
        # Sending without a relay server answers 500; only 403 matters here.
        status = operation_status(server, "boss", method, path)
        check(f"admin: {method} {path} is not forbidden", status != 403, str(status))
    check("user of the Default mailbox is not an admin", server.call("plain", "/api/Sessions")[0] == 403)

    # Recreate what the sweeps above deleted.
    ids = server.seed()

    for path in ("/api/Messages", "/api/Messages/new", "/api/Messages?MAILBOXNAME="):
        body = server.get_json("shop", path)
        rows = body["results"] if isinstance(body, dict) else body
        check(f"restricted user: {path} returns their own mailbox", rows and all("@shop.test" in str(r["to"]) for r in rows), str(rows)[:200])
    for query in (
        "mailboxName=Other", "mailboxName=Default", "mailboxName=shop",
        "mailboxName=Shop&MailboxName=Other", "mailbox%4Eame=Other",
    ):
        for method, path in (
            ("GET", "/api/Messages"), ("GET", "/api/Messages/new"), ("GET", "/api/Messages/folders"),
            ("POST", "/api/Messages/markAllRead"), ("DELETE", "/api/Messages/*"),
        ):
            status, _ = server.call("shop", f"{path}?{query}", method=method)
            check(f"restricted user: {method} {path}?{query} is forbidden", status == 403, str(status))

    for method, path in sorted(ALLOWED):
        if "{id}" not in path:
            continue
        url = path.replace("{id}", ids["Other"]).replace("{partid}", "1")
        status, body = server.call("shop", url, method=method)
        missing = server.call("shop", path.replace("{id}", UNKNOWN_ID).replace("{partid}", "1"), method=method)
        same = body.replace(ids["Other"].encode(), UNKNOWN_ID.encode()) == missing[1]
        check(f"restricted user: {method} {path} of another mailbox looks missing", status == 404 and missing[0] == 404 and same, f"{status} {missing[0]}")
    other = server.get_json("boss", "/api/Messages?mailboxName=Other")["results"]
    check("another mailbox's message survived and stayed unread", any(r["id"] == ids["Other"] and r["isUnread"] for r in other))

    for method, path in sorted(ALLOWED):
        if method != "GET" or "{id}" not in path or "part/" in path:
            continue
        status, body = server.call("shop", path.replace("{id}", ids["Shop"]))
        # A text-only message has no HTML body.
        expected = (200, 404) if path.endswith("/html") else (200,)
        check(f"restricted user: {path} of their own message works", status in expected, f"{status} {body[:100]!r}")

    mailboxes = server.get_json("shop", "/api/Mailboxes")
    check("restricted user lists only their mailbox", [m["name"] for m in mailboxes] == ["Shop"], str(mailboxes))
    view = server.get_json("shop", "/api/Server")
    check(
        "restricted user's server view has no users, mailboxes or relay settings",
        view["users"] == [] and view["mailboxes"] == [] and not view["relaySmtpServer"] and not view["relayLogin"]
        and view["currentUserIsAdmin"] is False and view["currentUserDefaultMailboxName"] == "Shop"
        and "pw-" not in json.dumps(view),
        json.dumps(view)[:300],
    )

    status, _ = server.call("SHOP", "/api/Server", password="pw-duplicate")
    check("password of a case-duplicate user is refused", status == 401, str(status))

    shop_events, boss_events = hub_events(server)
    check("hub: restricted user hears only about their mailbox", mailboxes_in(shop_events) == {"Shop"}, str(shop_events)[:300])
    check("hub: restricted user gets no session events", not any("session" in t for t, _ in shop_events), str(shop_events)[:300])
    check("hub: admin hears about every mailbox", mailboxes_in(boss_events) >= {"Default", "Shop", "Other"}, str(boss_events)[:300])
    check("hub: admin gets session events", any("session" in t for t, _ in boss_events))

    shop_events, boss_events = hub_events(server, EventStreamHub)
    check("event stream: restricted user hears only about their mailbox", mailboxes_in(shop_events) == {"Shop"}, str(shop_events)[:300])
    check("event stream: restricted user gets no session events", not any("session" in t for t, _ in shop_events), str(shop_events)[:300])
    check("event stream: admin hears about every mailbox", mailboxes_in(boss_events) >= {"Default", "Shop", "Other"}, str(boss_events)[:300])
    check("event stream: admin gets session events", any("session" in t for t, _ in boss_events))

    check_mail_protocols(server, "restriction on")
    logins = mail_logins(server, "SHOP", "pw-duplicate")
    check("IMAP and POP3 refuse the password of a case-duplicate user", logins == (False, False), str(logins))
    check_recipient_visibility(server)

    # Saving settings.
    settings = server.get_json("boss", "/api/Server")

    def save(value):
        return server.call("boss", "/api/Server", method="POST", data=json.dumps(value).encode(), headers={"Content-Type": "application/json"})

    status, body = save({**settings, "users": [{**u, "isAdmin": False} for u in settings["users"]]})
    check("saving without any admin is rejected", status == 400 and b"IsAdmin" in body, f"{status} {body!r}")
    omitted = {k: v for k, v in settings.items() if k != "restrictUsersToOwnMailbox"}
    status, body = save(omitted)
    check("saving without the field keeps the restriction", status == 200 and server.call("shop", "/api/Sessions")[0] == 403, f"{status} {body!r}")

    connected = Hub(server, "shop")
    try:
        status, body = save({**server.get_json("boss", "/api/Server"), "restrictUsersToOwnMailbox": False})
        check("admin can turn the restriction off", status == 200, f"{status} {body!r}")
        check("turning it off applies to the next request", server.call("shop", "/api/Sessions")[0] == 200)
        server.send("c@other.test", "after")
        check("turning it off applies to open hub connections", "Other" in mailboxes_in(connected.events()))
    finally:
        connected.close()


def check_unrestricted(server: Server):
    label = "restriction off"
    ids = server.seed()
    for method, path in server.operations():
        for user in ("shop", "plain"):
            status = operation_status(server, user, method, path)
            check(f"[{label}] {user}: {method} {path} is not forbidden", status != 403, str(status))
    ids = server.seed()
    for mailbox in ids:
        rows = server.get_json("shop", f"/api/Messages?mailboxName={mailbox}")["results"]
        check(f"[{label}] shop reads the {mailbox} mailbox", any(r["id"] == ids[mailbox] for r in rows))
        check(f"[{label}] shop opens a message in {mailbox}", server.call("shop", f"/api/Messages/{ids[mailbox]}")[0] == 200)
    default_rows = server.get_json("shop", "/api/Messages")["results"]
    check(f"[{label}] no mailboxName still means Default", any(r["id"] == ids["Default"] for r in default_rows))
    names = {m["name"] for m in server.get_json("shop", "/api/Mailboxes")}
    check(f"[{label}] shop lists every mailbox", names == {"Default", "Shop", "Other"}, str(names))
    view = server.get_json("shop", "/api/Server")
    check(f"[{label}] shop sees the settings", len(view["users"]) == len(USERS) and view["currentUserIsAdmin"] is True and view["restrictUsersToOwnMailbox"] is False)
    status, _ = server.call("SHOP", "/api/Server", password="pw-duplicate")
    check(f"[{label}] a case-duplicate user still logs in", status == 200, str(status))
    shop_events, _ = hub_events(server)
    check(f"[{label}] shop hears about every mailbox", mailboxes_in(shop_events) >= {"Default", "Shop", "Other"}, str(shop_events)[:300])
    check(f"[{label}] shop gets session events", any("session" in t for t, _ in shop_events))
    check_mail_protocols(server, label)
    logins = mail_logins(server, "SHOP", "pw-duplicate")
    check(f"[{label}] IMAP and POP3 still accept a case-duplicate user's password", logins == (True, True), str(logins))


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="smtp4dev-restrict-", ignore_cleanup_errors=True) as temp_name:
        temp = Path(temp_name)
        for label, restrict, scenario in (("on", True, check_restricted), ("default", None, check_unrestricted)):
            server = Server(temp, label, restrict)
            try:
                scenario(server)
            finally:
                server.stop()
        for label, args, env in (
            ("cli", ["--restrictuserstoownmailbox"], None),
            ("env", [], {"ServerOptions__RestrictUsersToOwnMailbox": "true"}),
        ):
            server = Server(temp, label, None, extra_args=args, extra_env=env)
            try:
                check(f"{label} option turns the restriction on", server.call("shop", "/api/Sessions")[0] == 403)
                locked = server.get_json("boss", "/api/Server")["lockedSettings"]
                check(f"{label} option is locked in the settings UI", "restrictUsersToOwnMailbox" in locked, str(locked))
            finally:
                server.stop()

    print("\nRESULT:", "ALL PASS" if not failures else f"{len(failures)} FAILURE(S): {failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
