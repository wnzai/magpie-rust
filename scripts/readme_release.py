"""Check public README pins, promote them, or preflight an unpublished release tag."""
import argparse
import os
import re
from pathlib import Path
from runpy import run_path

ROOT = Path(__file__).resolve().parents[1]
gate = run_path(str(ROOT / "scripts/check-pages-release.py"))
REPO = gate["DEFAULT_REPO"]
BASE = f"https://github.com/{REPO}/releases/"
RAW = f"https://raw.githubusercontent.com/{REPO}/"
TAG = r"v\d+\.\d+\.\d+"
README_NAMES = {"README.md", *(f"README.{lang}.md" for lang in
                              ("de", "es", "fr", "ja", "ko", "zh-CN", "zh-TW"))}
INSTALL_MODES = {
    **dict.fromkeys(README_NAMES, ("", "", "", "--desktop ")),
    "site/index.html": ("", "--desktop "),
    "site/languages.js": ("", "--desktop "),
}


def without_installer_query(text):
    # Match only a suffix on the installer path. Keep the shell pipeline,
    # repository and tag visible to both the snapshot and promotion checks.
    return re.sub(r"(/scripts/install\.sh)\?[A-Za-z0-9._~%=&+/-]+(?= \| sh )", r"\1", text)


def check_installers(text, name, tag):
    # Count all script references, not just valid commands: a typo, missing tag
    # argument, or unpinned branch URL must not silently escape the check.
    text = without_installer_query(text)
    # A substring of a broken command (e.g. <code>xcurl) is not executable.
    prefix = {
        "site/index.html": r"(?:<code>|^# or: )",
        "site/languages.js": r'^\s*(?:script|desktop): "',
    }.get(name, r"^(?:> )?")
    command = (prefix + rf"curl -fsSL {re.escape(RAW + tag)}/scripts/install\.sh"
               rf" \| sh -s -- (--desktop )?{re.escape(tag)}(?=$|[\s`\"'<])")
    modes = re.findall(command, text, re.M)
    if sorted(modes) != list(INSTALL_MODES[name]) or text.count("scripts/install.sh") != len(modes):
        raise ValueError(f"expected CLI and Desktop installers pinned to {tag} "
                         "in both the script URL and the argument")


def release_targets(text, name):
    # Extract the entire destination before comparing it. Searching for the
    # expected host inside a URL also accepts another host's path or query.
    if name == "site/index.html":
        pattern = r"""(?i)\shref\s*=\s*(["'])([^"']+)\1"""
    elif name == "site/languages.js":
        pattern = r"""(?m)^\s*url\s*:\s*(["'])([^"']+)\1\s*,?\s*$"""
    else:
        pattern = r"\]\(([^)\s]+)\)"
    destinations = [m.groups()[-1] for m in re.finditer(pattern, text)]
    targets = [url.partition("?")[0] for url in destinations]
    downloads = [url for url in targets if "/releases/download/" in url
                 or url.endswith((".dmg", ".apk", ".msi", ".AppImage", ".tar.gz", ".zip",
                                  ".deb", ".exe", ".sha256", "/SHA256SUMS.txt"))]
    if len(downloads) != text.count("/releases/download/"):
        raise ValueError("malformed release download target")
    return downloads + [url for url in targets if "/releases/tag/" in url]


def check_site_downloads(text, name, tag, code):
    apk = f"magpie-rust-android-{tag}-vc{code}-release.apk"
    assets = {apk, "magpie-rust-desktop-macos-arm64.dmg",
              "magpie-rust-desktop-windows-x64.msi", "magpie-rust-desktop-linux-x64.AppImage"}
    if name == "site/index.html":
        assets.add("SHA256SUMS.txt")
        for asset in (apk, "magpie-rust-linux-arm64.tar.gz", "magpie-rust-windows-x86_64.zip"):
            assets.update((asset, asset + ".sha256"))
    expected = {f"{BASE}download/{tag}/{asset}" for asset in assets}
    actual = {url for url in release_targets(text, name) if "/releases/download/" in url}
    if actual != expected:
        raise ValueError(f"invalid release downloads for {tag} vc{code}: {actual ^ expected}")


def check_tag(root, tag, code):
    """Validate the actual checkout; do not promote files or check unpublished assets."""
    problems = []
    for name in sorted(INSTALL_MODES):
        try:
            text = (root / name).read_text(encoding="utf-8")
            check_installers(text, name, tag)
            if name in README_NAMES:
                validate(text, tag, code)
            else:
                check_site_downloads(text, name, tag, code)
        except OSError as error:
            problems.append(f"{name}: {error.strerror}")
        except ValueError as error:
            problems.append(f"{name}: {error}")
    if problems:
        raise ValueError("\n".join(problems))


