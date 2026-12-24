#!/bin/bash
# Free Realms Revival for macOS: a wrapper that runs the Windows launcher in Wine, in a folder of
# its own. Unofficial fan project. Written for bash 3.2. SPDX-License-Identifier: AGPL-3.0-or-later
set -u

contents="$(cd "$(dirname "$0")/.." && pwd)" || exit 1
# shellcheck disable=SC2034 # used by core.sh
PACKAGE="$contents/Resources"
DATA="$HOME/Library/Application Support/Free Realms Revival"
# Experimental: FRR_ARM64_WINE=1 uses a Wine that needs no Rosetta 2, with a Windows folder of its own (README.md).
without_rosetta="${FRR_ARM64_WINE:-}"
[ -z "$without_rosetta" ] || DATA="$DATA arm64"
TITLE='Free Realms Revival'
umask 077
mkdir -p "$DATA" || exit 1

# Where Wine is found: WineHQ-style apps, then Homebrew and MacPorts. CrossOver keeps its Windows
# folders its own way and is not driven from here (see README.md).
WINE_CANDIDATES=()
for app in 'Wine Stable' 'Wine Staging' 'Wine Devel'; do
    WINE_CANDIDATES+=("/Applications/$app.app/Contents/Resources/wine/bin/wine" "$HOME/Applications/$app.app/Contents/Resources/wine/bin/wine")
done
WINE_CANDIDATES+=(/opt/homebrew/bin/wine /usr/local/bin/wine /opt/local/bin/wine)
if [ -n "${FRR_NO_SYSTEM_WINE:-}" ]; then # for tests
    WINE_CANDIDATES=(/nonexistent)
fi
# shellcheck disable=SC2034
PRIVATE_WINE_BIN="$DATA/wine/Contents/Resources/wine/bin/wine"
# shellcheck disable=SC2034
WINE_WHAT='Wine is the free program that runs Windows programs on a Mac, and this game is a Windows program.'
# shellcheck source=packaging/common/pins.sh
. "$PACKAGE/pins.sh"
# shellcheck source=packaging/common/core.sh
. "$PACKAGE/core.sh"
wine_name='Wine 11.0'
wine_origin="It is the community build that Homebrew's wine-stable used, checked against a fixed SHA-256."
wine_signed='Apple has not checked or notarised this Wine build, so macOS cannot vouch for it. Only continue if you accept that.'
if [ -n "$without_rosetta" ]; then
    WINE_CANDIDATES=(/nonexistent) # another Wine would need Rosetta 2, or could not open this Windows folder
    PRIVATE_WINE_BIN="$DATA/wine/bin/wine"
    WINE_MACOS_URL="$WINE_MACOS_ARM64_URL" WINE_MACOS_SHA256="$WINE_MACOS_ARM64_SHA256" WINE_MACOS_MB="$WINE_MACOS_ARM64_MB"
    wine_name='the Wine of Mach9 0.8.1'
    wine_origin='It is a community build for Apple Silicon, checked against a fixed SHA-256.'
    wine_signed='This is an experiment. Nobody has reported yet whether the game runs with it.'
fi

# --- dialogs: AppleScript, or the terminal with FRR_UI=terminal --------------------------------
ui="${FRR_UI:-mac}"

dialog() { # TEXT ICON BUTTON [BUTTON]: the last button is the default; prints the one pressed
    if [ $# -eq 4 ]; then
        osascript -e 'on run argv' \
            -e 'button returned of (display dialog (item 1 of argv) with title (item 5 of argv) buttons {item 3 of argv, item 4 of argv} default button 2)' \
            -e 'end run' "$1" "$2" "$3" "$4" "$TITLE" 2>/dev/null
    else
        osascript -e 'on run argv' \
            -e 'if item 2 of argv is "stop" then' \
            -e 'display dialog (item 1 of argv) with title (item 4 of argv) buttons {item 3 of argv} default button 1 with icon stop' \
            -e 'else' \
            -e 'display dialog (item 1 of argv) with title (item 4 of argv) buttons {item 3 of argv} default button 1' \
            -e 'end if' \
            -e 'end run' "$1" "$2" "$3" "$TITLE" 2>/dev/null
    fi
}

ui_info() {
    if [ "$ui" = mac ]; then dialog "$1" note OK >/dev/null; else printf '\n%s\n\n' "$1"; fi
}

ui_error() {
    log "ERROR: $1"
    if [ "$ui" = mac ]; then dialog "$1" stop OK >/dev/null; else printf '\n%s\n\n' "$1" >&2; fi
}

ui_ask() { # TEXT YES NO
    local answer
    if [ "$ui" = mac ]; then
        [ "$(dialog "$1" note "$3" "$2")" = "$2" ]
        return
    fi
    printf '\n%s\n\n[y] %s   [n] %s: ' "$1" "$2" "$3"
    read -r answer || return 1
    case "$answer" in [yY]*) return 0 ;; *) return 1 ;; esac
}

