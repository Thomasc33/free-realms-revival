#!/bin/bash
# Free Realms Revival for macOS: a wrapper that runs the Windows launcher in Wine, in a folder of
# its own. Unofficial fan project. Written for bash 3.2. SPDX-License-Identifier: AGPL-3.0-or-later
#
# free-realms-revival [LAUNCHER OPTIONS]        set up if needed, then start the launcher
# free-realms-revival --setup-only              set up, do not start the launcher
# free-realms-revival --choose-wine [...]       ask again which Wine to use (Apple Silicon, macOS 27 and later)
set -u

contents="$(cd "$(dirname "$0")/.." && pwd)" || exit 1
# shellcheck disable=SC2034 # used by core.sh
PACKAGE="$contents/Resources"
base="$HOME/Library/Application Support/Free Realms Revival"
# Mach9's Wine has a folder of its own: neither Wine may open a Windows folder that the other one made.
mach9_data="$base arm64"
DATA="$base"
ask_again=''
if [ "${1:-}" = --choose-wine ]; then
    ask_again=1
    shift
fi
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
which=rosetta # or mach9
agreed=''     # 1: the player has just agreed to the download
wine_name='Wine 11.0'
wine_origin="It is the community build that Homebrew's wine-stable used, checked against a fixed SHA-256."
wine_signed='Apple has not checked or notarised this Wine build, so macOS cannot vouch for it. Only continue if you accept that.'

# --- dialogs: AppleScript, or the terminal with FRR_UI=terminal --------------------------------
ui="${FRR_UI:-mac}"

dialog() { # TEXT ICON BUTTON [BUTTON [BUTTON]]: the last button is the default; prints the one pressed
    if [ $# -eq 5 ]; then
        osascript -e 'on run argv' \
            -e 'button returned of (display dialog (item 1 of argv) with title (item 6 of argv) buttons {item 3 of argv, item 4 of argv, item 5 of argv} default button 3)' \
            -e 'end run' "$1" "$2" "$3" "$4" "$5" "$TITLE" 2>/dev/null
    elif [ $# -eq 4 ]; then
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

ui_choose() { # TEXT FIRST SECOND: 0 for FIRST, which is the default, 1 for SECOND, 2 for neither
    local answer
    if [ "$ui" = mac ]; then
        answer="$(dialog "$1" note Quit "$3" "$2")"
    else
        printf '\n%s\n\n[1] %s   [2] %s   [q] Quit: ' "$1" "$2" "$3"
        read -r answer || return 2
    fi
    case "$answer" in 1 | "$2") return 0 ;; 2 | "$3") return 1 ;; *) return 2 ;; esac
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
arm_mac() { [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; }

mach9_runs_here() {
    local major
    major="$(sw_vers -productVersion 2>/dev/null)"
    major="${major%%.*}"
    [[ "$major" =~ ^[0-9]+$ ]] && [ "$major" -ge 27 ] && arm_mac
}

# Called by core.sh. An ARM Wine must not open the normal Windows folder, and only Mach9 opens its own.
# A script could start any Wine, so on Apple Silicon only an Intel program itself will do.
wine_fits() {
    local kind
    if [ "$which" = mach9 ]; then
        [ "$1" = "$PRIVATE_WINE_BIN" ]
    else
        arm_mac || return 0
        kind="$(file -b -L "$1")"
        [[ "$kind" == *x86_64* && "$kind" != *arm64* ]]
    fi
}

use_mach9() {
    which=mach9
    use_data "$mach9_data"
    mkdir -p "$DATA" || exit 1
    PRIVATE_WINE_BIN="$DATA/wine/bin/wine"
    WINE_MACOS_URL="$WINE_MACOS_ARM64_URL" WINE_MACOS_SHA256="$WINE_MACOS_ARM64_SHA256" WINE_MACOS_MB="$WINE_MACOS_ARM64_MB"
    wine_name='the Wine of Mach9 0.8.1'
    wine_origin='It is a young third-party project for Apple Silicon, checked against a fixed SHA-256.'
    wine_signed='The game was tested with it on one Mac only.'
    # The game brings Microsoft's d3dx9_31.dll. Mach9 prefers it by itself too; this keeps it so.
    export WINEDLLOVERRIDES="d3dx9_31=n,b${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
}

# Which Wine to use: the remembered one, or the player's answer. Remembered only when setup has worked.
choose_wine() {
    local now='' mach9 get='Download Mach9' consent=1
    mach9_runs_here || return 0
    [ ! -f "$base/which-wine" ] || now="$(cat "$base/which-wine")"
    case "$now" in
        mach9 | rosetta)
            if [ -z "$ask_again" ]; then
                [ "$now" = rosetta ] || use_mach9
                return 0
            fi
            ;;
        *)
            now=''
            [ ! -f "$base/prefix/system.reg" ] || now=rosetta
            ;;
    esac
    mach9="Mach9 0.8.1 is a Wine made for Apple Silicon. It needs no Rosetta 2. It is a young third-party project, and the game was tested with it on one Mac only."
    if [ -x "$mach9_data/wine/bin/wine" ]; then
        get='Use Mach9' consent=''
    else
        mach9="$mach9 It is a download of $WINE_MACOS_ARM64_MB MB from github.com/athei/mach9, checked against a fixed SHA-256."
    fi
    case "$now" in
        rosetta)
            ui_choose "Your game on this Mac uses a Wine that needs Rosetta 2. Your characters are in its folder. You can keep it as it is.

