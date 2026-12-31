"""Run the one-second MCP hub pin/revoke sequence from mcp_hub.py."""
import os
from pathlib import Path
import sys
import tempfile

from mcp_hub import hub


def run(binary):
    with hub(binary, idle=2) as (cli, root, tokens, proc, url):
        marker = root / "starts"
        fixture = ["--", sys.executable, str(Path(__file__).resolve()), "--backend", str(marker)]
        share = ["--share-stateless", "--client", "codex", "--client", "claude"]
        cli("add", "s", *share, "--timeout", "1", *fixture)
        cli("policy", "s", "--client", "codex", "--allow", "echo", "--allow", "pair")
        cli("pin", "s")
        marker.with_suffix(".drift").touch()
        cli("pin", "s", "--revoke")
        cli("remove", "s")
    print("MCP hub one-second pin/revoke passed")


if __name__ == "__main__":
    run(sys.argv[1])
