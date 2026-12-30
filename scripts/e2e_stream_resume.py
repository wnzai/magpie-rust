#!/usr/bin/env python3
"""Standalone end-to-end check for mid-reply stream resume (yetone/magpie#11931).

Starts a raw-TCP mock upstream (no HTTP library: it writes the bytes itself),
starts a real `magpie-rust serve` against it in a temporary HOME, and for each
protocol (Chat Completions, Anthropic Messages, Responses) and each cut shape:

  rst          TCP RST after part of the reply
  fin          clean FIN without [DONE] / message_stop / response.completed
  chunked      chunked body cut in the middle of a chunk (no terminating 0 chunk)
  short_cl     HTTP/1.1 Content-Length larger than the bytes sent, then FIN
  idle         part of the reply, then no more bytes until the read timeout
  error_event  the upstream sends an error event inside the 200 stream

it checks that the client gets the complete reply, byte for byte, with
--stream-resume, and an explicit upstream_stream_cut (or the upstream error)
without it. Tool calls cut in half-written JSON must end with an explicit
error and must never deliver invalid JSON arguments.

Usage: scripts/e2e_stream_resume.py [path/to/magpie-rust]
Exit status 0 when every case passes.
"""

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request

TEXT = "Hello world! The quick brown fox jumps over the lazy dog."
CUT_AT = 9  # "Hello wor"
IDLE_SECS = 2
SHAPES = ["rst", "fin", "chunked", "short_cl", "idle", "error_event"]
PROTOCOLS = {
    "chat": ("/v1/chat/completions", "openai"),
    "messages": ("/v1/messages", "anthropic"),
    "responses": ("/v1/responses", "openai-responses"),
}


# ---------------------------------------------------------------- SSE events
def chat_events(text, final=True, tool=None):
    ev = [{"id": "c1", "model": "m", "choices": [{"index": 0, "delta": {"role": "assistant", "content": ""}, "finish_reason": None}]}]
    if tool is not None:
        ev.append({"id": "c1", "model": "m", "choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "id": "call_1", "type": "function", "function": {"name": "get_weather", "arguments": tool}}]}, "finish_reason": None}]})
    else:
        for piece in split(text):
            ev.append({"id": "c1", "model": "m", "choices": [{"index": 0, "delta": {"content": piece}, "finish_reason": None}]})
    out = "".join(f"data: {json.dumps(e)}\n\n" for e in ev)
    if final:
        out += "data: " + json.dumps({"id": "c1", "model": "m", "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls" if tool else "stop"}], "usage": {"prompt_tokens": 5, "completion_tokens": 12, "total_tokens": 17}}) + "\n\n"
        out += "data: [DONE]\n\n"
    return out