There is also another way now. $mach9

Mach9 gets a new folder of its own. Nothing in your present folder is changed, and you can have your characters copied." 'Keep as it is' "$get"
            case $? in 0) ;; 1) agreed="$consent"; use_mach9 ;; *) return 1 ;; esac
            ;;
        mach9)
            ui_choose 'Your game on this Mac uses Mach9. Your characters are in its folder. You can keep it as it is.

The other way is Wine 11.0 with Rosetta 2. It has a folder of its own, and nothing in your Mach9 folder is changed.' 'Keep Mach9' 'Wine 11.0'
            case $? in 0) use_mach9 ;; 1) ;; *) return 1 ;; esac
            ;;
        *)
            ui_choose "This Mac can run the game in two ways.

$mach9

The other way is Wine 11.0. It needs Rosetta 2 from Apple. Only the launcher was tested with it on a Mac, not the game." "$get" 'Wine 11.0'
            case $? in 0) agreed="$consent"; use_mach9 ;; 1) ;; *) return 1 ;; esac
            ;;
    esac
}

offer_wine() { # REASON
    local yes="$agreed"
    agreed=''
    if [ -z "$yes" ] && ! ui_ask "$1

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
    arm_mac || return 0
    arch -x86_64 /usr/bin/true 2>/dev/null && return 0
    ui_error 'This Mac needs Rosetta 2, which Apple provides for running Intel programs.

Open Terminal, run this command and accept Apple'"'"'s licence, then open Free Realms Revival again:

softwareupdate --install-rosetta'"$(! mach9_runs_here || printf '\n\nOr choose Mach9, which does not need it:\n\n"%s" --choose-wine' "$0")"
    return 1
}

# --- characters --------------------------------------------------------------------------------
there() { [ -e "$1" ] || [ -L "$1" ]; } # also a link to a disk that is not connected

game_user() { # PREFIX: prints the folder of the Windows user who has the game's data
    local user
    for user in "$1/drive_c/users/$(id -un)" "$1/drive_c/users/"*; do
        if there "$user/AppData/Local/FreeRealmsExpanded"; then
            printf '%s\n' "$user"
            return 0
        fi
    done
    return 1
}

game_running() { pgrep -U "$(id -u)" -f '(osfr-(launcher|gateway|login|account)|FreeRealms)\.exe' >/dev/null; }

