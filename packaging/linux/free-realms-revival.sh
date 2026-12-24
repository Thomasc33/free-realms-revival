#!/usr/bin/env bash
# Free Realms Revival for Linux: a wrapper that runs the Windows launcher in Wine, in a folder of
# its own. Unofficial fan project. SPDX-License-Identifier: AGPL-3.0-or-later
set -u

here="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)" || exit 1
data_home="${XDG_DATA_HOME:-}"
[ "${data_home#/}" != "$data_home" ] || data_home="$HOME/.local/share"
# shellcheck disable=SC2034 # used by core.sh
PACKAGE="$here"
DATA="$data_home/free-realms-revival"
TITLE='Free Realms Revival'

usage() {
    cat <<USAGE
Free Realms Revival, unofficial fan project. Runs the Windows launcher in Wine.

  free-realms-revival [LAUNCHER OPTIONS]   set up if needed, then start the launcher
  free-realms-revival --setup-only         set up, do not start the launcher
  free-realms-revival --directx            install Microsoft's d3dx9_31.dll (only for broken graphics)
  free-realms-revival --remove-menu-entry  remove the app-menu entry the AppImage made

Everything is kept in $DATA
USAGE
}

case "${1:-}" in
    --help | -h) usage; exit 0 ;;
    --remove-menu-entry)
        rm -f "$data_home/applications/free-realms-revival.desktop" \
            "$data_home/icons/hicolor/256x256/apps/free-realms-revival.png"
        echo "The menu entry is gone. The game, saves and settings are still in $DATA"
        exit 0
        ;;
esac

if [ "$(id -u)" -eq 0 ]; then
    echo 'Do not run this as root. Start it as the person who plays.' >&2
    exit 1
fi
umask 077
mkdir -p "$DATA" || exit 1
# shellcheck disable=SC2034 # used by core.sh: where to look for Wine, first match wins
WINE_CANDIDATES=("$(command -v wine)" /opt/wine-stable/bin/wine /opt/wine-staging/bin/wine)
# shellcheck disable=SC2034
PRIVATE_WINE_BIN="$DATA/wine/bin/wine"
WINE_WHAT='Wine is the free program that runs Windows programs on Linux, and this game is a Windows program.'
# shellcheck source=packaging/common/pins.sh
. "$here/pins.sh"
# shellcheck source=packaging/common/core.sh
. "$here/core.sh"

# --- dialogs: zenity, kdialog or yad, whichever is there, otherwise the terminal ---------------
ui="${FRR_UI:-}"
if [ -z "$ui" ]; then
    ui=terminal
    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        order=(zenity kdialog yad)
        case "${XDG_CURRENT_DESKTOP:-}" in *KDE*) order=(kdialog zenity yad) ;; esac
        for tool in "${order[@]}"; do
            if command -v "$tool" >/dev/null 2>&1; then
                ui="$tool"
                break
            fi
        done
    fi
    # Double-clicked with no dialog program and no terminal to talk in: open one, once.
    if [ "$ui" = terminal ] && [ ! -t 0 ] && [ $# -eq 0 ] && [ -z "${FRR_IN_TERMINAL:-}" ] && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        export FRR_IN_TERMINAL=1
        for tool in x-terminal-emulator konsole xfce4-terminal xterm; do
            if command -v "$tool" >/dev/null 2>&1; then
                exec "$tool" -e "${APPIMAGE:-$here/free-realms-revival.sh}"
            fi
        done
    fi
fi

ui_info() {
    case "$ui" in
        zenity) zenity --info --no-markup --width=520 --title="$TITLE" --text="$1" 2>/dev/null ;;
        kdialog) kdialog --title "$TITLE" --msgbox "$1" 2>/dev/null ;;
        yad) yad --info --no-markup --width=520 --title="$TITLE" --text="$1" --button=OK:0 2>/dev/null ;;
        *) printf '\n%s\n\n' "$1" ;;
    esac
}

ui_error() {
    log "ERROR: $1"
    case "$ui" in
        zenity) zenity --error --no-markup --width=520 --title="$TITLE" --text="$1" 2>/dev/null ;;
        kdialog) kdialog --title "$TITLE" --error "$1" 2>/dev/null ;;
        yad) yad --error --no-markup --width=520 --title="$TITLE" --text="$1" --button=OK:0 2>/dev/null ;;
        *) printf '\n%s\n\n' "$1" >&2 ;;
    esac
}

ui_ask() { # TEXT YES NO
    local answer
    case "$ui" in
        zenity) zenity --question --no-markup --width=560 --title="$TITLE" --text="$1" --ok-label="$2" --cancel-label="$3" 2>/dev/null ;;
        kdialog) kdialog --title "$TITLE" --yes-label "$2" --no-label "$3" --yesno "$1" 2>/dev/null ;;
        yad) yad --question --no-markup --width=560 --title="$TITLE" --text="$1" --button="$3:1" --button="$2:0" 2>/dev/null ;;
        *)
            printf '\n%s\n\n[y] %s   [n] %s: ' "$1" "$2" "$3"
            read -r answer || return 1
            case "$answer" in [yY]*) return 0 ;; *) return 1 ;; esac
            ;;
    esac
}

