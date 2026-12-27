"""Synthetic stdio backend for the Rust integration test."""
import json
import os
import sys
from pathlib import Path


def send(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


assert "MCP_TEST_SECRET" not in os.environ
print("synthetic private stderr", file=sys.stderr)
cancellations = []
marker = Path(sys.argv[2])
for line in sys.stdin:
    message = json.loads(line)
    method = message["method"]
    if method == "notifications/cancelled":
        cancellations.append(message["params"]["requestId"])
        marker.with_suffix(".cancelled").write_text(str(len(cancellations)))
        continue
    if method == "notifications/initialized":
        continue
    if method == "initialize":
        result = {
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "fixture", "version": "1"},
        }
    elif method == "tools/list":
        result = {"tools": [
            {"name": name, "inputSchema": {"type": "object"}}
            for name in ["hang", "exit", "status", "hidden"]
        ]}
    else:
        name = message["params"]["name"]
        if name == "hang":
            marker.touch()
            send({"method": "notifications/message", "params": {"data": "private content"}})
            continue
        if name == "exit":
            sys.exit(12)
        if name == "hidden":
            raise AssertionError("hidden tool invoked")
        result = {"content": [], "structuredContent": {
            "pid": os.getpid(), "cancelled": cancellations, "argv": sys.argv[1:]
        }}
    send({"id": message["id"], "result": result})
