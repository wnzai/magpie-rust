"""Exercise the launcher without reading the invoking user's configuration."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

RUNNER = Path(__file__).with_name("test_sandbox.py")
CLIENTS = ("CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "OPENCODE_CONFIG",
           "GEMINI_CLI_HOME", "GEMINI_CONFIG_DIR", "OPENCODE_CONFIG_DIR")


class Isolation(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name).resolve()
        self.env = dict(os.environ, HOME=temp.name, USERPROFILE=temp.name)
        self.env.update(dict.fromkeys(CLIENTS, str(self.home / "outside")))

    def invoke(self, *args):
        return subprocess.run([sys.executable, "-I", RUNNER, *args], env=self.env,
                              capture_output=True, text=True)

    def test_launcher(self):
        for flags in [[], ["--harness"]]:
            result = self.invoke(*flags, sys.executable, "-I", "-c", """
import os, sys
from pathlib import Path
root = Path(os.environ["MAGPIE_RUST_TEST_SANDBOX"])
assert Path.home().parent == root
for key in sys.argv[2:]:
    if key in os.environ:
        assert root in Path(os.environ[key]).parents
    else:
        assert sys.argv[1] == "True" or key == "OPENCODE_CONFIG_DIR"
print(root)
""", str(bool(flags)), *CLIENTS)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse(Path(result.stdout.strip()).exists())

    def test_detect_creation_and_edit(self):
        state = self.home / "state"
        for name in (".codex", ".claude"):
            self.assertEqual(self.invoke("--snapshot", state).returncode, 0)
            directory = self.home / name
            directory.mkdir()
            self.assertNotEqual(self.invoke("--verify", state).returncode, 0)
            path = directory / "settings"
            path.write_bytes(b"one")
            self.assertEqual(self.invoke("--snapshot", state).returncode, 0)
            self.assertEqual(self.invoke("--verify", state).returncode, 0)
            path.write_bytes(b"two")
            self.assertNotEqual(self.invoke("--verify", state).returncode, 0)


if __name__ == "__main__":
    unittest.main()
