"""Official Python MCP 1.30.0. Use with a locally built magpie-rust."""
import asyncio
from contextlib import AsyncExitStack
import os
from pathlib import Path
import sys
import tempfile

import httpx
from mcp import ClientSession, StdioServerParameters, types
from mcp.client.stdio import stdio_client
from mcp.client.streamable_http import streamable_http_client
from mcp.shared.exceptions import McpError

from mcp_hub import hub


async def exercise(client, notifications):
    init = await client.initialize()
    assert init.capabilities.tools.listChanged
    initial = await client.list_tools()
    assert [tool.name for tool in initial.tools] == ["find_tools"]
    assert initial.tools[0].annotations.readOnlyHint
    try:
        await client.call_tool("demo__echo", {"text": "hidden"})
    except McpError as err:
        assert err.error.code == -32000
    else:
        raise AssertionError("unsearched tool accepted")
    found = await client.call_tool("find_tools", {"server": "demo", "query": "echo"})
    assert not found.isError and "demo__echo" in found.content[0].text
    await asyncio.wait_for(notifications.wait(), 3)
    # A host with a fixed initial list would still know only find_tools here.
    assert [tool.name for tool in initial.tools] == ["find_tools"]
    refreshed = await client.list_tools()
    assert [tool.name for tool in refreshed.tools] == ["find_tools", "demo__echo"]
    assert refreshed.tools[1].inputSchema["properties"]["text"]["type"] == "string"
    reply = await client.call_tool("demo__echo", {"text": "native"})
    assert reply.structuredContent["text"] == "native"
    assert not reply.structuredContent["leaked"]


async def main(binary):
    fixture = Path(__file__).with_name("mcp_sdk.py").resolve()
    backend = ["add", "demo", "--", sys.executable, str(fixture), "--backend"]
    with tempfile.TemporaryDirectory() as home:
        args = ["--home", home, "mcp"]
        env = {"HOME": home, "PATH": os.environ["PATH"]}
        proc = await asyncio.create_subprocess_exec(binary, *args, *backend, env=env)
        assert await proc.wait() == 0
        params = StdioServerParameters(command=binary, args=[*args, "serve", "--client",
                                      "codex", "--on-demand"], env=env)
        changed, notice = subscriber()

        async with stdio_client(params) as streams:
            async with ClientSession(*streams, message_handler=notice) as client:
                await exercise(client, changed)
        print("stdio: list_changed received, native tool after explicit refresh")
    with hub(binary, on_demand=True) as (cli, _, tokens, _, url):
        cli(*backend)
        async with AsyncExitStack() as stack:
            sessions = []
            for token in tokens.values():
                http = await stack.enter_async_context(httpx.AsyncClient(
                    headers={"Authorization": "Bearer " + token}, trust_env=False))
                read, write, _ = await stack.enter_async_context(
                    streamable_http_client(url, http_client=http))
                changed, notice = subscriber()
                client = await stack.enter_async_context(ClientSession(read, write, message_handler=notice))
                sessions.append((client, changed))
            await asyncio.gather(*(exercise(*session) for session in sessions))
        print("HTTP: two sessions received list_changed, native tool after explicit refresh")


def subscriber():
    changed = asyncio.Event()

    async def notice(message):
        if isinstance(message, types.ServerNotification) and isinstance(
                message.root, types.ToolListChangedNotification):
            changed.set()

    return changed, notice


if __name__ == "__main__":
    asyncio.run(asyncio.wait_for(main(str(Path(sys.argv[1]).resolve())), 30))
