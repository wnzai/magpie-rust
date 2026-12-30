"""Loopback regression for remote MCP OAuth refresh, SSE, resources and isolation."""
import http.server, json, os, subprocess, sys, tempfile, threading, time
from urllib.parse import parse_qs, quote, urlparse

BIN = os.path.abspath(sys.argv[1])
root = tempfile.mkdtemp(prefix="mcp-remote-home-")
refreshes = {"a": 0, "b": 0}
requests = {"a": 0, "b": 0}
lock = threading.Lock()

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *_): pass
    def do_GET(self):
        name = urlparse(self.path).path.rsplit("/", 1)[-1]
        if name not in refreshes:
            self.send_error(404); return
        # Keep the GET open like a real MCP SSE transport after endpoint discovery.
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "keep-alive")
        self.end_headers()
        self.wfile.write(f"event: endpoint\ndata: /messages/{name}\n\n".encode()); self.wfile.flush()
        while True:
            try:
                self.wfile.write(b": keepalive\n\n"); self.wfile.flush(); time.sleep(1)
            except (BrokenPipeError, ConnectionResetError): return
    def do_POST(self):
        path = urlparse(self.path).path
        if path.startswith("/token/"):
            name = path.rsplit("/", 1)[-1]
            with lock: refreshes[name] += 1
            self.send_response(200); self.send_header("Content-Type", "application/json")
            body = json.dumps({"access_token": f"fresh-{name}"}).encode()
            self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body); return
        name = path.rsplit("/", 1)[-1]
        if name not in requests: self.send_error(404); return
        token = self.headers.get("Authorization", "")
        # Each service has an independent token namespace. Stale tokens force refresh.
        if token != f"Bearer fresh-{name}":
            self.send_response(401); self.send_header("Content-Length", "0"); self.end_headers(); return
        with lock:
            requests[name] += 1
            n = requests[name]
        size = int(self.headers.get("Content-Length", "0")); raw = self.rfile.read(size)
        msg = json.loads(raw)
        if msg.get("method") == "notifications/initialized":
            self.send_response(202); self.send_header("Content-Length", "0"); self.end_headers(); return
        # Force one session to expire and verify the next operation reconnects cleanly.
        if name == "a" and n == 5 and msg.get("method") == "resources/list":
            self.send_response(404); self.send_header("Content-Length", "0"); self.end_headers(); return
        method = msg.get("method")
        if method == "initialize":
            result = {"protocolVersion":"2025-06-18", "capabilities":{"resources":{}}, "serverInfo":{"name":name,"version":"test"}}
        elif method == "resources/list":
            result = {"resources":[{"uri":f"test://{name}/item","name":f"{name}-item"}]}
        elif method == "resources/read":
            result = {"contents":[{"uri":f"test://{name}/item","text":f"resource-{name}"}]}
        else:
            result = {}
        body = json.dumps({"jsonrpc":"2.0", "id":msg.get("id"), "result":result}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)

server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
port = server.server_address[1]
env = {"PATH": os.environ.get("PATH", ""), "HOME":root, "MAGPIE_RUST_UPSTREAM_PROXY":"off", "MCP_A":"stale-a", "MCP_B":"stale-b", "REF_A":"refresh-a", "REF_B":"refresh-b", "NO_PROXY":"127.0.0.1,localhost"}
base = [BIN, "--home", root, "mcp"]
def run(args):
    p = subprocess.run(base + args, env=env, text=True, capture_output=True)
    assert p.returncode == 0, (p.stdout, p.stderr)
    assert "stale-a" not in p.stdout + p.stderr and "refresh-a" not in p.stdout + p.stderr
    assert "stale-b" not in p.stdout + p.stderr and "refresh-b" not in p.stdout + p.stderr
    return p
for name, token, ref in (("a", "MCP_A", "REF_A"), ("b", "MCP_B", "REF_B")):
    run(["add", "--url", f"http://127.0.0.1:{port}/sse/{name}", "--sse",
         "--oauth-token-env", token, "--oauth-refresh-env", ref,
         "--oauth-token-url", f"http://127.0.0.1:{port}/token/{name}", "--oauth-client-id", name, name])

p = subprocess.Popen(base + ["serve", "--client", "codex"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
def call(i, method, params={}):
    p.stdin.write(json.dumps({"jsonrpc":"2.0","id":i,"method":method,"params":params}) + "\n"); p.stdin.flush()
    while True:
        row = json.loads(p.stdout.readline())
        if row.get("id") == i: return row
assert call(1, "initialize", {"protocolVersion":"2025-06-18","capabilities":{}})["result"]["protocolVersion"] == "2025-06-18"
p.stdin.write(json.dumps({"jsonrpc":"2.0","method":"notifications/initialized","params":{}}) + "\n"); p.stdin.flush()
items = call(2, "resources/list")["result"]["resources"]
assert {x["uri"] for x in items} == {"magpie://resource?server=a&uri=test%3A%2F%2Fa%2Fitem", "magpie://resource?server=b&uri=test%3A%2F%2Fb%2Fitem"}
assert call(3, "resources/read", {"uri":items[0]["uri"]})["result"]["contents"][0]["text"] in ("resource-a", "resource-b")
# A forced 404 expires the session. The next list reconnects and succeeds.
first = call(4, "resources/list")
assert "error" in first
assert call(5, "resources/list")["result"]["resources"]
# Repeated unauthorized requests on both isolated services must share one refresh each.
for i in range(6, 10): call(i, "resources/list")
with lock:
    assert refreshes == {"a": 1, "b": 1}, refreshes
p.stdin.close(); p.terminate(); p.wait(timeout=5); server.shutdown()
print("remote OAuth/SSE resources, isolation, refresh singleflight and reconnect passed")
