"""Exercise release transitions offline across every translation."""
import unittest
import re
from unittest.mock import patch

import readme_release as pins


class DownloadTest(unittest.TestCase):
    def setUp(self):
        self.files = {p.name: p.read_text() for p in pins.ROOT.glob("README*.md")}
        self.assertEqual(len(self.files), 8)
        tag, code = pins.re.search(r"android-(v[\d.]+)-vc(\d+)", self.files["README.md"]).groups()
        self.files = {name: pins.promote_text(text, tag, code, "v1.2.3", "101")
                      for name, text in self.files.items()}
        self.target = ("v1.2.5", "103")  # skipped a failed tag
        sample = pins.promote_text(self.files["README.md"], "v1.2.3", "101", *self.target)
        self.assets = [{"name": name, "size": 10, "state": "uploaded"}
                       for name in pins.validate(sample, *self.target)]
        fetch = patch.dict(pins.gate["evaluate_release_readiness"].__globals__, {})
        self.addCleanup(fetch.stop)
        fetch.start()["fetch_release"] = lambda **kwargs: self.response

    def test_pending_failure_success_and_rerun(self):
        for self.response in [(404, None), (200, {"draft": True, "assets": self.assets}),
                              (200, {"prerelease": True, "assets": self.assets}),
                              (200, {"assets": self.assets[:-1]}),
                              (200, {"assets": [dict(a, size=0) for a in self.assets]})]:
            with self.assertRaises(ValueError):
                pins.check(self.files, self.target)
        self.response = (200, {"assets": self.assets})
        updated = pins.check(self.files, self.target)
        self.assertEqual(updated, pins.check(updated, self.target))
        for text in updated.values():
            self.assertIn("/download/v1.2.5/", text)
            self.assertNotIn("v1.2.3", text)

    def test_translation_drift(self):
        self.response = (200, {"assets": self.assets})
        for name, text in self.files.items():
            for needle in ("/download/", "/scripts/install.sh", "-vc101-", "sh -s -- v1.2.3"):
                with self.subTest(name=name, needle=needle), self.assertRaises(ValueError):
                    pins.check({**self.files, name: text.replace(needle, "broken", 1)}, self.target)

    def test_release_notes_label_matches_linked_document(self):
        pattern = re.compile(r"\[([^\]]*?v(\d+\.\d+\.\d+)[^\]]*?(?:release notes|Release Notes|发布说明|發行說明|リリースノート|릴리스 노트|Notas|Hinweise|Notes de version)[^\]]*)\]\(docs/releases/(v\d+\.\d+\.\d+)\.md\)", re.IGNORECASE)
        for name, text in self.files.items():
            for match in pattern.finditer(text):
                self.assertEqual(match.group(2), match.group(3)[1:], f"{name}: release-notes label/link mismatch")


if __name__ == "__main__":
    unittest.main()
