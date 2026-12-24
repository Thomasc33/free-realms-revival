#!/bin/bash
# Free Realms Revival for macOS: starts the native launcher. packaging/common/start.sh says why it runs a copy.
# Unofficial fan project. SPDX-License-Identifier: AGPL-3.0-or-later
set -u

complain() { # the text is an argument, never part of the script
    osascript -e 'on run argv' -e 'display dialog (item 1 of argv) with title "Free Realms Revival" buttons {"OK"} default button 1 with icon stop' \
        -e 'end run' "$1" >/dev/null 2>&1 || printf '%s\n' "$1" >&2
}

umask 077
PACKAGE="$(cd "$(dirname "$0")/../Resources" && pwd)" || exit 1
DATA="$HOME/Library/Application Support/Free Realms Revival"
# The launcher refuses to update itself through a link, so name the real folder.
if mkdir -p "$DATA"; then DATA="$(cd "$DATA" && pwd -P)"; fi
# shellcheck disable=SC2034 # used by start.sh
NEEDS='It needs macOS 12 or later. If you have that, the app may be damaged: download it again.'
# shellcheck source=packaging/common/start.sh
. "$PACKAGE/start.sh"
start_launcher "$@"
