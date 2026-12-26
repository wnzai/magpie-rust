#!/usr/bin/env python3
"""Targeted regression tests for the Magpie-Rust website (site/index.html & site/languages.js)."""

from __future__ import annotations

import importlib.util
import pathlib
import re
import subprocess
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
SITE_DIR = ROOT / "site"
INDEX_HTML = SITE_DIR / "index.html"
LANGUAGES_JS = SITE_DIR / "languages.js"

LANGS = ("en", "zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr")


def _load_module(name: str, path: pathlib.Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


check_metrics = _load_module("check_metrics_for_site_test", ROOT / "scripts/check-metrics.py")
pages_gate = _load_module("check_pages_release_for_site_test", ROOT / "scripts/check-pages-release.py")


class SiteRegressionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.html = INDEX_HTML.read_text(encoding="utf-8")
        cls.js = LANGUAGES_JS.read_text(encoding="utf-8")
        cls.translations = check_metrics.load_site_translations()
        cls.cargo_version = check_metrics.load_cargo_version()

    def test_languages_js_parses_cleanly_with_node(self) -> None:
        proc = subprocess.run(
            ["node", "--check", str(LANGUAGES_JS)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_all_eight_languages_have_identical_non_empty_keys(self) -> None:
        self.assertEqual(set(self.translations.keys()), set(LANGS))
        en_keys = set(self.translations["en"].keys())
        self.assertGreater(len(en_keys), 200)
        for lang in LANGS:
            lang_keys = set(self.translations[lang].keys())
            self.assertEqual(lang_keys, en_keys, f"key set mismatch for {lang}")
            for key, val in self.translations[lang].items():
                self.assertIsInstance(val, str, f"{lang}.{key} is not a string")
                self.assertTrue(val.strip(), f"{lang}.{key} is empty")

    def test_every_html_i18n_and_alt_key_exists_in_all_languages(self) -> None:
        html_keys = set(re.findall(r'data-i18n(?:-rich)?="([^"]+)"', self.html))
        html_keys.update(re.findall(r'data-alt="([^"]+)"', self.html))
        self.assertGreater(len(html_keys), 150)
        for lang in LANGS:
            missing = sorted(html_keys - set(self.translations[lang].keys()))
            self.assertEqual(missing, [], f"missing keys in {lang}: {missing}")

    def test_plain_i18n_keys_do_not_leak_raw_markdown_markers(self) -> None:
        plain_keys = set(re.findall(r'data-i18n="([^"]+)"', self.html))
        rich_keys = set(re.findall(r'data-i18n-rich="([^"]+)"', self.html))
        plain_only = plain_keys - rich_keys
        for lang in LANGS:
            for key in sorted(plain_only):
                val = self.translations[lang][key]
                self.assertNotIn("`", val, f"raw backtick in plain data-i18n {lang}.{key}: {val}")
                self.assertNotIn("**", val, f"raw bold marker in plain data-i18n {lang}.{key}: {val}")

    def test_core_sections_are_localized_in_all_non_english_languages(self) -> None:
        must_differ_from_en = [
            "unofficialBadge",
            "unofficialNotice",
            "heroValue",
            "headline",
            "chg0130Title",
            "chg0130Body",
            "whyTitle",
            "scopeCanBadge",
            "scopeManualBadge",
            "scopeKeepBadge",
            "mRowKeys",
            "mRowGroups",
            "mRowOAuth",
            "mRowProvPlugins",
            "mRowMcp",
            "exTitle",
            "exMockTitle",
            "exCase429",
            "exCase503",
            "exRevRevert",
            "demoBadge",
            "cSim429",
            "cSim503",
        ]
        for lang in LANGS[1:]:
            for key in must_differ_from_en:
                self.assertNotEqual(
                    self.translations[lang][key],
                    self.translations["en"][key],
                    f"{lang}.{key} was not translated from English",
                )

    def test_hero_name_unofficial_notice_and_value_sentence(self) -> None:
        self.assertIn("<h1>Magpie-Rust</h1>", self.html)
        self.assertIn('data-i18n="unofficialBadge"', self.html)
        self.assertIn('data-i18n="unofficialNotice"', self.html)
        self.assertIn('href="https://github.com/yetone/magpie"', self.html)
        self.assertIn('data-i18n="heroValue"', self.html)
        for lang in LANGS:
            self.assertIn("Magpie-Rust", self.translations[lang]["pageTitle"])
            self.assertIn("Claude Code", self.translations[lang]["heroValue"])
            # Title (heroValue) explains core value; subtitle (headline) explains 429/503 without repeating them in both.
            self.assertNotIn("429", self.translations[lang]["heroValue"])
            self.assertNotIn("503", self.translations[lang]["heroValue"])
            self.assertIn("429", self.translations[lang]["headline"])
            self.assertIn("503", self.translations[lang]["headline"])

    def test_migration_boundaries_cover_plugins_mcp_groups_and_logins(self) -> None:
        for key in (
            "mRowKeys",
            "mRowClients",
            "mRowGroups",
            "mRowOAuth",
            "mRowProvPlugins",
            "mRowMiddleware",
            "mRowExt",
            "mRowClientPlugins",
            "mRowMcp",
            "mRowShare",
        ):
            self.assertIn(f'data-i18n="{key}"', self.html)
        en = self.translations["en"]
        self.assertIn("failover", en["mRowGroupsDesc"])
        self.assertIn("round-robin", en["mRowGroupsDesc"])
        self.assertIn("smart", en["mRowGroupsDesc"])
        self.assertIn("Copilot", en["mRowOAuthDesc"])
        self.assertIn("--no-logins", en["mRowOAuthDesc"])
        self.assertIn("Bun", en["mRowProvPluginsDesc"])
        self.assertIn("onRequest", en["mRowMiddlewareDesc"])
        self.assertIn("MCP Hub", en["mRowMcpDesc"])
        self.assertIn("docs/migration.md", self.html)
        for lang in LANGS:
            strings = self.translations[lang]
            for key, terms in (
                ("mRowKeysDesc", ("provider update",)),
                ("mRowMiddlewareDesc", ("block-patterns", "guard on rules.json")),
                ("mRowProvPluginsDesc", ("Magpie", "Chat Completions", "SSE")),
            ):
                for term in terms:
                    self.assertIn(term, strings[key], f"{lang}.{key}")
                    self.assertIn(term, strings["chg0130Body"], lang)
            self.assertIn(f"v{self.cargo_version}", strings["chg0130Title"])
            self.assertIn("v0.12.7", strings["chg0127Title"])
            self.assertIn("v0.12.7 macOS arm64 CLI", strings["verifiedDetail"])
            self.assertIn("v0.9.1 macOS DMG", strings["verifiedDetail"])
            self.assertIn("v0.5.0 Apple M5", strings["verifiedDetail"])

    def test_429_503_example_simulation_markers_and_reversible_scope(self) -> None:
        for needle in (
            'id="c-sim429"',
            'id="c-sim503"',
            'data-scene="no503"',
            "group_5xx_failover_requires_idempotency_or_explicit_opt_in",
            "magpie-rust import-magpie --dry-run --no-logins",
            "x-magpie-failover-skipped",
            ".magpie-rust.bak",
            "~/.config/magpie-rust/magpie.json",
        ):
            self.assertIn(needle, self.html + "\n" + self.js)

    def test_no_absolute_promises_unsupported_multipliers_(self) -> None:
        combined = self.html + "\n" + self.js
        forbidden_patterns = [
            r"\b17×",
            r"\b7\.4×",
            r"17\s*倍",
            r"7\.4\s*倍",
            r"17\s*배",
            r"7\.4\s*배",
            r"No 2 AM 429s",
            r"zero 5xx double-billing",
            r"Never silently double-bills",
            r"\bseatbelt\b",
            r"安全带",
            r"安全帶",
            r"EXCLUSIVE IN PURE RUST",
            r"zero bloat",
            r"zero-PII",
            r"51K-star",
            r"5\.1万",
            r"5\.1만",
            r"never leaks a token",
            r"always preserved",
            r"20\.5 KiB",
            r"~80 KiB",
        ]
        for pat in forbidden_patterns:
            match = re.search(pat, combined, re.IGNORECASE)
            self.assertIsNone(match, f"forbidden pattern matched in site/: {pat} -> {match.group(0) if match else ''}")

    def test_version_changes_and_community_links(self) -> None:
        tag = f"v{self.cargo_version}"
        for url in (
            f"https://github.com/wnzai/magpie-rust/releases/tag/{tag}",
            "https://github.com/wnzai/magpie-rust/blob/main/docs/releases/v0.12.7.md",
            "https://github.com/wnzai/magpie-rust/blob/main/CHANGELOG.md",
            "https://github.com/wnzai/magpie-rust/issues",
            "https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml",
            "https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml",
            "https://github.com/wnzai/magpie-rust/pulls",
            "https://github.com/wnzai/magpie-rust/blob/main/CONTRIBUTING.md",
            "https://github.com/wnzai/magpie-rust/discussions",
        ):
            self.assertIn(url, self.html, f"missing community/release link: {url}")

    def test_macos_signing_guidance_in_every_language(self) -> None:
        # Check the meaning of the localized warnings, including the target of
        # the signature check. A bare mention of "ad-hoc" also matched the old DMG claim.
        warnings = {
            "en": ("DMG is unsigned", "developer identity", "notarization", "mounting"),
            "zh-CN": ("DMG 未签名", "不能证明开发者身份", "公证", "挂载后"),
            "zh-TW": ("DMG 未簽署", "無法證明開發者身分", "公證", "掛載後"),
            "ja": ("DMG は未署名", "開発者の身元", "公証", "マウント後"),
            "ko": ("DMG는 미서명", "개발자 신원", "공증", "마운트한 뒤"),
            "es": ("DMG no está firmado", "identidad del desarrollador", "notarización", "Tras montarlo"),
            "de": ("DMG ist unsigniert", "Identität des Entwicklers", "Notarisierung", "Einbinden"),
            "fr": ("DMG est non signé", "identité du développeur", "notarisation", "Après montage"),
        }
        verify = "codesign --verify --deep --strict"
        for lang in LANGS:
            strings = self.translations[lang]
            readme = ROOT / ("README.md" if lang == "en" else f"README.{lang}.md")
            text = readme.read_text()
            note = next(line for line in text.splitlines() if verify in line)
            unsigned, identity, notarization, mounted = warnings[lang]
            messages = {
                "artifacts": strings["artifacts"],
                "osMetaMac": strings["osMetaMac"],
                readme.name: note,
            }
            for name, message in messages.items():
                with self.subTest(lang=lang, surface=name):
                    for term in (unsigned, identity, notarization, ".app", "ad-hoc", "Apple Developer ID", "Gatekeeper"):
                        self.assertIn(term.lower(), message.lower())
                    self.assertLess(message.index("SHA256SUMS.txt"), message.index(unsigned))
                    self.assertLess(message.index(unsigned), message.index(".app"))
                    if name != "osMetaMac":
                        self.assertLess(message.index(mounted), message.index(verify))
                    self.assertLess(message.index(".app"), message.lower().index("ad-hoc"))
            self.assertNotRegex(text, r"(?i)quarantine|quarantäne|quarantaine|免隔[离離]|open anyway|xattr -")
            self.assertIn("docs/deployment.md#macos-desktop-dmg", text)

        defaults = re.findall(r'data-i18n="artifacts">([^<]+)', self.html)
        self.assertEqual(defaults, [self.translations["en"]["artifacts"]] * 2)
        self.assertNotRegex(self.html + self.js, r"(?i)quarantine|免隔[离離]|open anyway|xattr -")
        guide = (ROOT / "docs/deployment.md").read_text()
        self.assertIn("### macOS Desktop DMG\n", guide)
        self.assertIn(f'{verify} "/Volumes/Magpie-Rust Desktop/Magpie-Rust Desktop.app"', guide)
        first_run = (ROOT / "docs/first-run.md").read_text()
        for section in first_run.split("## 中文"):
            self.assertIn(verify, section)
            self.assertIn("Apple Developer ID", section)
            self.assertIn("Gatekeeper", section)

    def test_friend_links_downloads_and_release_gate(self) -> None:
        for friend in (
            "https://github.com/yetone/magpie",
            "https://github.com/wnzai/unrattle",
            "https://github.com/wnzai/curtain",
            "https://github.com/wnzai/parachute",
            "https://github.com/wnzai/portaplug",
        ):
            self.assertIn(friend, self.html, f"missing friend link: {friend}")

        reqs = pages_gate.extract_requirements(SITE_DIR)
        tag = f"v{self.cargo_version}"
        self.assertEqual(list(reqs.keys()), [tag])
        manifest = (ROOT / "mobile/android/AndroidManifest.xml").read_text()
        code = re.search(r'android:versionCode="(\d+)"', manifest).group(1)
        self.assertIn(f'android:versionName="{self.cargo_version}"', manifest)
        apk = f"magpie-rust-android-{tag}-vc{code}-release.apk"
        self.assertIn(apk, reqs[tag])
        self.assertIn(apk + ".sha256", reqs[tag])
        self.assertIn("magpie-rust-windows-x86_64.zip", reqs[tag])
        self.assertIn("magpie-rust-windows-x86_64.zip.sha256", reqs[tag])
        for lang in LANGS:
            readme = ROOT / ("README.md" if lang == "en" else f"README.{lang}.md")
            text = readme.read_text()
            self.assertIn(apk, text)
            # A correct download URL can still have an outdated visible label.
            for line in text.splitlines():
                if apk in line:
                    for label in re.findall(r"\bversionCode\s*=\s*(\d+)", line):
                        self.assertEqual(label, code, f"{readme.name}: stale APK versionCode")
            self.assertIn(f"docs/releases/{tag}.md", text)
            self.assertIn("7,045,040 B", text)
            self.assertIn("v0.12.7", next(line for line in text.splitlines() if "7,045,040 B" in line))
            for guide in ("provider-edit", "block-patterns", "plugin-bridge"):
                self.assertIn(f"docs/{guide}.md", text)
            self.assertNotIn("magpie-rust disconnect claude\nmagpie-rust down", text)

    def test_internal_anchors_and_assembled_assets_exist(self) -> None:
        ids = set(re.findall(r'\bid="([^"]+)"', self.html))
        for anchor in re.findall(r'href="#([^"]+)"', self.html):
            self.assertIn(anchor, ids, f"broken internal anchor: #{anchor}")

        assembled_files = {
            "index.html",
            "languages.js",
            "site.webmanifest",
            "favicon.ico",
            "apple-touch-icon.png",
            "icon-192.png",
            "icon-512.png",
            "mark.svg",
            "mark-dark.svg",
            "mark-small.svg",
            "mark-small-dark.svg",
            "showcase-light.svg",
            "showcase-dark.svg",
            "social-preview.png",
        }
        for folder in (ROOT / "docs/screenshots",):
            for p in folder.iterdir():
                if p.is_file() and (
                    p.name.startswith("phone-")
                    or p.name.startswith("app-dashboard")
                    or p.name == "app-wizard-light.png"
                    or p.name.startswith("demo-")
                ):
                    assembled_files.add(p.name)

        local_refs = re.findall(r'(?:src|srcset|href)="([^":#?][^":#?]*)"', self.html)
        for ref in local_refs:
            if ref in ("./",):
                continue
            self.assertIn(ref, assembled_files, f"referenced local asset not assembled by pages.yml: {ref}")

    def test_cool_gray_monochrome_palette(self) -> None:
        self.assertNotIn("#2563EB", self.html)
        self.assertNotIn("#1D4ED8", self.html)
        self.assertNotIn("sheenPass", self.html)
        self.assertNotIn("bandSweep", self.html)

    def test_detect_os_handles_mobile_ipados_desktop_and_unknown(self) -> None:
        m = re.search(r"function detectOs\([^\)]*\)\s*\{[\s\S]*?\n\}", self.js)
        self.assertIsNotNone(m, "detectOs function not found in site/languages.js")
        fn_src = m.group(0)
        node_script = (
            fn_src
            + """
const cases = [
  [{ userAgent: "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/128.0.0.0 Mobile Safari/537.36", platform: "Linux armv8l", maxTouchPoints: 5 }, "android"],
  [{ userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1", platform: "iPhone", maxTouchPoints: 5 }, "ios"],
  [{ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.0 Safari/605.1.15", platform: "MacIntel", maxTouchPoints: 5 }, "ios"],
  [{ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 Chrome/128.0.0.0 Safari/537.36", platform: "MacIntel", maxTouchPoints: 0 }, "mac"],
  [{ userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/128.0.0.0 Safari/537.36", platform: "Win32", maxTouchPoints: 0 }, "win"],
  [{ userAgent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/128.0.0.0 Safari/537.36", platform: "Linux x86_64", maxTouchPoints: 0 }, "linux"],
  [{ userAgent: "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 Chrome/128.0.0.0 Safari/537.36", platform: "Linux x86_64", maxTouchPoints: 0 }, "unknown"],
  [{ userAgent: "CustomBot/1.0", platform: "", maxTouchPoints: 0 }, "unknown"],
];
for (const [nav, expected] of cases) {
  const actual = detectOs(nav);
  if (actual !== expected) {
    console.error("Mismatch:", nav, "expected", expected, "got", actual);
    process.exit(1);
  }
}
"""
        )
        proc = subprocess.run(["node", "-e", node_script], capture_output=True, text=True, check=False)
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_mobile_safe_padding_and_install_bar_wrapping(self) -> None:
        self.assertNotRegex(self.html, r"\.top-inner\s*\{[^}]*\bpadding:\s*[^;]*\s0\s*;")
        self.assertIn(".top-inner { display: flex; flex-wrap: wrap; align-items: center; gap: .4rem 1.25rem; padding-block: .58rem; }", self.html)
        install_code_match = re.search(r"\.install-bar code\s*\{([^}]*)\}", self.html)
        self.assertIsNotNone(install_code_match)
        install_code_css = install_code_match.group(1)
        self.assertIn("pre-wrap", install_code_css)
        self.assertNotIn("nowrap", install_code_css)
        self.assertNotIn("scrollbar-width: none", install_code_css)

    def test_ex_rev_revert_does_not_tell_users_to_delete_whole_magpie_json(self) -> None:
        misleading = [
            "until you delete it",
            "需手动删除",
            "手動刪除",
            "手動で削除",
            "직접 삭제",
            "hasta que lo borres",
            "bis du sie löschst",
            "suppression manuelle",
        ]
        for lang in LANGS:
            val = self.translations[lang]["exRevRevert"]
            self.assertIn("magpie.json", val)
            self.assertIn("magpie-rust disconnect claude", val)
            self.assertIn("magpie-rust down", val)
            self.assertNotIn("magpie-rust disconnect claude && magpie-rust down", val, f"{lang}.exRevRevert should not chain down onto single-client disconnect")
            for phrase in misleading:
                self.assertNotIn(phrase, val, f"{lang}.exRevRevert still suggests deleting whole magpie.json: {val}")

    def test_simulation_epoch_guard_and_mock_captions(self) -> None:
        for needle in (
            "let simRunId = 0;",
            "function cancelActiveSim(",
            "runId !== simRunId",
            "consoleState.log = [];",
            "autoLoopKickoffTimer",
            "activeScene: null",
            "magpie-rust status  # gate: active",
            'heroInstallBar.hidden = !(selectedOs === "mac" || selectedOs === "linux")',
        ):
            self.assertIn(needle, self.js)
        # Superseded animation frame must return early without hiding the shared packet dot
        self.assertRegex(
            self.js,
            r"if\s*\(token !== activeAnimId\)\s*\{\s*return resolve\(false\);\s*\}",
        )
        # Narrow mobile log box must reserve room for two full wrapped entries without clipping
        self.assertIn(".c-log { height: 8.8rem; overflow-y: auto; }", self.html)
        for key in ("demoTag", "oauthMockCaption", "desktopMockCaption", "phoneMockCaption", "osDownloadAndroid", "osMetaAndroid", "osDownloadIos", "osMetaIos", "osDownloadUnknown", "osMetaUnknown"):
            for lang in LANGS:
                self.assertTrue(self.translations[lang][key].strip(), f"missing {lang}.{key}")
        self.assertEqual(self.translations["en"]["demoTag"], "SIMULATED")
        self.assertNotEqual(self.translations["zh-CN"]["demoTag"], "演示")


if __name__ == "__main__":
    unittest.main()
