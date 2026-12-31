"""Check pin's shared discovery deadline with a controlled stdio fixture."""
import json
from pathlib import Path
import sys
import time

from mcp_hub import Client, TOOL_NAMES, cancel_count, gone, hub, wait_for


def exercise(binary):
    with hub(binary) as (cli, root, tokens, _, url):
        marker = root / "starts"
        fixture = Path(__file__).with_name("mcp_hub.py").resolve()
        cli("add", "s", "--client", "codex", "--timeout", "1",
            "--", sys.executable, str(fixture), "--backend", str(marker))
        config = root / "mcp.json"
        approval = root / "mcp.approved"
        before = config.read_bytes(), approval.read_bytes()
        assert not marker.exists()
        delay = marker.with_suffix(".slow-probe")
        delay.touch()
        started = time.monotonic()
        cli("pin", "s", error=b"magpie-rust: MCP request timed out\n")
        elapsed = time.monotonic() - started
        assert 1 <= elapsed < 1.75, elapsed
        assert marker.with_suffix(".slow-list").exists()
        pid, = map(int, marker.read_text().splitlines())
        assert gone(pid)
        assert (config.read_bytes(), approval.read_bytes()) == before

        delay.unlink()
        assert cli("pin", "s") == b"Pinned s with 106 tools\n"
        timed_out, recovered = map(int, marker.read_text().splitlines())
        assert timed_out == pid and recovered != pid and gone(recovered)
        pin = json.loads(config.read_bytes())["servers"]["s"]["pin"]
        assert set(pin) == set(TOOL_NAMES)

        # Keep the hub's tool-call timeout check on this short-budget server.
        client = Client(url, tokens["codex"])
        client.start()
        live = client.data("s__echo", 2)["pid"]
        result = client.call("s__hang", 3)
        assert result["error"]["message"] == "MCP request timed out", result
        wait_for(lambda: cancel_count(marker) == 1)
        assert client.data("s__echo", 4)["pid"] == live
    assert gone(live)
    print(f"MCP pin reached tools/list and reaped its child after {elapsed:.3f}s. Recovery passed.")


if __name__ == "__main__":
    exercise(sys.argv[1])
