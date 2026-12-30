"""Strict one-use refresh grants, two real serve processes and a cold restart."""
import contextlib
import http.server
import json
import os
from pathlib import Path
import queue
import secrets
import subprocess
import sys
import tempfile
import threading
from urllib.parse import parse_qs

# Identical initial grant and client ID across services exercise endpoint isolation.
seed = secrets.token_hex(24)
old = secrets.token_hex(24)
marker = secrets.token_hex(24)
private = [seed, old, marker]
hold = threading.Event()
release = threading.Event()
race = threading.Barrier(2, timeout=6)
violations = []


class Service:
    def __init__(self):
        self.access = old
        self.refresh = seed
        self.attempts = 0
        self.rejected = 0
        self.expired = False
        self.action = None
        self.lock = threading.Lock()


services = {name: Service() for name in "ab"}


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, status, data=None):
        raw = json.dumps(data).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        try:
            self.wfile.write(raw)
        except OSError:
            pass

    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        _, name, path = self.path.split("/")
        service = services[name]
        auth = self.headers.get("Authorization")
        if path == "token":
            form = parse_qs(data.decode())
            with service.lock:
                service.attempts += 1
                if auth or form != {"client_id": ["public"], "grant_type": ["refresh_token"],
                                    "refresh_token": [service.refresh]}:
                    violations.append("wrong grant")
                    return self.answer(400, {"error": marker})
                action, service.action = service.action, None
            if action == "wait":
                hold.set()
                release.wait(10)
                return self.answer(503, {"error": marker})
            if action == "fail":
                return self.answer(503, {"error": marker})
            with service.lock:
                service.access, service.refresh = secrets.token_hex(24), secrets.token_hex(24)
                private.extend([service.access, service.refresh])
                service.expired = False
                return self.answer(200, {"access_token": service.access, "refresh_token": service.refresh})
        msg = json.loads(data)
        method = msg["method"]
        if method == "notifications/cancelled":
            return self.answer(202)
        if auth != "Bearer " + service.access or service.expired:
            service.rejected += 1
            if name == "a" and auth == "Bearer " + old and method == "resources/read":
                race.wait()
            return self.answer(401)
        if method == "notifications/initialized":
            return self.answer(202)
        if method == "initialize":
            result = {"protocolVersion": "2025-06-18", "capabilities": {"resources": {}},
                      "serverInfo": {"name": name, "version": "1"}}
        elif method == "resources/list":
            result = {"resources": [{"uri": f"test://{name}/item", "name": name}]}
        else:
            assert method == "resources/read" and msg["params"]["uri"] == f"test://{name}/item"
            result = {"contents": [{"uri": msg["params"]["uri"], "text": name}]}
        self.answer(200, {"jsonrpc": "2.0", "id": msg["id"], "result": result})


def sanitized(data):
    if any(secret in data for secret in private):
        raise RuntimeError("credential disclosed")


class Client:
    def __init__(self):
        self.proc = stack.enter_context(subprocess.Popen(base + ["serve", "--client", "codex"],
            env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True))
        stack.callback(self.proc.kill)
        self.lines = queue.Queue()
        threading.Thread(target=self.drain, daemon=True).start()
        self.send(1, "initialize", capabilities={}, protocolVersion="2025-06-18")
        assert "result" in self.receive(1)
        self.send(None, "notifications/initialized")
        self.send(2, "resources/list")
        self.uris = {i["name"]: i["uri"] for i in self.receive(2)["result"]["resources"]}
        assert set(self.uris) == set(services)

    def drain(self):
        for row in self.proc.stdout:
            self.lines.put(row)

    def send(self, seq, method, **params):
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if seq is not None:
            msg["id"] = seq
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()

    def receive(self, seq):
        while True:
            line = self.lines.get(timeout=8)
            sanitized(line)
            reply = json.loads(line)
            if reply["id"] == seq:
                return reply

    def read(self, seq, name):
        self.send(seq, "resources/read", uri=self.uris[name])
        assert self.receive(seq)["result"]["contents"][0]["text"] == name

    def close(self):
        self.proc.stdin.close()
        assert self.proc.wait(timeout=5) == 0
        sanitized(self.proc.stderr.read())


