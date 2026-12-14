#!/bin/sh
set -eu
cd "$(dirname "$0")/../src-tauri"
version=2.10.1
digest=1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27
dest=target/sparkle
if [ -f "$dest/.version-$version" ] && [ -x "$dest/bin/sign_update" ]; then exit 0; fi
mkdir -p target
temp=$(mktemp -d target/sparkle-download.XXXXXX)
trap 'rm -rf "$temp"' EXIT
curl -fsSL --retry 3 "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz" -o "$temp/release.tar.xz"
echo "$digest  $temp/release.tar.xz" | shasum -a 256 -c -
mkdir -p "$dest"
tar -xf "$temp/release.tar.xz" -C "$dest" Sparkle.framework bin
touch "$dest/.version-$version"
