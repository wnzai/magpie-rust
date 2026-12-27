"""Run with Python MCP 1.30.0 and a locally built magpie-rust."""
import asyncio
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client
from mcp.server.fastmcp import FastMCP, Image
from mcp.shared.exceptions import McpError
import uvicorn

server = FastMCP("fixture", streamable_http_path="/mcp")


@server.tool()
def echo(text: str) -> dict[str, str | int | bool]:
    return {"text": text, "pid": os.getpid(), "leaked": "MCP_TEST_SECRET" in os.environ}


@server.tool()
def picture() -> Image:
    return Image(data=b"image bytes", format="png")


@server.prompt()
def greet() -> str:
    return "hello"


@server.resource("test://fixture/hello")
def hello() -> str:
    return "hello"


async def exercise(binary):
    with tempfile.TemporaryDirectory() as home, socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        app = uvicorn.Server(uvicorn.Config(server.streamable_http_app(), log_level="error"))
        task = asyncio.create_task(app.serve(sockets=[sock]))
        try:
            while not app.started:
                if task.done():
                    await task
                    raise RuntimeError("HTTP fixture failed to start")
                await asyncio.sleep(0.01)
            args = ["--home", home, "mcp"]
            env = {"HOME": home, "MCP_TEST_SECRET": "synthetic"}
            if os.name == "nt":
                env["SystemRoot"] = os.environ["SystemRoot"]

            def cli(*command):
                subprocess.run([binary, *args, *command], env=env, check=True)

            cli("add", "local", "--", sys.executable, str(Path(__file__).resolve()), "--backend")
            cli("add", "remote", "--url", f"http://127.0.0.1:{port}/mcp")
            cli("policy", "local", "--client", "codex", "--allow", "echo", "--limit", "2")
            await asyncio.to_thread(cli, "doctor", "--probe", "--json")
            cli("pin", "local")
            await asyncio.to_thread(cli, "pin", "remote")
            params = StdioServerParameters(
                command=binary, args=[*args, "serve", "--client", "codex"], env=env
            )
            async with stdio_client(params) as (read, write), ClientSession(read, write) as client:
                init = await client.initialize()
                assert init.protocolVersion == "2025-11-25"
                await client.send_ping()
                tools = await client.list_tools()
                assert [t.name for t in tools.tools] == ["local__echo", "remote__echo", "remote__picture"]
                pids = []
                for name in ["local__echo", "remote__echo", "local__echo"]:
                    result = await client.call_tool(name, {"text": "hello"})
                    data = result.structuredContent
                    assert data["text"] == "hello" and not data["leaked"]
                    pids.append(data["pid"])
                assert pids[0] == pids[2] and pids[1] == os.getpid() and pids[0] != pids[1]
                image = await client.call_tool("remote__picture")
                assert image.content[0].data == "aW1hZ2UgYnl0ZXM="
                assert len((await client.list_prompts()).prompts) == 2
                assert (await client.get_prompt("local__greet")).messages[0].content.text == "hello"
                resources = (await client.list_resources()).resources
                assert len(resources) == 2 and resources[0].uri != resources[1].uri
                for resource in resources:
                    assert (await client.read_resource(resource.uri)).contents[0].text == "hello"
                for denied in ["local__picture", "local__echo"]:
                    try:
                        await client.call_tool(denied, {"text": "hello"})
                    except McpError as exc:
                        assert exc.error.code == -32000
                    else:
                        raise AssertionError(f"{denied} should be blocked")
                print(f"SDK {init.protocolVersion}, stdio PID {pids[0]} reused, HTTP PID {pids[1]}")
            if os.name == "posix":
                try:
                    os.kill(pids[0], 0)
                except ProcessLookupError:
                    print("stdio PID reaped on EOF")
                else:
                    raise AssertionError("stdio process still running")
        finally:
            app.should_exit = True
            await task


if __name__ == "__main__":
    if sys.argv[1] == "--backend":
        server.run()
    else:
        asyncio.run(asyncio.wait_for(exercise(str(Path(sys.argv[1]).resolve())), 45))
