#!/bin/bash
# Trusted macOS release runner only. Never execute code from the input image.
set -euo pipefail
umask 077
: "${APPLE_TEAM_ID:?missing team ID}" "${APPLE_CERTIFICATE_BASE64:?missing Developer ID Application certificate}"
: "${APPLE_CERTIFICATE_PASSWORD:?missing certificate password}" "${APPLE_ID:?missing Apple ID}" "${APPLE_APP_PASSWORD:?missing app-specific password}"
[[ "$APPLE_TEAM_ID" =~ ^[A-Z0-9]{10}$ ]] || exit 2
[[ $# == 2 && -f "$1" && ! -e "$2" && "$2" == *.dmg ]] || exit 2
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/magpie-sign.XXXXXXXX")
kc="$work/sign.keychain-db"
mnt="$work/mount"
cleanup() {
  security delete-keychain "$kc" >/dev/null 2>&1 || true
  rm -f "$work/identity.p12" "$kc"
  if mount | grep -Fq " on $mnt "; then
    hdiutil detach "$mnt" >/dev/null || return 1
  fi
  rm -rf "$work"
}
trap cleanup EXIT
mkdir "$mnt" "$work/stage"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mnt" "$1"
name='Magpie-Rust Desktop.app'
app="$work/stage/$name"
[[ -d "$mnt/$name" && ! -L "$mnt/$name" ]]
ditto "$mnt/$name" "$app"
hdiutil detach "$mnt"
codesign --verify --deep --strict "$app"
[[ -z "$(find "$app" -type l -print -quit)" ]] || { echo 'Unexpected bundle symlink' >&2; exit 1; }
password=$(openssl rand -hex 32)
security create-keychain -p "$password" "$kc"
security unlock-keychain -p "$password" "$kc"
printf '%s' "$APPLE_CERTIFICATE_BASE64" | base64 -D > "$work/identity.p12"
security import "$work/identity.p12" -k "$kc" -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
rm "$work/identity.p12"
unset APPLE_CERTIFICATE_BASE64 APPLE_CERTIFICATE_PASSWORD
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$kc" >/dev/null
identity=$(security find-identity -v -p codesigning "$kc" | awk -v team="($APPLE_TEAM_ID)" '/Developer ID Application:/ && index($0,team){print $2}')
[[ "$identity" =~ ^[A-F0-9a-f]{40}$ ]] || { echo 'Expected one matching Developer ID Application identity' >&2; exit 1; }
sign=(--force --timestamp --keychain "$kc" --sign "$identity")
for bin in "$app/Contents/MacOS/"*; do
  [[ -f "$bin" && -x "$bin" ]] || continue
  codesign "${sign[@]}" --options runtime "$bin"
done
codesign "${sign[@]}" --options runtime "$app"
codesign --verify --deep --strict "$app"
ln -s /Applications "$work/stage/Applications"
image="$work/verified.dmg"
hdiutil create -volname "Magpie-Rust Desktop" -srcfolder "$work/stage" -format UDZO "$image"
codesign "${sign[@]}" "$image"
xcrun notarytool submit "$image" --apple-id "$APPLE_ID" --password "$APPLE_APP_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait --timeout 30m --output-format json > "$work/result.json"
unset APPLE_APP_PASSWORD
[[ "$(plutil -extract status raw "$work/result.json")" == Accepted ]] || { echo 'Apple did not accept the DMG' >&2; exit 1; }
xcrun stapler staple "$image"
xcrun stapler validate "$image"
codesign --verify --strict "$image"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mnt" "$image"
codesign --verify --deep --strict "$mnt/$name"
codesign -dv --verbose=4 "$mnt/$name" 2>&1 | grep -Fx "TeamIdentifier=$APPLE_TEAM_ID"
spctl --assess --type execute --verbose=4 "$mnt/$name"
hdiutil detach "$mnt"
mv "$image" "$2"
