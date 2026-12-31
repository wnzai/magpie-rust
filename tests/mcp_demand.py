"""Offline tests and first-page benchmark for mcp hub --on-demand."""
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
from pathlib import Path
import sys
import time

from mcp_hub import Client, hub, wait_for


def register(cli, root, server, *flags):
    marker = root / server
    cli("add", server, *flags, "--", sys.executable,
        str(Path(__file__).with_name("mcp_hub.py").resolve()), "--backend", str(marker))
    return marker


def find(client, request_id, **args):
    packet = {"name": "find_tools", "arguments": args}
    started = time.monotonic()
    deadline = time.monotonic() + 6
    reply = None
    attempts = 0
    while time.monotonic() < deadline:
        attempts += 1
        reply = client.send("tools/call", packet, request_id)
        if "result" in reply:
            return json.loads(reply["result"]["content"][0]["text"])
        # The first on-demand search may include the backend's cold start in
        # its configured deadline. Retry only that transient timeout. Other
        # errors remain visible to the assertions below.
        message = reply.get("error", {}).get("message", "")
        if message not in {"MCP request timed out", "MCP discovery timed out"}:
            raise AssertionError(
                f"find_tools failed category=non_timeout after {attempts} attempts "
                f"({(time.monotonic() - started) * 1000:.0f}ms)"
            )
        time.sleep(0.05)
    elapsed = (time.monotonic() - started) * 1000
    raise AssertionError(f"find_tools failed category=timeout after {attempts} attempts ({elapsed:.0f}ms)")


def page(client, request_id, **args):
    started = time.monotonic()
    deadline = time.monotonic() + 6
    reply = None
    attempts = 0
    while time.monotonic() < deadline:
        attempts += 1
        reply = client.send("tools/list", args, request_id)
        if "result" in reply:
            result = reply["result"]
            return [tool["name"] for tool in result["tools"]], result.get("nextCursor")
        message = reply.get("error", {}).get("message", "")
        if message not in {"MCP request timed out", "MCP discovery timed out"}:
            raise AssertionError(
                f"tools/list failed category=non_timeout after {attempts} attempts "
                f"({(time.monotonic() - started) * 1000:.0f}ms)"
            )
        time.sleep(0.05)
    elapsed = (time.monotonic() - started) * 1000
    raise AssertionError(f"tools/list failed category=timeout after {attempts} attempts ({elapsed:.0f}ms)")


def stream(client, **headers):
    conn = http.client.HTTPConnection(client.address, timeout=4)
    conn.request("GET", "/mcp", headers={**client.headers, "Accept": "text/event-stream", **headers})
    response = conn.getresponse()
    assert response.status == 200 and response.getheader("Content-Type") == "text/event-stream"
    assert response.readline().startswith(b":")
    assert response.readline() == b"\n"
    return conn, response


def changed(response):
    assert response.readline() == b"event: message\n"
    assert json.loads(response.readline().removeprefix(b"data: ")) == {
        "jsonrpc": "2.0", "method": "notifications/tools/list_changed", "params": {}}
    assert response.readline() == b"\n"


def subscriptions(binary):
    with hub(binary, on_demand=True) as (cli, root, tokens, _, url):
        a, b = [Client(url, token) for token in tokens.values()]
        a.start()
        b.start()
        register(cli, root, "demo")
        a.send("", verb="GET", status=406, headers={"Accept": "application/json"})
        b.send("", verb="GET", status=404, headers={"Mcp-Session-Id": a.headers["Mcp-Session-Id"]})
        left, first = stream(a)
        a.send("", verb="GET", status=409)
        find(b, 2, server="demo", query="echo")
        right, late = stream(b)
        changed(late)
        find(a, 2, server="demo", query="other")
        changed(first)
        assert page(a, 3)[0] == ["find_tools", "demo__other"]
        assert page(b, 3)[0] == ["find_tools", "demo__echo"]
        first.close()
        left.close()
        find(a, 4, server="demo", query="echo")
        left, first = stream(a, **{"Last-Event-ID": "ignored"})
        changed(first)
        assert page(a, 5)[0] == ["find_tools", "demo__echo"]
        cli("disable", "demo")
        changed(first)
        changed(late)
        for client, conn, response in [(a, left, first), (b, right, late)]:
            client.send("", verb="DELETE", status=204)
            assert response.read() == b""
            conn.close()
            client.send("", verb="GET", status=404)