with contextlib.ExitStack() as stack:
    home = stack.enter_context(tempfile.TemporaryDirectory(prefix="orca-magpie-parity-"))
    env = {"HOME": home, "MAGPIE_RUST_UPSTREAM_PROXY": "off", "ACCESS": old, "REFRESH": seed}
    base = [sys.argv[1], "--home", home, "mcp"]
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    stack.callback(server.server_close)
    stack.callback(server.shutdown)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def run(*args):
        cmd = subprocess.run(base + list(args), env=env, capture_output=True, text=True, timeout=10)
        sanitized(cmd.stdout + cmd.stderr)
        assert cmd.returncode == 0
        return cmd.stdout

    for name in services:
        root = f"http://127.0.0.1:{server.server_port}/{name}"
        run("add", name, "--url", root + "/mcp", "--oauth-token-env", "ACCESS",
            "--oauth-refresh-env", "REFRESH", "--oauth-token-url", root + "/token",
            "--oauth-client-id", "public")
    a, b = services.values()
    x, y = Client(), Client()
    assert x.proc.pid != y.proc.pid
    a.expired = True
    for client in (x, y):
        client.send(3, "resources/read", uri=client.uris["a"])
    for client in (x, y):
        assert client.receive(3)["result"]["contents"][0]["text"] == "a"
    assert (a.rejected, a.attempts, b.attempts) == (2, 1, 0)
    x.close()
    y.close()

    x, y = Client(), Client()
    x.read(4, "a")
    assert a.rejected == 2 and a.attempts == 1
    a.expired, a.action = True, "wait"
    x.send(5, "resources/read", uri=x.uris["a"])
    assert hold.wait(5)
    # Neither another service nor a registry writer should wait for the network.
    b.expired = True
    y.read(6, "b")
    run("add", "other", "--url", root + "/unused", "--client", "claude")
    registry = next(Path(home).rglob("mcp.json"))
    snapshot = registry.read_bytes()
    x.send(None, "notifications/cancelled", requestId=5)
    try:
        y.read(7, "a")
    finally:
        release.set()
    assert a.attempts == 3 and b.attempts == 1
    x.read(10, "a")  # Adopt the other process grant before expiring it again.
    a.action, a.expired = "fail", True
    y.send(8, "resources/read", uri=y.uris["a"])
    assert "error" in y.receive(8)
    x.read(9, "a")
    assert a.attempts == 5 and b.attempts == 1
    x.close()
    y.close()
    assert registry.read_bytes() == snapshot
    sanitized(registry.read_text())
    cache = list(registry.parent.glob("mcp-oauth-*.json"))
    assert len(cache) == 2
    for file in cache:
        assert file.is_file() and not file.is_symlink()
        if os.name == "posix":
            assert file.stat().st_mode & 0o777 == 0o600
    # Another account using the same registered service and env variable
    # names must not adopt the previous account's access or refresh tokens.
    previous = env.copy()
    env["ACCESS"], env["REFRESH"] = secrets.token_hex(24), secrets.token_hex(24)
    private.extend([env["ACCESS"], env["REFRESH"]])
    for service in services.values():
        service.access, service.refresh = env["ACCESS"], env["REFRESH"]
        service.expired = True
    account = Client()
    account.read(11, "a")
    account.read(12, "b")
    account.close()
    assert (a.attempts, b.attempts) == (6, 2)
    assert len(list(registry.parent.glob("mcp-oauth-*.json"))) == 4
    env = previous
    # Reject public files before sending any request.
    if os.name == "posix":
        for file in cache:
            file.chmod(0o644)
        before = (a.attempts, b.attempts)
        result = json.loads(run("doctor", "--probe", "--json"))
        assert sum(row["state"] == "error" for row in result if row["name"] in ("a", "b")) == 2
        assert (a.attempts, b.attempts) == before
    assert not violations
    print("processes=2 concurrent_401=2 grants=1 reads=2 restart=ok cancellation=ok failure_retry=ok isolation=ok")
