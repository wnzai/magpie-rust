"""macOS opt-in round trip with installed clients, two mock servers and a real gateway.

Run with python3 -IB tests/client_roundtrip.py MAGPIE_RUST CODEX OPENCODE GEMINI
Pass absolute executable paths. Requires Node on PATH for clients shipped as JS.
Does not install software. Use a clean test account, with no system keychain logins.
"""

import http.server
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading
import time

if sys.platform != "darwin" or not shutil.which("sandbox-exec"):
    sys.exit("This check needs macOS sandbox-exec for loopback-only requests.")
if len(sys.argv) != 5 or not __debug__:
    sys.exit(__doc__)
BIN, CODEX, OPEN, GEMINI = (str(pathlib.Path(x).absolute()) for x in sys.argv[1:])
node = shutil.which("node")
if not node:
    sys.exit("Node is required.")


class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers.get("content-length", "0"))
        body = self.rfile.read(n)
        if self.client_address[0] != "127.0.0.1":
            self.send_error(403)
            return
        try:
            data = json.loads(body)
        except ValueError:
            self.send_error(400)
            return
        answer = "BEFORE_OK" if self.server is prior else "LOCAL_OK"
        receipts.append(answer)
        if self.server is backend and data.get("model") != "demo-model":
            self.send_error(400)
            return
        if "generateContent" in self.path or "streamGenerateContent" in self.path:
            chunk = json.dumps(
                {
                    "candidates": [
                        {
                            "content": {"role": "model", "parts": [{"text": answer}]},
                            "index": 0,
                            "finishReason": "STOP",
                        }
                    ],
                    "usageMetadata": {
                        "promptTokenCount": 1,
                        "candidatesTokenCount": 1,
                        "totalTokenCount": 2,
                    },
                }
            )
            stream = "streamGenerateContent" in self.path
            raw = ("data: " + chunk + "\n\n" if stream else chunk).encode()
            self.send_response(200)
            self.send_header(
                "Content-Type", "text/event-stream" if stream else "application/json"
            )
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
            return
        if self.path.endswith("/responses"):
            out = {
                "id": "resp-local",
                "object": "response",
                "status": "completed",
                "model": data.get("model", "demo/m"),
                "output": [
                    {
                        "type": "message",
                        "id": "msg-local",
                        "status": "completed",
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": answer}],
                    }
                ],
                "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2},
            }
        else:
            out = {
                "id": "chat-local",
                "object": "chat.completion",
                "model": data.get("model", "demo/m"),
                "choices": [
                    {
                        "index": 0,
                        "message": {"role": "assistant", "content": answer},
                        "finish_reason": "stop",
                    }
                ],
                "usage": {
                    "prompt_tokens": 1,
                    "completion_tokens": 1,
                    "total_tokens": 2,
                },
            }
        if data.get("stream"):
            if self.path.endswith("/responses"):
                item = out["output"][0]
                item["content"][0].update(annotations=[], logprobs=[])
                out.update(
                    created_at=int(time.time()), error=None, incomplete_details=None
                )
                events = [
                    {
                        "type": "response.created",
                        "response": dict(out, status="in_progress", output=[]),
                    },
                    {
                        "type": "response.output_item.added",
                        "output_index": 0,
                        "item": dict(item, content=[], status="in_progress"),
                    },
                    {
                        "type": "response.content_part.added",
                        "output_index": 0,
                        "item_id": item["id"],
                        "content_index": 0,
                        "part": dict(item["content"][0], text=""),
                    },
                    {
                        "type": "response.output_text.delta",
                        "item_id": item["id"],
                        "output_index": 0,
                        "content_index": 0,
                        "delta": answer,
                        "logprobs": [],
                    },
                    {
                        "type": "response.output_text.done",
                        "item_id": item["id"],
                        "output_index": 0,
                        "content_index": 0,
                        "text": answer,
                    },
                    {
                        "type": "response.content_part.done",
                        "item_id": item["id"],
                        "output_index": 0,
                        "content_index": 0,
                        "part": item["content"][0],
                    },
                    {
                        "type": "response.output_item.done",
                        "output_index": 0,
                        "item": item,
                    },
                    {"type": "response.completed", "response": out},
                ]
                for i, evt in enumerate(events):
                    evt["sequence_number"] = i
            else:
                events = [
                    {
                        "id": "chat-local",
                        "object": "chat.completion.chunk",
                        "choices": [
                            {
                                "index": 0,
                                "delta": {"role": "assistant", "content": answer},
                                "finish_reason": None,
                            }
                        ],
                    },
                    {
                        "id": "chat-local",
                        "object": "chat.completion.chunk",
                        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                    },
                ]
            raw = "".join(
                (("event: " + e["type"] + "\n") if "type" in e else "")
                + "data: "
                + json.dumps(e)
                + "\n\n"
                for e in events
            )
            if not self.path.endswith("/responses"):
                raw += "data: [DONE]\n\n"
            raw = raw.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
        else:
            raw = json.dumps(out).encode()
            self.send_response(200)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

    def log_message(self, *a):
        pass


