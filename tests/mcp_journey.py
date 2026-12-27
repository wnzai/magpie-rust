#!/usr/bin/env python3
"""Offline release-CLI acceptance test for the local-plugin MCP journey.

End-to-end user-runnable gate against any published or locally built `magpie-rust`
binary and an explicit absolute Bun executable:
  minimal deterministic local plugin -> inspect -> trust -> enable
  -> mcp add --plugin -> strict mcp doctor --probe
  -> isolated temp projects for all 6 clients (preview -> connect -> status)
  -> launch stdio directly from each generated client config
  -> tools/list (0 executions) + 1 explicit tools/call (exact result + Bun check)
  -> plugin disable enforcement -> disconnect (preserving existing user content)
  -> mcp remove -> plugin uninstall

Usage:
  python3 -IB tests/mcp_journey.py <magpie-rust-binary> <absolute-bun-path>
"""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import tempfile
import time

try:
    import tomllib
except ImportError:  # Python < 3.11 fallback for Codex TOML
    tomllib = None

CLIENTS = ("openwork", "opencode", "claude", "codex", "gemini", "cursor")
FORBIDDEN_APPROVAL_KEYS = frozenset({
    "trust", "permission", "approval_policy", "sandbox_mode",
    "enableAllProjectMcpServers", "autoApprove", "alwaysAllow",
})
PROTOCOL_VERSION = "2025-03-26"
SERVER_NAME = "math"
PLUGIN_NAME = "calc"
TOOL_NAME = f"{SERVER_NAME}__{PLUGIN_NAME}_add"


class Failure(AssertionError):
    pass


def require(cond, message):
    if not cond:
        raise Failure(message)


def resolve_binary(raw):
    path = Path(raw)
    require(path.exists() and path.is_file(), f"magpie-rust binary not found: {raw}")
    require(os.access(path, os.X_OK), f"magpie-rust binary is not executable: {raw}")
    return path.parent.resolve() / path.name  # preserve leaf symlink (e.g. Homebrew)


def resolve_bun(raw):
    path = Path(raw)
    require(path.is_absolute(), f"Bun path must be absolute, got: {raw}")
    require(path.exists() and path.is_file(), f"Bun executable not found: {raw}")
    require(os.access(path, os.X_OK), f"Bun path is not executable: {raw}")
    return path


