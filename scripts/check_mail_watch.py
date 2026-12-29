"""Check offline Mail Watch previews against the reviewed 0.1.0 archive."""
import argparse
import json
import subprocess
import tempfile
import time
from pathlib import Path

SRI = "sha512-nKCE1iL+Us4RWn4ghD9WQ2jL48rsaAbe8wSopxto3t23PCJFOCj0GevlCeYcwA1bdobB1tuhBptoB2zKQMOTyw=="
DIGEST = "f46edd0ad07522f43bc7f7e9aee5eb3cdcf272eec3bcc3c156077f4c62418583"
NOW = 1800000000000
MINUTE = 60000
PROVIDER = "PRIVATE_PROVIDER"


def row(status, handed=False, provider=PROVIDER):
    return dict(provider=provider, status=status, err_type="PRIVATE_ERROR", handed_on=handed)


def scan(offset=0, usage=(), used=None, reset=NOW + 86400000):
    quotas = {}
    if used is not None:
        window = dict(name="PRIVATE_WINDOW", used=used, resetsAt=reset)
        quotas[PROVIDER + "/PRIVATE_ACCOUNT"] = dict(quota=dict(windows=[window]))
    return dict(now_ms=NOW + offset, usage=list(usage), quotas=quotas)


def check(binary, archive, home):
    def run(*args, payload=None):
        result = subprocess.run(
            [binary, "--home", home, *args], cwd=home, timeout=60,
            env=dict(HOME=str(home), TMPDIR=str(home), PATH="/usr/bin:/bin",
                     XDG_CONFIG_HOME=str(home / ".config")),
            input=json.dumps(payload) if payload else "", capture_output=True, text=True)
        if payload and any(marker in result.stdout + result.stderr
                           for marker in ("PRIVATE_", str(home))):
            raise RuntimeError("Private data in preview output or diagnostics")
        return result

    doctor = run("doctor", "--clients-only", "--json")
    doctor.check_returncode()
    state = json.loads(doctor.stdout)
    paths = state["client_paths"]
    if not paths or any(state["clients"].values()) or not all(
            Path(path).resolve().is_relative_to(home) for path in paths.values()):
        raise RuntimeError("Expected isolated client paths")

    def preview(label, scans, expected, limit=20, capped=0, recovery=False):
        payload = dict(watch=dict(quotaLow=True, clearOnRecovery=recovery), cooldownMinutes=dict(error=10, quota=240),
                       maxMailsPerHour=limit, scans=scans)
        result = run("plugin", "host", "mail-watch", "--json", payload=payload)
        if expected is None:
            if result.returncode <= 0 or result.stdout.strip():
                raise RuntimeError(f"{label}: expected refusal without preview")
            return
        if result.returncode:
            raise RuntimeError(f"{label}: {result.stderr.strip()}")
        data = json.loads(result.stdout)
        if data.get("capped") != capped or set(data) != {"alerts", "sent", "capped"} or data["sent"] is not False or data["alerts"] != expected:
            raise RuntimeError(f"{label}: unexpected preview {data!r}")

    failure = scan(usage=[row(503)])
    preview("uninstalled", [failure], None)
    package = home / "package"
    unpack = run("plugin", "host", "unpack", archive, "--integrity", SRI, "--dir", package)
    unpack.check_returncode()
    if json.loads(unpack.stdout)["source"]["sha256"] != DIGEST:
        raise RuntimeError("Unexpected Mail Watch source digest")
    store = home / ".config/magpie-rust/plugin-packages" / DIGEST
    store.parent.mkdir(parents=True, exist_ok=True)
    package.rename(store)

    error = dict(category="error", status_code=503, suggestion="retry_after_recovery")
    low = dict(category="quota_low", quota_percent=90, suggestion="reduce_usage")
    exhausted = dict(category="quota_exhausted", quota_percent=100, suggestion="wait_for_quota_reset")
    preview("handoff", [scan(usage=[row(503, True)])], [])
    preview("error cooldown", [failure, scan(10 * MINUTE - 1, [row(503)]),
                               scan(10 * MINUTE, [row(429)])],
            [error, dict(category="error", status_code=429, suggestion="wait_for_rate_limit")])
    preview("error recovery", [failure, scan(1, [row(200)]), scan(2, [row(503)])], [error, error], recovery=True)
    preview("quota categories", [scan(used=89), scan(1, used=90), scan(2, used=95),
                                 scan(3, used=100), scan(4, used=100)], [low, exhausted])
    preview("expired", [scan(used=100, reset=NOW - 1), scan(1, used=90, reset=NOW + 1)], [low])
    preview("quota recovery", [scan(used=100), scan(1, used=20), scan(2, used=100)],
            [exhausted, exhausted], recovery=True)
    preview("quota cooldown", [scan(used=90), scan(240 * MINUTE - 1, used=91),
                               scan(240 * MINUTE, used=90)], [low, low])
    rows = [row(503, provider=f"PRIVATE_{i}") for i in range(21)]
    preview("hourly cap", [scan(usage=rows)], [error] * 20, capped=1)
    preview("hourly release", [scan(usage=rows[:1]), scan(60 * MINUTE - 1, rows[1:2]),
                               scan(60 * MINUTE, rows[2:3])], [error, error], limit=1, capped=1)
    # Read-only local ledger mode. Failed history must not affect stdin replays.
    ledger = home / ".config/magpie-rust/usage.jsonl"
    now = time.time_ns() // 1_000_000
    def event(age, status):
        return dict(time_unix_ms=now-age, provider=PROVIDER, agent="PRIVATE_AGENT",
                    model="PRIVATE_MODEL", account="PRIVATE_ACCOUNT", route="/v1/messages",
                    failed=status >= 400, failover=False, status=status,
                    input_bytes=1, output_bytes=1, input_tokens=0, output_tokens=0,
                    estimated_input_tokens=0, estimated_output_tokens=0)
    records = [event(0, 503), event(100, 503), event(1000, 200),
               event(7200000, 400), event(-7200000, 401)]
    ledger.write_text("".join(json.dumps(r) + "\n" for r in records))
    before = ledger.read_bytes(), ledger.stat().st_mtime_ns
    command = ["plugin", "host", "mail-watch", "--recent-minutes", "60"]
    for _ in range(2):
        result = run(*command, "--json")
        result.check_returncode()
        if json.loads(result.stdout) != {"alerts": [error], "sent": False, "capped": 0}:
            raise RuntimeError("Recent alerts incorrect")
    plain = run(*command)
    if "HTTP 503" not in plain.stdout or "PRIVATE_" in plain.stdout + plain.stderr:
        raise RuntimeError("Invalid plain preview")
    if before != (ledger.read_bytes(), ledger.stat().st_mtime_ns):
        raise RuntimeError("Ledger changed")
    ledger.write_bytes(b"PRIVATE_INCOMPLETE")
    preview("stdin independent of ledger", [failure], [error])
    bad = run(*command)
    if bad.returncode == 0 or bad.stdout or "PRIVATE_" in bad.stderr:
        raise RuntimeError("Invalid ledger did not fail closed")
    with (store / "watch.js").open("ab") as source:
        source.write(b"\n// changed digest\n")
    preview("modified source", [failure], None)
    print("Mail Watch acceptance passed", DIGEST)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        check(args.binary.resolve(strict=True), args.archive.resolve(strict=True), Path(directory).resolve())
