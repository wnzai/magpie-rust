"""Run a test harness or a manual smoke script inside a disposable home."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def sandbox(root, harness):
    home = root / "home"
    home.mkdir()
    env = os.environ.copy()
    for key in list(env):
        if key in ("MAGPIE_RUST_HOME", "MAGPIE_RUST_CONFIG",
            "OPENCODE_CONFIG_DIR", "GEMINI_CONFIG_DIR", "XDG_STATE_HOME",
            "XDG_CACHE_HOME", "XDG_DATA_HOME",
        ):
            del env[key]
    env.update(HOME=str(home), USERPROFILE=str(home), TMPDIR=str(root),
               TEMP=str(root), TMP=str(root), MAGPIE_RUST_TEST_SANDBOX=str(root),
               APPDATA=str(home / "AppData/Roaming"), LOCALAPPDATA=str(home / "AppData/Local"))
    clients = {
        "CODEX_HOME": home / ".codex",
        "CLAUDE_CONFIG_DIR": home / ".claude",
        "XDG_CONFIG_HOME": home / ".config",
        "OPENCODE_CONFIG": home / ".config/opencode/opencode.json",
        "GEMINI_CLI_HOME": home,
        "GEMINI_CONFIG_DIR": home / ".gemini",
    }
    for key, path in clients.items():
        # Rust harnesses create a different HOME per test. Fixed overrides
        # here would pin all of their children to the same client files.
        if harness:
            env.pop(key, None)
        else:
            env[key] = str(path)
    return env


def snapshot():
    result = {}
    for name in (".codex", ".claude"):
        top = Path.home() / name
        if not top.exists() and not top.is_symlink():
            continue
        for path in [top] + ([] if top.is_symlink() else list(top.rglob("*"))):
            st = path.lstat()
            digest = None
            if path.is_symlink():
                digest = os.readlink(path)
            elif path.is_file():
                digest = hashlib.sha256(path.read_bytes()).hexdigest()
            result[str(path)] = [st.st_mode, st.st_mtime_ns, digest]
    return result


def main(args):
    if args[0] in ("--snapshot", "--verify"):
        state = Path(args[1])
        if args[0] == "--snapshot":
            state.write_text(json.dumps(snapshot()), encoding="utf-8")
        elif json.loads(state.read_text(encoding="utf-8")) != snapshot():
            sys.exit("tests changed runner ~/.codex or ~/.claude")
        return 0
    harness = args[0] == "--harness"
    with tempfile.TemporaryDirectory(prefix="magpie-test-") as directory:
        env = sandbox(Path(directory).resolve(), harness)
        return subprocess.call(args[int(harness):], env=env)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
