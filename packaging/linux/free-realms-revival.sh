#!/usr/bin/env bash
# Free Realms Revival for Linux: starts the native launcher. packaging/common/start.sh says why it runs a copy.
# Unofficial fan project. SPDX-License-Identifier: AGPL-3.0-or-later
set -u

here="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)" || exit 1
data_home="${XDG_DATA_HOME:-}"
[ "${data_home#/}" != "$data_home" ] || data_home="$HOME/.local/share"
# shellcheck disable=SC2034 # used by start.sh
PACKAGE="$here"
DATA="$data_home/free-realms-revival"

complain() {
    local title='Free Realms Revival'
    printf '%s\n' "$1" >&2
    [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || return 0
    zenity --error --no-markup --width=520 --title="$title" --text="$1" 2>/dev/null ||
        kdialog --title "$title" --error "$1" 2>/dev/null || xmessage "$1" 2>/dev/null || true
}

if [ "${1:-}" = --remove-menu-entry ]; then
    rm -f "$data_home/applications/free-realms-revival.desktop" \
        "$data_home/icons/hicolor/256x256/apps/free-realms-revival.png"
    echo "The menu entry is gone. The game, saves and settings are still in $DATA"
    exit 0
fi
if [ "$(id -u)" -eq 0 ]; then
    complain 'Do not run this as root. Start it as the person who plays.'
    exit 1
fi

# --- app menu ----------------------------------------------------------------------------------
desktop_quote() { # a path as one quoted Exec= argument, by the Desktop Entry rules
    local text="$1"
    text="${text//\\/\\\\\\\\}"
    text="${text//\"/\\\\\"}"
    text="${text//\`/\\\\\`}"
    text="${text//\$/\\\\\$}"
    printf '"%s"' "${text//%/%%}"
}

menu_entry() { # only for the AppImage: the .deb brings its own entry
    [ -n "${APPIMAGE:-}" ] || return 0
    local entry="$data_home/applications/free-realms-revival.desktop"
    local icons="$data_home/icons/hicolor/256x256/apps" program line text=''
    program="$(desktop_quote "$APPIMAGE")"
    while IFS= read -r line; do
        case "$line" in Exec=free-realms-revival*) line="Exec=$program${line#Exec=free-realms-revival}" ;; esac
        text="$text$line"$'\n'
    done <"$here/free-realms-revival.desktop"
    [ "${text%$'\n'}" != "$(cat "$entry" 2>/dev/null)" ] || return 0
    mkdir -p "$data_home/applications" "$icons"
    install -m 644 "$here/icon.png" "$icons/free-realms-revival.png"
    printf '%s' "$text" >"$entry"
    chmod 644 "$entry"
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$data_home/applications" 2>/dev/null
    fi
    return 0
}

# --- start -------------------------------------------------------------------------------------
umask 077
# The launcher refuses to update itself through a link, so name the real folder.
if mkdir -p "$DATA"; then DATA="$(cd "$DATA" && pwd -P)"; fi
# shellcheck disable=SC2034 # used by start.sh
NEEDS='This system may be too old: it needs glibc 2.35 or newer, as in Ubuntu 22.04, Debian 12 or Fedora 36. Or a library is missing.'
# shellcheck source=packaging/common/start.sh
. "$here/start.sh"
menu_entry
start_launcher "$@"