def validate(text, tag, code):
    text = without_installer_query(text)
    apk = f"magpie-rust-android-{tag}-vc{code}-release.apk"
    assets = {
        apk, apk + ".sha256", "SHA256SUMS.txt",
        "magpie-rust-desktop-macos-arm64.dmg",
        "magpie-rust-desktop-windows-x64.msi",
        "magpie-rust-desktop-windows-x64.exe",
        "magpie-rust-desktop-linux-x64.AppImage",
        "magpie-rust-desktop-linux-x64.deb",

        "magpie-rust-linux-x86_64.tar.gz",
        "magpie-rust-macos-arm64.tar.gz",
        "magpie-rust-macos-x86_64.tar.gz",
        "magpie-rust-windows-x86_64.zip",
    }
    arm = "magpie-rust-linux-arm64.tar.gz"
    if arm in text:
        assets.add(arm)
    expected = {f"{BASE}download/{tag}/{asset}" for asset in assets}
    expected.add(f"{BASE}tag/{tag}")
    # Historical benchmark citations are independent of the download table.
    current = "\n".join(line for line in text.splitlines() if "yetone/magpie/releases/tag/" not in line)
    links = release_targets(current, "README.md")
    commands = re.findall(r"sh -s -- (?:--desktop )?([^\s`]+)", text)
    scripts = re.findall(r"https://raw\.githubusercontent\.com/\S+/scripts/install\.sh", text)
    headings = re.findall(r"^### .*?(" + TAG + r")", text, re.M)
    for line in text.splitlines():
        if "scripts/install.sh" in line and f"/{tag}/scripts/install.sh | sh -s --" not in line:
            raise ValueError("installer must pin both script and argument")
        if BASE + "tag/" in line and "Desktop" in line and f"Desktop {tag}" not in line:
            raise ValueError("stale Desktop label")
    if (set(links) != expected or any(links.count(url) < 2 for url in expected
                                      if url.endswith((".apk", ".dmg", ".msi", ".AppImage")))
            or headings != [tag] or len(scripts) != text.count("curl -fsSL ") or len(scripts) < 3
            or set(scripts) != {f"{RAW}{tag}/scripts/install.sh"}
            or set(commands) != {tag}
            or any(value != code for value in re.findall(r"versionCode\s*=\s*(\d+)", text))):
        raise ValueError(f"inconsistent README downloads for {tag}: {expected ^ set(links)}")
    if arm in assets:
        assets.add(arm + ".sha256")
    return assets.union(gate["CLI_INSTALL_ASSETS"])


def promote_text(text, old, old_code, tag, code):
    lines = text.splitlines(keepends=True)
    for i, line in enumerate(lines):
        if BASE + "download/" in line or BASE + "tag/" in line or "sh -s --" in line or line.startswith("### "):
            lines[i] = line.replace(old, tag).replace(f"-vc{old_code}-", f"-vc{code}-").replace(
                f"versionCode={old_code}", f"versionCode={code}")
    updated = "".join(lines)
    if old != tag and "magpie-rust-linux-arm64.tar.gz" not in updated:
        linux = f"{BASE}download/{tag}/magpie-rust-linux-x86_64.tar.gz)"
        updated = updated.replace(linux, linux + f" · [CLI ARM64]({BASE}download/{tag}/magpie-rust-linux-arm64.tar.gz)")
    return updated


def check(files, target=None):
    old, old_code = re.search(r"magpie-rust-android-(" + TAG + r")-vc(\d+)-release.apk",
                              files["README.md"]).groups()
    tag, code = target or (old, old_code)
    if tuple(map(int, tag[1:].split("."))) < tuple(map(int, old[1:].split("."))):
        raise ValueError("refusing a release rollback")
    result = {}
    assets = validate(promote_text(files["README.md"], old, old_code, tag, code), tag, code)
    for name, text in files.items():
        try:
            result[name] = promote_text(text, old, old_code, tag, code)
            required = validate(result[name], tag, code)
            if required != assets:
                raise ValueError("download table differs from English")
        except ValueError as error:
            raise ValueError(f"{name}: {error}") from error
    ready, reasons = gate["evaluate_release_readiness"]({tag: assets}, token=os.getenv("GH_TOKEN"))
    if not ready:
        raise ValueError("\n".join(reasons))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--promote", action="store_true")
    mode.add_argument("--check-tag", metavar="TAG", help="validate a candidate snapshot offline")
    args = parser.parse_args()
    target = None
    if args.promote or args.check_tag is not None:
        version = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
        manifest = (ROOT / "mobile/android/AndroidManifest.xml").read_text(encoding="utf-8")
        target = ("v" + version, re.search(r'android:versionCode="(\d+)"', manifest)[1])
    if args.check_tag is not None:
        if not re.fullmatch(TAG, args.check_tag) or args.check_tag != target[0]:
            parser.error(f"release tag must match the stable Cargo version {target[0]}")
        try:
            check_tag(ROOT, *target)
        except ValueError as error:
            parser.exit(1, f"{error}\n")
        print(f"Install documentation matches {args.check_tag} (offline)")
        raise SystemExit(0)
    files = {path.name: path.read_text() for path in ROOT.glob("README*.md")}
    for name, text in check(files, target).items():
        if files[name] != text:
            (ROOT / name).write_text(text)
