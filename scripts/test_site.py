#!/usr/bin/env python3
"""Targeted regression tests for the Magpie-Rust website (site/index.html & site/languages.js)."""

from __future__ import annotations

import importlib.util
import json
import pathlib
import re
import subprocess
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
SITE_DIR = ROOT / "site"
INDEX_HTML = SITE_DIR / "index.html"
LANGUAGES_JS = SITE_DIR / "languages.js"

LANGS = ("en", "zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr")
SITE_RELEASE_VERSION = "0.14.18"
SITE_RELEASE_TAG = f"v{SITE_RELEASE_VERSION}"
SITE_ANDROID_VC = "65"
SITE_ANDROID_APK = f"magpie-rust-android-{SITE_RELEASE_TAG}-vc{SITE_ANDROID_VC}-release.apk"


def version_parts(tag: str) -> tuple[int, ...]:
    return tuple(map(int, tag.removeprefix("v").split(".")))


# Failed builds can leave both tags and release notes.
skipped_tags = set(re.findall(
    r"(v\d+\.\d+\.\d+) was never published",
    (ROOT / f"docs/releases/{SITE_RELEASE_TAG}.md").read_text(),
))
PREVIOUS_TAG = max(
    (path.stem for path in (ROOT / "docs/releases").glob("v*.md")
     if re.fullmatch(r"v\d+\.\d+\.\d+", path.stem)
     and path.stem not in skipped_tags
     and version_parts(path.stem) < version_parts(SITE_RELEASE_TAG)),
    key=version_parts,
)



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

    def test_ledger_compression_and_backup_in_every_locale(self) -> None:
        terms = {
            "en": ("compresses", "backup"),
            "zh-CN": ("压缩", "备份"),
            "zh-TW": ("壓縮", "備份"),
            "ja": ("圧縮", "バックアップ"),
            "ko": ("압축", "백업"),
            "es": ("comprime", "copia de seguridad"),
            "de": ("komprimiert", "Sicherungskopie"),
            "fr": ("compresse", "sauvegarde"),
        }
        self.assertEqual(set(terms), set(self.translations))
        for lang, words in terms.items():
            with self.subTest(lang=lang):
                for word in words:
                    self.assertIn(word, self.translations[lang]["b2Desc"])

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
            for key in sorted(rich_keys):
                val = self.translations[lang][key]
                for bold_match in re.findall(r"\*\*([^*]+)\*\*", val):
                    self.assertNotIn("`", bold_match, f"nested backtick inside bold in {lang}.{key}: {val}")

    def test_core_sections_are_localized_in_all_non_english_languages(self) -> None:
        must_differ_from_en = [
            "unofficialBadge",
            "unofficialNotice",
            "heroValue",
            "headline",
            "chg0130Title",
            "chg0130Body",
            "chg0127Title",
            "chg0127Body",
            "linkReleaseNotesPrev",
            "verified",
            "verifiedDetail",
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
            "navExtensions",
            "extTitle",
            "extLead",
            "extMcpTitle",
            "extTargetOpenwork",
            "extNoteOpenwork",
            "extNoteOpencode",
            "extPlugTitle",
            "extCopyRegister",
            "extCopyStatus",
            "extCopyPreview",
            "extCopyConnect",
            "extCopyCheck",
            "extCopyDisconnect",
            "extCopyInspect",
            "extCopyTrust",
            "extCopyEnable",
            "extCopyDisable",
            "extMcpMoreSummary",
            "extPlugMoreSummary",
            "extBoundMoreSummary",
            "extRuleConflict",
            "extRuleConfirm",
            "extRuleBun",
            "extRuleCoexist",
            "extRuleOpenworkScope",
            "extRuleSseLimit",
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
                ("mRowProvPluginsDesc", ("plugin host login", "plugin host serve --oauth", "SSE")),
            ):
                for term in terms:
                    self.assertIn(term, strings[key], f"{lang}.{key}")
            self.assertIn(SITE_RELEASE_TAG, strings["chg0130Title"])
            for term in (SITE_RELEASE_TAG,):
                self.assertIn(term, strings["chg0130Body"], lang)
            self.assertIn("v0.14.9", strings["chg0127Title"])
            self.assertIn("v0.14.9", strings["linkReleaseNotesPrev"])
            migration_terms = {
                "en": "bridge failures", "zh-CN": "桥接失败", "zh-TW": "橋接失敗",
                "ja": "ブリッジ失敗", "ko": "브리지 실패", "es": "fallos del puente",
                "de": "Bridge-Fehler", "fr": "échecs du pont",
            }
            quota_terms = {"de": "HTTP-422"}
            for term in (migration_terms[lang], "32 MiB", quota_terms.get(lang, "HTTP 422"), {"de": "Claude-Codes"}.get(lang, "Claude Code")):
                self.assertIn(term, strings["chg0127Body"], lang)
            baseline_terms = {
                "en": "local baseline", "zh-CN": "本地基线", "zh-TW": "本機基線",
                "ja": "ローカル基準", "ko": "로컬 기준", "es": "Base local",
                "de": "Lokale macOS-arm64-Basis", "fr": "Base locale",
            }
            nums = {"de": ("8.154.656 B", "8.168.253 B"), "fr": ("8,154,656 B", "8,168,253 B")}
            cli_bytes, dmg_bytes = nums.get(lang, ("8,154,656 B", "8,168,253 B"))
            for term in (baseline_terms[lang], SITE_RELEASE_TAG, "7.78 MiB", cli_bytes, "5.4 MiB", "12.3 MiB", "+62 µs", "+78 µs", "7.79 MiB", dmg_bytes):
                self.assertIn(term, strings["verifiedDetail"], lang)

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
        tag = SITE_RELEASE_TAG
        for stale in ("v0.13.5", "vc47", "v0.12.7", "v0.9.1", "v0.5.0"):
            self.assertNotIn(stale, self.html + "\n" + self.js, f"stale version {stale} still present in site/")
        for url in (
            f"https://github.com/wnzai/magpie-rust/releases/tag/{tag}",
            f"https://github.com/wnzai/magpie-rust/releases/tag/{PREVIOUS_TAG}",
            f"https://github.com/wnzai/magpie-rust/blob/main/docs/releases/{PREVIOUS_TAG}.md",
            "https://github.com/wnzai/magpie-rust/blob/main/CHANGELOG.md",
            "https://github.com/wnzai/magpie-rust/issues",
            "https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml",
            "https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml",
            "https://github.com/wnzai/magpie-rust/pulls",
            "https://github.com/wnzai/magpie-rust/blob/main/CONTRIBUTING.md",
            "https://github.com/wnzai/magpie-rust/discussions",
        ):
            self.assertIn(url, self.html, f"missing community/release link: {url}")

    def test_static_oauth_copy_requires_login_then_session_service(self) -> None:
        self.assertNotIn("for local plugin sign-in", self.html)
        for match in re.finditer(r"plugin host serve --oauth", self.html):
            context = self.html[max(0, match.start() - 140):match.end() + 140]
            self.assertRegex(context, r"saved session|stored session")
        self.assertIn("plugin host login to complete login", self.html)
        self.assertIn("only loads the saved session and starts", self.html)

    def test_release_cards_keep_historical_links_and_facts_aligned(self) -> None:
        self.assertIn(f"docs/releases/{PREVIOUS_TAG}.md", self.html)
        self.assertIn('docs/releases/v0.14.9.md', self.html)
        self.assertIn('v0.14.9 (historical)', self.html)
        self.assertIn('request-body limit to 32 MiB', self.html)
        self.assertIn('HTTP 422 quota members', self.html)
        self.assertNotIn('MCP routing fixes', self.html)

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
        self.assertIn(SITE_RELEASE_TAG, reqs)
        self.assertIn(PREVIOUS_TAG, reqs)
        expected_site_assets = (
            SITE_ANDROID_APK,
            SITE_ANDROID_APK + ".sha256",
            "magpie-rust-desktop-macos-arm64.dmg",
            "magpie-rust-desktop-windows-x64.msi",
            "magpie-rust-desktop-linux-x64.AppImage",
            "magpie-rust-macos-arm64.tar.gz",
            "magpie-rust-macos-arm64.tar.gz.sha256",
            "magpie-rust-linux-x86_64.tar.gz",
            "magpie-rust-linux-arm64.tar.gz",
            "magpie-rust-linux-x86_64.tar.gz.sha256",
            "magpie-rust-linux-arm64.tar.gz.sha256",
            "magpie-rust-windows-x86_64.zip",
            "magpie-rust-windows-x86_64.zip.sha256",
            "SHA256SUMS.txt",
        )
        for asset in expected_site_assets:
            self.assertIn(asset, reqs[SITE_RELEASE_TAG], f"missing release asset in site/: {asset}")

        # Verify repo manifest & README consistency against the active Cargo.toml version
        cargo_tag = f"v{self.cargo_version}"
        manifest = (ROOT / "mobile/android/AndroidManifest.xml").read_text()
        code = re.search(r'android:versionCode="(\d+)"', manifest).group(1)
        self.assertIn(f'android:versionName="{self.cargo_version}"', manifest)
        if self.cargo_version == SITE_RELEASE_VERSION:
            self.assertEqual(code, SITE_ANDROID_VC)
        for lang in LANGS:
            readme = ROOT / ("README.md" if lang == "en" else f"README.{lang}.md")
            text = readme.read_text()
            self.assertIn(f"docs/releases/{cargo_tag}.md", text)
            self.assertIn("7,045,040 B", text)
            self.assertIn("v0.12.7", next(line for line in text.splitlines() if "7,045,040 B" in line))
            for guide in ("provider-edit", "block-patterns", "plugin-bridge"):
                self.assertIn(f"docs/{guide}.md", text)
            self.assertNotIn("magpie-rust disconnect claude\nmagpie-rust down", text)

    def test_current_release_labels_and_downloads_match_latest(self) -> None:
        tag = SITE_RELEASE_TAG
        self.assertIn(f'<span class="brand-ver">{tag}</span>', self.html)
        self.assertIn(f'{tag} · MIT · 127.0.0.1:8787', self.html)
        self.assertIn(f'releases/tag/{tag}', self.html)
        for asset in (
            "magpie-rust-desktop-macos-arm64.dmg",
            "magpie-rust-desktop-windows-x64.msi",
            "magpie-rust-desktop-linux-x64.AppImage",
            f"magpie-rust-android-{tag}-vc{SITE_ANDROID_VC}-release.apk",
        ):
            self.assertIn(f'releases/download/{tag}/{asset}', self.html)
        self.assertNotIn(f"releases/download/{PREVIOUS_TAG}/", self.html)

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

    def test_language_and_os_switches_refresh_release_card_and_badge(self) -> None:
        self.assertIn("renderOsSelection();", self.js)
        self.assertIn("renderMcpQuickStart();", self.js)
        self.assertIn("badge.textContent = `${label} · v0.14.18`;", self.js)
        bodies = [self.translations[lang]["chg0130Body"] for lang in LANGS]
        for body in bodies:
            self.assertIn("0.14.18", body)
            self.assertNotIn("Nested routing and optional intent classification", body)
        self.assertEqual(len(set(bodies)), len(bodies), "release card body must remain translated per language")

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

    def test_no_outdated_all_plugins_and_mcp_require_original_claims(self) -> None:
        combined = self.html + "\n" + self.js
        self.assertNotIn("v0.1.7769", combined, "stale yetone/magpie v0.1.7769 reference still present")
        self.assertIn("https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md", self.html)
        for lang in LANGS:
            strings = self.translations[lang]
            for key in ("whyLead", "cmpRefLink", "cmpColDecision"):
                self.assertIn("v0.1.7847", strings[key], f"{lang}.{key} must pin yetone/magpie v0.1.7847")

        outdated_patterns = [
            r"leaves plugins,\s*MCP Hub",
            r"No Bun host for",
            r"no plugin tools or client plugin sync",
            r"No plugin tool execution",
            r"No MCP Hub,\s*server sync",
            r"omitting a Bun plugin host",
            r"No JavaScript `onRequest`",
            r"JavaScript hooks still require Magpie",
            r"JavaScript 钩子仍需原版 Magpie",
            r"JavaScript 掛鉤仍需原版 Magpie",
            r"JavaScript フックには引き続き Magpie",
            r"JavaScript 훅에는 여전히 원본 Magpie",
            r"Los hooks de JavaScript requieren Magpie",
            r"JavaScript-Hooks benötigen weiterhin Magpie",
            r"Les hooks JavaScript nécessitent toujours Magpie",
            r"Bun プラグインホスト、JS ミドルウェア、MCP Hub、意図分類器は含みません",
        ]
        for pat in outdated_patterns:
            m = re.search(pat, combined, re.IGNORECASE)
            self.assertIsNone(m, f"outdated plugin/MCP claim still present: {pat} -> {m.group(0) if m else ''}")

    def test_mcp_and_local_plugin_quickstart_coverage_and_client_switcher(self) -> None:
        self.assertIn('id="mcp-plugins"', self.html)
        self.assertIn('href="#mcp-plugins"', self.html)
        for client in ("claude", "codex", "opencode", "openwork", "gemini", "cursor"):
            self.assertIn(f'data-mcp-client="{client}"', self.html)
        # Secondary actions & technical boundaries live inside collapsible <details>
        for details_id in ("mcp-more-actions", "plugin-more-actions", "ext-more-boundaries"):
            self.assertIn(f'<details class="ext-details" id="{details_id}">', self.html)
        for doc_path in (
            "docs/mcp-client.md",
            "docs/mcp.md",
            "docs/mcp-hub.md",
            "docs/mcp-on-demand.md",
            "docs/plugin-host.md",
            "docs/desktop-extensions.md",
            "docs/plugin-bridge.md",
        ):
            self.assertIn(f"https://github.com/wnzai/magpie-rust/blob/main/{doc_path}", self.html)
        for needle in (
            'id="mcp-cmd-register"',
            'id="mcp-cmd-status"',
            'id="mcp-cmd-preview"',
            'id="mcp-cmd-connect"',
            'id="mcp-cmd-check"',
            'id="mcp-cmd-disconnect"',
            'id="plugin-cmd-inspect"',
            'id="plugin-cmd-trust"',
            'id="plugin-cmd-enable"',
            'id="plugin-cmd-update"',
            'id="plugin-cmd-rollback"',
            'id="plugin-cmd-disable"',
            "mcp-client preview claude --project /abs/path/project",
            "mcp-client connect claude --project /abs/path/project",
            "mcp-client status claude --project /abs/path/project",
            "mcp-client disconnect claude --project /abs/path/project",
            "mcp doctor --probe local --json",
            "plugin host inspect /abs/path/my-plugin --json",
            "plugin host trust --name my-plugin /abs/path/my-plugin --sha256 REVIEWED_SHA256",
            "plugin host enable --name my-plugin",
            "plugin host update --name my-plugin /abs/path/my-plugin-v2 --json",
            "plugin host rollback --name my-plugin --json",
            "plugin host disable --name my-plugin",
        ):
            self.assertIn(needle, self.html)

        for lang in LANGS:
            strings = self.translations[lang]
            self.assertIn("opencode.jsonc", strings["extRuleConflict"], lang)
            self.assertIn("mcp.servers", strings["extRuleConflict"], lang)
            self.assertIn("all --project", strings["extRuleConflict"], lang)
            self.assertIn("enableAllProjectMcpServers", strings["extRuleConfirm"], lang)
            self.assertIn("permission", strings["extRuleConfirm"], lang)
            self.assertIn("notifications/tools/list_changed", strings["extRuleConfirm"], lang)
            self.assertIn("Bun", strings["extRuleBun"], lang)
            self.assertIn("choices[].delta.content", strings["extRuleBun"], lang)
            self.assertIn("choices[].delta.content", strings["mRowMiddlewareDesc"], lang)
            self.assertIn("--middleware-hook event", strings["extRuleSseLimit"], lang)
            self.assertIn("yetone/magpie", strings["extRuleCoexist"], lang)
            self.assertIn("plugin add", strings["extRuleCoexist"], lang)
            # OpenWork --project target vs Magpie-Rust --home registry isolation must be explained without contradiction
            self.assertIn("--project", strings["extNoteOpenwork"], lang)
            self.assertIn("mcp.json", strings["extNoteOpenwork"], lang)
            self.assertIn("runtime.sqlite", strings["extNoteOpenwork"], lang)
            self.assertIn("--project", strings["extRuleOpenworkScope"], lang)
            self.assertIn("mcp.json", strings["extRuleOpenworkScope"], lang)
            self.assertIn("runtime.sqlite", strings["extRuleOpenworkScope"], lang)
            self.assertIn("opencode.jsonc", strings["extNoteOpencode"], lang)

        for action in ("register", "preview", "connect", "status", "check", "disconnect"):
            button = f"copy-mcp-{action}"
            command = f"mcp-cmd-{action}"
            self.assertEqual(self.html.count(f'id="{button}"'), 1)
            self.assertEqual(self.html.count(f'id="{command}"'), 1)
            self.assertIn(f'["{button}", "{command}"]', self.js)

        # Verify every single separated copy action in site/languages.js via Node (no dangerous chaining)
        m_cfg = re.search(r"const MCP_CLIENT_CONFIGS\s*=\s*\{[\s\S]*?\n\};", self.js)
        m_mcp = re.search(r"function buildMcpClientStepCommands\([^\)]*\)\s*\{[\s\S]*?\n\}", self.js)
        m_plug = re.search(r"function buildPluginStepCommands\([^\)]*\)\s*\{[\s\S]*?\n\}", self.js)
        self.assertIsNotNone(m_cfg)
        self.assertIsNotNone(m_mcp)
        self.assertIsNotNone(m_plug)
        node_script = (
            m_cfg.group(0)
            + "\n"
            + m_mcp.group(0)
            + "\n"
            + m_plug.group(0)
            + """
function assert(cond, msg) {
  if (!cond) { console.error("ASSERT FAILED:", msg); process.exit(1); }
}
for (const id of ["claude", "codex", "opencode", "openwork", "gemini", "cursor"]) {
  const m = buildMcpClientStepCommands(id);
  const proj = id === "openwork" ? "/abs/path/workspace" : "/abs/path/project";
  // Copying a preview must not register a backend.
  const cli = "magpie-rust --home /abs/path/demo";
  assert(m.register === `${cli} mcp add local --client ${id} -- /abs/path/mcp-server --stdio`, `${id} registration mismatch`);
  assert(m.preview === `${cli} mcp-client preview ${id} --project ${proj}`, `${id} preview mismatch`);
  // Connect: only connects, never disconnects
  assert(m.connect === `magpie-rust --home /abs/path/demo mcp-client connect ${id} --project ${proj}`, `${id} connect mismatch: ${m.connect}`);
  assert(!m.connect.includes("disconnect") && !m.connect.includes("--global"), `${id} connect unsafe`);
  // Reading client status must not start a backend.
  assert(m.status === `${cli} mcp-client status ${id} --project ${proj}`, `${id} status mismatch`);
  assert(m.check === `${cli} mcp doctor --probe local --json`, `${id} probe mismatch`);
  // Disconnect: only disconnects, never connects
  assert(m.disconnect === `magpie-rust --home /abs/path/demo mcp-client disconnect ${id} --project ${proj}`, `${id} disconnect mismatch`);

  const p = buildPluginStepCommands(id);
  // Inspect: read-only, never trusts/enables/disables
  assert(p.inspect.includes("plugin host inspect /abs/path/my-plugin --json"), "inspect mismatch");
  assert(!p.inspect.includes("trust") && !p.inspect.includes("enable") && !p.inspect.includes("disable"), "inspect unsafe");
  // Trust: manual review digest only, never inspects/enables/disables
  assert(p.trust.includes("plugin host trust --name my-plugin /abs/path/my-plugin --sha256 REVIEWED_SHA256"), "trust mismatch");
  assert(!p.trust.includes("inspect") && !p.trust.includes("enable") && !p.trust.includes("disable"), "trust unsafe");
  // Enable: enables + registers to selected client, never trusts or disables
  assert(p.enable.includes("plugin host enable --name my-plugin"), "enable missing enable");
  assert(p.enable.includes(`mcp add my-plugin --client ${id} -- /abs/path/magpie-rust plugin host mcp --name my-plugin`), `${id} enable client mismatch`);
  assert(!p.enable.includes("trust") && !p.enable.includes("disable"), "enable unsafe");
  // Update & rollback: read-only --json previews, never auto-accept or enable/disable
  assert(p.update.includes("plugin host update --name my-plugin /abs/path/my-plugin-v2 --json") && !p.update.includes("--accept"), "update mismatch");
  assert(p.rollback.includes("plugin host rollback --name my-plugin --json") && !p.rollback.includes("--accept"), "rollback mismatch");
  // Disable: only disables, never enables or trusts
  assert(p.disable === "magpie-rust --home /abs/path/demo plugin host disable --name my-plugin", "disable mismatch");
}
"""
        )
        proc = subprocess.run(["node", "-e", node_script], capture_output=True, text=True, check=False)
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_static_webpage_never_accesses_host_or_external_assets(self) -> None:
        # Never fetch loopback/localhost or access host filesystem from the webpage.
        self.assertNotRegex(self.js, r"fetch\s*\(\s*['\"]https?://(?:127\.0\.0\.1|localhost|\[::1\])")
        self.assertNotRegex(self.html + "\n" + self.js, r"\b(?:showOpenFilePicker|showDirectoryPicker|showSaveFilePicker|webkitdirectory)\b")
        # No external scripts, stylesheets, or remote images.
        self.assertNotRegex(self.html, r'<script[^>]+src=["\']https?://', re.IGNORECASE)
        self.assertNotRegex(self.html, r'<link[^>]+rel=["\']stylesheet["\'][^>]+href=["\']https?://', re.IGNORECASE)
        self.assertNotRegex(self.html, r'<img[^>]+src=["\']https?://', re.IGNORECASE)

    def test_banner_cards_cannot_hide_behind_correct_headline(self) -> None:
        spec = importlib.util.spec_from_file_location("metrics", ROOT / "scripts/check-metrics.py")
        metrics = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(metrics)
        local = json.loads((ROOT / "docs/benchmarks.json").read_text())["local_build"]
        figures = [
            f"{local['cli_binary_bytes'] / 1048576:.2f} MiB",
            f"{local['overhead']['idle_ram_mib']} MiB",
            f"+{local['overhead']['json_p50_us']['added']} µs p50",
        ]
        for theme in ("light", "dark"):
            rel = f"assets/banner-{theme}.svg"
            original = (ROOT / rel).read_text()
            self.assertFalse(metrics.check_diagram(rel, original, figures))
            for value in figures:
                card = value.removesuffix(" p50")
                with self.subTest(theme=theme, card=card):
                    old = f">{card}</text>"
                    self.assertEqual(original.count(old), 1)
                    altered = original.replace(old, f">{card.replace(' ', '1 ', 1)}</text>")
                    self.assertTrue(metrics.check_diagram(rel, altered, figures))

    def test_check_metrics_historical_baselines_gate_passes(self) -> None:
        proc = subprocess.run(
            ["python3", str(ROOT / "scripts/check-metrics.py")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)


if __name__ == "__main__":
    unittest.main()
