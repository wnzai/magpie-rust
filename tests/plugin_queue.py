"""Run with an absolute magpie-rust path, Bun path and optional idle ms.
The fixture waits on a loopback socket for deterministic ordering, never a sleep.
"""
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile

binary, bun = map(lambda value: Path(value).resolve(), sys.argv[1:3])
idle = sys.argv[3:]
backend = ["plugin", "host", "mcp", "--name", "q", "--timeout", "10"]
if idle:
    backend += ["--reuse-idle-ms", idle[0]]


def frame(method, params, request_id=None):
    message = dict(jsonrpc="2.0", method=method, params=params)
    if request_id is not None:
        message["id"] = request_id
    return message


def send(proc, *frames):
    proc.stdin.write(b"".join(json.dumps(f).encode()+b"\n" for f in frames))
    proc.stdin.flush()


def recv(proc):
    assert select.select([proc.stdout], [], [], 5)[0], "timed out waiting for reply"
    return json.loads(proc.stdout.readline())


def cancel(request_id):
    return frame("notifications/cancelled", {"requestId":request_id})


def exercise(home, listener, marker, hub):
    env = {"HOME":str(home), "TMPDIR":str(home), "PATH":str(bun.parent)}
    base = [binary, "--home", home]
    name = "local__q_q" if hub else "q_q"

    def call(request_id,tag):
        return frame("tools/call", {"name":name, "arguments":{"tag":tag}}, request_id)

    marker.write_text("")
    if hub:
        subprocess.run([*base,"mcp","add","local","--",binary,*backend],
                       env=env,check=True,capture_output=True)
    args = ["mcp","serve","--client","codex"] if hub else backend
    proc = subprocess.Popen([*base,*args],env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE,bufsize=0)
    try:
        send(proc,frame("initialize",{"protocolVersion":"2025-03-26"},1))
        assert recv(proc)["id"] == 1
        send(proc,frame("notifications/initialized",{}),call(2,"first"))
        gate,_ = listener.accept()
        with gate:
            gate.settimeout(5)
            pid = int(gate.recv(64))
            assert marker.read_text().splitlines() == ["first"]
            if hub:
                # The router translates the client ID to its backend ID and
                # drops the caller's reply. Cancel both before the gate opens.
                send(proc,call("target","cancelled"),cancel("target"),cancel(2),call(4,"survivor"))
                assert recv(proc)["id"] == 4
            else:
                send(proc,call(3,"cancelled"),call("3","survivor"),cancel("2"),cancel(999),
                     cancel(3),cancel(3))
                assert recv(proc) == {"jsonrpc":"2.0","id":3,"error":{"code":-32800,"message":"Request cancelled"}}
                assert marker.read_text().splitlines() == ["first"]
                gate.sendall(b"release")
                assert [recv(proc)["id"],recv(proc)["id"]] == [2,"3"]
        send(proc,call(5,"new"))
        assert recv(proc)["id"] == 5
        assert marker.read_text().splitlines() == ["first","survivor","new"]
        if hub:
            assert not select.select([proc.stdout],[],[],0)[0]
        else:
            send(proc,call(6,"first"))
            gate,_ = listener.accept()
            with gate:
                gate.settimeout(5)
                pid = int(gate.recv(64))
                send(proc,*(call(i,"queued") for i in range(10,26)),call(26,"overflow"),
                     cancel(10),call("10","cancelled"),cancel("10"),cancel(6))
                replies = [recv(proc) for _ in range(4)]
                assert [(r["id"],r["error"]["code"]) for r in replies] == [
                    (26,-32000),(10,-32800),("10",-32800),(6,-32800)]
                assert gate.recv(1) == b""
                try:
                    os.kill(pid,0)
                except ProcessLookupError:
                    pass
                else:
                    raise AssertionError("cancelled worker not reaped")
            assert [recv(proc)["id"] for _ in range(15)] == list(range(11,26))
            assert marker.read_text().splitlines() == ["first","survivor","new","first"]+["queued"]*15
            send(proc,call(40,"first"))
            gate,_ = listener.accept()
            with gate:
                gate.settimeout(5)
                pid = int(gate.recv(64))
                send(proc,call(41,"eof"))
                proc.stdin.close()
                assert proc.wait(5) == 0
                assert gate.recv(1) == b""
                assert "eof" not in marker.read_text()
        if not proc.stdin.closed:
            proc.stdin.close()
        assert proc.wait(5) == 0
        assert not list(home.glob(".tmp*"))
        print("PASS", "hub" if hub else "direct", idle or "fresh", "zero cancelled executions")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(5)


def main():
    with tempfile.TemporaryDirectory() as folder, socket.socket() as listener:
        home = Path(folder)
        env = {"HOME":str(home),"PATH":str(bun.parent)}
        listener.bind(("127.0.0.1",0))
        listener.listen()
        listener.settimeout(5)
        marker = home/"events"
        source = home/"tool.mjs"
        source.write_text("""import {appendFileSync} from "node:fs"
import {createConnection} from "node:net"
import {once} from "node:events"
export default ()=>({tool:{q:{args:{type:"object"},async execute({tag}){
  appendFileSync(MARKER, tag+"\\n")
  if (tag==="first") {
    const gate=createConnection({host:"127.0.0.1",port:PORT})
    await once(gate,"connect")
    gate.write(String(process.pid))
    await once(gate,"data")
    gate.destroy()
  }
  return tag
}}}})""".replace("MARKER",json.dumps(str(marker))).replace("PORT",str(listener.getsockname()[1])))

        def cli(*args):
            return json.loads(subprocess.check_output(
                [binary,"--home",home,"plugin","host","--json",*args],env=env))
        digest = cli("inspect",source)["sha256"]
        cli("trust","--name","q",source,"--sha256",digest)
        cli("enable","--name","q")
        exercise(home,listener,marker,False)
        if not idle:
            exercise(home,listener,marker,True)


if __name__=="__main__":
    main()
