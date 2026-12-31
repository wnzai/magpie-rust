"""Offline Unix regression test. Run with python3 tests/mcp_hub.py PATH_TO_BINARY."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import secrets
import select
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

VERSION = "2025-11-25"
PRIVATE = "synthetic-private-payload"
TOOL_NAMES = ["echo", "other", "hang", "crash", "pair"] + [f"extra{i}" for i in range(101)]
INIT = {"protocolVersion": VERSION, "capabilities": {},
        "clientInfo": {"name": "claude", "version": "1"}}


def backend(marker):
    assert "MCP_TEST_SECRET" not in os.environ
    print(PRIVATE, file=sys.stderr)
    pid = os.getpid()
    with marker.open("a") as log:
        print(pid, file=log)
    slow_probe = marker.with_suffix(".slow-probe").exists()
    waiting = {}
    cancelled = []

    def reply(request_id, result):
        print(json.dumps({"jsonrpc": "2.0", "id": request_id, "result": result}), flush=True)

    for line in sys.stdin:
        msg = json.loads(line)
        method = msg["method"]
        params = msg.get("params", {})
        if method == "notifications/initialized":
            continue
        if method == "notifications/cancelled":
            cancelled.append(params["requestId"])
            marker.with_suffix(".cancel").write_text(str(len(cancelled)))
            continue
        if method == "initialize":
            if slow_probe:
                time.sleep(0.5)
            reply(msg["id"], {"protocolVersion": VERSION, "capabilities": {"tools": {}},
                              "serverInfo": {"name": "fake", "version": "1"}})
        elif method == "tools/list":
            if slow_probe:
                # Both delays fit individually, but their sum exceeds the
                # probe's one-second total budget.
                marker.with_suffix(".slow-list").touch()
                time.sleep(0.75)
            if marker.with_suffix(".block").exists():
                marker.with_suffix(".blocked").touch()
                continue
            if marker.with_suffix(".fail").exists():
                reply(msg["id"], {"tools": None})
                continue
            names = TOOL_NAMES.copy()
            if marker.with_suffix(".drift").exists():
                names.append(PRIVATE)
            tools = [{"name": n, "inputSchema": {"type": "object"}} for n in names]
            if marker.with_suffix(".changed").exists():
                tools[0]["description"] = "changed"
            try:
                reply(msg["id"], {"tools": tools})
            except BrokenPipeError:
                if not slow_probe:
                    raise
                # The deadline can close stdout while the fixture is sleeping.
                with open(os.devnull, "w") as sink:
                    os.dup2(sink.fileno(), sys.stdout.fileno())
                return
        else:
            name = params["name"]
            args = params.get("arguments", {})
            if name == "crash":
                marker.with_suffix(".crash").open("a").write("call\n")
                sys.exit(12)
            if name == "hang":
                marker.with_suffix(".hang").write_text(str(msg["id"]))
                continue
            result = {"content": [], "structuredContent": {
                "pid": pid, "value": args.get("value"), "cancelled": cancelled}}
            if name == "pair":
                waiting[msg["id"]] = result
                if len(waiting) == 2:
                    for key in reversed(waiting):
                        reply(key, waiting[key])
                    waiting.clear()
            else:
                reply(msg["id"], result)


def wait_for(condition):
    deadline = time.monotonic() + 6
    while not condition():
        assert time.monotonic() < deadline, "timed out"
        time.sleep(0.02)


def list_page(client, request_id, params=None, expected=None):
    """Wait briefly for a cold stdio backend, while retaining list assertions."""
    started = time.monotonic()
    deadline = time.monotonic() + 6
    last = None
    attempts = 0
    while True:
        attempts += 1
        last = client.send("tools/list", params, request_id)
        result = last.get("result")
        if result is not None:
            tools = result.get("tools", [])
            names = {tool.get("name") for tool in tools}
            if expected is None or expected <= names:
                return result
        else:
            message = last.get("error", {}).get("message", "")
            if message not in {"MCP request timed out", "MCP discovery timed out"}:
                raise AssertionError(
                    f"tools/list failed category=non_timeout after {attempts} attempts "
                    f"({(time.monotonic() - started) * 1000:.0f}ms)"
                )
        if time.monotonic() >= deadline:
            elapsed = (time.monotonic() - started) * 1000
            category = "incomplete_tools" if result is not None else "timeout"
            raise AssertionError(
                f"tools/list failed category={category} after {attempts} attempts ({elapsed:.0f}ms)"
            )
        time.sleep(0.05)


def gone(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True
    return False


def cancel_count(marker):
    try:
        return int(marker.with_suffix(".cancel").read_text())
    except (FileNotFoundError, ValueError):
        return 0


@contextmanager
def hub(binary, idle=10, on_demand=False):
    with tempfile.TemporaryDirectory() as home:
        root = Path(home) / ".config/magpie-rust"
        root.mkdir(parents=True)
        tokens = {name: secrets.token_hex(32) for name in ["codex", "claude"]}
        for name, token in tokens.items():
            file = root / f"mcp-hub-{name}.token"
            file.touch(mode=0o600)
            file.write_text(token + "\n")
        env = {"HOME": home, "MCP_TEST_SECRET": PRIVATE}
        base = [str(Path(binary).resolve()), "--home", home, "mcp"]

        def cli(*args, success=True, retry_timeout=False, error=None):
            for attempt in range(2 if retry_timeout else 1):
                result = subprocess.run([*base, *args], env=env, capture_output=True, timeout=10)
                if error is not None:
                    assert result.returncode == 1 and result.stderr == error, result
                    assert not result.stdout
                    return result.stdout
                if (result.returncode == 0) == success:
                    return result.stdout
                if (
                    not retry_timeout
                    or attempt
                    or result.returncode != 1
                    or result.stderr.strip() != b"magpie-rust: MCP request timed out"
                ):
                    break
            assert (result.returncode == 0) == success, result.stderr
            return result.stdout

        args = ["hub", "--client", "codex", "--client", "claude", "--idle", str(idle)]
        if on_demand:
            args.append("--on-demand")
        cli("hub", "--client", "codex", "--client", "codex", success=False)
        file.chmod(0o644)
        cli(*args, success=False)
        file.chmod(0o600)
        file.write_text(tokens["codex"])
        cli(*args, success=False)
        file.write_text(tokens["claude"])
        proc = subprocess.Popen([*base, *args], env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, text=True)
        try:
            assert select.select([proc.stdout], [], [], 5)[0]
            url = proc.stdout.readline().strip()
            assert url.startswith("http://127.0.0.1:")
            yield cli, root, tokens, proc, url
        finally:
            proc.terminate()
            try:
                out, err = proc.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
                raise
            assert proc.returncode == 0, err
            for secret in [PRIVATE, *tokens.values()]:
                assert secret not in out + err


class Client:
    def __init__(self, url, token):
        self.address = urlsplit(url).netloc
        self.headers = {"Authorization": "Bearer " + token,
                        "Content-Type": "application/json",
                        "Accept": "application/json, text/event-stream"}

    def send(self, method, params=None, request_id=None, status=200, headers=None,
             verb="POST", path="/mcp"):
        packet = {"jsonrpc": "2.0", "method": method, "params": params or {}}
        if request_id is not None:
            packet["id"] = request_id
        conn = http.client.HTTPConnection(self.address, timeout=6)
        conn.request(verb, path, json.dumps(packet) if verb == "POST" else None,
                     {**self.headers, **(headers or {})})
        res = conn.getresponse()
        body = res.read()
        self.response_bytes = len(body)
        conn.close()
        assert res.status == status, (method, res.status, body)
        if status != 200:
            assert not body
            return
        assert res.getheader("Content-Type") == "application/json"
        data = json.loads(body)
        assert data["id"] == request_id
        if method == "initialize":
            assert data["result"]["protocolVersion"] == VERSION
            self.headers["Mcp-Session-Id"] = res.getheader("Mcp-Session-Id")
            self.headers["MCP-Protocol-Version"] = VERSION
        return data

    def start(self):
        self.send("initialize", INIT, 0)
        self.send("tools/list", request_id=1)["error"]
        self.send("notifications/initialized", status=202)

    def call(self, name, request_id, value=PRIVATE):
        return self.send("tools/call", {"name": name, "arguments": {"value": value}}, request_id)

    def data(self, name, request_id, value=PRIVATE):
        return self.call(name, request_id, value)["result"]["structuredContent"]


def exercise_cold_pin(cli, root, marker, client, request_id):
    cli("enable", "s")
    pid = client.data("s__echo", request_id)["pid"]
    wait_for(lambda: gone(pid))
    assert cli("pin", "s") == b"Pinned s with 106 tools\n"
    pin = json.loads((root / "mcp.json").read_bytes())["servers"]["s"]["pin"]
    assert set(pin) == set(TOOL_NAMES)
    marker.with_suffix(".drift").touch()
    drift, = json.loads(cli("doctor", "--probe", "s", "--json", "--strict"))
    assert drift["drift"] is True and drift["tools"] == len(pin) + 1
    assert drift["clients"] == {"claude": len(pin), "codex": 1}
    pid = client.data("s__echo", request_id + 1)["pid"]
    cli("pin", "s", "--revoke")
    assert "error" in client.call("s__echo", request_id + 2)
    wait_for(lambda: gone(pid))


def exercise(binary):
    with hub(binary, idle=2) as (cli, root, tokens, proc, url):
        marker = root / "starts"
        fixture = ["--", sys.executable, str(Path(__file__).resolve()), "--backend", str(marker)]
        share = ["--share-stateless", "--client", "codex", "--client", "claude"]
        cli("add", "bad", "--share-stateless", *fixture, success=False)
        cli("add", "bad", *share, "--", "relative", success=False)
        cli("add", "bad", *share, "--", sys.executable, "plugin", "host", success=False)
        cli("add", "bad", *share, "--url", url, success=False)
        cli("add", "s", *share, *fixture)
        cli("policy", "s", "--client", "codex", "--allow", "echo", "--allow", "pair",
            "--allow", "hang", "--allow", "crash")
        cli("policy", "s", "--client", "claude", "--limit", "3")
        a, b = [Client(url, token) for token in tokens.values()]
        for headers, status in [
            ({"Host": "localhost:1234"}, 403), ({"Origin": "null"}, 403),
            ({"Origin": "http://" + a.address}, 403), ({"Authorization": "Bearer " + "0"*64}, 401),
            ({"Content-Type": "text/plain"}, 415), ({"Accept": "application/json"}, 406),
            ({"MCP-Protocol-Version": "bad"}, 400),
        ]:
            a.send("initialize", INIT, 0, status, headers)
        a.send("initialize", INIT, 0, 404, path="/mcp/claude")
        a.send("initialize", INIT, 0, 400, path="/mcp?client=claude")
        a.start()
        b.start()
        a.send("ping", request_id=2, verb="GET", status=405)
        a.send("ping", request_id=2, headers={"MCP-Protocol-Version": "2025-06-18"}, status=400)
        a.send("initialize", INIT, 2, status=400)
        a.send("ping", request_id=2, headers={"Authorization": b.headers["Authorization"]}, status=404)
        b.send("", verb="DELETE", headers={"Mcp-Session-Id": a.headers["Mcp-Session-Id"]}, status=404)
        assert not marker.exists()
        tools = list_page(a, 3, expected={"s__echo", "s__hang", "s__crash", "s__pair"})["tools"]
        assert {t["name"] for t in tools} == {"s__echo", "s__hang", "s__crash", "s__pair"}
        page = list_page(b, 3, expected={"s__echo", "s__hang", "s__crash", "s__pair"})
        assert len(page["tools"]) == 100
        cursor = {"cursor": page["nextCursor"]}
        assert "error" in a.send("tools/list", cursor, 4)
        assert len(list_page(b, 4, cursor)["tools"]) == 6
        assert "error" in a.call("s__other", 5)
        with ThreadPoolExecutor(2) as pool:
            first = pool.submit(a.data, "s__pair", 6, "a")
            second = pool.submit(b.data, "s__pair", 6, "b")
            x, y = first.result(), second.result()
            assert (x["value"], y["value"]) == ("a", "b")
            pid = x["pid"]
            assert pid == y["pid"] and marker.read_text().splitlines() == [str(pid)]
            hang = pool.submit(a.call, "s__hang", "same")
            wait_for(marker.with_suffix(".hang").exists)
            a.send("ping", request_id="same", status=400)
            b.send("notifications/cancelled", {"requestId": "same"}, status=202)
            assert b.data("s__other", "same")["pid"] == pid
            a.send("notifications/cancelled", {"requestId": "same"}, status=202)
            assert hang.result()["error"]["code"] == -32800
        wait_for(lambda: cancel_count(marker) == 1)
        assert len(set(a.data("s__echo", 8)["cancelled"])) == 1
        assert "error" in a.call("s__crash", 9)
        wait_for(lambda: gone(pid))
        assert marker.with_suffix(".crash").read_text() == "call\n"
        pid = b.data("s__other", 10)["pid"]
        b.send("", verb="DELETE", status=204)
        b.send("ping", request_id=11, status=404)
        b = Client(url, tokens["claude"])
        b.start()
        assert "limit" in b.call("s__other", 12)["error"]["message"]
        assert a.data("s__echo", 11)["pid"] == pid
        cli("policy", "s", "--client", "codex", "--allow", "echo")
        wait_for(lambda: gone(pid))
        assert "error" in a.call("s__hang", 12)
        pid = a.data("s__echo", 13)["pid"]
        cli("disable", "s")
        cli("enable", "s")
        replacement = a.data("s__echo", 14)["pid"]
        assert replacement != pid
        wait_for(lambda: gone(pid))
        cli("disable", "s")
        wait_for(lambda: gone(replacement))
        assert "error" in a.call("s__echo", 15)
        exercise_cold_pin(cli, root, marker, a, 16)
        cli("remove", "s")
        cli("add", "p", *fixture)
        pids = {a.data("p__echo", 19)["pid"], b.data("p__echo", 19)["pid"]}
        assert len(pids) == 2
        a.send("", verb="DELETE", status=204)
        wait_for(lambda: sum(gone(pid) for pid in pids) == 1)
        assert not gone(proc.pid)
        marker.with_suffix(".hang").unlink()
        with ThreadPoolExecutor(1) as pool:
            hanging = pool.submit(b.send, "tools/call", {"name": "p__hang"}, 20, 503)
            wait_for(marker.with_suffix(".hang").exists)
            proc.terminate()
            try:
                hanging.result()
            except ConnectionError:
                pass
    assert all(gone(pid) for pid in pids)
    print("MCP hub isolation, cancellation, recovery, pins, idle and shutdown passed")


if __name__ == "__main__":
    if sys.argv[1] == "--backend":
        backend(Path(sys.argv[2]))
    else:
        exercise(sys.argv[1])