ui_copy() { # TEXT COMMAND: show a command that can be selected and copied
    case "$ui" in
        zenity) zenity --entry --width=640 --title="$TITLE" --text="$1" --entry-text="$2" >/dev/null 2>&1 ;;
        kdialog) kdialog --title "$TITLE" --inputbox "$1" "$2" >/dev/null 2>&1 ;;
        yad) yad --entry --width=640 --title="$TITLE" --text="$1" --entry-text="$2" >/dev/null 2>&1 ;;
        *) printf '\n%s\n\n    %s\n\n' "$1" "$2" ;;
    esac
}

ui_busy() { # TEXT COMMAND...: run COMMAND behind a "please wait" window; its exit code is ours
    local text="$1" job
    local -a window
    shift
    "$@" &
    job=$!
    case "$ui" in
        zenity | yad)
            window=(--progress --pulsate --auto-close --width=480 "--title=$TITLE" "--text=$text")
            if [ "$ui" = zenity ]; then window+=(--no-cancel); else window+=(--no-buttons); fi
            while kill -0 "$job" 2>/dev/null; do
                echo
                sleep 0.5
            done | "$ui" "${window[@]}" 2>/dev/null
            ;;
        kdialog) kdialog --title "$TITLE" --passivepopup "$text" 15 2>/dev/null & ;;
        *) printf '%s\n' "$text" ;;
    esac
    wait "$job"
}

# --- Wine --------------------------------------------------------------------------------------
wine_command() ( # what installs Wine with 32-bit support on this distribution
    if [ "$(uname -m)" = aarch64 ]; then # a plain Wine for ARM runs no PC programs
        echo 'https://github.com/AndreRH/hangover#packages'
        return
    fi
    ID='' ID_LIKE=''
    # shellcheck disable=SC1090,SC1091 # the distribution's own file
    [ -r "${FRR_OS_RELEASE:-/etc/os-release}" ] && . "${FRR_OS_RELEASE:-/etc/os-release}"
    for word in $ID $ID_LIKE; do
        case "$word" in
            debian | ubuntu)
                echo 'sudo dpkg --add-architecture i386 && sudo apt update && sudo apt install wine wine64 wine32:i386'
                return
                ;;
            fedora) echo 'sudo dnf install wine'; return ;;
            arch) echo 'sudo pacman -S wine'; return ;;
            opensuse* | suse) echo 'sudo zypper install wine'; return ;;
        esac
    done
    echo 'https://gitlab.winehq.org/wine/wine/-/wikis/Download'
)

offer_wine() { # REASON
    if [ "$(uname -m)" = x86_64 ] && ui_ask "$1

This program can download Wine 11.0 for you ($WINE_LINUX_MB MB). It is a build by Kron4ek, a community packager. It is checked against a fixed SHA-256, stays in this program's own folder and changes nothing else on this computer. No password is needed.

Or install Wine from your distribution. You will be shown how." 'Download Wine' 'Show me how'; then
        if ui_busy "Downloading and unpacking Wine ($WINE_LINUX_MB MB)…" download_wine "$WINE_LINUX_URL" "$WINE_LINUX_SHA256"; then
            return 0
        fi
        ui_error "Wine could not be downloaded, or it was not the expected file. Nothing was installed.

Details: $LOG"
        return 1
    fi
    ui_copy 'Install Wine like this, then start Free Realms Revival again:' "$(wine_command)"
    rm -f "$DATA/wine-refused" # look at the system's Wine again next time
    return 1
}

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
# One setup at a time: a second double-click must not write into a half-made prefix.
exec 9>"$DATA/lock"
if command -v flock >/dev/null 2>&1 && ! flock -n 9; then
    ui_info 'Free Realms Revival is already being set up in another window.'
    exit 0
fi
[ ! -f "$LOG" ] || [ "$(wc -c <"$LOG")" -lt 1000000 ] || : >"$LOG"

if [ ! -f "$DATA/welcomed" ]; then
    ui_ask "Welcome to Free Realms Revival, an unofficial fan project. It is not connected with or endorsed by the game's former publishers.

The game and its launcher are Windows programs. This program runs them with Wine, in a folder of their own:
$DATA

The launcher then downloads the game itself, about 4.5 GB.

Please know: the launcher is tested in Wine. The game itself has not been tested in Wine yet, so it may run badly or not at all.

A new game folder does not show your own folders to the game. But Wine is not a sandbox: a harmful program can still reach your files." 'Set up' 'Cancel' || exit 0
    : >"$DATA/welcomed"
fi

ready_wine || exit 1
if ! sync_launcher; then
    ui_error "The launcher could not be copied to $LAUNCHER_DIR. Is the disk full? Details: $LOG"
    exit 1
fi
menu_entry

case "${1:-}" in
    --setup-only)
        echo "Ready: $DATA"
        exit 0
        ;;
    --directx)
        ui_busy 'Fetching DirectX files from Microsoft (about 96 MB)…' install_directx
        case $? in
            0) ui_info "Microsoft's d3dx9_31.dll is installed." ;;
            2) ui_error 'Please install the package "cabextract" first, then try again.'; exit 1 ;;
            *) ui_error "The DirectX files could not be installed. Details: $LOG"; exit 1 ;;
        esac
        exit 0
        ;;
esac

exec 9>&-
start_launcher "$@"
status=$?
if [ "$status" -ne 0 ]; then
    ui_error "The launcher stopped with an error ($status). Details: $DATA/launcher.log"
fi
exit "$status"
