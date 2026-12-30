"""Exercise a persistent HTTP+SSE connection using synthetic, service-specific grants."""
import contextlib
import http.server
import json
import os
import queue
import secrets
import subprocess
import sys
import tempfile
import threading
from urllib.parse import parse_qs, urlencode, urlsplit

channels = {}
counts = dict.fromkeys("ab", 0)
connections = counts.copy()
violations = []
started = threading.Event()
cancelled = threading.Event()
barrier = threading.Barrier(2, timeout=5)
tokens = {(n, k): secrets.token_hex(16) for n in "ab" for k in ("old", "new", "ref", "first")}
origin = ""


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, status, body=b"", location=None):
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        if location:
            self.send_header("Location", location)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        name = self.path.split("/")[-1]
        assert self.headers["Accept"] == "text/event-stream"
        if name == "redirect":
            return self.answer(307, location=trap)
        if name == "bad":
            endpoint = trap
        else:
            if name == "b" and not counts[name]:
                return self.answer(401)
            if self.headers.get("Authorization") != "Bearer " + tokens[name, "new" if counts[name] else "old"]:
                violations.append("get")
                return self.answer(403)
            connections[name] += 1
            endpoint = f"/messages/{name}?session={connections[name]}"
        events = queue.Queue()
        channels[endpoint] = events
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        self.wfile.write(f": ready\r\n\r\nevent: endpoint\r\ndata: {endpoint}\r\n\r\n".encode())
        try:
            while True:
                try:
                    data = events.get(timeout=0.2)
                    if data is None:
                        self.close_connection = True
                        return
                    self.wfile.write(f"event: message\ndata: {json.dumps(data)}\n\n".encode())
                except queue.Empty:
                    self.wfile.write(b": alive\n\n")
                self.wfile.flush()
        except OSError:
            pass

    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        name = urlsplit(self.path).path.split("/")[-1]
        if self.path.startswith("/token/"):
            form = parse_qs(raw.decode())
            if self.headers.get("Authorization") or form != {
                "client_id": [name], "grant_type": ["refresh_token"],
                "refresh_token": [tokens[name, "ref"]]
            }:
                violations.append("grant")
                return self.answer(403)
            counts[name] += 1
            return self.answer(200, json.dumps({"access_token": tokens[name, "new"]}).encode())
        msg = json.loads(raw)
        method = msg["method"]
        auth = self.headers.get("Authorization")
        if auth == "Bearer " + tokens[name, "old"]:
            if method == "resources/read" and name == "a":
                barrier.wait()
                return self.answer(401)
        elif auth != "Bearer " + tokens[name, "new"]:
            violations.append("post")
            return self.answer(403)
        events = channels[self.path]
        if method == "initialize":
            result = {"protocolVersion": "2025-06-18", "capabilities": {"resources": {}},
                      "serverInfo": {"name": name, "version": "1"}}
        elif method == "resources/list":
            result = {"resources": [{"uri": f"test://{name}/item", "name": name}]}
        elif method == "resources/read":
            uri = msg["params"]["uri"]
            assert uri == f"test://{name}/item"
            if msg["params"].get("_meta", {}).get("hold"):
                started.set()
                return self.answer(202)
            result = {"contents": [{"uri": uri, "text": name}]}
        elif method == "notifications/cancelled":
            cancelled.set()
            events.put(None)
            return self.answer(202)
        else:
            assert method == "notifications/initialized"
            return self.answer(202)
        events.put({"jsonrpc": "2.0", "id": msg["id"], "result": result})
        self.answer(202)


class Sink(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        violations.append("cross-origin")
        self.send_error(403)

    do_POST = do_GET


def listener(cls):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), cls)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.server_close)
    stack.callback(server.shutdown)
    return f"http://127.0.0.1:{server.server_port}"


with contextlib.ExitStack() as stack:
    home = stack.enter_context(tempfile.TemporaryDirectory(prefix="orca-magpie-parity-"))
    origin = listener(Handler)
    trap = listener(Sink)
    env = {"HOME": home, "MAGPIE_RUST_UPSTREAM_PROXY": "off"}
    base = [sys.argv[1], "--home", home, "mcp"]

    def check(output):
        assert all(token not in output for token in tokens.values())

    def run(*args):
        child = subprocess.run(base + list(args), env=env, capture_output=True, text=True, timeout=10)
        check(child.stdout + child.stderr)
        assert child.returncode == 0
        return child.stdout

    for name in "ab":
        env["ACCESS_" + name] = tokens[name, "old"]
        env["REF_" + name] = tokens[name, "ref"]
        run("add", name, "--url", origin + "/sse/" + name, "--sse",
            "--oauth-token-env", "ACCESS_" + name, "--oauth-refresh-env", "REF_" + name,
            "--oauth-token-url", origin + "/token/" + name, "--oauth-client-id", name)
    for name in ("bad", "redirect"):
        run("add", name, "--url", origin + "/" + name, "--sse", "--bearer-env", "ACCESS_a")
        assert json.loads(run("doctor", "--probe", name, "--json"))[0]["state"] == "error"
        run("remove", name)
    p = stack.enter_context(subprocess.Popen(base + ["serve", "--client", "codex"], env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True))
    stack.callback(p.kill)
    rows = queue.Queue()
    threading.Thread(target=lambda: [rows.put(x) for x in p.stdout], daemon=True).start()

    def send(i, method, **params):
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if i is not None:
            msg["id"] = i
        p.stdin.write(json.dumps(msg) + "\n")
        p.stdin.flush()

    def receive():
        line = rows.get(timeout=10)
        check(line)
        return json.loads(line)

    send(1, "initialize", protocolVersion="2025-06-18", capabilities={})
    assert receive()["result"]["protocolVersion"] == "2025-06-18"
    send(None, "notifications/initialized")
    send(2, "resources/list")
    items = receive()["result"]["resources"]
    uris = {x["name"]: x["uri"] for x in items}
    assert uris == {n: "magpie://resource?" + urlencode({"server": n, "uri": f"test://{n}/item"}) for n in "ab"}
    for i, n in enumerate("aab", 3):
        send(i, "resources/read", uri=uris[n])
    for _ in range(3):
        reply = receive()
        n = "aab"[reply["id"] - 3]
        content = reply["result"]["contents"][0]
        assert content["text"] == n and content["uri"] == uris[n]
    assert counts == {"a": 1, "b": 1}
    send(6, "resources/read", uri=uris["a"], _meta={"hold": True})
    assert started.wait(5)
    send(None, "notifications/cancelled", requestId=6)
    assert cancelled.wait(5)
    for i in range(7, 12):
        send(i, "resources/list")
        row = receive()
        if row["id"] == 6:
            row = receive()
        if len(row["result"]["resources"]) == 2 and connections["a"] == 2:
            break
    assert connections == {"a": 2, "b": 1}
    assert len(row["result"]["resources"]) == 2
    assert counts == {"a": 1, "b": 1}
    assert not violations
    p.stdin.close()
    assert p.wait(timeout=5) == 0
    check(p.stderr.read())
    print("services=2 concurrent_401=2 refresh_per_service=1 cancellation=1 reconnect=1 cross_origin=0")
