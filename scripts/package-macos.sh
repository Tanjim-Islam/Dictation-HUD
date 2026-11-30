#!/bin/bash
# Build a universal app, first-install DMG and signed Sparkle update on macOS.
set -euo pipefail
cd "$(dirname "$0")/.."
export DICTATION_ASR_TARGET=universal-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=14.2
# Apple's strip can corrupt Rust proc-macro dylibs with newer SDKs.
export CARGO_PROFILE_RELEASE_STRIP=none
version=$(node -p "require('./package.json').version")
cargo_dir=${CARGO_TARGET_DIR:-src-tauri/target}
app="$cargo_dir/universal-apple-darwin/release/bundle/macos/Dictation HUD.app"
out="src-tauri/target/mac-release/$version"
bin=src-tauri/target/sparkle/bin
rustup target add aarch64-apple-darwin x86_64-apple-darwin
npx --no-install tauri build --target universal-apple-darwin --bundles app
for binary in "$app/Contents/MacOS/dictation-hud" "$app/Contents/MacOS/dictation-asr" "$app/Contents/Frameworks/Sparkle.framework/Sparkle"; do
  lipo -verify_arch arm64 "$binary"
  lipo -verify_arch x86_64 "$binary"
done
codesign --verify --deep --strict "$app"
# Check the packaged executable can request microphone access with the hardened runtime.
codesign -d --entitlements - --xml "$app" |
  /usr/bin/plutil -extract 'com\.apple\.security\.device\.audio-input' raw - |
  grep -qx true
# Ad hoc signatures have no Team ID, so the host needs this entitlement to load Sparkle.
codesign -d --entitlements - --xml "$app" |
  /usr/bin/plutil -extract 'com\.apple\.security\.cs\.disable-library-validation' raw - |
  grep -qx true
mkdir -p "$out"
stage=$(mktemp -d "$out/.pack.XXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/feed" "$stage/disk"
name="Dictation-HUD-$version-universal"
ditto -c -k --sequesterRsrc --keepParent "$app" "$stage/feed/$name.zip"
args=(--download-url-prefix "https://github.com/Tanjim-Islam/Dictation-HUD/releases/download/v$version/" --maximum-deltas 0)
if [[ -n "${SPARKLE_PRIVATE_KEY:-}" ]]; then
  printf '%s\n' "$SPARKLE_PRIVATE_KEY" | "$bin/generate_appcast" --ed-key-file - "${args[@]}" "$stage/feed"
else
  "$bin/generate_appcast" --account com.r0ju.dictationhud "${args[@]}" "$stage/feed"
fi
# Fail a release if a signing key is missing or does not match the key embedded in the app.
python3 - "$stage/feed/appcast.xml" "$stage/feed/$name.zip" "$app/Contents/Info.plist" <<'PY'
import pathlib, plistlib, subprocess, sys, xml.etree.ElementTree as ET
feed, archive, info = map(pathlib.Path, sys.argv[1:])
item = ET.parse(feed).find('./channel/item/enclosure')
ns = '{http://www.andymatuschak.org/xml-namespaces/sparkle}'
assert item is not None and item.get(ns+'edSignature') and int(item.get('length')) == archive.stat().st_size
assert item.get('url').endswith('/'+archive.name)
metadata = plistlib.loads(info.read_bytes())
assert metadata['SUFeedURL'] == 'https://github.com/Tanjim-Islam/Dictation-HUD/releases/download/v2.3.0/appcast.xml'
key = metadata['SUPublicEDKey']
subprocess.run(['swift','scripts/verify-sparkle.swift',str(archive),item.get(ns+'edSignature'),key], check=True)
PY
ditto "$app" "$stage/disk/Dictation HUD.app"
ln -s /Applications "$stage/disk/Applications"
hdiutil create -quiet -format UDZO -volname 'Dictation HUD' -srcfolder "$stage/disk" "$stage/$name.dmg"
hdiutil verify "$stage/$name.dmg"
mv "$stage/feed/$name.zip" "$stage/feed/appcast.xml" "$stage/$name.dmg" "$out/"
echo "Mac installer and signed update: $out"
