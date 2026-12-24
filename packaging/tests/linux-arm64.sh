#!/usr/bin/env bash
# EXPERIMENTAL: does the launcher open on 64-bit ARM Linux? Hangover's Wine emulates it. For a
# throwaway Ubuntu 24.04 ARM machine. Usage: packaging/tests/linux-arm64.sh PACKAGE-FOLDER RESULTS-FOLDER
# Needs xvfb and zenity. SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
packages="$(readlink -f "$1")"
mkdir -p "$2"
results="$(readlink -f "$2")"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
unset XDG_DATA_HOME
data="$HOME/.local/share/free-realms-revival"
work="$(mktemp -d)"
trap 'cp "$data"/*.log "$results/" 2>/dev/null || true; tail -n 60 "$data"/*.log 2>/dev/null || true' EXIT
[ "$(uname -m)" = aarch64 ]

echo '== without an emulating Wine: the player is told where to get one'
sudo apt-get install -yq "$packages/free-realms-revival_arm64.deb"
if printf 'y\n' | FRR_UI=terminal free-realms-revival --setup-only >"$results/no-wine.txt"; then exit 1; fi
grep -q 'AndreRH/hangover' "$results/no-wine.txt"

echo '== Hangover'
# shellcheck source=packaging/common/pins.sh
. "$repo/packaging/common/pins.sh"
curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 -o "$work/hangover.tar" "$HANGOVER_NOBLE_URL"
echo "$HANGOVER_NOBLE_SHA256  $work/hangover.tar" | sha256sum -c
tar -xf "$work/hangover.tar" -C "$work"
sudo apt-get install -yq "$work"/hangover-*.deb

echo '== setup, which runs a 32-bit PC program, then a picture of the launcher'
for emulator in '' libwow64fex.dll; do
    [ -z "$emulator" ] || export HODLL="$emulator"
    rm -rf "$data"
    printf 'y\n' | FRR_UI=terminal xvfb-run -a free-realms-revival --setup-only
    picture="launcher-${emulator:-default}.png"
    xvfb-run -a -s '-screen 0 1280x1024x24' timeout 300 free-realms-revival --screenshot "C:\\$picture"
    cp "$data/prefix/drive_c/$picture" "$results/"
    grep 'PNG image data' <<<"$(file "$results/$picture")"
    WINEPREFIX="$data/prefix" wineserver -k || true
done
echo 'The launcher opened on ARM Linux. The game was not tested.'