receipts = []
prior = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=prior.serve_forever, daemon=True).start()
backend = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=backend.serve_forever, daemon=True).start()
with tempfile.TemporaryDirectory(prefix="client-roundtrip-") as td:
    td = str(pathlib.Path(td).resolve())
    h = pathlib.Path(td)
    env = {
        "HOME": td,
        "TMPDIR": td,
        "XDG_CONFIG_HOME": td + "/.config",
        "XDG_CACHE_HOME": td + "/.cache",
        "XDG_STATE_HOME": td + "/.state",
        "XDG_DATA_HOME": td + "/.local/share",
        "CODEX_HOME": td + "/.codex",
        "PATH": os.path.dirname(node) + ":/usr/bin:/bin",
        "NO_COLOR": "1",
        "CI": "1",
        "MAGPIE_RUST_NO_UPDATE_CHECK": "1",
        "OPENCODE_DISABLE_AUTOUPDATE": "1",
        "OPENCODE_DISABLE_MODELS_FETCH": "1",
        "OPENCODE_DISABLE_DEFAULT_PLUGINS": "1",
        "GEMINI_CLI_NO_RELAUNCH": "true",
        "NO_PROXY": "127.0.0.1,localhost",
        "no_proxy": "127.0.0.1,localhost",
    }

    def run(*args, timeout=30):
        p = subprocess.run(
            [str(BIN), "--home", td, *args],
            check=False,
            stdin=subprocess.DEVNULL,
            env=env,
            cwd=td,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        if p.returncode:
            raise RuntimeError((args[0], p.returncode))
        return p

    run(
        "provider",
        "add",
        "demo",
        "--base-url",
        f"http://127.0.0.1:{backend.server_port}",
        "--api-key",
        "synthetic",
        "--models",
        "demo-model",
    )
    gw = subprocess.Popen(
        [str(BIN), "--home", td, "serve", "--listen", "127.0.0.1:0"],
        env=env,
        cwd=td,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        env["MAGPIE_RUST_LISTEN"] = json.loads(gw.stderr.readline())["address"]
        # Limit the clients to the two ephemeral test ports. The project is empty.
        port = int(env["MAGPIE_RUST_LISTEN"].split(":")[-1])
        policy = f'(version 1)(allow default)(deny network*)(allow network-outbound (remote ip "localhost:{port}") (remote ip "localhost:{prior.server_port}"))(deny file-write*)(allow file-write* (subpath {json.dumps(td)}) (literal "/dev/null"))'
        # Bind each client to the local provider, then issue one non-interactive request.
        configs = [
            (
                "codex",
                [
                    CODEX,
                    "exec",
                    "--skip-git-repo-check",
                    "--ephemeral",
                    "--color",
                    "never",
                    "Hello",
                ],
            ),
            ("opencode", [str(OPEN), "run", "--format", "json", "Hello"]),
            (
                "gemini",
                [GEMINI, "-p", "Hello", "--output-format", "text", "--skip-trust"],
            ),
        ]
        old = f"http://127.0.0.1:{prior.server_port}"
        originals = {
            ".codex/config.toml": f'model = "before"\nmodel_provider = "magpie-rust"\n[model_providers.magpie-rust]\nname="Original"\nbase_url="{old}/v1"\nwire_api="responses"\nrequires_openai_auth=false\n',
            ".config/opencode/opencode.json": json.dumps(
                {
                    "model": "before/model",
                    "provider": {
                        "before": {
                            "npm": "@ai-sdk/openai-compatible",
                            "name": "Before",
                            "options": {"apiKey": "fake", "baseURL": old + "/v1"},
                            "models": {"model": {"name": "model"}},
                        }
                    },
                }
            ),
            ".gemini/settings.json": json.dumps(
                {
                    "model": {"name": "gemini-2.5-flash"},
                    "security": {"auth": {"selectedType": "gemini-api-key"}},
                }
            ),
            ".gemini/.env": "GOOGLE_GEMINI_BASE_URL=" + old + "\nGEMINI_API_KEY=fake\n",
        }
        for fn, data in originals.items():
            path = h / fn
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_text(data)
        registry = h / ".config/magpie-rust/magpie.json"

        def routes():
            return json.loads(registry.read_bytes()).get("agent_routes", {})

        expected_routes = routes()
        for name, args in configs:
            for phase, expected in [
                ("before", "BEFORE_OK"),
                ("during", "LOCAL_OK"),
                ("after", "BEFORE_OK"),
            ]:
                if phase == "during":
                    # Some clients add metadata such as $schema on first startup.
                    snapshot = {k: (h / k).read_bytes() for k in originals}
                    run(name, "demo/demo-model")
                if phase == "after":
                    current = {k: (h / k).read_bytes() for k in originals}
                    current_routes = routes()
                    run("reset", name, "--dry-run")
                    assert routes() == current_routes
                    assert all((h / k).read_bytes() == v for k, v in current.items()), (
                        name
                    )
                    run("reset", name)
                    assert all(
                        (h / k).read_bytes() == v for k, v in snapshot.items()
                    ), name
                receipts.clear()
                p = subprocess.run(
                    ["/usr/bin/sandbox-exec", "-p", policy, *args],
                    check=False,
                    stdin=subprocess.DEVNULL,
                    env=env,
                    cwd=td,
                    capture_output=True,
                    text=True,
                    timeout=30,
                )
                assert (
                    p.returncode == 0
                    and expected in p.stdout
                    and set(receipts) == {expected}
                ), (name, phase, p.returncode, receipts)
                print(name, phase, "PASS", flush=True)
        run("reset")
        assert routes() == expected_routes, "Gateway routes were not restored"
    finally:
        gw.terminate()
        try:
            gw.wait(timeout=10)
        except subprocess.TimeoutExpired:
            gw.kill()
            gw.wait()
backend.shutdown()
prior.shutdown()