def messages_events(text, final=True, tool=None):
    ev = [("message_start", {"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "model": "m", "content": [], "usage": {"input_tokens": 5, "output_tokens": 1}}})]
    if tool is not None:
        ev.append(("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "tu_1", "name": "get_weather", "input": {}}}))
        ev.append(("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": tool}}))
    else:
        ev.append(("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}))
        for piece in split(text):
            ev.append(("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": piece}}))
    if final:
        ev.append(("content_block_stop", {"type": "content_block_stop", "index": 0}))
        ev.append(("message_delta", {"type": "message_delta", "delta": {"stop_reason": "tool_use" if tool else "end_turn", "stop_sequence": None}, "usage": {"output_tokens": 12}}))
        ev.append(("message_stop", {"type": "message_stop"}))
    return "".join(f"event: {n}\ndata: {json.dumps(d)}\n\n" for n, d in ev)


def responses_events(text, final=True, tool=None):
    seq = iter(range(1000))
    ev = [{"type": "response.created", "sequence_number": next(seq), "response": {"id": "resp_1", "model": "m", "status": "in_progress", "output": []}}]
    if tool is not None:
        ev.append({"type": "response.output_item.added", "sequence_number": next(seq), "output_index": 0, "item": {"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "get_weather", "arguments": "", "status": "in_progress"}})
        ev.append({"type": "response.function_call_arguments.delta", "sequence_number": next(seq), "output_index": 0, "item_id": "fc_1", "delta": tool})
    else:
        ev.append({"type": "response.output_item.added", "sequence_number": next(seq), "output_index": 0, "item": {"type": "message", "id": "msg_a", "role": "assistant", "status": "in_progress", "content": []}})
        ev.append({"type": "response.content_part.added", "sequence_number": next(seq), "output_index": 0, "item_id": "msg_a", "content_index": 0, "part": {"type": "output_text", "text": "", "annotations": []}})
        for piece in split(text):
            ev.append({"type": "response.output_text.delta", "sequence_number": next(seq), "output_index": 0, "item_id": "msg_a", "content_index": 0, "delta": piece})
    if final:
        if tool is not None:
            ev.append({"type": "response.function_call_arguments.done", "sequence_number": next(seq), "output_index": 0, "item_id": "fc_1", "arguments": tool})
            item = {"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "get_weather", "arguments": tool, "status": "completed"}
        else:
            ev.append({"type": "response.output_text.done", "sequence_number": next(seq), "output_index": 0, "item_id": "msg_a", "content_index": 0, "text": text})
            ev.append({"type": "response.content_part.done", "sequence_number": next(seq), "output_index": 0, "item_id": "msg_a", "content_index": 0, "part": {"type": "output_text", "text": text, "annotations": []}})
            item = {"type": "message", "id": "msg_a", "role": "assistant", "status": "completed", "content": [{"type": "output_text", "text": text, "annotations": []}]}
        ev.append({"type": "response.output_item.done", "sequence_number": next(seq), "output_index": 0, "item": item})
        ev.append({"type": "response.completed", "sequence_number": next(seq), "response": {"id": "resp_1", "model": "m", "status": "completed", "output": [item], "usage": {"input_tokens": 5, "output_tokens": 12, "total_tokens": 17}}})
    return "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in ev)


def error_event(proto):
    if proto == "chat":
        return "data: " + json.dumps({"error": {"message": "upstream overloaded", "type": "server_error", "code": "overloaded"}}) + "\n\n"
    if proto == "messages":
        return "event: error\ndata: " + json.dumps({"type": "error", "error": {"type": "overloaded_error", "message": "upstream overloaded"}}) + "\n\n"
    return "event: error\ndata: " + json.dumps({"type": "error", "code": "server_error", "message": "upstream overloaded", "param": None}) + "\n\n"


EVENTS = {"chat": chat_events, "messages": messages_events, "responses": responses_events}


def split(text, size=6):
    return [text[i:i + size] for i in range(0, len(text), size)] or [""]


# ---------------------------------------------------------------- mock upstream
class Upstream:
    """Raw TCP HTTP/1.1 server. The scenario decides the bytes of each reply."""

    def __init__(self):
        self.sock = socket.socket()
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(64)
        self.port = self.sock.getsockname()[1]
        self.lock = threading.Lock()
        self.requests = []
        self.scenario = None
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            threading.Thread(target=self.handle, args=(conn,), daemon=True).start()

    def handle(self, conn):
        try:
            head, body = read_request(conn)
            if not head:
                conn.close()  # TCP health check with no request
                return
            path = head.split(b" ")[1].split(b"?")[0].decode()
            with self.lock:
                n = len(self.requests)
                self.requests.append((path, json.loads(body or b"null")))
                scenario = self.scenario
            scenario(conn, n)
        except Exception as e:  # noqa: BLE001
            print("mock upstream error:", e, file=sys.stderr)
            try:
                conn.close()
            except OSError:
                pass


def read_request(conn):
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = conn.recv(65536)
        if not chunk:
            return b"", b""
        data += chunk
    head, rest = data.split(b"\r\n\r\n", 1)
    length = 0
    for line in head.split(b"\r\n")[1:]:
        k, _, v = line.partition(b":")
        if k.strip().lower() == b"content-length":
            length = int(v.strip())
    while len(rest) < length:
        chunk = conn.recv(65536)
        if not chunk:
            break
        rest += chunk
    return head, rest[:length]


def chunk_frame(payload):
    return f"{len(payload):x}\r\n".encode() + payload + b"\r\n"


def send_whole(conn, payload):
    conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
    conn.sendall(chunk_frame(payload.encode()))
    conn.sendall(b"0\r\n\r\n")
    conn.close()


def send_cut(conn, shape, partial, proto):
    data = partial.encode()
    if shape == "short_cl":
        conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n" + f"Content-Length: {len(data) + 4096}\r\n".encode() + b"Connection: close\r\n\r\n")
        conn.sendall(data)
        time.sleep(0.05)
        conn.shutdown(socket.SHUT_WR)
        conn.close()
        return
    conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
    if shape == "chunked":
        # Announce a chunk longer than what follows, then close.
        conn.sendall(f"{len(data) + 4096:x}\r\n".encode() + data)
        time.sleep(0.05)
        conn.close()
        return
    conn.sendall(chunk_frame(data))
    if shape == "error_event":
        conn.sendall(chunk_frame(error_event(proto).encode()))
        conn.sendall(b"0\r\n\r\n")
        conn.close()
        return
    if shape == "fin":
        conn.sendall(b"0\r\n\r\n")
        time.sleep(0.05)
        conn.close()
        return
    if shape == "idle":
        time.sleep(IDLE_SECS * 3)
        conn.close()
        return
    # rst
    time.sleep(0.05)
    conn.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, b"\x01\x00\x00\x00\x00\x00\x00\x00")
    conn.close()


# ---------------------------------------------------------------- gateway
class Gateway:
    def __init__(self, binary, home, extra):
        self.home = home
        env = {
            "HOME": home,
            "MAGPIE_RUST_HOME": home,
            "MAGPIE_RUST_NO_UPDATE_CHECK": "1",
            "MOCK_API_KEY": "sk-e2e-resume",
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        }
        if os.name == "nt":
            env["SystemRoot"] = os.environ["SystemRoot"]
        self.env = env
        self.binary = binary
        self.proc = subprocess.Popen(
            [binary, "--home", home, "serve", "--listen", "127.0.0.1:0", "--duplicate-window-ms", "0",
             "--upstream-timeout-secs", str(IDLE_SECS), *extra],
            env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        self.base = None
        deadline = time.time() + 15
        while time.time() < deadline:
            line = self.proc.stderr.readline()
            if not line:
                break
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            if ev.get("event") == "listening":
                self.base = "http://" + ev["address"]
                break
        if not self.base:
            self.stop()
            raise SystemExit("gateway did not start")
        threading.Thread(target=self.drain, daemon=True).start()

    def drain(self):
        for _ in self.proc.stderr:
            pass

    def stop(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()


def cli(binary, home, *args):
    env = {"HOME": home, "MAGPIE_RUST_HOME": home, "MAGPIE_RUST_NO_UPDATE_CHECK": "1", "PATH": os.environ.get("PATH", "")}
    subprocess.run([binary, "--home", home, *args], env=env, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)


def request_body(proto, model, tool):
    tools_chat = [{"type": "function", "function": {"name": "get_weather", "parameters": {"type": "object", "properties": {"city": {"type": "string"}}}}}]
    if proto == "chat":
        b = {"model": model, "stream": True, "messages": [{"role": "user", "content": "go"}]}
        if tool:
            b["tools"] = tools_chat
        return b
    if proto == "messages":
        b = {"model": model, "stream": True, "max_tokens": 128, "messages": [{"role": "user", "content": "go"}]}
        if tool:
            b["tools"] = [{"name": "get_weather", "input_schema": {"type": "object", "properties": {"city": {"type": "string"}}}}]
        return b
    b = {"model": model, "stream": True, "input": "go"}
    if tool:
        b["tools"] = [{"type": "function", "name": "get_weather", "parameters": {"type": "object", "properties": {"city": {"type": "string"}}}}]
    return b


def post(base, path, body, timeout=30):
    req = urllib.request.Request(base + path, data=json.dumps(body).encode(), method="POST",
                                 headers={"content-type": "application/json", "anthropic-version": "2023-06-01"})
    started = time.time()
    raw = b""
    broken = False
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            status = resp.status
            while True:
                try:
                    chunk = resp.read1(65536)
                except Exception:  # noqa: BLE001  (IncompleteRead, reset)
                    broken = True
                    break
                if not chunk:
                    break
                raw += chunk
    except urllib.error.HTTPError as e:
        status = e.code
        raw = e.read()
    return status, raw.decode("utf-8", "replace"), broken, time.time() - started


# ---------------------------------------------------------------- parsing
def events(raw):
    out = []
    for block in raw.replace("\r\n", "\n").split("\n\n"):
        name, data = None, []
        for line in block.split("\n"):
            if line.startswith("event:"):
                name = line[6:].strip()
            elif line.startswith("data:"):
                data.append(line[5:].lstrip(" "))
        if data:
            d = "\n".join(data)
            try:
                out.append((name, json.loads(d)))
            except ValueError:
                out.append((name, d))
    return out


def answer(proto, raw):
    text, args = "", ""
    for _, d in events(raw):
        if not isinstance(d, dict):
            continue
        if proto == "chat":
            for c in d.get("choices") or []:
                delta = c.get("delta") or {}
                text += delta.get("content") or ""
                for tc in delta.get("tool_calls") or []:
                    args += (tc.get("function") or {}).get("arguments") or ""
        elif proto == "messages":
            delta = d.get("delta") or {}
            if delta.get("type") == "text_delta":
                text += delta.get("text", "")
            if delta.get("type") == "input_json_delta":
                args += delta.get("partial_json", "")
        else:
            if d.get("type") == "response.output_text.delta":
                text += d.get("delta", "")
            if d.get("type") == "response.function_call_arguments.delta":
                args += d.get("delta", "")
    return text, args


def finished(proto, raw):
    if proto == "chat":
        return "data: [DONE]" in raw
    if proto == "messages":
        return "event: message_stop" in raw
    return "event: response.completed" in raw


def has_error(raw):
    return any(
        (isinstance(d, dict) and (d.get("error") or d.get("type") == "error")) or name == "error"
        for name, d in events(raw)
    )


def completed_output_text(raw):
    for _, d in events(raw):
        if isinstance(d, dict) and d.get("type") == "response.completed":
            parts = []
            for item in d["response"].get("output", []):
                for c in item.get("content") or []:
                    if c.get("type") == "output_text":
                        parts.append(c.get("text", ""))
            return "".join(parts)
    return None


# ---------------------------------------------------------------- cases
def run(binary):
    failures = []
    results = []

    def check(name, ok, detail=""):
        results.append((name, ok))
        print(("PASS " if ok else "FAIL ") + name + ("" if ok else f"\n     {detail}"))
        if not ok:
            failures.append(name)

    # Two ways to reach one upstream: a configured provider (`flaky/m`) and
    # the plain `--upstream URL` route (model `m`, body passed through).
    for route in ("provider", "upstream"):
      for resume in (True, False):
        for proto, (path, protocol) in PROTOCOLS.items():
            home = tempfile.mkdtemp(prefix="e2e-resume-")
            try:
                up = Upstream()
                origin = f"http://127.0.0.1:{up.port}"
                extra = ["--stream-resume"] if resume else []
                if route == "provider":
                    cli(binary, home, "provider", "add", "flaky", "--protocol", protocol, "--base-url", origin,
                        "--api-key-env", "MOCK_API_KEY", "--models", "m")
                    model = "flaky/m"
                else:
                    extra += ["--upstream", origin]
                    model = "m"
                gw = Gateway(binary, home, extra)
                try:
                    for shape in SHAPES:
                        mk = EVENTS[proto]
                        partial = mk(TEXT[:CUT_AT], final=False)

                        def scenario(conn, n, shape=shape, partial=partial, mk=mk):
                            if n == 0:
                                send_cut(conn, shape, partial, proto)
                            else:
                                # The continuation: echo the partial answer, then finish.
                                send_whole(conn, mk(TEXT))

                        with up.lock:
                            up.scenario = scenario
                            up.requests.clear()
                        status, raw, broken, secs = post(gw.base, path, request_body(proto, model, False))
                        text, _ = answer(proto, raw)
                        label = f"{route}/{'resume' if resume else 'default'}/{proto}/{shape}"
                        with up.lock:
                            reqs = list(up.requests)
                        if resume:
                            sent_back = len(reqs) >= 2 and TEXT[:CUT_AT] in json.dumps(reqs[1][1])
                            ok = status == 200 and text == TEXT and finished(proto, raw) and not broken and sent_back
                            if proto == "responses" and ok:
                                ok = completed_output_text(raw) == TEXT
                            check(label, ok, f"status={status} broken={broken} text={text!r} requests={len(reqs)} secs={secs:.1f}\n{raw[-600:]}")
                        else:
                            if shape == "error_event":
                                ok = text == TEXT[:CUT_AT] and has_error(raw) and "overloaded" in raw
                            else:
                                ok = text == TEXT[:CUT_AT] and "upstream_stream_cut" in raw
                            ok = ok and status == 200 and len(reqs) == 1 and not finished(proto, raw)
                            check(label, ok, f"status={status} text={text!r} requests={len(reqs)}\n{raw[-600:]}")

                    # Tool call cut in half-written JSON: never resumed, never invalid JSON.
                    for shape in ("rst", "fin"):
                        mk = EVENTS[proto]

                        def tool_scenario(conn, n, shape=shape, mk=mk):
                            send_cut(conn, shape, mk("", final=False, tool='{"city":'), proto)

                        with up.lock:
                            up.scenario = tool_scenario
                            up.requests.clear()
                        status, raw, broken, _ = post(gw.base, path, request_body(proto, model, True))
                        _, args = answer(proto, raw)
                        label = f"{route}/{'resume' if resume else 'default'}/{proto}/tool_half_json/{shape}"
                        with up.lock:
                            reqs = len(up.requests)
                        try:
                            json.loads(args)
                            args_valid = True
                        except ValueError:
                            args_valid = False
                        ok = ("upstream_stream_cut" in raw and "tool call had already started" in raw
                              and not finished(proto, raw) and reqs == 1)
                        # Whatever arrived must not be presented as a finished call.
                        ok = ok and not args_valid
                        check(label, ok, f"status={status} args={args!r} requests={reqs}\n{raw[-600:]}")

                    # A complete tool call passes through unchanged and is valid JSON.
                    mk = EVENTS[proto]
                    with up.lock:
                        up.scenario = lambda conn, n, mk=mk: send_whole(conn, mk("", tool='{"city":"Paris"}'))
                        up.requests.clear()
                    status, raw, broken, _ = post(gw.base, path, request_body(proto, model, True))
                    _, args = answer(proto, raw)
                    label = f"{route}/{'resume' if resume else 'default'}/{proto}/tool_complete"
                    check(label, status == 200 and finished(proto, raw) and json.loads(args or "null") == {"city": "Paris"},
                          f"args={args!r}\n{raw[-400:]}")
                finally:
                    gw.stop()
            finally:
                shutil.rmtree(home, ignore_errors=True)

    # Next-member continuation: the first member always cuts, the second finishes.
    for proto, (path, protocol) in PROTOCOLS.items():
        home = tempfile.mkdtemp(prefix="e2e-resume-")
        try:
            bad, good = Upstream(), Upstream()
            mk = EVENTS[proto]
            bad.scenario = lambda conn, n, mk=mk: send_cut(conn, "rst", mk(TEXT[:CUT_AT], final=False), proto)
            good.scenario = lambda conn, n, mk=mk: send_whole(conn, mk(TEXT))
            for name, up in (("bad", bad), ("good", good)):
                cli(binary, home, "provider", "add", name, "--protocol", protocol, "--base-url",
                    f"http://127.0.0.1:{up.port}", "--api-key-env", "MOCK_API_KEY", "--models", "m")
            cli(binary, home, "group", "add", "g", "models=bad/m,good/m", "routing=failover")
            gw = Gateway(binary, home, ["--stream-resume"])
            try:
                status, raw, broken, _ = post(gw.base, path, request_body(proto, "group/g", False))
                text, _ = answer(proto, raw)
                sent_back = good.requests and TEXT[:CUT_AT] in json.dumps(good.requests[0][1])
                check(f"group/resume/{proto}/next_member", status == 200 and text == TEXT and finished(proto, raw)
                      and len(bad.requests) == 2 and len(good.requests) == 1 and bool(sent_back),
                      f"text={text!r} bad={len(bad.requests)} good={len(good.requests)}\n{raw[-400:]}")
            finally:
                gw.stop()
        finally:
            shutil.rmtree(home, ignore_errors=True)

    print(f"\n{len(results) - len(failures)}/{len(results)} passed")
    return 1 if failures else 0


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
        os.path.dirname(os.path.abspath(__file__)), "..", "target", "debug", "magpie-rust")
    binary = os.path.abspath(binary)
    if not os.path.exists(binary):
        raise SystemExit(f"binary not found: {binary} (run cargo build first)")
    sys.exit(run(binary))


if __name__ == "__main__":
    main()