ui_busy() { # TEXT COMMAND...: run COMMAND behind a "please wait" window; its exit code is ours
    local text="$1" window='' status
    shift
    if [ "$ui" = mac ]; then
        dialog "$text" note 'Hide this window' >/dev/null &
        window=$!
    else
        printf '%s\n' "$text"
    fi
    "$@"
    status=$?
    if [ -n "$window" ]; then
        pkill -P "$window" osascript 2>/dev/null
        wait "$window" 2>/dev/null
    fi
    return "$status"
}

# --- Wine --------------------------------------------------------------------------------------
offer_wine() { # REASON
    if ! ui_ask "$1

This app can download $wine_name for you ($WINE_MACOS_MB MB, about 1 GB unpacked). $wine_origin It stays in this app's own folder and needs no password.

$wine_signed" 'Download Wine' 'Not now'; then
        ui_info 'Other ways to get Wine are in the file "Read me first" on the disk image. When Wine is installed, open Free Realms Revival again.'
        rm -f "$DATA/wine-refused"
        return 1
    fi
    if ui_busy "Downloading and unpacking Wine ($WINE_MACOS_MB MB). This can take some minutes…" download_wine "$WINE_MACOS_URL" "$WINE_MACOS_SHA256"; then
        return 0
    fi
    ui_error "Wine could not be downloaded, or it was not the expected file. Nothing was installed.

Details: $LOG"
    return 1
}

# Wine for the Mac is an Intel program. Apple Silicon runs it through Rosetta 2, an Apple download.
ready_rosetta() {
    [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] || return 0
    arch -x86_64 /usr/bin/true 2>/dev/null && return 0
    ui_error 'This Mac needs Rosetta 2, which Apple provides for running Intel programs.

Open Terminal, run this command and accept Apple'"'"'s licence, then open Free Realms Revival again:

softwareupdate --install-rosetta'
    return 1
}

ready_without_rosetta() {
    local major
    major="$(sw_vers -productVersion)"
    if [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] && [ "${major%%.*}" -ge 27 ]; then return 0; fi
    ui_error 'The experiment without Rosetta 2 needs a Mac with Apple Silicon and macOS 27 or later. Start the app without FRR_ARM64_WINE.'
    return 1
}

# --- start -------------------------------------------------------------------------------------
if ! shlock -f "$DATA/lock" -p $$; then
    ui_info 'Free Realms Revival is already being set up in another window.'
    exit 0
fi
trap 'rm -f "$DATA/lock"' EXIT
[ ! -f "$LOG" ] || [ "$(wc -c <"$LOG")" -lt 1000000 ] || : >"$LOG"

if [ ! -f "$DATA/welcomed" ]; then
    ui_ask "Welcome to Free Realms Revival, an unofficial fan project. It is not connected with or endorsed by the game's former publishers.

The game and its launcher are Windows programs. This app runs them with Wine, in a folder of their own: Library/Application Support/Free Realms Revival.

The launcher then downloads the game itself, about 4.5 GB.

Please know: this is a preview. The launcher opens in our tests on Apple Silicon, but the game itself has not been tested on a Mac, so it may run badly or not at all. Wine is not a safety cage: a Windows program in Wine can read your files like any other program." 'Set up' 'Cancel' || exit 0
    : >"$DATA/welcomed"
fi

if [ -n "$without_rosetta" ]; then
    ready_without_rosetta || exit 1
else
    ready_rosetta || exit 1
fi
ready_wine || exit 1
if ! sync_launcher; then
    ui_error "The launcher could not be copied to $LAUNCHER_DIR. Is the disk full? Details: $LOG"
    exit 1
fi
if [ "${1:-}" = --setup-only ]; then
    echo "Ready: $DATA"
    exit 0
fi

rm -f "$DATA/lock"
start_launcher "$@"
status=$?
if [ "$status" -ne 0 ]; then
    ui_error "The launcher stopped with an error ($status). Details: $DATA/launcher.log"
fi
exit "$status"
