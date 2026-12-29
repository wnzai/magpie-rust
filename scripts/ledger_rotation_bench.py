"""macOS: python3 scripts/ledger_rotation_bench.py BASELINE CANDIDATE"""
import json
import os
import pathlib
import statistics
import subprocess
import sys
import tempfile
import time

def run(binary, home, *args):
    env = os.environ.copy()
    for key in ("CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "OPENCODE_CONFIG", "GEMINI_CLI_HOME", "MAGPIE_RUST_CONFIG"):
        env.pop(key, None)
    env.update(HOME=str(home), MAGPIE_RUST_NO_UPDATE_CHECK="1", MAGPIE_LEDGER_MAX_BYTES="1048576")
    start = time.perf_counter()
    proc = subprocess.run(["/usr/bin/time", "-l", binary, *args], env=env, capture_output=True, check=True)
    elapsed = (time.perf_counter() - start) * 1000
    rss = next(int(line.split()[0]) for line in proc.stderr.splitlines() if b"maximum resident set size" in line)
    return json.loads(proc.stdout), elapsed, rss

def dataset(path, now, count):
    with path.open("w") as fp:
        for i in range(count):
            age = (30-i//2000)*86400000 - 7200000 if i<count-8300 else 1000
            row = dict(time_unix_ms=now-age, provider=f"p{i%3}", model=f"m{i%4}", agent="claude", client="cli",
                       caller=f"client{i%5}", route="/v1/messages", status=429 if i%17==0 else 200,
                       failed=i%17==0, failover=i%31==0, input_bytes=120, output_bytes=80,
                       input_tokens=i%200, output_tokens=42, estimated_input_tokens=0, estimated_output_tokens=0,
                       cache_read_tokens=2, cache_write_tokens=1, cost_usd=0.03125, priced=True)
            print(json.dumps(row,separators=(",",":")),file=fp)

def benchmark(binary, now, count):
    with tempfile.TemporaryDirectory() as tmp:
        home = pathlib.Path(tmp)
        doctor, _, _ = run(binary, home, "doctor", "--clients-only", "--json")
        assert doctor["client_paths"] and all(pathlib.Path(p).is_relative_to(home) for p in doctor["client_paths"].values())
        root = home/".config/magpie-rust"
        root.mkdir(parents=True,exist_ok=True)
        dataset(root/"usage.jsonl", now, count)
        quota = ["quota","--offline","--json"]
        _, first, _ = run(binary, home, *quota)
        print(binary, "binary",os.stat(binary).st_size,"ledger",sum(p.stat().st_size for p in root.glob("usage*")),"first ms",round(first,2))
        for args in [["status","--json"],quota]:
            samples = [run(binary,home,*args) for _ in range(20)]
            times = sorted(t for _,t,_ in samples)
            print(args[0],"median",round(statistics.median(times),2),"p95",round(times[18],2),"peak RSS",max(r for _,_,r in samples))
        results = {}
        for flag in ([],["--today"],["--7d"],["--30d"]):
            q,_,_ = run(binary,home,*quota,*flag)
            # The CLI samples wall time independently. Keep the burst inside
            # the one-minute rate floor and check the elapsed span separately.
            assert 1 <= q["burn_rate"].pop("observed_seconds") < 60
            results[q["window"]] = {k:v for k,v in q.items() if k.startswith("by_") or k in ("totals","cache","burn_rate")}
        assert results["all"]["totals"]["requests"]==count
        return results

if __name__=="__main__":
    for count in (19500, 68300):
        print("Events", count)
        now = int(time.time()*1000)
        before,after=(benchmark(binary,now,count) for binary in sys.argv[1:])
        for key in before:
            for field,v in before[key].items():
                assert v==after[key][field], (key,field,v,after[key][field])
        print("Exact parity",sorted(before),sorted(before["all"]))
