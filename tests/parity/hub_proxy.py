"""Minimal reverse proxy that rewrites Host, for notification hub fallback tests.

One request per upstream connection, so every request gets the rewritten Host.
Upgrades and event streams are piped until either side closes.
"""
import socket
import threading


class RewritingProxy:
    def __init__(self, upstream_port: int):
        self.upstream_port = upstream_port
        self.rewrite = True
        self.block_events = False
        self._live = set()  # client sockets of open WebSockets and event streams
        self.requests = []  # (method, target, status)
        self._lock = threading.Lock()
        self._listener = socket.socket()
        self._listener.bind(("127.0.0.1", 0))
        self._listener.listen(64)
        self.port = self._listener.getsockname()[1]
        self.base = f"http://127.0.0.1:{self.port}"
        threading.Thread(target=self._accept, daemon=True).start()

    def close(self):
        self._listener.close()

    def drop_live(self):
        """Cuts every open WebSocket and event stream."""
        with self._lock:
            live, self._live = self._live, set()
        for client in live:
            try:
                client.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def event_streams(self):
        """Statuses of the requests that asked for an event stream."""
        with self._lock:
            return [status for method, target, status in self.requests if method == "EVENTS"]

    def seen(self, method: str, prefix: str):
        with self._lock:
            return [r for r in self.requests if r[0] == method and r[1].startswith(prefix)]

    def _accept(self):
        while True:
            try:
                client, _ = self._listener.accept()
            except OSError:
                return
            threading.Thread(target=self._serve, args=(client,), daemon=True).start()

    def _serve(self, client):
        upstream = None
        try:
            data = b""
            while b"\r\n\r\n" not in data:
                chunk = client.recv(65536)
                if not chunk:
                    return
                data += chunk
            head, body = data.split(b"\r\n\r\n", 1)
            request_line, *headers = head.split(b"\r\n")
            method, target = request_line.decode("latin-1").split(" ")[:2]
            upgrade = any(h.lower().startswith(b"upgrade:") for h in headers)
            events = any(h.lower().startswith(b"accept:") and b"text/event-stream" in h for h in headers)
            if events and self.block_events:
                with self._lock:
                    self.requests.append(("EVENTS", target, 502))
                client.sendall(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                return
            if self.rewrite:
                headers = [f"Host: 127.0.0.1:{self.upstream_port}".encode() if h.lower().startswith(b"host:") else h
                           for h in headers]
            if not upgrade:
                headers = [h for h in headers if not h.lower().startswith(b"connection:")] + [b"Connection: close"]
            upstream = socket.create_connection(("127.0.0.1", self.upstream_port))
            upstream.sendall(b"\r\n".join([request_line, *headers]) + b"\r\n\r\n" + body)
            threading.Thread(target=self._pipe, args=(client, upstream), daemon=True).start()
            first = upstream.recv(65536)
            if not first:
                return
            status = int(first.split(b" ", 2)[1])
            with self._lock:
                self.requests.append(("EVENTS" if events else method, target, status))
                if events or upgrade:
                    self._live.add(client)
            client.sendall(first)
            self._pipe(upstream, client)
        except OSError:
            pass
        finally:
            for sock in (client, upstream):
                if sock is not None:
                    sock.close()

    @staticmethod
    def _pipe(source, sink):
        try:
            while True:
                chunk = source.recv(65536)
                if not chunk:
                    break
                sink.sendall(chunk)
        except OSError:
            pass
        try:
            sink.shutdown(socket.SHUT_WR)
        except OSError:
            pass
