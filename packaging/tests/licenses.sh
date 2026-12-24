#!/usr/bin/env bash
# The packages must hold the licences of the libraries that are in the programs now, and every licence must fit ours.
# On a Linux PC, with cargo. SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# shellcheck source=packaging/common/pins.sh
. packaging/common/pins.sh
curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$work/tool.tar.gz" "$CARGO_ABOUT_URL"
echo "$CARGO_ABOUT_SHA256  $work/tool.tar.gz" | sha256sum -c --quiet
tar -xzf "$work/tool.tar.gz" -C "$work" --strip-components=1
CARGO_ABOUT="$work/cargo-about" python3 packaging/licenses.py --check
