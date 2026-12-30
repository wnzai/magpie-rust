#!/bin/sh
# macOS/Linux. All provider traffic runs against synthetic, in-process fakes.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d "${TMPDIR:-/tmp}/magpie-oauth.XXXXXXXX")
cleanup() {
  python3 - "$work" <<'PY_CLEAN'
import pathlib, shutil, sys
tree = pathlib.Path(sys.argv[1])
records = len(list(tree.glob("*/.config/magpie-rust/plugin-auth-*.json")))
shutil.rmtree(tree)
print(f"cleanup: temporary trees removed=1, remaining records removed={records}, credentials retained=0, shared Cargo target retained=1")
PY_CLEAN
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
if [ -z "${MAGPIE_BIN:-}" ]; then
  cargo build --locked --bin magpie-rust
  MAGPIE_BIN="$CARGO_TARGET_DIR/debug/magpie-rust"
fi
rev=5ecd00641d54a20567df5581b16bea2c19ef336f
if [ -n "${MAGPIE_PLUGIN_CHECKOUT:-}" ]; then
  git -C "$MAGPIE_PLUGIN_CHECKOUT" archive "$rev" packages/doubao-work packages/kimi-work packages/workbuddy > "$work/packages.tar"
else
  git init -q "$work/upstream"
  git -C "$work/upstream" fetch -q --depth=1 https://github.com/magpie-community/plugins.git "$rev"
  git -C "$work/upstream" archive "$rev" packages/doubao-work packages/kimi-work packages/workbuddy > "$work/packages.tar"
fi
tar -xf "$work/packages.tar" -C "$work"
python3 scripts/original-oauth/run.py "$work" "$MAGPIE_BIN"
