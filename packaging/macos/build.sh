#!/bin/bash
# Build FreeRealmsRevival.dmg on macOS. Only tools that come with macOS (and python3 for the icon).
# Usage: packaging/macos/build.sh OSFR-LAUNCHER.EXE VERSION OUTPUT-FOLDER
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail

if [ $# -ne 3 ] || ! [[ "$2" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Usage: $0 OSFR-LAUNCHER.EXE VERSION(x.y.z) OUTPUT-FOLDER" >&2
    exit 2
fi
exe="$1"
version="$2"
out="$3"
mkdir -p "$out"
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 022

[ "$(head -c 2 "$exe")" = MZ ] || { echo "$exe is not a Windows program" >&2; exit 1; }

app="$work/image/Free Realms Revival.app"
resources="$app/Contents/Resources"
mkdir -p "$app/Contents/MacOS" "$resources"
install -m 755 "$here/free-realms-revival.sh" "$app/Contents/MacOS/free-realms-revival"
install -m 644 "$repo/packaging/common/core.sh" "$repo/packaging/common/pins.sh" "$repo/LICENSE" "$repo/NOTICE" "$resources/"
install -m 644 "$exe" "$resources/osfr-launcher.exe"
printf '%s\n' "$version" >"$resources/VERSION"
sed "s/@VERSION@/$version/g" "$here/Info.plist" >"$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# icon.icns from the 512 pixel icon
if [ -f "$repo/packaging/icon/icon-512.png" ]; then
    cp "$repo/packaging/icon/icon-512.png" "$work/icon.png"
else
    python3 "$repo/packaging/common/fallback_icon.py" 512 "$work/icon.png"
fi
mkdir "$work/icon.iconset"
for size in 16 32 128 256; do
    sips -z "$size" "$size" "$work/icon.png" --out "$work/icon.iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" "$work/icon.png" --out "$work/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
sips -z 512 512 "$work/icon.png" --out "$work/icon.iconset/icon_512x512.png" >/dev/null
iconutil -c icns -o "$resources/icon.icns" "$work/icon.iconset"

# An ad-hoc signature: it names nobody, but it seals the files. Without it macOS calls a downloaded
# app "damaged" and offers no way to open it.
xattr -cr "$app"
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

ln -s /Applications "$work/image/Applications"
install -m 644 "$here/READ-ME-FIRST.txt" "$work/image/Read me first.txt"
hdiutil create -volname 'Free Realms Revival' -srcfolder "$work/image" -fs HFS+ -format UDZO -ov "$out/FreeRealmsRevival.dmg"
ls -l "$out"
