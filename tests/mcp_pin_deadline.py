"""Check pin's shared discovery deadline with a controlled stdio fixture."""
import json
import os
from pathlib import Path
import sys
import time

from mcp_hub import Client, TOOL_NAMES, VERSION, cancel_count, gone, hub, list_page, wait_for

# Intel macOS runners can spend most of a second starting Python.
# Extend the last page by the same amount so the shared deadline still fires.
STARTUP_SLACK = 2 if sys.platform == "darwin" and os.uname().machine == "x86_64" else 0
PHASES = ["initialize", "initialized", "list:first", "list:second"]


def backend(trace):
    def record(event):
        with trace.open("a") as log:
            print(json.dumps(event), file=log)

    record(os.getpid())
    tools = [{"name": name, "inputSchema": {"type": "object"}} for name in TOOL_NAMES]
    for line in sys.stdin:
        msg = json.loads(line)
        method = msg["method"]
        if method == "initialize":
            record("initialize")
            time.sleep(0.4)
            result = {"protocolVersion": VERSION, "capabilities": {"tools": {}},
                      "serverInfo": {"name": "deadline-fixture", "version": "1"}}
        elif method == "notifications/initialized":
            record("initialized")
            continue
        elif method == "notifications/cancelled":
            continue
        else:
            assert method == "tools/list", msg
            cursor = msg["params"].get("cursor")
            if cursor is None:
                record("list:first")
                time.sleep(0.2)
                result = {"tools": tools[:1], "nextCursor": "tail"}
            else:
                assert cursor == "tail", cursor
                record("list:second")
                # Each phase fits separately. Together they exceed the short
                # budget by 0.25 seconds, even with no startup cost.
                time.sleep(0.65 + STARTUP_SLACK)
                result = {"tools": tools[1:]}
        try:
            print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
        except BrokenPipeError:
            # The probe may close stdout before the second page is ready.
            with open(os.devnull, "w") as sink:
                os.dup2(sink.fileno(), sys.stdout.fileno())
            return


def observed_probe(trace):
    pid, *phases = map(json.loads, trace.read_text().splitlines())
    assert phases == PHASES, phases
    assert gone(pid), pid
    return pid


def exercise(binary):
    with hub(binary) as (cli, root, tokens, _, url):
        script = Path(__file__).resolve()
        trace = root / "probe-trace"
        fixture = ["--client", "claude", "--", sys.executable, "-B", str(script),
                   "--backend", str(trace)]
        cli("add", "short", "--timeout", str(1 + STARTUP_SLACK), *fixture)
        config = root / "mcp.json"
        approval = root / "mcp.approved"
        before = config.read_bytes(), approval.read_bytes()
        assert not trace.exists()
        cli("pin", "short", error=b"magpie-rust: MCP request timed out\n")
        timed_out = observed_probe(trace)
        assert (config.read_bytes(), approval.read_bytes()) == before

        # Use the exact same delayed protocol sequence at the normal budget.
        trace.unlink()
        cli("add", "regular", *fixture)
        assert cli("pin", "regular") == b"Pinned regular with 106 tools\n"
        assert observed_probe(trace) != timed_out
        servers = json.loads(config.read_bytes())["servers"]
        assert servers["short"] == json.loads(before[0])["servers"]["short"]
        assert set(servers["regular"]["pin"]) == set(TOOL_NAMES)

        # Exercise the tool deadline only after discovery and echo have warmed
        # a separate one-second server. The hang must use that same process.
        marker = root / "tool-starts"
        cli("add", "tool", "--client", "codex", "--timeout", "1", "--", sys.executable,
            str(script.with_name("mcp_hub.py")), "--backend", str(marker))
        client = Client(url, tokens["codex"])
        client.start()
        list_page(client, 2, expected={"tool__echo", "tool__hang"})
        live = client.data("tool__echo", 3)["pid"]
        cancelled = cancel_count(marker)
        result = client.call("tool__hang", 4)
        assert result["error"]["message"] == "MCP request timed out", result
        wait_for(lambda: cancel_count(marker) == cancelled + 1)
        echo = client.data("tool__echo", 5)
        assert echo["pid"] == live
        assert int(marker.with_suffix(".hang").read_text()) in echo["cancelled"]
        assert int(marker.read_text().splitlines()[-1]) == live
    assert gone(live)
    print("MCP shared discovery deadline, normal-budget recovery, and warm tool timeout passed.")


if __name__ == "__main__":
    if sys.argv[1] == "--backend":
        backend(Path(sys.argv[2]))
    else:
        exercise(sys.argv[1])
