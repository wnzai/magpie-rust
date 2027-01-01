"""Exercise release transitions offline across every translation."""
import re
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import readme_release as pins


class PluginOAuthTest(unittest.TestCase):
    def test_login_precedes_saved_session_use(self):
        readmes = list(pins.ROOT.glob("README*.md"))
        self.assertEqual(len(readmes), 8)
        for path in readmes:
            with self.subTest(language=path.name):
                rows = [line for line in path.read_text().splitlines()
                        if line.startswith("|") and "`doubao-work`" in line]
                self.assertEqual(len(rows), 1)
                row = rows[0]
                self.assertLess(row.index("`plugin host login`"), row.index("`plugin host serve --oauth`"))
                # Both commands can be ordered correctly while the text still
                # describes serve as a second sign-in.
                if path.name == "README.zh-CN.md":
                    self.assertRegex(row, r"先用\s*`plugin host login`\s*登录，再用\s*"
                                          r"`plugin host serve --oauth`\s*加载已保存的会话并启动服务。")
                elif path.name == "README.zh-TW.md":
                    self.assertRegex(row, r"先用\s*`plugin host login`\s*登入，再用\s*"
                                          r"`plugin host serve --oauth`\s*載入已儲存的工作階段並啟動服務。")
                for marker in ("v0.14.13 macOS arm64", "doubao-work", "kimi-work", "workbuddy"):
                    self.assertIn(marker, row)

    def test_host_example_uses_saved_account(self):
        guide = (pins.ROOT / "docs/plugin-provider-host.md").read_text()
        commands = [line.split()[3:] for line in guide.splitlines()
                    if line.startswith("magpie-rust plugin host ") and "--name workbuddy" in line]
        self.assertEqual([cmd[0] for cmd in commands],
                         ["auth-methods", "login", "status", "serve", "logout"])
        account = ["--name", "workbuddy", "--provider", "workbuddy"]
        self.assertEqual(commands[1][1:], account + ["--method", "0"])
        self.assertEqual(commands[3][1:], account + ["--oauth", "--gateway-key-env",
                                                   "MAGPIE_PLUGIN_LOCAL_KEY", "--listen", "127.0.0.1:3430"])

    def test_published_cli_scope(self):
        parity = (pins.ROOT / "docs/magpie-parity.md").read_text()
        section = parity.split("## v0.14.13 macOS arm64", 1)[1].split("\n## ", 1)[0]
        rows = [line for line in section.splitlines() if line.startswith("| `")]
        self.assertEqual(len(rows), 3)
        self.assertIn("Only WorkBuddy", section)
        self.assertIn("仅 WorkBuddy", section)
        for baseline in ("68fe333", "Trae CN", "Qwen Token Plan Cookie"):
            self.assertNotIn(baseline, section)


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


class TagSnapshotTest(unittest.TestCase):
    def test_tag_preflight_is_offline_and_rejects_drift_in_each_file(self):
        files = {name: (pins.ROOT / name).read_text(encoding="utf-8")
                 for name in pins.INSTALL_MODES}
        stable, code = re.search(r"android-(v[\d.]+)-vc(\d+)", files["README.md"]).groups()
        tag = "v99.1.2"
        with tempfile.TemporaryDirectory() as tmp, patch.dict(pins.gate, {"evaluate_release_readiness": None}):
            root = Path(tmp)
            (root / "site").mkdir()
            for name, text in files.items():
                (root / name).write_text(text.replace(stable, tag), encoding="utf-8")
            pins.check_tag(root, tag, code)
            for name in files:
                path = root / name
                text = path.read_text(encoding="utf-8")
                queried = text.replace(".dmg)", ".dmg?download=1)").replace('.dmg"', '.dmg?download=1"')
                queried = queried.replace("scripts/install.sh ", "scripts/install.sh?ref=docs%20test ", 1)
                queried = re.sub(r"-release\.apk(?!\.)", "-release.apk?download=1", queried)
                path.write_text(queried, encoding="utf-8")
                pins.check_tag(root, tag, code)
                path.write_text(text, encoding="utf-8")
                changes = [(f"/{tag}/scripts/install.sh", f"/{stable}/scripts/install.sh"),
                           (f"/download/{tag}/", f"/download/{stable}/")]
                download = f"{pins.BASE}download/{tag}/"
                for prefix in ("x", "https://example.invalid/"):
                    changes.append((download, prefix + download))
                changes.extend((download, download.replace(before, after)) for before, after in
                               (("https:", "http:"), ("github.com", "example.invalid"),
                                ("/releases/download/", "/releases/broken/")))
                for asset in ("magpie-rust-desktop-macos-arm64.dmg",
                              "magpie-rust-linux-arm64.tar.gz", "magpie-rust-android-"):
                    if download + asset in text:
                        changes.append((download + asset, download + "x" + asset))
                if name == "site/index.html":
                    changes.extend([("<code>curl", "<code>xcurl"),
                                    ("<code>curl", "<code>broken curl"),
                                    (pins.BASE + "download/", "bad" + pins.BASE + "download/"),
                                    ("/magpie-rust-android-", "/bad-magpie-rust-android-")])
                arg = re.search(r"sh -s -- (?:--desktop )?" + re.escape(tag), text)[0]
                changes += [(arg, arg.replace(tag, stable)), (arg, arg.removesuffix(tag))]
                for before, after in changes:
                    with self.subTest(name=name, before=before, after=after):
                        self.assertIn(before, text)
                        path.write_text(text.replace(before, after, 1), encoding="utf-8")
                        with self.assertRaisesRegex(ValueError, re.escape(name)):
                            pins.check_tag(root, tag, code)
                if name.startswith("site/"):
                    stale = text.replace(f"-vc{code}-", f"-vc{int(code) - 1}-", 1)
                    self.assertNotEqual(stale, text)
                    path.write_text(stale, encoding="utf-8")
                    with self.assertRaisesRegex(ValueError, re.escape(name)):
                        pins.check_tag(root, tag, code)
                    path.write_text(text, encoding="utf-8")
                    pins.check_tag(root, tag, code)
                path.unlink()
                with self.assertRaisesRegex(ValueError, re.escape(name)):
                    pins.check_tag(root, tag, code)
                path.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    unittest.main()
