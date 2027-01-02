# Contributing to Magpie-Rust

Start with [architecture](docs/architecture.md),
[support matrix](docs/support-matrix.md), and the
[migration & scope guide](docs/migration.md). For security issues, follow
[SECURITY.md](SECURITY.md) privately instead of opening a public issue.

## Report bugs and track work

- Use the [Bug report](.github/ISSUE_TEMPLATE/bug_report.yml) or
  [Feature request](.github/ISSUE_TEMPLATE/feature_request.yml) template so
  version, platform, component, and reproduction steps stay searchable.
- State whether you ran a published release (`magpie-rust --version`) or a
  local build from `main`.
- Prefer minimal reproductions with an isolated `--home <tmp-dir>`, dummy
  keys, and loopback mock servers.
- **Protect privacy:** redact API keys, OAuth tokens, caller keys (`mgp_...`),
  `magpie.json` secrets, private prompts, and personal file paths before
  pasting logs, `magpie-rust doctor` output, configs, or screenshots.

## Build and test the gateway

Use stable Rust (MSRV 1.88) with `rustfmt` and Clippy. Run from the repository
root. Keep all tests on loopback with mock upstreams and dummy keys—never send
test requests to a paid API.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python3 scripts/check-metrics.py
cargo build --release --locked
./target/release/magpie-rust --version
```

Cargo runs Rust test harnesses in disposable homes using Python 3. For manual
smoke tests, run `python3 -I scripts/test_sandbox.py sh path/to/smoke.sh` so
the shell itself and all fixture writes are isolated before the CLI starts.
Never redirect into a client path in the calling shell. In particular, a single
`export HOME=... CODEX_HOME="$HOME/.codex"` expands the previous HOME.

After fetching dependencies you can add `--offline` to Cargo commands.
For request-path performance changes, reproduce the
[overhead benchmark](README.md#overhead) and report hardware, settings, and the
direct baseline.

## Test Magpie-Rust Desktop (headless)

Use Node.js 22, npm, native Tauri 2 build tools, and headless Chrome/Chromium
(see [desktop workflow](.github/workflows/desktop.yml) for platform packages).
Build the release gateway above first, then run from a POSIX shell (including
Git Bash on Windows):

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
ext=""
case "$host" in *windows*) ext=.exe ;; esac
export MAGPIE_RUST_BIN="$(pwd)/target/release/magpie-rust$ext"
test -x "$MAGPIE_RUST_BIN" || exit 1
mkdir -p app/src-tauri/binaries
cp "$MAGPIE_RUST_BIN" "app/src-tauri/binaries/magpie-rust-$host$ext"
cd app
npm ci && npm test && npm run build && npm run screenshots
cd src-tauri
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Set `CHROME` if needed. The screenshot suite uses mock status data and headless
Chrome; inspect changes under `docs/screenshots/` before staging. Keep checks
headless—do not launch the desktop app, open a visible browser, or record the
screen. To build installers headless, run `npx tauri build --ci` from `app/`.

## Release steps

1. Bump the version in `Cargo.toml`, `app/package.json`, `app/package-lock.json`,
   `app/src-tauri/Cargo.toml`, `app/src-tauri/tauri.conf.json`, and `scripts/install.sh`.
   Record a fresh measurement with its environment in `docs/benchmarks.json`
   under `local_build`; keep historical comparison figures tied to their sources.
   Match `android:versionName`, increment `android:versionCode`, add the release
   notes, update `CHANGELOG.md`, and refresh `Cargo.lock` files. The eight README
   download sections and site downloads on `main` stay on the last verified release.
2. Once the release prep PR has merged, prepare a release candidate commit on
   top of the green release base. Update the eight README download sections and
   website installer/download references to the candidate tag and update the site
   test expectations. Keep that commit off `main` while assets are unpublished.
   Run `python3 -IB scripts/readme_release.py --check-tag vX.Y.Z` and the site tests
   at the candidate SHA. After independent review of that exact snapshot, green
   checks on the release base and clearance of any release blockers, a maintainer
   tags the reviewed candidate SHA (not whatever is at `main`):
   `git tag -a vX.Y.Z <reviewed-sha> -m "Release vX.Y.Z" && git push origin vX.Y.Z`.
   The Release workflow checks the tagged docs offline before building; branch
   and PR CI still checks public README assets against GitHub Releases.
3. Wait for the Release workflow to create the GitHub Release, then run
   `scripts/release-apk.sh vX.Y.Z` on the offline signing machine (see
   [SIGNING.md](mobile/android/SIGNING.md)). Confirm `android-apk` verification
   and the Homebrew tap update (`wnzai/homebrew-tap`).
4. Submit the candidate's documentation changes to `main` in a follow-up PR
   after asset verification. Pages deploys from `main` only after it independently
   confirms the referenced assets are public. Verify the live Pages deployment
   and spot-check the installer commands on the exact public tag and the homepage.
   Do not move old tags or replace stable assets to correct historical docs.

PRs are welcome, including reports with a minimal plugin reproduction. In release notes, describe what changed for users, link the relevant PRs and call out any remaining limitations.

欢迎提交 PR，也欢迎附上最小插件复现步骤。发布说明请写清用户能感知的变化、相关 PR 和仍有的限制。

## Pull request checklist

- [ ] Link the related issue (`Closes #` / `Refs #`) and describe user-visible
      behavior, reproduction steps, checks run, and any untested platforms.
- [ ] Add or update a regression test for fixes, and run the relevant local
      checks above (including `python3 scripts/check-metrics.py` when editing
      READMEs, banners, or website metrics).
- [ ] Verify logs, fixtures, configs, and screenshots contain no API keys,
      OAuth tokens, caller keys, personal paths, or real prompts.
- [ ] Keep docs, changelog, manifests, lockfiles, and all eight README links
      and anchors in sync; keep build output and temporary captures out of the PR.
- [ ] For website changes, assemble files as in the
      [Pages workflow](.github/workflows/pages.yml) and verify mobile/desktop
      layouts, both themes, images, language switching, and keyboard navigation
      in headless Chrome.
