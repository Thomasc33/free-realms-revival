#!/bin/bash
# Build FreeRealmsRevival.dmg on macOS. Only tools that come with macOS (and python3 for the icon).
# One app for Apple Silicon and Intel, from the two native launchers.
# Usage: packaging/macos/build.sh ARM64-LAUNCHER X86_64-LAUNCHER VERSION OUTPUT-FOLDER
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail

if [ $# -ne 4 ] || ! [[ "$3" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Usage: $0 ARM64-LAUNCHER X86_64-LAUNCHER VERSION(x.y.z) OUTPUT-FOLDER" >&2
    exit 2
fi
version="$3"
out="$4"
mkdir -p "$out"
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 022

[ "$(lipo -archs "$1")" = arm64 ] || { echo "$1 is not a program for Apple Silicon" >&2; exit 1; }
[ "$(lipo -archs "$2")" = x86_64 ] || { echo "$2 is not a program for Intel Macs" >&2; exit 1; }
lipo -create -output "$work/osfr-launcher" "$1" "$2"
chmod 755 "$work/osfr-launcher" # files that come from another job on GitHub have lost it
codesign --force --sign - "$work/osfr-launcher" # ad hoc: Apple Silicon starts nothing without a signature
[ "$("$work/osfr-launcher" --version)" = "$version" ] || { echo "the launcher is not version $version" >&2; exit 1; }

app="$work/image/Free Realms Revival.app"
resources="$app/Contents/Resources"
mkdir -p "$app/Contents/MacOS" "$resources"
install -m 755 "$here/free-realms-revival.sh" "$app/Contents/MacOS/free-realms-revival"
install -m 644 "$repo/packaging/common/start.sh" "$repo/LICENSE" "$repo/NOTICE" "$resources/"
install -m 644 "$repo/packaging/licenses/THIRD-PARTY-LICENSES-launcher.txt" "$resources/THIRD-PARTY-LICENSES.txt"
# As data, not to be started in here: a launcher that updated itself in place would break the seal below.
install -m 644 "$work/osfr-launcher" "$resources/osfr-launcher"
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
# macOS sometimes says "Resource busy" here, most of all on GitHub's machines: four tries in all.
image="$out/FreeRealmsRevival.dmg"
for pause in 5 10 20 0; do
    hdiutil create -volname 'Free Realms Revival' -srcfolder "$work/image" -fs HFS+ -format UDZO -ov "$image" && break
    status=$?
    [ "$pause" -gt 0 ] || { echo "hdiutil create failed (code $status) four times" >&2; exit "$status"; }
    echo "hdiutil create failed (code $status), trying again in $pause seconds" >&2
    rm -f "$image" # perhaps half made
    sleep "$pause"
done
ls -l "$out"
