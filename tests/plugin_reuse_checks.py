"""Run with the same three arguments as plugin_reuse_bench.py on macOS."""
from plugin_reuse_bench import approve, binary, bun, children, cli, params
import json
import os
from pathlib import Path
import select
import shutil
import subprocess
import tempfile
import time

SOURCE = """import {appendFileSync} from "node:fs"
export default () => ({tool:{probe:{args:{type:"object"},async execute({op}) {
  appendFileSync(MARKER, process.pid + "\\n")
  if (op === "hang") await Bun.sleep(10000)
  if (op === "exit") process.exit(1)
  return String(process.pid)
}}}})"""


def start(home, idle=1000):
    cfg = params(home, idle)
    proc = subprocess.Popen([binary, *cfg.args, "--timeout", "1"], env=cfg.env, cwd=home,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    return proc


def send(proc, id, op):
    message = dict(jsonrpc="2.0", id=id, method="tools/call",
                   params={"name":"calc_probe", "arguments":{"op":op}})
    proc.stdin.write(json.dumps(message)+"\n")
    proc.stdin.flush()


def read(proc):
    assert select.select([proc.stdout], [], [], 3)[0]
    return json.loads(proc.stdout.readline())


def call(proc, id, op="ok"):
    send(proc, id, op)
    result = read(proc)
    assert result["id"] == id
    return result["result"]["content"][0]["text"]


def clean(proc, home):
    assert not children(proc.pid) and not list(home.glob(".tmp*"))
    proc.stdin.close()
    assert proc.wait(3) == 0


def main():
    with tempfile.TemporaryDirectory() as base:
        home = Path(base)
        source = home / "plugin"
        source.mkdir()
        entry, dep, pkg = (source / name for name in ("index.mjs","dep.mjs","package.json"))
        marker = home / "calls"
        entry.write_text('import "./dep.mjs"\n' + SOURCE.replace("MARKER", json.dumps(str(marker))))
        dep.write_text("export const a=1")
        pkg.write_text('{"version":"1"}')
        approve(home, source)
        for idle in (0,250,1000):
            proc = start(home,idle)
            first, second = call(proc,1), call(proc,2)
            assert (first == second) == bool(idle)
            assert "failed" in call(proc,3,"exit")
            assert not children(proc.pid)
            assert "timed out" in call(proc,4,"hang")
            assert not children(proc.pid)
            assert call(proc,5).isdigit()
            if idle:
                time.sleep(idle/1000 + .2)
            clean(proc,home)
        print("PASS fresh, reuse, crash, timeout and idle")
        for path in (entry, dep, pkg):
            proc = start(home)
            assert call(proc,1).isdigit()
            before = path.read_bytes()
            path.write_bytes(before+b"\n")
            assert "plugin changed" in call(proc,2)
            clean(proc,home)
            path.write_bytes(before)
        for change in ("disable","uninstall","trust","move"):
            proc = start(home)
            assert call(proc,1).isdigit()
            if change in ("disable","uninstall"):
                cli(home,change,"--name","calc")
            if change == "disable":
                cli(home,"enable","--name","calc")
            elif change == "move":
                other = home / "changed-path"
                shutil.copytree(source,other)
                approve(home,other)
            else:
                approve(home,source)
            assert "approval changed" in call(proc,2)
            clean(proc,home)
        print("PASS entry, dependency, version, disable/enable, uninstall, reapproval and identical copy")
        for mode in ("cancel","eof","term","queue"):
            proc = start(home)
            marker.write_text("")
            send(proc,1,"hang")
            deadline = time.monotonic()+2
            while not marker.read_text():
                assert time.monotonic()<deadline
                time.sleep(.005)
            [pid] = children(proc.pid)
            if mode == "cancel":
                proc.stdin.write('{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}\n')
                proc.stdin.flush()
                assert read(proc)["error"]["code"] == -32800
                clean(proc,home)
            elif mode == "queue":
                send(proc,2,"ok")
                cli(home,"disable","--name","calc")
                cli(home,"enable","--name","calc")
                assert read(proc)["result"]["isError"]
                assert "approval changed" in read(proc)["result"]["content"][0]["text"]
                clean(proc,home)
            else:
                if mode=="eof":
                    proc.stdin.close()
                else:
                    proc.terminate()
                assert proc.wait(3)==0
            assert marker.read_text().splitlines()==[str(pid)]
            assert not list(home.glob(".tmp*"))
            try:
                os.kill(pid,0)
            except ProcessLookupError:
                pass
            else:
                raise AssertionError(f"{mode}: surviving worker {pid}")
            print("PASS",mode)
        proc = start(home)
        ids = [call(proc,i) for i in range(65)]
        assert len(set(ids[:64])) == 1 and ids[64]!=ids[0]
        proc.stdin.close()
        assert proc.wait(3)==0 and not list(home.glob(".tmp*"))
        print("PASS request cap")


if __name__=="__main__":
    main()
