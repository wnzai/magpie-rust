"""Run with Python 3 and the built binary. All requests use a temporary loopback fixture."""
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import threading
import time


class Fixture(BaseHTTPRequestHandler):
    revision = 0
    calls = 0
    lists = 0

    def log_message(self, *args):
        pass

    def do_POST(self):
        msg = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        method = msg["method"]
        if self.path == "/auth":
            self.send_response(401)
            self.end_headers()
            return
        if method == "notifications/initialized":
            self.send_response(202)
            self.end_headers()
            return
        if method == "initialize":
            result = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                      "serverInfo": {"name": "fake", "version": "1"}}
        elif method == "tools/list":
            Fixture.lists += 1
            revision = Fixture.revision
            schema = {"type": "object", "properties": {"x": {"type": "string"}}}
            if revision == 1:
                schema = dict(reversed(list(schema.items())))
            tool = {"name": "echo", "description": "private body", "inputSchema": schema,
                    "annotations": {"readOnlyHint": True}}
            if revision >= 2:
                tool["description"] = "private body changed"
                tool["annotations"]["readOnlyHint"] = False
            if revision >= 3:
                tool["inputSchema"]["required"] = ["x"]
            if msg["params"].get("cursor"):
                result = {"tools": [dict(tool, name="new" if revision >= 2 else "old")]}
                if revision == 4:
                    result["nextCursor"] = "second"
            else:
                result = {"tools": [tool], "nextCursor": "second"}
        else:
            assert method == "tools/call"
            Fixture.calls += 1
            result = {"content": []}
        body = json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def exercise(binary, home, address):
    args = [binary, "--home", home, "mcp"]
    env = {"HOME": home}
    if os.name == "nt":
        env["SystemRoot"] = os.environ["SystemRoot"]

    def cli(*command, success=True):
        proc = subprocess.run(args + list(command), env=env, capture_output=True, text=True, timeout=10)
        assert (proc.returncode == 0) == success, proc.stderr
        assert "private body" not in proc.stderr + proc.stdout
        return proc.stdout

    cli("add", "x", "--url", f"http://127.0.0.1:{address}/mcp", "--client", "codex")
    cli("add", "missing", "--", str(Path(home) / "missing"))
    cli("add", "auth", "--url", f"http://127.0.0.1:{address}/auth")
    cli("add", "off", "--url", f"http://127.0.0.1:{address}/mcp")
    cli("disable", "off")
    cli("doctor")
    assert Fixture.lists == 0
    rows = json.loads(cli("doctor", "--probe", "--json"))
    assert [r["name"] for r in rows] == ["auth", "missing", "x"]
    assert rows[0]["state"] == rows[0]["why"] == "auth"
    assert rows[1]["why"] == "notfound"
    assert rows[2]["clients"] == {"codex": 2} and rows[2]["protocol"] == "2025-06-18"
    assert Fixture.lists == 2
    strict = json.loads(cli("doctor", "--probe", "--strict", "--json", success=False))
    assert [r["state"] for r in strict] == ["auth", "error", "ok"]
    assert [r["name"] for r in strict] == ["auth", "missing", "x"]
    assert all(r.keys() == rows[0].keys() for r in strict)
    assert all(r["detail"] is None and r["hint"] is None for r in strict)
    assert Fixture.lists == 4 and Fixture.calls == 0
    cli("doctor", "--strict", success=False)
    assert json.loads(cli("doctor", "--probe", "x", "--strict", "--json"))[0]["state"] == "ok"
    cli("doctor", "--probe", "off", "--json", success=False)
    cli("remove", "auth")
    cli("remove", "missing")
    assert Fixture.calls == 0
    with subprocess.Popen(args + ["serve", "--client", "codex"], env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as server:
        counter = 0

        def rpc(method, **params):
            nonlocal counter
            counter += 1
            message = {"jsonrpc": "2.0", "method": method, "params": params}
            if method != "notifications/initialized":
                message["id"] = counter
            print(json.dumps(message), file=server.stdin, flush=True)
            if "id" in message:
                return json.loads(server.stdout.readline())

        rpc("initialize", protocolVersion="2025-11-25", capabilities={}, clientInfo={"name": "test", "version": "1"})
        rpc("notifications/initialized")

        def call():
            return rpc("tools/call", name="x__echo", arguments={"x": "private argument"})

        def measure():
            samples = []
            for _ in range(31):
                start = time.perf_counter()
                assert "result" in call()
                samples.append((time.perf_counter() - start) * 1000)
            return statistics.median(samples[1:])

        baseline = measure()
        cli("pin", "x")
        pinned = measure()
        print(f"median of 30 warmed calls, unpinned {baseline:.3f} ms, pinned {pinned:.3f} ms")
        Fixture.revision = 1
        assert "result" in call()
        count = Fixture.calls
        Fixture.revision = 2
        row, = json.loads(cli("doctor", "--probe", "x", "--json"))
        assert row["drift"] and row["clients"] == {"codex": 0}
        assert "error" in call()
        assert rpc("tools/list")["result"]["tools"] == []
        assert "error" in rpc("tools/call", name="x__new")
        review = cli("pin", "x")
        assert "+ new" in review and "- old" in review and "annotations, description" in review
        digest = review.split("Review digest ")[1].strip()
        Fixture.revision = 3
        cli("pin", "x", "--accept", digest, success=False)
        assert "error" in call()
        Fixture.revision = 4
        cli("pin", "x", success=False)
        assert "error" in call()
        assert Fixture.calls == count
        Fixture.revision = 2

        def accept(_):
            return subprocess.run(args + ["pin", "x", "--accept", digest], env=env,
                                  capture_output=True, timeout=10).returncode

        with ThreadPoolExecutor(2) as pool:
            assert list(pool.map(accept, range(2))).count(0) == 1
        assert "result" in call()
        cli("disable", "x")
        before = Fixture.lists
        cli("pin", "x", success=False)
        assert "error" in call() and before == Fixture.lists
        cli("enable", "x")
        assert "result" in call()
        cli("pin", "x", "--revoke")
        assert "error" in call()
        assert Fixture.calls == count + 2
        cli("remove", "x")
        cli("add", "x", "--url", f"http://127.0.0.1:{address}/mcp")
        assert "result" in call()
        server.stdin.close()
        assert server.wait(timeout=5) == 0
        log = server.stderr.read()
        assert "definition changed" in log and "private body" not in log and "private argument" not in log
        print(f"{Fixture.calls} forwarded calls, {Fixture.lists} discovery pages")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as home, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            exercise(str(Path(sys.argv[1]).resolve()), home, server.server_port)
        finally:
            server.shutdown()
            thread.join()
