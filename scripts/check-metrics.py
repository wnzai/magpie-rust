#!/usr/bin/env python3
"""Verify that published benchmark figures (MiB and × multipliers) in READMEs,
website, and banners match Cargo.toml + docs/benchmarks.json.

Run in CI to prevent stale or contradictory numbers across languages and assets.
"""

from html.parser import HTMLParser
import json
import pathlib
import re
import sys
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parent.parent

README_FILES = [
    "README.md",
    "README.zh-CN.md",
    "README.zh-TW.md",
    "README.ja.md",
    "README.ko.md",
    "README.es.md",
    "README.de.md",
    "README.fr.md",
]

SITE_FILES = [
    "site/index.html",
    "site/languages.js",
]

BANNER_FILES = [
    "assets/banner-light.svg",
    "assets/banner-dark.svg",
    "assets/social-preview.svg",
    "assets/showcase-light.svg",
    "assets/showcase-dark.svg",
]


def check_diagram(rel: str, svg: str, figures: list[str]) -> list[str]:
    """Compare individual visible measurements, independently of accessible text."""
    cli, idle, delay = figures
    delay = delay.removesuffix(" p50")
    root = ET.fromstring(svg)
    metric = re.compile(r"(?<![\d.])[+−-]?\d+(?:\.\d+)?\s*(?:MiB|µs|microseconds)\b")

    def measurements(tag: str) -> list[list[str]]:
        rows = []
        for node in root.iter(f"{{http://www.w3.org/2000/svg}}{tag}"):
            found = metric.findall("".join(node.itertext()))
            if found:
                rows.append(found)
        return rows

    expected = {"text": [[cli, idle, delay]]}
    if rel.startswith("assets/banner-"):
        expected = {
            "title": [[cli]],
            "desc": [[cli, idle, delay.replace("µs", "microseconds")]],
            "text": [[cli, delay], [cli], [idle], [delay]],
        }
    return [
        f"{rel}: expected <{tag}> measurements {rows}, found {actual}"
        for tag, rows in expected.items()
        if (actual := measurements(tag)) != rows
    ]


def load_cargo_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'^version\s*=\s*"([^"]+)"', text, re.M)
    if not m:
        raise SystemExit("ERROR: could not read version from Cargo.toml")
    return m.group(1)


def load_site_translations() -> dict[str, dict[str, str]]:
    """Extract and merge `translations` and `*Strings` objects from site/languages.js."""
    src = (ROOT / "site/languages.js").read_text(encoding="utf-8")
    merged: dict[str, dict[str, str]] = {}
    decl_re = re.compile(r"^const\s+(translations|[A-Za-z0-9_]+Strings)\s*=\s*\{", re.M)
    for m in decl_re.finditer(src):
        start = m.end() - 1
        depth = 0
        in_str = False
        esc = False
        end = -1
        for i in range(start, len(src)):
            ch = src[i]
            if in_str:
                if esc:
                    esc = False
                elif ch == "\\":
                    esc = True
                elif ch == '"':
                    in_str = False
            else:
                if ch == '"':
                    in_str = True
                elif ch == "{":
                    depth += 1
                elif ch == "}":
                    depth -= 1
                    if depth == 0:
                        end = i + 1
                        break
        if end == -1:
            raise ValueError(f"Unclosed object literal for {m.group(1)} in site/languages.js")
        raw = re.sub(r",(\s*[}\]])", r"\1", src[start:end])
        obj = json.loads(raw)
        for lang, entries in obj.items():
            if isinstance(entries, dict):
                merged.setdefault(lang, {}).update(entries)
    return merged


def strip_rich_markers(text: str) -> str:
    text = re.sub(r"\*\*([^*]+)\*\*", r"\1", text)
    text = re.sub(r"`([^`]+)`", r"\1", text)
    return text


def is_pure_code_or_number_cell(cell_text: str, code_spans: list[str]) -> bool:
    """Return True when a cell contains only code tokens, numbers, symbols, or product names."""
    remainder = cell_text
    for c in code_spans:
        remainder = remainder.replace(c, " ")
    # Remove known product names, version tags, units, and pure numeric/acronym tokens.
    remainder = re.sub(
        r"\b(?:Magpie-Rust|Magpie|yetone/magpie|DMG|JSON|SSE|MiB|KiB|µs|v\d+(?:\.\d+)*)\b",
        " ",
        remainder,
    )
    remainder = re.sub(r"[0-9.,+\-×✕✓◐—·→↔/()&:\s]+", "", remainder)
    return len(remainder) == 0