def strip_jsonc(text):
    """Strip // comments, /* */ comments, and trailing commas outside JSON strings."""
    tokens, i, n = [], 0, len(text)
    while i < n:
        ch = text[i]
        if ch == '"':
            j = i + 1
            while j < n:
                if text[j] == "\\":
                    j += 2
                elif text[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            tokens.append(("str", text[i:j]))
            i = j
        elif text.startswith("//", i):
            nl = text.find("\n", i + 2)
            i = n if nl < 0 else nl
        elif text.startswith("/*", i):
            end = text.find("*/", i + 2)
            require(end >= 0, "unterminated /* */ comment in JSONC")
            i = end + 2
        else:
            tokens.append(("raw", ch))
            i += 1
    out = []
    for idx, (kind, val) in enumerate(tokens):
        if kind == "raw" and val == ",":
            k = idx + 1
            while k < len(tokens) and tokens[k][0] == "raw" and tokens[k][1] in " \t\r\n":
                k += 1
            if k < len(tokens) and tokens[k] in (("raw", "}"), ("raw", "]")):
                continue
        out.append(val)
    return "".join(out)


def parse_jsonc(text):
    try:
        return json.loads(strip_jsonc(text))
    except json.JSONDecodeError as exc:
        raise Failure(f"invalid JSON/JSONC content: {exc}\n{text}") from exc


def parse_toml(text):
    if tomllib is not None:
        return tomllib.loads(text)
    # Minimal stdlib fallback for Codex config.toml on Python < 3.11.
    root, current, lines, idx = {}, None, text.splitlines(), 0
    current = root

    def uncomment(line):
        in_dq = in_sq = False
        for i, ch in enumerate(line):
            if in_dq:
                if ch == '"' and (i == 0 or line[i - 1] != "\\"):
                    in_dq = False
            elif in_sq:
                if ch == "'":
                    in_sq = False
            elif ch == '"':
                in_dq = True
            elif ch == "'":
                in_sq = True
            elif ch == "#":
                return line[:i]
        return line

    while idx < len(lines):
        line = uncomment(lines[idx]).strip()
        idx += 1
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            current = root
            for part in line[1:-1].split("."):
                current = current.setdefault(part.strip().strip('"').strip("'"), {})
            continue
        require("=" in line, f"unexpected TOML line: {line!r}")
        key, rhs = (p.strip() for p in line.split("=", 1))
        while rhs.startswith("[") and rhs.count("[") > rhs.count("]"):
            require(idx < len(lines), "unterminated TOML array")
            rhs += "\n" + uncomment(lines[idx]).strip()
            idx += 1
        key = key.strip('"').strip("'")
        if rhs.startswith(('"', "[")):
            val = json.loads(strip_jsonc(rhs))
        elif rhs.startswith("'") and rhs.endswith("'"):
            val = rhs[1:-1]
        elif rhs in ("true", "false"):
            val = rhs == "true"
        elif re.fullmatch(r"-?\d+", rhs):
            val = int(rhs)
        else:
            raise Failure(f"unsupported TOML value: {rhs!r}")
        current[key] = val
    return root


def assert_no_approval_keys(obj, where):
    if isinstance(obj, dict):
        for k, v in obj.items():
            require(k not in FORBIDDEN_APPROVAL_KEYS, f"forbidden auto-approval key {k!r} in {where}")
            assert_no_approval_keys(v, f"{where}.{k}")
    elif isinstance(obj, list):
        for i, item in enumerate(obj):
            assert_no_approval_keys(item, f"{where}[{i}]")


def seed_client_project(client, project_dir):
    """Seed realistic pre-existing user config (comments, extra keys, user server)."""
    project_dir.mkdir(parents=True, exist_ok=True)
    if client == "openwork":
        rel = Path("opencode.jsonc")
        content = (
            "// user openwork comment\n{\n"
            '  "userNote": "keep-openwork",\n  "mcp": {\n'
            '    /* keep user server */\n    "user_keep": {\n'
            '      "type": "local",\n      "command": ["echo", "keep-openwork"]\n'
            "    }\n  }\n}\n"
        )
        markers = ("// user openwork comment", "/* keep user server */", '"userNote": "keep-openwork"', '"user_keep"')
    elif client == "opencode":
        rel = Path("opencode.jsonc")
        content = (
            "// user opencode v2 comment\n{\n"
            '  "userNote": "keep-opencode",\n  "mcp": {\n    "servers": {\n'
            '      /* keep user server */\n      "user_keep": {\n'
            '        "type": "local",\n        "command": ["echo", "keep-opencode"]\n'
            "      }\n    }\n  }\n}\n"
        )
        markers = ("// user opencode v2 comment", "/* keep user server */", '"userNote": "keep-opencode"', '"user_keep"')
    elif client == "codex":
        rel = Path(".codex/config.toml")
        content = (
            '# user codex comment\nmodel = "keep-codex"\n\n'
            '[mcp_servers.user_keep]\ncommand = "echo"\nargs = ["keep-codex"]\n'
        )
        markers = ("# user codex comment", 'model = "keep-codex"', "[mcp_servers.user_keep]")
    else:
        spec = {
            "claude": (Path(".mcp.json"), "userMeta"),
            "gemini": (Path(".gemini/settings.json"), "theme"),
            "cursor": (Path(".cursor/mcp.json"), "userMeta"),
        }[client]
        rel, extra_key = spec
        content = (
            "{\n"
            f'  "{extra_key}": "keep-{client}",\n'
            '  "mcpServers": {\n    "user_keep": {\n'
            f'      "command": "echo",\n      "args": ["keep-{client}"]\n'
            "    }\n  }\n}\n"
        )
        markers = (f'"{extra_key}": "keep-{client}"', '"user_keep"')
    path = project_dir / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path, content, markers


def extract_servers(client, raw_text):
    doc = parse_toml(raw_text) if client == "codex" else parse_jsonc(raw_text)
    assert_no_approval_keys(doc, f"{client} config")
    if client == "codex":
        servers = doc.get("mcp_servers")
    elif client == "openwork":
        servers = doc.get("mcp")
        require(not isinstance(servers, dict) or "servers" not in servers, "openwork unexpectedly nested mcp.servers")
    elif client == "opencode":
        servers = doc.get("mcp", {}).get("servers")
    else:
        servers = doc.get("mcpServers")
    require(isinstance(servers, dict), f"{client} missing MCP server map in config")
    require("user_keep" in servers, f"{client} lost pre-existing user_keep server")
    return servers


def parse_generated_argv(client, raw_text):
    servers = extract_servers(client, raw_text)
    require("magpie-rust" in servers, f"{client} missing magpie-rust entry")
    entry = servers["magpie-rust"]
    if client in ("openwork", "opencode"):
        require(entry.get("type") == "local", f"{client} entry type != local: {entry!r}")
        argv = entry.get("command")
        require(isinstance(argv, list) and len(argv) >= 2 and all(isinstance(a, str) for a in argv),
                f"invalid {client} command array: {entry!r}")
        return argv
    cmd, args = entry.get("command"), entry.get("args")
    require(isinstance(cmd, str) and isinstance(args, list) and all(isinstance(a, str) for a in args),
            f"invalid {client} entry: {entry!r}")
    return [cmd, *args]


class StdioMcpSession:
    """Timeout-bounded JSON-RPC over stdio session with process-group reaping."""

    def __init__(self, argv, cwd, env, timeout):
        self.argv = argv
        self.timeout = timeout
        self._buf = bytearray()
        kwargs = dict(
            cwd=str(cwd), env=env, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
        )
        if os.name == "posix":
            kwargs["start_new_session"] = True
        self.proc = subprocess.Popen(argv, **kwargs)
        self._stdout_fd = self.proc.stdout.fileno()

    def send(self, payload):
        raw = (json.dumps(payload, separators=(",", ":")) + "\n").encode("utf-8")
        try:
            self.proc.stdin.write(raw)
            self.proc.stdin.flush()
        except BrokenPipeError as exc:
            raise Failure(f"stdio pipe closed early for {self.argv}: {self._stderr_snippet()}") from exc

    def recv(self, expected_id):
        deadline = time.monotonic() + self.timeout
        while True:
            nl = self._buf.find(b"\n")
            if nl >= 0:
                line = bytes(self._buf[:nl]).decode("utf-8", errors="replace").strip()
                del self._buf[:nl + 1]
                if not line:
                    continue
                try:
                    msg = json.loads(line)
                except json.JSONDecodeError as exc:
                    raise Failure(f"non-JSON line from MCP stdio: {line!r}") from exc
                if "id" not in msg:
                    continue
                require(msg.get("id") == expected_id, f"unexpected JSON-RPC id: expected {expected_id!r}, got {msg!r}")
                return msg
            remaining = deadline - time.monotonic()
            require(
                remaining > 0,
                f"timed out after {self.timeout}s waiting for JSON-RPC id={expected_id!r}; stderr={self._stderr_snippet()!r}",
            )
            if not select.select([self._stdout_fd], [], [], remaining)[0]:
                continue
            chunk = os.read(self._stdout_fd, 65536)
            require(
                bool(chunk),
                f"MCP stdio EOF before reply id={expected_id!r} (rc={self.proc.poll()}); stderr={self._stderr_snippet()!r}",
            )
            self._buf.extend(chunk)

    def request(self, req_id, method, params):
        self.send({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
        return self.recv(req_id)

    def initialize(self):
        reply = self.request("init", "initialize", {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "mcp-journey-acceptance", "version": "1.0"},
        })
        require("error" not in reply, f"initialize error: {reply}")
        require(isinstance(reply.get("result", {}).get("protocolVersion"), str), f"missing protocolVersion: {reply}")
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def _stderr_snippet(self):
        if self.proc.stderr is None or self.proc.stderr.closed:
            return ""
        fd, chunks = self.proc.stderr.fileno(), []
        while sum(len(c) for c in chunks) < 4096 and select.select([fd], [], [], 0.05)[0]:
            data = os.read(fd, 4096)
            if not data:
                break
            chunks.append(data)
        return b"".join(chunks).decode("utf-8", errors="replace").strip()

    def _close_pipes(self):
        for s in (self.proc.stdin, self.proc.stdout, self.proc.stderr):
            if s is not None and not s.closed:
                try:
                    s.close()
                except OSError:
                    pass

    def close_clean(self):
        if self.proc.stdin and not self.proc.stdin.closed:
            self.proc.stdin.close()
        try:
            rc = self.proc.wait(timeout=self.timeout)
        except subprocess.TimeoutExpired as exc:
            self.force_reap()
            raise Failure(f"MCP stdio server did not exit within {self.timeout}s after EOF") from exc
        stderr = self.proc.stderr.read().decode("utf-8", errors="replace").strip() if self.proc.stderr else ""
        self._close_pipes()
        require(rc == 0, f"MCP stdio server exited with code {rc}; stderr={stderr!r}")

    def force_reap(self):
        if self.proc.poll() is None:
            for sig_name, wait_s in (("SIGTERM", 2), ("SIGKILL", 5)):
                try:
                    if os.name == "posix":
                        os.killpg(self.proc.pid, getattr(signal, sig_name))
                    else:
                        (self.proc.terminate if sig_name == "SIGTERM" else self.proc.kill)()
                    self.proc.wait(timeout=wait_s)
                    break
                except ProcessLookupError:
                    break
                except subprocess.TimeoutExpired:
                    continue
        self._close_pipes()


@contextmanager
def open_stdio_session(argv, cwd, env, timeout):
    session = StdioMcpSession(argv, cwd, env, timeout)
    try:
        yield session
        session.close_clean()
    except Exception:
        session.force_reap()
        raise


def read_call_log(log_path):
    if not log_path.exists():
        return []
    return [json.loads(line) for line in log_path.read_text(encoding="utf-8").splitlines() if line.strip()]


def run_cmd(argv, env, timeout, expect_ok=True):
    try:
        res = subprocess.run(
            argv, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=timeout,
        )
    except subprocess.TimeoutExpired as exc:
        raise Failure(f"command timed out after {timeout}s: {argv}") from exc
    if expect_ok and res.returncode != 0:
        raise Failure(f"command failed (rc={res.returncode}): {argv}\nstdout: {res.stdout}\nstderr: {res.stderr}")
    if not expect_ok and res.returncode == 0:
        raise Failure(f"command unexpectedly succeeded: {argv}\nstdout: {res.stdout}\nstderr: {res.stderr}")
    return res


def run_journey(binary, bun_path, timeout):
    started = time.monotonic()
    clean_env = {"SystemRoot": os.environ["SystemRoot"]} if os.name == "nt" and "SystemRoot" in os.environ else {}
    cli_ver = run_cmd([str(binary), "--version"], env=clean_env, timeout=timeout).stdout.strip()
    bun_ver = run_cmd([str(bun_path), "--version"], env=clean_env, timeout=timeout).stdout.strip()
    require(cli_ver.startswith("magpie-rust "), f"unexpected binary --version: {cli_ver!r}")
    require(bool(bun_ver), "Bun --version returned empty output")

    with tempfile.TemporaryDirectory(prefix="magpie-mcp-journey-") as tmp:
        root = Path(tmp)
        home, plugin_dir, call_log = root / "home", root / "plugin", root / "tool-calls.jsonl"
        home.mkdir()
        plugin_dir.mkdir()

        # Expose ONLY the passed absolute Bun executable on PATH.
        bun_name = "bun.exe" if os.name == "nt" else "bun"
        if os.name == "posix":
            bun_dir = root / "bun-bin"
            bun_dir.mkdir()
            (bun_dir / bun_name).symlink_to(bun_path)
        else:
            require(bun_path.name.lower() == bun_name, f"expected {bun_name}, got: {bun_path}")
            bun_dir = bun_path.parent

        base_env = {**clean_env, "HOME": str(home), "TMPDIR": str(home), "XDG_CONFIG_HOME": str(home / "xdg")}
        bun_env = {**base_env, "PATH": str(bun_dir)}

        def cli(*args, with_bun=False, expect_ok=True):
            return run_cmd(
                [str(binary), "--home", str(home), *args],
                env=bun_env if with_bun else base_env,
                timeout=timeout,
                expect_ok=expect_ok,
            )

        def cli_json(*args, with_bun=False, expect_ok=True):
            res = cli(*args, with_bun=with_bun, expect_ok=expect_ok)
            try:
                return json.loads(res.stdout), res
            except json.JSONDecodeError as exc:
                raise Failure(f"invalid JSON from {args}: {exc}\nstdout: {res.stdout}\nstderr: {res.stderr}") from exc

        # 1. Minimal deterministic offline local plugin.
        (plugin_dir / "package.json").write_text(
            json.dumps({"name": "journey-calc", "version": "0.1.0", "type": "module", "exports": {".": "./index.mjs"}}) + "\n",
            encoding="utf-8",
        )
        plugin_index = plugin_dir / "index.mjs"
        plugin_index.write_text(
            'import { appendFileSync } from "node:fs";\n'
            f"const LOG = {json.dumps(str(call_log))};\n"
            "export default () => ({ tool: { add: {\n"
            '  description: "Deterministic integer addition",\n'
            '  args: { type: "object", properties: { a: { type: "integer" }, b: { type: "integer" }, client: { type: "string" } }, required: ["a", "b", "client"] },\n'
            "  execute({ a, b, client }) {\n"
            "    const sum = a + b;\n"
            '    appendFileSync(LOG, JSON.stringify({ a, b, client, sum, bun: process.execPath }) + "\\n");\n'
            "    return `${client}:${a}+${b}=${sum}`;\n"
            "  }\n"
            "} } });\n",
            encoding="utf-8",
        )
        original_index = plugin_index.read_text(encoding="utf-8")

        # 2. Review (inspect), trust (starts disabled), enable.
        inspected, _ = cli_json("plugin", "host", "--json", "inspect", str(plugin_dir))
        digest = inspected.get("sha256", "")
        require(re.fullmatch(r"[0-9a-f]{64}", digest) is not None, f"invalid inspect sha256: {inspected}")
        require(inspected.get("package") == "journey-calc" and inspected.get("version") == "0.1.0", f"unexpected inspect: {inspected}")
        require(not call_log.exists(), "inspect executed plugin code")

        trusted, _ = cli_json("plugin", "host", "--json", "trust", "--name", PLUGIN_NAME, str(plugin_dir), "--sha256", digest)
        require(trusted.get("action") == "trusted_disabled", f"unexpected trust: {trusted}")
        listed, _ = cli_json("plugin", "host", "--json", "list")
        require(len(listed.get("plugins", [])) == 1 and listed["plugins"][0].get("status") == "disabled", f"not disabled after trust: {listed}")

        enabled, _ = cli_json("plugin", "host", "--json", "enable", "--name", PLUGIN_NAME)
        require(enabled.get("action") == "enabled", f"unexpected enable: {enabled}")
        listed, _ = cli_json("plugin", "host", "--json", "list")
        require(listed["plugins"][0].get("status") == "enabled", f"not enabled: {listed}")
        require(not call_log.exists(), "trust/enable executed plugin code")

        # 3. Register MCP route via `mcp add --plugin` for all 6 clients.
        add_args = ["mcp", "add", SERVER_NAME, "--plugin", PLUGIN_NAME]
        for client in CLIENTS:
            add_args.extend(["--client", client])
        add_out = cli(*add_args).stdout
        require(f"mcp doctor --probe {SERVER_NAME} --json" in add_out, f"missing doctor hint:\n{add_out}")
        for client in CLIENTS:
            require(f"mcp-client preview {client} --project ." in add_out, f"missing preview hint for {client}:\n{add_out}")
        require(str(home) not in add_out, "mcp add leaked --home path")

        # 4. Strict doctor probe (discovers 1 tool across all 6 clients with 0 executions).
        rows, _ = cli_json("mcp", "doctor", "--probe", SERVER_NAME, "--json", "--strict", with_bun=True)
        require(isinstance(rows, list) and len(rows) == 1, f"unexpected doctor rows: {rows}")
        row = rows[0]
        require(row.get("name") == SERVER_NAME and row.get("state") == "ok" and row.get("why") is None and row.get("detail") is None,
                f"strict probe failed: {row}")
        require(row.get("tools") == 1, f"expected 1 tool in strict probe: {row}")
        for client in CLIENTS:
            require(row.get("clients", {}).get(client) == 1, f"missing visibility for {client}: {row}")
        require(not call_log.exists(), "mcp doctor --probe executed plugin tool")

        # 5. All 6 clients in independent temporary projects: preview, connect, actual stdio launch.
        client_state, expected_calls = {}, []
        for idx, client in enumerate(CLIENTS, start=1):
            project_dir = root / "projects" / client
            cfg_path, original_text, markers = seed_client_project(client, project_dir)

            preview, _ = cli_json("mcp-client", "preview", client, "--project", str(project_dir), "--json")
            p_entry = preview["clients"][0]
            require(p_entry.get("client") == client and p_entry.get("status") == "added" and p_entry.get("would_write") is True,
                    f"{client} preview mismatch: {p_entry}")
            require(os.path.realpath(p_entry["path"]) == os.path.realpath(cfg_path), f"{client} path mismatch: {p_entry}")
            require(cfg_path.read_text(encoding="utf-8") == original_text, f"{client} preview wrote to disk")

            connected, _ = cli_json("mcp-client", "connect", client, "--project", str(project_dir), "--json")
            require(connected["clients"][0].get("status") == "added", f"{client} connect mismatch: {connected}")

            written_text = cfg_path.read_text(encoding="utf-8")
            if isinstance(p_entry.get("preview_content"), str):
                require(written_text == p_entry["preview_content"], f"{client} written config differs from preview")
            for marker in markers:
                require(marker in written_text, f"{client} connect dropped user marker {marker!r}")

            status_entry = cli_json("mcp-client", "status", client, "--project", str(project_dir), "--json")[0]["clients"][0]
            require(status_entry.get("connected") is True and status_entry.get("status") == "connected",
                    f"{client} status mismatch: {status_entry}")

            argv = parse_generated_argv(client, written_text)
            require(Path(argv[0]).is_absolute() and os.path.realpath(argv[0]) == os.path.realpath(binary),
                    f"{client} generated command mismatch: {argv}")
            require(argv[-4:] == ["mcp", "serve", "--client", client], f"{client} serve args mismatch: {argv}")
            require("--home" in argv, f"{client} missing --home in generated args: {argv}")
            home_arg = argv[argv.index("--home") + 1]
            require(Path(home_arg).is_absolute() and os.path.realpath(home_arg) == os.path.realpath(home),
                    f"{client} --home mismatch: {home_arg!r} vs {str(home)!r}")

            calls_before = len(read_call_log(call_log))
            a, b = 10 + idx, 30 + idx
            expected_text = f"{client}:{a}+{b}={a + b}"
            with open_stdio_session(argv, cwd=project_dir, env=bun_env, timeout=timeout) as session:
                session.initialize()
                list_reply = session.request(1, "tools/list", {})
                require("error" not in list_reply, f"{client} tools/list error: {list_reply}")
                names = [t.get("name") for t in list_reply.get("result", {}).get("tools", [])]
                require(names == [TOOL_NAME], f"{client} expected [{TOOL_NAME}], got {names}")
                require(len(read_call_log(call_log)) == calls_before, f"{client} tools/list invoked plugin execute")

                call_reply = session.request(2, "tools/call", {"name": TOOL_NAME, "arguments": {"a": a, "b": b, "client": client}})
                require("error" not in call_reply, f"{client} tools/call JSON-RPC error: {call_reply}")
                res = call_reply.get("result", {})
                require(res.get("isError") is not True, f"{client} tools/call returned isError: {call_reply}")
                content = res.get("content", [])
                require(len(content) == 1 and content[0].get("type") == "text" and content[0].get("text") == expected_text,
                        f"{client} unexpected call output: {call_reply}")

            expected_calls.append({"a": a, "b": b, "client": client, "sum": a + b})
            actual_calls = read_call_log(call_log)
            require(len(actual_calls) == len(expected_calls), f"{client} call count mismatch")
            latest = actual_calls[-1]
            require({k: latest.get(k) for k in ("a", "b", "client", "sum")} == expected_calls[-1], f"{client} log mismatch: {latest}")
            require(isinstance(latest.get("bun"), str) and os.path.realpath(latest["bun"]) == os.path.realpath(bun_path),
                    f"{client} executed wrong Bun: {latest.get('bun')!r} vs {str(bun_path)!r}")
            client_state[client] = (project_dir, cfg_path, original_text, markers, argv)

        # 6. Disable plugin -> strict doctor fails & wired client stdio blocks calls.
        require(cli_json("plugin", "host", "--json", "disable", "--name", PLUGIN_NAME)[0].get("action") == "disabled",
                "disable action mismatch")
        d_rows, _ = cli_json("mcp", "doctor", "--probe", SERVER_NAME, "--json", "--strict", with_bun=True, expect_ok=False)
        require(len(d_rows) == 1 and d_rows[0].get("state") == "error" and d_rows[0].get("detail") == "plugin_disabled" and d_rows[0].get("tools") == 0,
                f"disabled strict probe mismatch: {d_rows}")

        c_proj, _, _, _, c_argv = client_state["claude"]
        with open_stdio_session(c_argv, cwd=c_proj, env=bun_env, timeout=timeout) as session:
            session.initialize()
            require(session.request(1, "tools/list", {}).get("result", {}).get("tools") == [],
                    "disabled plugin still exposed tools")
            call_after = session.request(2, "tools/call", {"name": TOOL_NAME, "arguments": {"a": 1, "b": 2, "client": "claude"}})
            require(("error" in call_after) or (call_after.get("result", {}).get("isError") is True),
                    f"disabled plugin unexpectedly executed tools/call: {call_after}")
        require(len(read_call_log(call_log)) == len(expected_calls), "disabled plugin executed tool code")

        # 7. Disconnect all 6 clients and verify existing user content is preserved.
        for client in CLIENTS:
            project_dir, cfg_path, original_text, markers, _ = client_state[client]
            d_entry = cli_json("mcp-client", "disconnect", client, "--project", str(project_dir), "--json")[0]["clients"][0]
            require(d_entry.get("status") == "removed" and d_entry.get("file_removed") is False, f"{client} disconnect mismatch: {d_entry}")
            ps_entry = cli_json("mcp-client", "status", client, "--project", str(project_dir), "--json")[0]["clients"][0]
            require(ps_entry.get("connected") is False and ps_entry.get("exists") is True and ps_entry.get("status") == "not_connected",
                    f"{client} post-disconnect status mismatch: {ps_entry}")
            require(cfg_path.exists(), f"{client} user config deleted on disconnect")
            restored = cfg_path.read_text(encoding="utf-8")
            require("magpie-rust" not in extract_servers(client, restored), f"{client} magpie-rust still present")
            for marker in markers:
                require(marker in restored, f"{client} disconnect lost marker {marker!r}")
            require(restored == original_text, f"{client} disconnect altered pre-existing user content:\n{restored}")

        # 8. Remove MCP route, uninstall plugin, confirm source & call count & clean home.
        cli("mcp", "remove", SERVER_NAME)
        require(SERVER_NAME not in cli("mcp", "list").stdout, "mcp remove left server registered")
        require(cli_json("plugin", "host", "--json", "uninstall", "--name", PLUGIN_NAME)[0].get("action") == "uninstalled",
                "uninstall action mismatch")
        require(cli_json("plugin", "host", "--json", "list")[0].get("plugins") == [], "plugin still listed after uninstall")
        require(plugin_index.exists() and plugin_index.read_text(encoding="utf-8") == original_index,
                "uninstall modified or deleted plugin source")
        require(len(read_call_log(call_log)) == len(CLIENTS), f"unexpected total call count: {len(read_call_log(call_log))}")
        leftover_tmps = list(home.rglob(".tmp*"))
        require(not leftover_tmps, f"leftover temp files in isolated home: {leftover_tmps}")

    return {
        "status": "ok",
        "cli_version": cli_ver,
        "bun_version": bun_ver,
        "clients": list(CLIENTS),
        "tool": TOOL_NAME,
        "explicit_calls": len(expected_calls),
        "elapsed_ms": int((time.monotonic() - started) * 1000),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Offline release-CLI acceptance test for local Bun plugin MCP journey across all 6 clients."
    )
    parser.add_argument("binary", help="Path to the magpie-rust CLI binary to test")
    parser.add_argument("bun", help="Absolute path to the Bun executable")
    parser.add_argument("--timeout", type=float, default=20.0, help="Per-command / RPC timeout in seconds (default: 20)")
    parser.add_argument("--json", action="store_true", help="Print structured JSON summary on success")
    args = parser.parse_args(argv)
    require(args.timeout > 0, "--timeout must be positive")
    summary = run_journey(resolve_binary(args.binary), resolve_bun(args.bun), args.timeout)
    if args.json:
        print(json.dumps(summary))
    else:
        print(
            f"PASS {summary['cli_version']} (bun {summary['bun_version']}) "
            f"clients={','.join(summary['clients'])} calls={summary['explicit_calls']} "
            f"elapsed={summary['elapsed_ms']}ms"
        )
    return 0


if __name__ == "__main__":
    if os.name == "posix":
        signal.signal(signal.SIGTERM, lambda _sig, _frame: sys.exit(143))
    try:
        sys.exit(main())
    except Failure as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        sys.exit(1)
