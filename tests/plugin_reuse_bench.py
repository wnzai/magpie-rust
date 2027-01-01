"""macOS release benchmark. Run with Python mcp 1.30.0 and reviewed local inputs."""
import asyncio
import ctypes
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

binary, bun, calc = (Path(x).resolve() for x in sys.argv[1:4])
libproc = ctypes.CDLL("/usr/lib/libproc.dylib")
groups = (0, 250, 1000)
clock = time.perf_counter


def children(pid):
    ids = (ctypes.c_int * 16)()
    n = libproc.proc_listchildpids(pid, ids, ctypes.sizeof(ids))
    assert n >= 0
    return list(ids[:n])


def is_worker(pid):
    # Bun resolution spawns a short-lived "bun --version" before each fresh
    # worker. Only count the invocation that actually executes the plugin.
    # Darwin CTL_KERN / KERN_PROCARGS2: argc, executable, padding, argv.
    mib = (ctypes.c_int * 3)(1, 49, pid)
    args = ctypes.create_string_buffer(65536)
    size = ctypes.c_size_t(len(args))
    if ctypes.CDLL(None).sysctl(mib, len(mib), args, ctypes.byref(size), None, 0):
        return False
    argv = args.raw[4:size.value].partition(b"\0")[2].lstrip(b"\0").split(b"\0", 2)
    return len(argv) >= 2 and argv[1] == b"run"


def usage(pid):
    # Darwin proc_taskinfo, flavor PROC_PIDTASKINFO. Resident size in bytes.
    info = (ctypes.c_uint64 * 12)()
    if libproc.proc_pidinfo(pid, 4, 0, info, ctypes.sizeof(info)) <= 0:
        return 0, 0
    return info[1] / 1048576, info[2] + info[3]


def cli(home, *args):
    return json.loads(subprocess.check_output(
        [binary, "--home", home, "plugin", "host", "--json", *args],
        env={"HOME": str(home), "PATH": str(bun.parent)}, timeout=10))


def approve(home, source):
    digest = cli(home, "inspect", source)["sha256"]
    cli(home, "trust", "--name", "calc", source, "--sha256", digest)
    cli(home, "enable", "--name", "calc")
    return digest


def params(home, idle):
    args = ["--home", str(home), "plugin", "host", "mcp", "--name", "calc"]
    if idle:
        args += ["--reuse-idle-ms", str(idle)]
    return StdioServerParameters(command=str(binary), args=args, cwd=str(home),
        env={"HOME": str(home), "TMPDIR": str(home), "PATH": str(bun.parent)})


async def measure(home, idle, gaps, label):
    old = set(children(os.getpid()))
    records = []
    async with stdio_client(params(home, idle)) as io, ClientSession(*io) as client:
        await client.initialize()
        [host] = set(children(os.getpid())) - old
        assert not children(host)
        start = clock()
        tools = await client.list_tools()
        assert {t.name for t in tools.tools} == {"calc_eval", "calc_convert", "calc_date"}
        records.append(dict(group=idle, label="discovery", ms=(clock()-start)*1000))
        for index, gap in enumerate(gaps):
            await asyncio.sleep(gap)
            before = children(host)
            start = clock()
            async def call():
                result = await client.call_tool("calc_eval", {"expression": f"{index}+0.25"})
                return result, (clock() - start) * 1000
            task = asyncio.create_task(call())
            pids, peak = set(), 0
            while not task.done():
                for pid in children(host):
                    if pid not in pids and not is_worker(pid):
                        continue
                    pids.add(pid)
                    peak = max(peak, usage(pid)[0])
                await asyncio.sleep(0.001)
            result, elapsed = await task
            assert not result.isError and json.loads(result.content[0].text)["decimal"] == f"{index}.25"
            assert len(pids) == 1, pids
            [pid] = pids
            if idle:
                assert children(host) == [pid]
            else:
                assert not children(host)
            records.append(dict(group=idle, label=label, gap=gap, pid=pid,
                warm=pid in before, ms=elapsed, rss_mib=peak))
        start = clock()
        cpu = usage(pid)[1] if idle else 0
        idle_cpu = 0
        while children(host) or list(home.glob(".tmp*")):
            assert clock() - start < 2
            if idle:
                idle_cpu = max(idle_cpu, usage(pid)[1]-cpu)
            await asyncio.sleep(.001)
        records[-1]["reap_ms"] = (clock() - start) * 1000
        records[-1]["idle_cpu_ms"] = idle_cpu / 1e6
        assert not children(host)
    for row in records:
        print(json.dumps(row), flush=True)
    return records


