"""Verify the reviewed Skill Usage page using one isolated Claude session."""
import argparse
from datetime import datetime, timezone
import base64
import html
import json
import subprocess
import tempfile
from pathlib import Path


SRI = "sha512-SxJjbnfWtgsJfzO7wrijVfuHBHlbhGKDBIBA/sJcW66QFng3xRn9eq7HQs1T4xXlggxOKmOHudLBZM+KWvFHAg=="
DIGEST = "4122c04170fe3a1923e27b3764c63779fddcd87f234d8ec82421392490aee4f4"
PACKAGE = "@magpie-community/page-skill-usage"


def documents(data):
    """Yield a document and every embedded base64 data document in it."""
    yield data
    for marker in (b"data:",):
        start = 0
        while (at := data.find(marker, start)) >= 0:
            comma = data.find(b",", at)
            if comma < 0 or b";base64" not in data[at:comma]:
                start = at + len(marker)
                continue
            end = comma + 1
            while end < len(data) and data[end] in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=":
                end += 1
            try:
                yield from documents(base64.b64decode(data[comma + 1 : end], validate=True))
            except ValueError:
                pass
            start = end


def check(executable: Path, archive: Path, install=None) -> None:
    with tempfile.TemporaryDirectory() as temporary:
        home = Path(temporary).resolve()
        config = home / ".config"
        config.mkdir()
        # Deliberately construct a small environment. In particular, never inherit
        # a real client account or an agent's config directory.
        env = {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(config),
            "TMPDIR": str(home),
            "PATH": "/usr/bin:/bin",
        }

        def run(*args, input_text=None):
            return subprocess.run(
                [str(executable), "--home", str(home), *args],
                cwd=home,
                env=env,
                input=input_text,
                capture_output=True,
                text=True,
                timeout=90,
            )

        doctor = run("doctor", "--clients-only", "--json")
        doctor.check_returncode()
        status = json.loads(doctor.stdout)
        if any(status["clients"].values()) or not all(
            Path(path).resolve().is_relative_to(home)
            for path in status["client_paths"].values()
        ):
            raise RuntimeError("Expected isolated client paths")

        # The command must not discover or unpack an uninstalled package.
        today = datetime.now(timezone.utc).date().isoformat()
        session = (
            json.dumps({"timestamp": today + "T03:04:05Z", "type": "assistant", "message": {"content": [
                {"type": "tool_use", "name": "Skill", "input": {"skill": "alpha", "args": "PRIVATE_MARKER"}},
            ]}})
            + "\n"
        )
        output = home / "NEW.html"
        absent = run("plugin", "host", "skill-usage", "--agent", "claude", "--output", str(output), "--lang", "en", input_text=session)
        if absent.returncode == 0 or output.exists():
            raise RuntimeError("uninstalled package was accepted")

        store = config / "magpie-rust" / "plugin-packages"
        store.mkdir(parents=True)
        package = home / "package"
        unpack = run("plugin", "host", "unpack", str(archive), "--integrity", SRI, "--dir", str(package))
        unpack.check_returncode()
        report = json.loads(unpack.stdout)
        source = report["source"]
        if source["sha256"] != DIGEST or source.get("package") != PACKAGE:
            raise RuntimeError("Unexpected Skill Usage package digest")
        if report["executed"] is not False or report["compatibility"]["status"] != "skill_snapshot":
            raise RuntimeError("Unexpected Skill Usage unpack classification")
        if install is None:
            package.rename(store / DIGEST)
        else:
            install(home, package, report)

        bad = run("plugin", "host", "skill-usage", "--agent", "claude", "--output", str(output), "--lang", "en", input_text="{bad json}\n")
        if bad.returncode == 0 or output.exists():
            raise RuntimeError("malformed JSONL was accepted")

        session += "".join(
            json.dumps({"timestamp": stamp, "type": "assistant", "message": {"content": [
                {"type": "tool_use", "name": "Skill", "input": {"skill": skill}},
            ]}}) + "\n"
            for stamp, skill in [(today + "T03:05:05Z", "alpha"), (today + "T04:05:06Z", "beta"), (today + "T04:06:06Z", "alpha")]
        )
        session += json.dumps({"timestamp": today + "T04:07:06Z", "type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": "Read", "input": {"file_path": str(home / "skills" / "gamma" / "SKILL.md")}},
        ]}}) + "\n"
        result = run("plugin", "host", "skill-usage", "--agent", "claude", "--output", str(output), "--lang", "en", input_text=session)
        result.check_returncode()
        page = html.unescape(output.read_text())
        blobs = list(documents(page.encode()))
        rows = next(
            (json.loads(line.removeprefix(b"const data=").removesuffix(b";"))["rows"]
             for blob in blobs for line in blob.splitlines() if line.startswith(b"const data=")),
            [],
        )
        day = str(int(datetime.fromisoformat(today + "T00:00:00+00:00").timestamp()) * 1000)
        if {row["name"]: row["days"] for row in rows} != {
            "alpha": {day: [3, 0]}, "beta": {day: [1, 0]}, "gamma": {day: [0, 1]},
        }:
            raise RuntimeError("Unexpected explicit or inferred skill counts")
        if any(b"PRIVATE_MARKER" in blob or str(home).encode() in blob for blob in blobs) or b"/Users/" in b"\n".join(blobs):
            raise RuntimeError("source path leaked into page")
        if "script-src data:" not in page or "connect-src 'none'" not in page:
            raise RuntimeError("unsafe page policy")

        original = output.read_bytes()
        overwritten = run("plugin", "host", "skill-usage", "--agent", "claude", "--output", str(output), "--lang", "en", input_text=session)
        if overwritten.returncode == 0 or output.read_bytes() != original:
            raise RuntimeError("existing output was overwritten")

        removed_tree = home / "removed-package"
        (store / DIGEST).rename(removed_tree)
        revoked = home / "revoked.html"
        removed = run("plugin", "host", "skill-usage", "--agent", "claude", "--output", str(revoked), "--lang", "en", input_text=session)
        if removed.returncode <= 0 or revoked.exists():
            raise RuntimeError("removed package was accepted")
        removed_tree.rename(store / DIGEST)

        # A reviewed tree is immutable. Changing even an unused asset invalidates it.
        changed = store / DIGEST / "page" / "dashboard.js"
        changed.write_text("throw new Error('must not execute')")
        modified = run("plugin", "host", "skill-usage", "--agent", "claude", "--output", str(home / "changed.html"), "--lang", "en", input_text=session)
        if modified.returncode == 0 or (home / "changed.html").exists():
            raise RuntimeError("modified package was accepted")
        print("Skill Usage acceptance passed", DIGEST)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    check(args.binary.resolve(), args.archive.resolve())
