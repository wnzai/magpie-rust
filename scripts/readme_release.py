"""Check public README pins or promote them after the offline APK upload."""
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


def validate(text, tag, code):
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
    links = re.findall(re.escape(BASE) + r"(?:download|tag)/[^)\s]+", current)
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
    parser.add_argument("--promote", action="store_true")
    args = parser.parse_args()
    files = {path.name: path.read_text() for path in ROOT.glob("README*.md")}
    target = None
    if args.promote:
        version = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
        manifest = (ROOT / "mobile/android/AndroidManifest.xml").read_text()
        target = ("v" + version, re.search(r'android:versionCode="(\d+)"', manifest)[1])
    for name, text in check(files, target).items():
        if files[name] != text:
            (ROOT / name).write_text(text)