async def isolation(home):
    # A deliberately stateful test fixture checks that separate clients cannot
    # exchange their globals or working directories. Never use this as a tool.
    source = home / "probe.mjs"
    source.write_text("""let prior = null
        export default () => ({tool:{probe:{args:{type:"object"},execute({value}){
          const result = {prior, pid:process.pid, cwd:process.cwd()}
          prior = value
          return result
        }}}})""")
    approve(home, source)
    async with stdio_client(params(home, 1000)) as io1, ClientSession(*io1) as a, \
               stdio_client(params(home, 1000)) as io2, ClientSession(*io2) as b:
        await a.initialize()
        await b.initialize()
        async def probe(client, value):
            response = await client.call_tool("calc_probe", {"value":value})
            return json.loads(response.content[0].text)
        first, second = await probe(a, "A"), await probe(b, "B")
        assert first["prior"] is None and second["prior"] is None
        assert first["pid"] != second["pid"] and first["cwd"] != second["cwd"]
        assert (await probe(a, "A2"))["prior"] == "A"
        assert (await probe(b, "B2"))["prior"] == "B"
        cli(home, "disable", "--name", "calc")
        cli(home, "enable", "--name", "calc")
        for client in (a,b):
            result = await client.call_tool("calc_probe", {"value":"denied"})
            assert result.isError and "approval changed" in result.content[0].text
        assert not Path(first["cwd"]).exists() and not Path(second["cwd"]).exists()
    print("PASS isolation and disable/enable", flush=True)


async def main():
    with tempfile.TemporaryDirectory() as base:
        home = Path(base)
        source = home / "calc"
        shutil.copytree(calc, source)
        assert approve(home, source) == "049dfabff3c4243509b7a8d50f17e83ef3a628df0ac8cd1a22aa2e60a5ec9bc5"
        rows = []
        for turn in range(30):
            for i in range(3):
                idle = groups[(turn + i) % 3]
                rows += await measure(home, idle, [0]*16, "burst")
        for turn in range(3):
            for i in range(3):
                idle = groups[(turn + i) % 3]
                rows += await measure(home, idle, [0, .1, .5, 2, .1], "gaps")
        for idle in groups:
            burst = [r for r in rows if r["group"] == idle and r["label"] == "burst"]
            print("burst", idle, "calls", len(burst), "pids", len({r["pid"] for r in burst}),
                  "total_ms", sum(r["ms"] for r in burst), "rss_mib", max(r["rss_mib"] for r in burst))
            discovery = [r["ms"] for r in rows if r["group"] == idle and r["label"] == "discovery"]
            print("discovery",idle, len(discovery), statistics.median(discovery),
                  statistics.quantiles(discovery,n=100,method="inclusive")[94])
            for kind in ("cold", "warm"):
                samples = [r["ms"] for r in rows if r["group"] == idle and r["label"] != "discovery"
                           and r["warm"] == (kind == "warm")]
                if samples:
                    q = statistics.quantiles(samples, n=100, method="inclusive")
                    print("summary",idle,kind,len(samples),statistics.median(samples),q[94],q[98])
        await isolation(home)
        print("PASS benchmark")


if __name__ == "__main__":
    asyncio.run(main())
