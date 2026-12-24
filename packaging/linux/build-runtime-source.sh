#!/usr/bin/env bash
# Pack the source of the small program in front of our AppImages. It is linked with libfuse (LGPL-2.1), whose licence asks,
# in section 6(d), that whoever offers the program offers this source at the same place: our release.
# Usage: packaging/linux/build-runtime-source.sh OUTPUT-FOLDER
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
[ $# -eq 1 ] || { echo "Usage: $0 OUTPUT-FOLDER" >&2; exit 2; }
mkdir -p "$1"
out="$(readlink -f "$1")/AppImage-runtime-source.tar.gz"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 022
# shellcheck source=packaging/common/pins.sh
. "$repo/packaging/common/pins.sh"
top="$work/AppImage-runtime-source"
mkdir "$top"

fetch() { # URL SHA256 FILE
    curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$top/$3" "$1"
    echo "$2  $top/$3" | sha256sum -c --quiet
}
fetch "$APPIMAGE_RUNTIME_SOURCE_URL" "$APPIMAGE_RUNTIME_SOURCE_SHA256" type2-runtime.tar.gz
fetch "$LIBFUSE_SOURCE_URL" "$LIBFUSE_SOURCE_SHA256" "${LIBFUSE_SOURCE_URL##*/}"
fetch "$SQUASHFUSE_SOURCE_URL" "$SQUASHFUSE_SOURCE_SHA256" "squashfuse-${SQUASHFUSE_SOURCE_URL##*/}"
install -m 644 "$repo/packaging/licenses/parts-appimage.txt" "$top/LICENSES.txt"
cat >"$top/README.txt" <<EOF
The source of the AppImage runtime: the program in front of FreeRealmsRevival-x86_64.AppImage and
FreeRealmsRevival-aarch64.AppImage, which mounts the rest of the file. We use the builds of its makers unchanged.

  type2-runtime.tar.gz   the runtime itself, its change to libfuse (patches/libfuse) and its build scripts
  fuse-*.tar.xz          libfuse, under LGPL-2.1
  squashfuse-*.tar.gz    squashfuse
  LICENSES.txt           the licences of all its parts

To build it with a libfuse that you changed: unpack type2-runtime.tar.gz and follow its BUILD.md. Its script
scripts/common/install-dependencies.sh downloads libfuse and squashfuse; let it take your files instead. The other
libraries (musl, mimalloc, zstd and zlib, all under permissive licences) come unchanged from Alpine Linux 3.21.
Then put the new runtime in front of an AppImage's contents:

  ./FreeRealmsRevival-x86_64.AppImage --appimage-extract
  appimagetool --runtime-file YOUR-RUNTIME squashfs-root New.AppImage
EOF
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-$(git -C "$repo" log -1 --format=%ct)}" \
    -C "$work" -cf - AppImage-runtime-source | gzip -n9 >"$out"
ls -l "$out"