# outside_link FOLDER: prints the first link in it that a copy of FOLDER would share with FOLDER, or that
# cannot be followed. FOLDER itself may be a link: what it leads to is copied.
outside_link() {
    local root link target place
    root="$(cd -P "$1" 2>/dev/null && pwd)" || return 1
    while IFS= read -r -d '' link; do
        target="$(readlink "$link")"
        case "$target" in
            /*) place='' ;;
            *)
                place="$(cd -P "$(dirname "$link")/$target" 2>/dev/null && pwd)" ||
                    place="$(cd -P "$(dirname "$link")/$(dirname "$target")" 2>/dev/null && pwd)"
                ;;
        esac
        case "$place/" in "$root"/*) continue ;; esac
        printf '%s\n' "$link"
        return 0
    done < <(find "$root" -type l -print0)
    return 1
}

# shellcheck disable=SC2317,SC2329 # called through copy_game
copy_folder() { # FROM TO; -c shares the disk space with the original, where the disk can do that
    rm -rf "${2:?}"
    cp -RHpc "$1" "$2" 2>>"$LOG" && return 0
    rm -rf "${2:?}"
    cp -RHp "$1" "$2" 2>>"$LOG"
}

# copy_game FROM TO, both the folder of a Windows user. Roaming holds the settings and login keys; Local
# the realm with the characters and the downloaded game. Local gets its name last, so where it is there,
# the copy is complete. A Roaming that is there already stays: it is the player's, or from a copy that was
# cut off. Fails with 1: nothing was kept; 2: the same, because the game was started; 3: Roaming was kept.
# shellcheck disable=SC2317,SC2329 # called through ui_busy
copy_game() {
    local part to status=0 placed='' roaming="$2/AppData/Roaming/FreeRealmsExpanded"
    rm -rf "$roaming.copying" "$2/AppData/Local/FreeRealmsExpanded.copying" # from a copy that was cut off
    for part in Roaming Local; do
        to="$2/AppData/$part/FreeRealmsExpanded"
        [ -d "$1/AppData/$part/FreeRealmsExpanded" ] || continue
        ! there "$to" || continue
        { mkdir -p "$2/AppData/$part" 2>>"$LOG" && copy_folder "$1/AppData/$part/FreeRealmsExpanded" "$to.copying"; } || status=1
    done
    if game_running; then # it may have been writing while we copied
        log 'the game was started during the copy'
        status=2
    fi
    for part in Roaming Local; do
        to="$2/AppData/$part/FreeRealmsExpanded"
        [ "$status" -eq 0 ] && [ -d "$to.copying" ] || continue
        if ! there "$to" && mv "$to.copying" "$to" 2>>"$LOG"; then
            placed="$placed $part"
        else
            status=1
        fi
    done
    if [ "$status" -ne 0 ] && [ -n "$placed" ]; then # Roaming, and it is our own copy: take it back
        mv "$roaming" "$roaming.copying" 2>>"$LOG" || status=3
    fi
    rm -rf "$roaming.copying" "$2/AppData/Local/FreeRealmsExpanded.copying"
    return "$status"
}

# Offer to copy the game's data from the other Wine's folder, as long as this one has none.
# Fails when the player wants to stop here.
bring_characters() {
    local other="$mach9_data/prefix" from to link part what why
    [ "$which" = rosetta ] || other="$base/prefix"
    from="$(game_user "$other")" || return 0
    ! game_user "$PREFIX" >/dev/null || return 0
    to="$PREFIX/drive_c/users/$(id -un)"
    if [ ! -d "$to/AppData" ]; then
        log "no Windows user folder at $to"
        return 0
    fi
    if [ ! -d "$from/AppData/Local/FreeRealmsExpanded" ]; then
        ui_ask "Your characters cannot be copied now: the game's data in your other Free Realms folder is a link to a place that is not there. Is a disk not connected?

$from/AppData/Local/FreeRealmsExpanded" 'Start without them' 'Quit'
        return
    fi
    for part in Local Roaming; do
        link="$(outside_link "$from/AppData/$part/FreeRealmsExpanded")" || continue
        ui_ask "Your characters cannot be copied. The game's data in your other Free Realms folder has a link that leads out of it. With a copy of that link, both folders would use and change the same files. Nothing was copied or changed.

The link: $link" 'Start without them' 'Quit'
        return
    done
    what='Copy your characters, settings, login keys and the downloaded game from your other Free Realms folder to this one?'
    if there "$to/AppData/Roaming/FreeRealmsExpanded"; then
        what='Copy your characters and the downloaded game from your other Free Realms folder to this one? This folder already has settings and login keys, and those stay.'
    fi
    ui_ask "$what

The other folder stays as it is. After that the two are separate: what you do in one does not show in the other.

This is asked only until you have started the game in this folder." 'Copy' 'Start without them' || return 0
    while game_running; do
        ui_ask 'Free Realms is running. Close the game and its launcher first, then try again.' 'Try again' 'Quit' || return 1
    done
    ui_busy 'Copying your characters and the game…' copy_game "$from" "$to"
    case $? in
        0)
            log "copied the game's data from $from"
            return 0
            ;;
        2) why='The copy was stopped because the game was started meanwhile. Nothing was kept of it.' ;;
        3) why='The copy did not work. Your settings and login keys were copied, your characters and the game were not.' ;;
        *) why='The copy did not work, and nothing was kept of it. Is the disk full?' ;;
    esac
    ui_ask "$why Your other folder is unchanged. To try again, quit and open this app again. Details: $LOG" 'Start without them' 'Quit'
}

# --- start -------------------------------------------------------------------------------------
# The lock and the welcome are in the normal folder, whichever Wine is used.
if ! shlock -f "$base/lock" -p $$; then
    ui_info 'Free Realms Revival is already being set up in another window.'
    exit 0
fi
trap 'rm -f "$base/lock"' EXIT

if [ ! -f "$base/welcomed" ]; then
    ui_ask "Welcome to Free Realms Revival, an unofficial fan project. It is not connected with or endorsed by the game's former publishers.

The game and its launcher are Windows programs. This app runs them with Wine, in a folder of their own: Library/Application Support/Free Realms Revival.

The launcher then downloads the game itself, about 4.5 GB.

Please know: this is a preview. The game was played for a short time on one Mac with Apple Silicon and macOS 27. On other Macs it has not been tested and may run badly or not at all.

A new game folder does not show your own folders to the game. But Wine is not a sandbox: a harmful program can still reach your files." 'Set up' 'Cancel' || exit 0
    : >"$base/welcomed"
fi

choose_wine || exit 0
[ ! -f "$LOG" ] || [ "$(wc -c <"$LOG")" -lt 1000000 ] || : >"$LOG"
[ "$which" = mach9 ] || ready_rosetta || exit 1
if ! ready_wine; then
    [ "$which" = rosetta ] || ui_info "You can also use Wine 11.0 with Rosetta 2. To choose again, run this in Terminal:

\"$0\" --choose-wine"
    exit 1
fi
if ! sync_launcher; then
    ui_error "The launcher could not be copied to $LAUNCHER_DIR. Is the disk full? Details: $LOG"
    exit 1
fi
! mach9_runs_here || printf '%s\n' "$which" >"$base/which-wine"
bring_characters || exit 0
if [ "${1:-}" = --setup-only ]; then
    echo "Ready: $DATA"
    exit 0
fi

rm -f "$base/lock"
trap - EXIT # the lock may belong to another window by the time the launcher ends
start_launcher "$@"
status=$?
if [ "$status" -ne 0 ]; then
    ui_error "The launcher stopped with an error ($status). Details: $DATA/launcher.log"
fi
exit "$status"
