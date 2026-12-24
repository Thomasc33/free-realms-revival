#!/usr/bin/env bash
# Build the AppImage and the .deb around a native launcher, on a Linux PC (x86-64). The launcher may be the one
# for x86-64 or the one for 64-bit ARM: the packages are for the processor it is for.
# Usage: packaging/linux/build.sh OSFR-LAUNCHER VERSION OUTPUT-FOLDER
# Needs: dpkg-deb, curl, python3, file, desktop-file-utils. SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail

if [ $# -ne 3 ] || ! [[ "$2" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Usage: $0 OSFR-LAUNCHER VERSION(x.y.z) OUTPUT-FOLDER" >&2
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

case "$(LC_ALL=C file -b "$exe")" in
    ELF*x86-64*) deb_arch=amd64 arch=x86_64 ;;
    ELF*aarch64*) deb_arch=arm64 arch=aarch64 ;;
    *) echo "$exe is not a Linux program for x86-64 or 64-bit ARM" >&2; exit 1 ;;
esac
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
    SOURCE_DATE_EPOCH="$(git -C "$repo" log -1 --format=%ct)"
fi
export SOURCE_DATE_EPOCH

# shellcheck source=packaging/common/pins.sh
. "$repo/packaging/common/pins.sh"

fetch() { # URL SHA256 FILE
    curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$3" "$1"
    echo "$2  $3" | sha256sum -c --quiet
}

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
install -m 644 "$repo/packaging/common/start.sh" "$here/free-realms-revival.desktop" "$lib/"
install -m 644 "$exe" "$lib/osfr-launcher" # as data: free-realms-revival.sh starts a copy
printf '%s\n' "$version" >"$lib/VERSION"
icon 256 "$lib/icon.png"
icon 256 "$icons/256x256/apps/free-realms-revival.png"
icon 512 "$icons/512x512/apps/free-realms-revival.png"
ln -s ../lib/free-realms-revival/free-realms-revival.sh "$root/usr/bin/free-realms-revival"
install -m 644 "$here/free-realms-revival.desktop" "$root/usr/share/applications/"
install -m 644 "$here/README.md" "$repo/NOTICE" "$doc/"
install -m 644 "$repo/packaging/licenses/THIRD-PARTY-LICENSES-launcher.txt" "$doc/THIRD-PARTY-LICENSES.txt"
cat >"$doc/copyright" <<EOF
Free Realms Revival, unofficial fan project.
Source: https://github.com/Thomasc33/free-realms-revival (tag v$version)
Licence: AGPL-3.0-or-later. The full text follows; third-party notices are in NOTICE and
THIRD-PARTY-LICENSES.txt.

EOF
cat "$repo/LICENSE" >>"$doc/copyright"
desktop-file-validate "$here/free-realms-revival.desktop"

# --- .deb --------------------------------------------------------------------------------------
deb="$work/deb"
cp -a "$root" "$deb"
mkdir "$deb/DEBIAN"
wine=wine wine_text=' and offers a private,
 checksum-checked Wine when none is installed'
if [ "$deb_arch" = arm64 ]; then # nobody offers a download of a Wine that runs PC programs there
    wine=hangover-wine wine_text='. You need a Wine that
 runs PC programs, such as Hangover'
fi
cat >"$deb/DEBIAN/control" <<EOF
Package: free-realms-revival
Version: $version
Architecture: $deb_arch
Maintainer: Free Realms Revival <free-realms-revival@users.noreply.github.com>
Installed-Size: $(du -sk "$root" | cut -f 1)
Depends: bash, coreutils, findutils, procps, tar, xz-utils, xdg-utils, libc6 (>= 2.35), libgcc-s1, libudev1, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0
Recommends: libwayland-client0, libwayland-egl1, libfreetype6, libgnutls30t64 | libgnutls30, libxext6, libxrandr2, libxrender1, libxinerama1, libpulse0
Suggests: $wine, winetricks, zenity | kdialog
Section: contrib/games
Priority: optional
Homepage: https://github.com/Thomasc33/free-realms-revival
Description: fan revival of Free Realms (unofficial)
 The launcher and its servers are Linux programs. The game is a Windows program
 and runs in Wine. The launcher downloads the game$wine_text.
 .
 Not connected with or endorsed by the game's former publishers.
EOF
dpkg-deb --root-owner-group --build -Zxz "$deb" "$out/free-realms-revival_$deb_arch.deb"

# --- AppImage ----------------------------------------------------------------------------------
app="$work/AppDir"
cp -a "$root" "$app"
ln -s usr/lib/free-realms-revival/free-realms-revival.sh "$app/AppRun"
cp "$here/free-realms-revival.desktop" "$app/"
cp "$lib/icon.png" "$app/free-realms-revival.png"
ln -s free-realms-revival.png "$app/.DirIcon"
fetch "$APPIMAGETOOL_URL" "$APPIMAGETOOL_SHA256" "$work/appimagetool"
if [ "$arch" = x86_64 ]; then
    fetch "$APPIMAGE_RUNTIME_X86_64_URL" "$APPIMAGE_RUNTIME_X86_64_SHA256" "$work/runtime"
else
    fetch "$APPIMAGE_RUNTIME_AARCH64_URL" "$APPIMAGE_RUNTIME_AARCH64_SHA256" "$work/runtime"
fi
chmod +x "$work/appimagetool"
ARCH="$arch" "$work/appimagetool" --appimage-extract-and-run --no-appstream --runtime-file "$work/runtime" \
    "$app" "$out/FreeRealmsRevival-$arch.AppImage"
chmod 755 "$out/FreeRealmsRevival-$arch.AppImage"
ls -l "$out"
