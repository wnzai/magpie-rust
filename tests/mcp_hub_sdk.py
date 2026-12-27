"""Run with Python MCP 1.30.0 on macOS/Linux and a locally built magpie-rust."""
import asyncio
from contextlib import AsyncExitStack
from pathlib import Path
import subprocess
import sys

import httpx
from mcp import ClientSession
from mcp.client.streamable_http import streamable_http_client
from mcp.shared.exceptions import McpError

from mcp_hub import gone, hub, wait_for


def rss(pid):
    return int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)]))


def children(pid):
    result = subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, check=False)
    assert result.returncode in [0, 1]
    return {int(child) for child in result.stdout.split()}


async def exercise(binary, shared):
    with hub(binary) as (cli, _, tokens, proc, url):
        fixture = Path(__file__).with_name("mcp_sdk.py").resolve()
        args = ["--share-stateless"] if shared else []
        cli("add", "local", "--client", "codex", "--client", "claude", *args,
            "--", sys.executable, str(fixture), "--backend")
        cli("policy", "local", "--client", "codex", "--allow", "echo", "--limit", "1")
        cli("policy", "local", "--client", "claude", "--allow", "echo", "--allow", "picture")
        async with AsyncExitStack() as stack:
            clients = []
            sessions = []
            for token in tokens.values():
                http = await stack.enter_async_context(httpx.AsyncClient(
                    headers={"Authorization": "Bearer " + token}, trust_env=False))
                read, write, session_id = await stack.enter_async_context(
                    streamable_http_client(url, http_client=http))
                client = await stack.enter_async_context(ClientSession(read, write))
                init = await client.initialize()
                assert init.protocolVersion == "2025-11-25"
                clients.append(client)
                sessions.append(session_id())
            assert sessions[0] and sessions[1] and sessions[0] != sessions[1]
            assert not children(proc.pid)
            print(f"hub before discovery: {rss(proc.pid)} KiB")
            a, b = clients
            tools = await asyncio.gather(a.list_tools(), b.list_tools())
            assert [[tool.name for tool in result.tools] for result in tools] == [
                ["local__echo"], ["local__echo", "local__picture"]]
            replies = await asyncio.gather(
                a.call_tool("local__echo", {"text": "codex"}),
                b.call_tool("local__echo", {"text": "claude"}))
            data = [reply.structuredContent for reply in replies]
            assert [d["text"] for d in data] == ["codex", "claude"]
            assert not any(d["leaked"] for d in data)
            pids = {d["pid"] for d in data}
            assert len(pids) == (1 if shared else 2)
            assert children(proc.pid) == pids
            for denied in ["local__picture", "local__echo"]:
                try:
                    await a.call_tool(denied, {"text": "blocked"})
                except McpError as exc:
                    assert exc.error.code == -32000
                else:
                    raise AssertionError("policy bypass")
            assert (await b.call_tool("local__picture")).content[0].data == "aW1hZ2UgYnl0ZXM="
            assert (await a.get_prompt("local__greet")).messages[0].content.text == "hello"
            uri = (await b.list_resources()).resources[0].uri
            assert (await b.read_resource(uri)).contents[0].text == "hello"
            backend_rss = [rss(pid) for pid in sorted(pids)]
            print(f"shared={shared} hub PID={proc.pid} RSS={rss(proc.pid)} KiB "
                  f"children={sorted(pids)} RSS={backend_rss} KiB")
        wait_for(lambda: all(gone(pid) for pid in pids))
        assert not children(proc.pid)
        print("DELETE reaped all backends")


async def main():
    for shared in [False, True]:
        await exercise(sys.argv[1], shared)


if __name__ == "__main__":
    asyncio.run(asyncio.wait_for(main(), 45))