def exercise(binary):
    with hub(binary, on_demand=True) as (cli, root, tokens, _, url):
        a, b = [Client(url, token) for token in tokens.values()]
        a.start()
        b.start()
        assert page(a, 2) == (["find_tools"], None)
        assert find(a, 3) == {"servers": []}
        shared = register(cli, root, "one", "--share-stateless", "--client", "codex",
                          "--client", "claude", "--timeout", "1")
        private = register(cli, root, "two", "--client", "claude")
        cli("policy", "one", "--client", "codex", "--allow", "echo", "--limit", "2")
        assert find(a, 4) == {"servers": ["one"]}
        assert "error" in a.call("one__echo", 5)
        assert "error" in a.call("two__echo", 6)
        assert "error" in a.call("call_tool", 7)
        for args in [{"query": "echo"}, {"server": "two"}, {"server": "one", "arguments": {}}]:
            assert "error" in a.send("tools/call", {"name": "find_tools", "arguments": args}, 8)
        assert not shared.exists() and not private.exists()
        assert find(a, 9, server="one", query="other")["matches"] == 0
        assert find(a, 10, server="one", query="ECHO")["names"] == ["one__echo"]
        assert not private.exists()
        assert page(a, 11) == (["find_tools", "one__echo"], None)
        assert page(b, 11) == (["find_tools"], None)
        assert "error" in b.call("one__echo", 12)
        pid = a.data("one__echo", 12)["pid"]
        assert find(b, 13, server="one", query="echo", exact=True)["matches"] == 1
        assert b.data("one__echo", 14)["pid"] == pid
        assert len(shared.read_text().splitlines()) == 1
        assert find(b, 15, server="two", query="echo")["matches"] == 1
        assert page(b, 16)[0] == ["find_tools", "one__echo", "two__echo"]
        assert b.data("two__echo", 17)["pid"] != pid
        assert find(b, 18, server="one", query="extra")["matches"] == 101
        first, cursor = page(b, 19)
        second, end = page(b, 20, cursor=cursor)
        assert len(first) == 100 and len(second) == 3 and not end
        assert len(set(first + second)) == 103
        assert "error" in b.call("one__echo", 21)
        _, cursor = page(b, 22)
        assert find(b, 23, server="one", query="absent")["matches"] == 0
        assert "error" in b.send("tools/list", {"cursor": cursor}, 24)
        assert page(b, 25)[0] == ["find_tools", "two__echo"]
        shared.with_suffix(".block").touch()
        with ThreadPoolExecutor(1) as pool:
            pending = pool.submit(b.send, "tools/call", {
                "name": "find_tools", "arguments": {"server": "one"}}, 26)
            wait_for(shared.with_suffix(".blocked").exists)
            b.send("notifications/cancelled", {"requestId": 26}, status=202)
            assert pending.result()["error"]["code"] == -32800
        wait_for(shared.with_suffix(".cancel").exists)
        shared.with_suffix(".block").unlink()
        shared.with_suffix(".fail").touch()
        assert "error" in b.send("tools/call", {"name": "find_tools",
                            "arguments": {"server": "one"}}, 27)
        shared.with_suffix(".fail").unlink()
        assert page(b, 28)[0] == ["find_tools", "two__echo"]
        shared.with_suffix(".changed").touch()
        assert "changed" in a.call("one__echo", 29)["error"]["message"]
        assert "limit" in a.call("one__echo", 30)["error"]["message"]
        shared.with_suffix(".changed").unlink()
        cli("pin", "one", retry_timeout=True)
        assert page(a, 31)[0] == ["find_tools"]
        assert find(b, 32, server="one", query="echo")["matches"] == 1
        shared.with_suffix(".changed").touch()
        assert "error" in b.call("one__echo", 33)
        assert find(b, 34, server="one", query="echo")["matches"] == 0
        cli("disable", "two")
        assert page(b, 35)[0] == ["find_tools"]
        assert "error" in b.call("two__echo", 36)
        assert find(b, 37) == {"servers": ["one"]}
    print("On-demand scope, discovery, pagination, cancellation, failure and pin checks passed")


def benchmark(binary):
    for demand in [False, True]:
        samples = []
        for _ in range(5):
            with hub(binary, on_demand=demand) as (cli, root, tokens, _, url):
                markers = [register(cli, root, name) for name in ["one", "two", "three"]]
                client = Client(url, tokens["codex"])
                client.start()
                start = time.perf_counter()
                names, cursor = page(client, 2)
                samples.append((time.perf_counter() - start) * 1000)
                count = sum(len(p.read_text().splitlines()) for p in markers if p.exists())
                assert (len(names), bool(cursor), count) == ((1, False, 0) if demand else (100, True, 3))
                size = client.response_bytes
                if demand:
                    assert find(client, 3, server="one", query="echo")["matches"] == 1
                    assert page(client, 4)[0] == ["find_tools", "one__echo"]
                    assert [p.exists() for p in markers] == [True, False, False]
        print(f"on_demand={demand} bytes={size} processes={count} "
              f"median_ms={sorted(samples)[2]:.3f}")


if __name__ == "__main__":
    exercise(sys.argv[1])
    subscriptions(sys.argv[1])
    if "--benchmark" in sys.argv:
        benchmark(sys.argv[1])
