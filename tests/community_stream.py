"""Replay the 51 upstream fix-tool-args 0.1.7 cases through a loopback Chat gateway.

Run with Python 3.9+ on Unix. Pass the local CLI, Bun and an already reviewed
packages/fix-tool-args directory from magpie-community/plugins at 3d180bd.
No download, real model, client configuration or actual tool execution is needed.
"""
import argparse
import hashlib
import http.client
import http.server
import json
from pathlib import Path
import select
import subprocess
import tempfile
import threading


class Upstream(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for event in self.server.events:
            data = event["data"]
            if not isinstance(data, str):
                data = json.dumps(data)
            self.wfile.write(f"data: {data}\n\n".encode())


def verified(path, digest):
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"unexpected version of {path.name}")
    return data


def replay(address, index, case):
    conn = http.client.HTTPConnection(address, timeout=6)
    request = {"model": "demo", "stream": True,
               "messages": [{"role": "user", "content": f"sample {index}"}]}
    try:
        conn.request("POST", "/v1/chat/completions", json.dumps(request),
                     {"Content-Type": "application/json"})
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError(f"unexpected HTTP status {response.status}")
        try:
            data = response.read().decode()
        except http.client.IncompleteRead as exc:
            # The upstream JS accepts arbitrary values. The gateway deliberately
            # rejects a string in place of choices before sending any data.
            # Case 35 ends at [DONE] without releasing a buffered call.
            # Treating that as a success would silently lose the call.
            if index in (7, 35) and not exc.partial:
                return
            raise
        frames = [line[5:].strip() for line in data.splitlines() if line.startswith("data:")]
        got = [v if v == "[DONE]" else json.loads(v) for v in frames]
        wanted = case.get("expect_events", [e["data"] for e in case["events"]])
        if index in (7, 35) or got != wanted:
            raise RuntimeError(f"unexpected stream for {case['name']}")
    finally:
        conn.close()


def run(args, home, server):
    entry = home / "fix-tool-args.middleware.js"
    entry.write_bytes(verified(args.package / entry.name,
        "e872ac1ef44a7dfefe3ac645e71a831e65e15745399b6ede38fce22f0decb7c0"))
    cases = json.loads(verified(args.package / "cases.json",
        "69e552ba60456e7dd1d6493c582fc11c19089147255e74ff3ed9e6b97dc46d96"))
    (home / "bun").symlink_to(args.bun.resolve(strict=True))
    env = dict(HOME=str(home), TMPDIR=str(home), XDG_CONFIG_HOME=str(home),
               PATH=str(home), MAGPIE_RUST_NO_UPDATE_CHECK="1")
    cli = args.cli.resolve(strict=True)

    def host(*cmd):
        return json.loads(subprocess.check_output(
            [cli, "plugin", "host", *cmd, "--json"], env=env, timeout=10))

    digest = host("inspect", entry)["sha256"]
    host("trust", "--name", "repair", entry, "--sha256", digest)
    host("enable", "--name", "repair")
    groups = {}
    for index, case in enumerate(cases):
        groups.setdefault(json.dumps(case.get("options", {})), []).append((index, case))
    for options, group in groups.items():
        cmd = [cli, "serve", "--listen", "127.0.0.1:0", "--upstream",
               f"http://127.0.0.1:{server.server_port}", "--middleware", "repair",
               "--middleware-sha256", digest, "--middleware-model", "demo",
               "--middleware-hook", "event-tool-calls", "--middleware-options", options]
        with subprocess.Popen(cmd, env=env, stderr=subprocess.PIPE, bufsize=0) as gw:
            try:
                while True:
                    if not select.select([gw.stderr], [], [], 6)[0]:
                        raise TimeoutError("gateway did not start")
                    line = gw.stderr.readline()
                    if not line:
                        raise RuntimeError("gateway exited before listening")
                    if b'"listening"' in line:
                        address = json.loads(line)["address"]
                        break
                for index, case in group:
                    server.events = case["events"]
                    replay(address, index, case)
            finally:
                gw.terminate()
                try:
                    gw.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    gw.kill()
    print("PASS: 49 matched, malformed choices and unfinished calls refused")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ["cli", "bun", "package"]:
        parser.add_argument(name, type=Path)
    with tempfile.TemporaryDirectory() as tmp, http.server.HTTPServer(("127.0.0.1", 0), Upstream) as srv:
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            run(parser.parse_args(), Path(tmp), srv)
        finally:
            srv.shutdown()
