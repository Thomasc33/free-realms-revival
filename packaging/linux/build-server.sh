#!/usr/bin/env bash
# Build free-realms-server-linux-x86_64.tar.gz, or -aarch64 on a 64-bit ARM computer. Build on the oldest distribution to support: the
# programs need at least its glibc. Usage: packaging/linux/build-server.sh VERSION OUTPUT-FOLDER
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
if [ $# -ne 2 ] || ! [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Usage: $0 VERSION(x.y.z) OUTPUT-FOLDER" >&2
    exit 2
fi
version="$1"
arch="$(uname -m)"
case "$arch" in x86_64 | aarch64) ;; *) echo "No server package for $arch" >&2; exit 1 ;; esac
mkdir -p "$2"
out="$(readlink -f "$2")"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 022

cd "$repo/prototype/osfr-tools"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~" # no path of this computer in the programs
OSFR_RELEASE_VERSION="$version" cargo "+${RUST_TOOLCHAIN:-1.99.0}" build --release --locked \
    --bin freerealms-server --bin osfr-gateway --bin osfr-login --bin osfr-account

top="$work/free-realms-server"
mkdir -p "$top/bin"
install -m 755 target/release/freerealms-server target/release/osfr-gateway target/release/osfr-login target/release/osfr-account "$top/bin/"
strip "$top/bin/"*
python3 "$repo/packaging/home_paths.py" "$top/bin/"*
install -m 644 "$here/server/"* "$repo/LICENSE" "$repo/LICENSE-Apache-2.0.txt" "$repo/NOTICE" "$repo/launcher/release-key.pub" "$top/"
install -m 644 "$repo/packaging/licenses/THIRD-PARTY-LICENSES-server.txt" "$top/THIRD-PARTY-LICENSES.txt"
install -m 755 "$repo/packaging/cloud/install.sh" "$top/" # so an installed server also updates its installer
printf '%s\n' "$version" >"$top/VERSION"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-$(git -C "$repo" log -1 --format=%ct)}" \
    -C "$work" -cf - free-realms-server | gzip -n9 >"$out/free-realms-server-linux-$arch.tar.gz"
ls -l "$out"