class CmpTableParser(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.in_table = False
        self.table_depth = 0
        self.in_cell = False
        self.cell_depth = 0
        self.in_code = False
        self.cells: list[dict] = []
        self._cur: dict | None = None
        self._i18n_stack: list[tuple[int, str, bool]] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        attr_map = dict(attrs)
        if not self.in_table and tag == "table":
            classes = (attr_map.get("class") or "").split()
            if "cmp-table" in classes:
                self.in_table = True
                self.table_depth = 1
                return
        if not self.in_table:
            return
        if tag == "table":
            self.table_depth += 1
        if not self.in_cell and tag in ("th", "td"):
            self.in_cell = True
            self.cell_depth = 1
            self._cur = {"parts": [], "code_spans": [], "keys": []}
            if "data-i18n" in attr_map and attr_map["data-i18n"]:
                key = attr_map["data-i18n"]
                self._cur["keys"].append((key, False))
                self._cur["parts"].append(("i18n", key, False))
                self._i18n_stack.append((self.cell_depth, key, False))
            elif "data-i18n-rich" in attr_map and attr_map["data-i18n-rich"]:
                key = attr_map["data-i18n-rich"]
                self._cur["keys"].append((key, True))
                self._cur["parts"].append(("i18n", key, True))
                self._i18n_stack.append((self.cell_depth, key, True))
            return
        if self.in_cell:
            self.cell_depth += 1
            if tag == "code":
                self.in_code = True
            if not self._i18n_stack:
                if "data-i18n" in attr_map and attr_map["data-i18n"]:
                    key = attr_map["data-i18n"]
                    self._cur["keys"].append((key, False))
                    self._cur["parts"].append(("i18n", key, False))
                    self._i18n_stack.append((self.cell_depth, key, False))
                elif "data-i18n-rich" in attr_map and attr_map["data-i18n-rich"]:
                    key = attr_map["data-i18n-rich"]
                    self._cur["keys"].append((key, True))
                    self._cur["parts"].append(("i18n", key, True))
                    self._i18n_stack.append((self.cell_depth, key, True))

    def handle_endtag(self, tag: str) -> None:
        if not self.in_table:
            return
        if self.in_cell:
            if tag == "code":
                self.in_code = False
            if self._i18n_stack and self._i18n_stack[-1][0] == self.cell_depth:
                self._i18n_stack.pop()
            self.cell_depth -= 1
            if self.cell_depth == 0:
                self.cells.append(self._cur)
                self._cur = None
                self.in_cell = False
                return
        if tag == "table":
            self.table_depth -= 1
            if self.table_depth == 0:
                self.in_table = False

    def handle_data(self, data: str) -> None:
        if not self.in_cell or self._cur is None:
            return
        if self.in_code and not self._i18n_stack:
            self._cur["code_spans"].append(data)
        if not self._i18n_stack:
            self._cur["parts"].append(("lit", data, False))


def check_cmp_table_translations(errors: list[str]) -> None:
    """Fail if any non-English #why comparison table cell still equals its English source."""
    translations = load_site_translations()
    non_en_langs = ["zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr"]
    for lang in ["en", *non_en_langs]:
        if lang not in translations:
            errors.append(f"site/languages.js: missing language '{lang}'")
            return

    html = (ROOT / "site/index.html").read_text(encoding="utf-8")
    parser = CmpTableParser()
    parser.feed(html)
    if not parser.cells:
        errors.append("site/index.html: could not find .cmp-table cells")
        return

    def render_cell(cell: dict, lang: str) -> str:
        out: list[str] = []
        for kind, val, is_rich in cell["parts"]:
            if kind == "lit":
                out.append(val)
            else:
                tr = translations[lang].get(val, translations["en"].get(val, ""))
                out.append(strip_rich_markers(tr) if is_rich else tr)
        return " ".join("".join(out).split())

    for idx, cell in enumerate(parser.cells):
        en_text = render_cell(cell, "en")
        en_code_spans = list(cell["code_spans"])
        for key, is_rich in cell["keys"]:
            if is_rich:
                en_code_spans.extend(re.findall(r"`([^`]+)`", translations["en"].get(key, "")))
        if is_pure_code_or_number_cell(en_text, en_code_spans):
            continue
        for lang in non_en_langs:
            for key, _ in cell["keys"]:
                if key not in translations[lang]:
                    errors.append(
                        f"site/languages.js: missing cmp-table key '{key}' for '{lang}'"
                    )
            loc_text = render_cell(cell, lang)
            if loc_text == en_text:
                errors.append(
                    f"site .cmp-table cell #{idx} ({lang}) equals English source: '{en_text}'"
                )


def main() -> int:
    check_binary: pathlib.Path | None = None
    args = sys.argv[1:]
    if len(args) == 2 and args[0] == "--check-binary":
        check_binary = pathlib.Path(args[1])
    elif args:
        raise SystemExit("Usage: check-metrics.py [--check-binary <path>]")

    cargo_ver = load_cargo_version()
    metrics = json.loads((ROOT / "docs/benchmarks.json").read_text(encoding="utf-8"))
    local = metrics["local_build"]
    bench = metrics["published_baselines"]
    errors: list[str] = []

    if local["version"] != cargo_ver:
        errors.append(
            f"docs/benchmarks.json local build ({local['version']}) != Cargo.toml ({cargo_ver})"
        )

    # Verify arithmetic consistency inside docs/benchmarks.json
    calc_cli_mib = f"{bench['cli_binary_bytes'] / (1024 * 1024):.1f}"
    if calc_cli_mib != bench["cli_binary_mib"]:
        errors.append(
            f"docs/benchmarks.json cli_binary_mib={bench['cli_binary_mib']} != {calc_cli_mib}"
        )
    calc_idle_mib = f"{bench['idle_ram_kib'] / 1024:.1f}"
    if calc_idle_mib != bench["idle_ram_mib"]:
        errors.append(
            f"docs/benchmarks.json idle_ram_mib={bench['idle_ram_mib']} != {calc_idle_mib}"
        )
    calc_dmg_mib = f"{bench['dmg_bytes'] / (1024 * 1024):.1f}"
    if calc_dmg_mib != bench["dmg_mib"]:
        errors.append(f"docs/benchmarks.json dmg_mib={bench['dmg_mib']} != {calc_dmg_mib}")
    calc_yetone_cli = f"{bench['yetone_cli_bytes'] / (1024 * 1024):.1f}"
    if calc_yetone_cli != bench["yetone_cli_mib"]:
        errors.append(
            f"docs/benchmarks.json yetone_cli_mib={bench['yetone_cli_mib']} != {calc_yetone_cli}"
        )
    calc_yetone_dmg = f"{bench['yetone_dmg_bytes'] / (1024 * 1024):.1f}"
    if calc_yetone_dmg != bench["yetone_dmg_mib"]:
        errors.append(
            f"docs/benchmarks.json yetone_dmg_mib={bench['yetone_dmg_mib']} != {calc_yetone_dmg}"
        )
    calc_cli_ratio = str(round(bench["yetone_cli_bytes"] / bench["cli_binary_bytes"]))
    if calc_cli_ratio != bench["cli_size_ratio"]:
        errors.append(
            f"docs/benchmarks.json cli_size_ratio={bench['cli_size_ratio']} != {calc_cli_ratio}"
        )
    calc_dmg_ratio = f"{bench['yetone_dmg_bytes'] / bench['dmg_bytes']:.1f}"
    if calc_dmg_ratio != bench["dmg_size_ratio"]:
        errors.append(
            f"docs/benchmarks.json dmg_size_ratio={bench['dmg_size_ratio']} != {calc_dmg_ratio}"
        )

    allowed_mib = {
        bench["cli_binary_mib"],
        bench["idle_ram_mib"],
        bench["loaded_ram_mib"],
        bench["dmg_mib"],
        bench["yetone_cli_mib"],
        bench["yetone_dmg_mib"],
        *bench.get("allowed_non_benchmark_mib", []),
    }
    dmg_ratio_comma = bench["dmg_size_ratio"].replace(".", ",")
    allowed_ratios = {
        bench["cli_size_ratio"],
        bench["dmg_size_ratio"],
        dmg_ratio_comma,
        # Interactive demo button label ("Simulate loop ×4") is allowed, not a size ratio.
    }

    mib_re = re.compile(r"(\d+(?:\.\d+)?)(?:\s|-|%20)MiB\b")
    ratio_re = re.compile(r"(?<![A-Za-z0-9_])(\d+(?:[.,]\d+)?)(?:×|\s*(?:倍|배))")

    # Keep the current local benchmark row separate from published baselines.
    # Translated labels may vary but the three figures and their order may not.
    overhead = local["overhead"]
    local_cli_mib = f"{local['cli_binary_bytes'] / 1048576:.2f}"
    local_dmg_mib = f"{local['release_dmg_bytes'] / 1048576:.2f}"
    readme_figures = [
        f"{local_cli_mib} MiB",
        f"{overhead['idle_ram_mib']} MiB",
        f"+{overhead['json_p50_us']['added']} µs p50",
    ]
    site_allowed_mib = {
        local_cli_mib,
        local_dmg_mib,
        overhead["idle_ram_mib"],
        overhead["loaded_ram_mib"],
        *bench.get("allowed_non_benchmark_mib", []),
    }

    # The active diagrams and website describe the current local/release build.
    # Historical figures in README comparison tables remain tied to their original measurements.
    local_art = {
        f"assets/{kind}-{theme}.svg"
        for kind in ("banner", "showcase")
        for theme in ("light", "dark")
    }
    all_targets = README_FILES + SITE_FILES + BANNER_FILES
    for rel in all_targets:
        path = ROOT / rel
        if not path.exists():
            errors.append(f"missing tracked file: {rel}")
            continue
        text = path.read_text(encoding="utf-8")
        lines = text.splitlines()

        if rel in README_FILES:
            rows = [line.replace("\u00a0", " ") for line in lines if line.startswith("**CLI** `")]
            if len(rows) != 1 or re.findall(r"`([^`]+)`", rows[0]) != readme_figures:
                errors.append(f"{rel}: local benchmark row must match {readme_figures}")

        if rel in local_art:
            errors.extend(check_diagram(rel, text, readme_figures))
        target_allowed_mib = site_allowed_mib if rel in SITE_FILES else allowed_mib
        for lineno, line in enumerate(lines, 1):
            if rel in local_art:
                for figure in readme_figures[:2]:
                    line = line.replace(figure, "")
            if rel in README_FILES and line.startswith("**CLI** `"):
                line = line.replace("\u00a0", " ")
                for figure in readme_figures:
                    line = line.replace(f"`{figure}`", "")
            for m in mib_re.finditer(line):
                val = m.group(1)
                if val not in target_allowed_mib:
                    errors.append(
                        f"{rel}:{lineno}: unexpected MiB figure '{m.group(0)}' (allowed: {sorted(target_allowed_mib)})"
                    )
            for m in ratio_re.finditer(line):
                val = m.group(1)
                # Ignore pixel dimensions like 1280×640 or 16×16
                after = line[m.end() : m.end() + 1]
                if after.isdigit():
                    continue
                if val not in allowed_ratios:
                    errors.append(
                        f"{rel}:{lineno}: unexpected multiplier '{m.group(0)}' (allowed: {sorted(allowed_ratios)})"
                    )

        if rel in local_art:
            continue
        if rel in SITE_FILES:
            for label, needed in (
                ("local CLI size", local_cli_mib),
                ("release DMG size", local_dmg_mib),
                ("local idle RAM", overhead["idle_ram_mib"]),
                ("local loaded RAM", overhead["loaded_ram_mib"]),
            ):
                if needed not in text:
                    errors.append(f"{rel}: missing current {label} ({needed} MiB)")
            continue
        if bench["cli_binary_mib"] not in text:
            errors.append(f"{rel}: missing historical CLI size")
        if rel in README_FILES:
            if bench["idle_ram_mib"] not in text:
                errors.append(f"{rel}: missing historical idle RAM")
            if not re.search(rf"(?<![A-Za-z0-9_]){re.escape(bench['cli_size_ratio'])}\s*(?:×|倍|배)", text):
                errors.append(
                    f"{rel}: missing current cli_size_ratio ({bench['cli_size_ratio']}×)"
                )

    check_cmp_table_translations(errors)

    if errors:
        print("Published metrics consistency check FAILED:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    if check_binary is not None:
        if not check_binary.is_file():
            print(f"ERROR: binary not found: {check_binary}", file=sys.stderr)
            return 1
        actual_bytes = check_binary.stat().st_size
        actual_mib = actual_bytes / (1024 * 1024)
        expected_mib = local["cli_binary_bytes"] / (1024 * 1024)
        if abs(actual_mib - expected_mib) >= 0.2:
            print(
                f"::warning::macOS arm64 CLI binary is {actual_bytes} B ({actual_mib:.2f} MiB), "
                f"which differs from the local v{cargo_ver} build ({expected_mib:.2f} MiB). "
                "Check the release build and measurement environment.",
                file=sys.stderr,
            )

    print(
        f"Local build version v{cargo_ver} matches Cargo.toml. "
        f"Published historical baselines check OK ({bench['cli_binary_mib']} MiB binary, "
        f"{bench['cli_size_ratio']}× vs yetone/magpie {bench['yetone_magpie_version']} {bench['yetone_cli_mib']} MiB, "
        f"{bench['idle_ram_mib']} MiB idle RAM, {bench['dmg_mib']} MiB DMG / {bench['dmg_size_ratio']}× vs {bench['yetone_dmg_mib']} MiB)."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
