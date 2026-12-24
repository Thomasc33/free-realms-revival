#!/usr/bin/env bash
# Build the AppImage and the .deb on Linux (x86-64).
# Usage: packaging/linux/build.sh OSFR-LAUNCHER.EXE VERSION OUTPUT-FOLDER
# FRR_ARM64=1 also makes the experimental free-realms-revival_arm64.deb (README.md).
# Needs: dpkg-deb, curl, python3, file, desktop-file-utils. SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail

if [ $# -ne 3 ] || ! [[ "$2" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Usage: $0 OSFR-LAUNCHER.EXE VERSION(x.y.z) OUTPUT-FOLDER" >&2
    exit 2
fi
exe="$(readlink -f "$1")"
version="$2"
mkdir -p "$3"
out="$(readlink -f "$3")"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 022

[ "$(head -c 2 "$exe")" = MZ ] || { echo "$exe is not a Windows program" >&2; exit 1; }
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
    SOURCE_DATE_EPOCH="$(git -C "$repo" log -1 --format=%ct)"
fi
export SOURCE_DATE_EPOCH

DATA="$work"
PACKAGE=''
export DATA PACKAGE
# shellcheck source=packaging/common/pins.sh
. "$repo/packaging/common/pins.sh"
# shellcheck source=packaging/common/core.sh
. "$repo/packaging/common/core.sh" # fetch

icon() { # SIZE OUTPUT
    if [ -f "$repo/packaging/icon/icon-$1.png" ]; then
        cp "$repo/packaging/icon/icon-$1.png" "$2"
    else
        python3 "$repo/packaging/common/fallback_icon.py" "$1" "$2"
    fi
}

# --- the files both packages hold --------------------------------------------------------------
root="$work/root"
lib="$root/usr/lib/free-realms-revival"
doc="$root/usr/share/doc/free-realms-revival"
icons="$root/usr/share/icons/hicolor"
mkdir -p "$lib" "$doc" "$root/usr/bin" "$root/usr/share/applications" "$icons/256x256/apps" "$icons/512x512/apps"
install -m 755 "$here/free-realms-revival.sh" "$lib/"
install -m 644 "$repo/packaging/common/core.sh" "$repo/packaging/common/pins.sh" "$here/free-realms-revival.desktop" "$lib/"
install -m 644 "$exe" "$lib/osfr-launcher.exe"
printf '%s\n' "$version" >"$lib/VERSION"
icon 256 "$lib/icon.png"
icon 256 "$icons/256x256/apps/free-realms-revival.png"
icon 512 "$icons/512x512/apps/free-realms-revival.png"
ln -s ../lib/free-realms-revival/free-realms-revival.sh "$root/usr/bin/free-realms-revival"
install -m 644 "$here/free-realms-revival.desktop" "$root/usr/share/applications/"
install -m 644 "$here/README.md" "$repo/NOTICE" "$doc/"
cat >"$doc/copyright" <<EOF
Free Realms Revival, unofficial fan project.
Source: https://github.com/Thomasc33/free-realms-revival (tag v$version)
Licence: AGPL-3.0-or-later. The full text follows; third-party notices are in NOTICE.

EOF
cat "$repo/LICENSE" >>"$doc/copyright"
desktop-file-validate "$here/free-realms-revival.desktop"

# --- .deb --------------------------------------------------------------------------------------
deb="$work/deb"
cp -a "$root" "$deb"
mkdir "$deb/DEBIAN"
cat >"$deb/DEBIAN/control" <<EOF
Package: free-realms-revival
Version: $version
Architecture: amd64
Maintainer: Free Realms Revival <free-realms-revival@users.noreply.github.com>
Installed-Size: $(du -sk "$root" | cut -f 1)
Depends: bash, coreutils, util-linux, tar, xz-utils, ca-certificates, curl | wget, zenity | kdialog | yad
Recommends: libfreetype6, libgl1, libgnutls30t64 | libgnutls30, libx11-6, libxext6, libxrandr2, libxcursor1, libxi6, libxrender1, libxinerama1, libpulse0
Suggests: wine, cabextract
Section: contrib/games
Priority: optional
Homepage: https://github.com/Thomasc33/free-realms-revival
Description: fan revival of Free Realms (unofficial), run through Wine
 Runs the project's Windows launcher in Wine, in a folder of its own. The
 first start explains what happens, checks for Wine and offers a private,
 checksum-checked copy when none is installed. The launcher downloads the game.
 .
 Not connected with or endorsed by the game's former publishers.
EOF
dpkg-deb --root-owner-group --build -Zxz "$deb" "$out/free-realms-revival_amd64.deb"

# EXPERIMENTAL: the same files for 64-bit ARM. They hold no program of the PC's kind: Wine there emulates the launcher
# and the game, and the player has to install such a Wine first.
if [ -n "${FRR_ARM64:-}" ]; then
    sed -i -e 's/^Architecture: amd64$/Architecture: arm64/' -e 's/^Suggests: wine, /Suggests: hangover-wine, /' "$deb/DEBIAN/control"
    dpkg-deb --root-owner-group --build -Zxz "$deb" "$out/free-realms-revival_arm64.deb"
fi

# --- AppImage ----------------------------------------------------------------------------------
app="$work/AppDir"
cp -a "$root" "$app"
ln -s usr/lib/free-realms-revival/free-realms-revival.sh "$app/AppRun"
cp "$here/free-realms-revival.desktop" "$app/"
cp "$lib/icon.png" "$app/free-realms-revival.png"
ln -s free-realms-revival.png "$app/.DirIcon"
fetch "$APPIMAGETOOL_URL" "$APPIMAGETOOL_SHA256" "$work/appimagetool" || { cat "$LOG"; exit 1; }
fetch "$APPIMAGE_RUNTIME_URL" "$APPIMAGE_RUNTIME_SHA256" "$work/runtime" || { cat "$LOG"; exit 1; }
chmod +x "$work/appimagetool"
ARCH=x86_64 "$work/appimagetool" --appimage-extract-and-run --no-appstream --runtime-file "$work/runtime" \
    "$app" "$out/FreeRealmsRevival-x86_64.AppImage"
chmod 755 "$out/FreeRealmsRevival-x86_64.AppImage"
ls -l "$out"
