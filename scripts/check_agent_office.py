"""Verify Agent Office from a pinned archive in an isolated home."""
import argparse
import base64
import html
import json
import re
import subprocess
import tempfile
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

DIGEST = "93284719a571652f654f2973490bd4aefec16a29c909e6f4f8af5c162dc9b63f"
SRI = "sha512-hujj++k+90da0FSz0E7L38SPH/LT8uGGVJnCEWy4IdEUi54WobzmR2cUCXc1JGvbwiOp9wDC0BNJlRhIICSatg=="
DAY = 86400000
OFFSET = 480 * 60000


def documents(data):
    yield data
    for match in re.finditer(rb"data:[^\s,\"'<>]*;base64,([A-Za-z0-9+/=]+)", data):
        yield from documents(base64.b64decode(match[1], validate=True))


def event(agent, timestamp, tokens):
    return dict(time_unix_ms=timestamp, provider="PRIVATE_PROVIDER", agent=agent,
                client=agent, caller="PRIVATE_CALLER", account="PRIVATE_ACCOUNT",
                model="PRIVATE_MODEL", route="/v1/responses", status=200,
                failed=False, failover=False, input_bytes=5, output_bytes=4,
                input_tokens=tokens, output_tokens=5, cache_read_tokens=0,
                cache_write_tokens=0, estimated_input_tokens=0, estimated_output_tokens=0,
                estimated=False, cost_usd=0.25, cache_saved_usd=0.0, priced=True)


def check(exe, home, archive, install=None):
    def run(*args):
        return subprocess.run([exe, "--home", home, *args], cwd=home, timeout=90,
                              env=dict(HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"), TMPDIR=str(home), PATH="/usr/bin:/bin"),
                              capture_output=True, text=True)

    doctor = run("doctor", "--clients-only", "--json")
    doctor.check_returncode()
    status = json.loads(doctor.stdout)
    if any(status["clients"].values()) or not all(
        Path(path).resolve().is_relative_to(home) for path in status["client_paths"].values()
    ):
        raise RuntimeError("Expected isolated client paths")

    cfg = home / ".config/magpie-rust"
    store = cfg / "plugin-packages"
    store.mkdir(parents=True, exist_ok=True)
    package = home / "package"
    unpack = run("plugin", "host", "unpack", archive, "--integrity", SRI, "--dir", package)
    unpack.check_returncode()
    report = json.loads(unpack.stdout)
    sha = report["source"]["sha256"]
    if sha != DIGEST:
        raise RuntimeError("Unexpected Agent Office digest")
    if report["executed"] is not False or report["compatibility"]["status"] != "offline_page":
        raise RuntimeError("Unexpected Agent Office unpack classification")

    args = ["plugin", "host", "page", "--sha256", sha, "--lang", "en"]
    absent = home / "absent.html"
    result = run(*args, "--output", absent, "--allow-usage-day")
    if result.returncode <= 0 or absent.exists():
        raise RuntimeError("Uninstalled Agent Office package was accepted")
    if install is None:
        package.rename(store / sha)
    else:
        install(home, package, report)

    def classification():
        result = run("plugin", "check", str(store / sha), "--json")
        return json.loads(result.stdout)["items"][0]["status"]

    if classification() != "offline_page":
        raise RuntimeError("Original Office not recognized")
    now = time.time_ns() // 1000000
    start = (now + OFFSET) // DAY * DAY - OFFSET
    today = datetime.fromtimestamp(start / 1000, timezone(timedelta(hours=8))).date()
    events = [event("codex", start, 20), event("codex", now, 30), event("claude", now, 40),
              event("codex", start - 1, 918273), event("claude", now + DAY, 918274),
              event("PRIVATE_AGENT", now, 918275)]
    ledger = cfg / "usage.jsonl"
    ledger.write_text("".join(json.dumps(row) + "\n" for row in events))
    before = ledger.read_bytes(), ledger.stat().st_mtime_ns
    failures = []
    try:
        for name, flags in [("none", []), ("summary", ["--allow-usage-summary"])]:
            output = home / (name + ".html")
            result = run(*args, "--output", output, *flags)
            if result.returncode <= 0 or output.exists():
                failures.append(name + " permission unexpectedly exported")

        output = home / "day.html"
        result = run(*args, "--output", output, "--allow-usage-day", "--day-offset-minutes", "480")
        if result.returncode:
            failures.append(result.stderr.strip())
        else:
            page = html.unescape(output.read_text())
            if "UTC+08:00" not in page or str(today) not in page:
                failures.append("missing UTC+08:00")
            blobs = list(documents(page.encode()))
            for marker in ["PRIVATE_", str(today - timedelta(days=1)), str(today + timedelta(days=1)),
                           "918273", "918274", "918275", str(home)]:
                if any(marker.encode() in blob for blob in blobs):
                    failures.append("embedded " + marker)
            if "script-src 'none'" not in page or "allow-scripts" in page or "text/javascript" in page:
                failures.append("unexpected script permissions")
            if not all(v in page for v in (str(today), "Codex", "Claude Code", "105 <small>Tokens", "<td>50</td><td>10</td><td><b>60", "<td>40</td><td>5</td><td><b>45")):
                failures.append("unexpected token totals")
        # Removing the installed tree revokes future exports with the same digest.
        removed = home / "removed-package"
        (store / sha).rename(removed)
        revoked = home / "revoked.html"
        result = run(*args, "--output", revoked, "--allow-usage-day")
        if result.returncode <= 0 or revoked.exists():
            failures.append("removed package was accepted")
        removed.rename(store / sha)
    finally:
        if before != (ledger.read_bytes(), ledger.stat().st_mtime_ns):
            raise RuntimeError("ledger modified")
    # A modified package retaining a bin entry cannot use the reviewed exception.
    (store / sha / "page" / "app.js").write_text("throw new Error('must not run')")
    if classification() != "review_only":
        failures.append("unreviewed bin treated as a static page")
    changed = home / "changed.html"
    result = run(*args, "--output", changed, "--allow-usage-day")
    if result.returncode == 0 or changed.exists():
        failures.append("modified source accepted")
    if failures:
        raise SystemExit("\n".join(failures))
    print("Agent Office acceptance passed", sha)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        check(args.binary.resolve(), Path(directory).resolve(), args.archive.resolve())
