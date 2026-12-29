"""Offline control-flow tests. No Apple identity, network or macOS required."""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("notarize-macos.sh")
MOCK = r"""#!/bin/bash
set -eu
echo "${0##*/} ${1:-}" >> "$TRACE"
case "${0##*/} $1" in
  "base64 -D") cat >/dev/null ;;
  "security find-identity") printf '1) %040d Developer ID Application: Test (A123456789)\n' 1 ;;
  "hdiutil attach")
     app="$6/Magpie-Rust Desktop.app/Contents/MacOS"
     mkdir -p "$app"
     touch "$app/app" "$app/sidecar"
     chmod +x "$app/"* ;;
  "hdiutil create") touch "${!#}" ;;
  "ditto "*) cp -R "$1" "$2" ;;
  "codesign -dv") echo TeamIdentifier=A123456789 ;;
  "plutil -extract") echo "$VERDICT" ;;
  "xcrun stapler") if [[ $2 == validate && $VERDICT_STEP == ticket ]]; then exit 1; fi ;;
  "spctl --assess") if [[ $VERDICT_STEP == gatekeeper ]]; then exit 1; fi ;;
esac
"""


class Distribution(unittest.TestCase):
    def test_fail_closed(self):
        for failure in ("missing", "rejected", "ticket", "gatekeeper", "none"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                for cmd in (
                    "base64 security hdiutil ditto codesign plutil xcrun spctl".split()
                ):
                    path = root / cmd
                    path.write_text(MOCK)
                    path.chmod(0o700)
                (root / "input.dmg").touch()
                trace = root / "trace"
                env = dict(
                    PATH=tmp + os.pathsep + os.defpath + ":/sbin",
                    RUNNER_TEMP=tmp,
                    TRACE=str(trace),
                    APPLE_TEAM_ID="A123456789",
                    APPLE_CERTIFICATE_BASE64="dummy",
                    APPLE_CERTIFICATE_PASSWORD="dummy",
                    APPLE_ID="test.invalid",
                    APPLE_APP_PASSWORD="" if failure == "missing" else "dummy",
                    VERDICT_STEP=failure,
                    VERDICT="Invalid" if failure == "rejected" else "Accepted",
                )
                result = subprocess.run(
                    ["bash", str(SCRIPT.resolve()), "input.dmg", "out.dmg"],
                    cwd=tmp,
                    env=env,
                    capture_output=True,
                    check=False,
                )
                self.assertEqual(
                    result.returncode == 0, failure == "none", result.stderr
                )
                self.assertEqual((root / "out.dmg").exists(), failure == "none")
                self.assertFalse(list(root.glob("magpie-sign.*")))
                if failure != "missing":
                    log = trace.read_text()
                    self.assertIn("security delete-keychain", log)
                    self.assertEqual(log.count("codesign --force"), 4)
                    self.assertIn("xcrun notarytool", log)


if __name__ == "__main__":
    unittest.main()
