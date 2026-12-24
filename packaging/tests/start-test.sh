#!/bin/bash
# Tests of the start scripts with a stand-in launcher and a throwaway home. Runs on Linux and macOS (bash 3.2).
set -u
repo="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(cd "$(mktemp -d)" && pwd -P)"
trap 'chmod -R u+w "$work"; rm -rf "$work"' EXIT
unset XDG_DATA_HOME APPIMAGE DISPLAY WAYLAND_DISPLAY
failures=0

check() { # NAME COMMAND...
    local name="$1"
    shift
    if "$@"; then echo "ok    $kind: $name"; else echo "FAIL  $kind: $name"; failures=$((failures + 1)); fi
}
launcher() { # FILE VERSION NAME: says its version, else writes down who was started with what
    # shellcheck disable=SC2016 # for the stand-in
    printf '#!/bin/sh\n[ "$1" != --version ] || { echo %s; exit; }\necho "%s $*" >"$HOME/started"\n' "$2" "$3" >"$1"
}
package() { # VERSION NAME
    chmod -R u+w "$package"
    printf '%s\n' "$1" >"$package/VERSION"
    launcher "$package/osfr-launcher" "$1" "$2"
    chmod -R a-w "$package" # like /Applications or /usr/lib for a player who is no administrator
}
start() { rm -f "$HOME/started"; "$script" "$@" >"$work/said" 2>&1; }
expect() { # NAME WHO: after a start, the launcher that runs is WHO
    start --one 'two words'
    check "$1" [ "$(cat "$HOME/started" 2>/dev/null)" = "$2 --one two words" ]
}

for kind in macos linux; do
    export HOME="$work/$kind home's \$folder"
    mkdir -p "$HOME"
    if [ "$kind" = macos ]; then
        package="$work/Free Realms Revival.app/Contents/Resources"
        script="${package%Resources}MacOS/free-realms-revival"
        data="$HOME/Library/Application Support/Free Realms Revival"
        mkdir -p "$package" "${script%/*}" "$work/bin"
        printf '#!/bin/sh\nexit 1\n' >"$work/bin/osascript" # no dialogs here: the text goes to the terminal
        chmod +x "$work/bin/osascript"
        export PATH="$work/bin:$PATH"
    else
        package="$work/lib"
        script="$package/free-realms-revival.sh"
        data="$HOME/.local/share/free-realms-revival"
        mkdir -p "$package"
        cp "$repo/packaging/linux/free-realms-revival.desktop" "$package/"
        cp "$repo/packaging/icon/icon-256.png" "$package/icon.png"
    fi
    cp "$repo/packaging/$kind/free-realms-revival.sh" "$script"
    cp "$repo/packaging/common/start.sh" "$package/"
    copy="$data/launcher/osfr-launcher"

    # What the package before this one left: its Windows folder with the player's characters.
    old="$data/prefix/drive_c/users/me/AppData/Local/FreeRealmsExpanded/server/state"
    mkdir -p "$old" "$data/prefix/drive_c/FreeRealmsRevival"
    echo character >"$old/world.db"
    echo MZ >"$data/prefix/drive_c/FreeRealmsRevival/osfr-launcher.exe"
    before="$(cd "$data/prefix" && find . -type f -exec cksum {} +)"

    package 0.6.0 six
    expect 'the first start runs a copy of the packaged launcher, with the arguments as they were' six
    check 'which is for this player only' [ "$(find "$copy" -perm 700)" = "$copy" ]
    package 0.10.0 ten
    expect 'a newer package replaces it' ten
    package 0.9.0 nine
    expect 'an older package does not' ten
    launcher "$copy" 0.10.0 damaged
    package 0.10.0 ten
    expect 'a copy of the same version with other content is replaced' ten
    chmod 000 "$data/start.log"
    expect 'a log that cannot be written stops nobody' ten
    chmod 600 "$data/start.log"
    launcher "$copy" 0.12.0 twelve
    package 0.11.0 eleven
    expect 'a launcher that updated itself further stays' twelve

    mkdir "$copy.osfr-update"
    mv "$copy" "$copy.osfr-update/previous-for-abc.exe"
    expect 'a self-update that was cut off is undone' twelve
    echo stuck >"$copy.osfr-update/previous-for-abc.exe"
    package 0.13.0 thirteen
    expect 'a newer package replaces a launcher that updated itself' thirteen
    check 'and its backup, which would stop the next self-update' [ ! -e "$copy.osfr-update/previous-for-abc.exe" ]
    echo 'for another processor' >"$copy"
    expect 'a copy that does not run is replaced' thirteen

    package 0.14.0 fourteen
    chmod u+w "$package/osfr-launcher"
    echo 'needs a library that is not there' >"$package/osfr-launcher"
    expect 'a packaged launcher that does not run here leaves the one before' thirteen
    check 'and nothing half-made' [ "$(ls "$data/launcher")" = "osfr-launcher
osfr-launcher.osfr-update" ]
    rm "$copy"
    start && echo 'it said that all is well' >"$work/said"
    check 'without one the player is told what the system may lack' grep -Eq 'does not run on this computer.*(glibc 2\.35|macOS 12)' "$work/said"
    package 0.14.0 fourteen
    chmod u-w "$data/launcher"
    start && echo 'it said that all is well' >"$work/said"
    check 'and about the disk when the copy cannot be written' grep -q 'disk may be full' "$work/said"
    chmod u+w "$data/launcher"
    check 'the folder of the package before is as it was' [ "$(cd "$data/prefix" && find . -type f -exec cksum {} +)" = "$before" ]
done

package 1.0.0 one
printf '#!/bin/sh\nsleep 98765\necho 9.9.9\n' >"$copy"
chmod 700 "$copy"
SECONDS=0
expect 'a copy that never answers is given up and replaced' one
check "after about 10 seconds ($SECONDS)" [ "$SECONDS" -ge 9 -a "$SECONDS" -le 25 ]
if pgrep -f 'sleep 98765' >/dev/null; then echo left >"$work/left"; fi
check 'and leaves no process behind' [ ! -e "$work/left" ]
export APPIMAGE="$HOME/My \$Games \"fun\"/F 100%.AppImage"
expect 'an AppImage starts' one
entry="$HOME/.local/share/applications/free-realms-revival.desktop"
# shellcheck disable=SC2016
check 'and has a menu entry that starts it' grep -qF 'My \\$Games \\"fun\\"/F 100%%.AppImage"' "$entry"
start --remove-menu-entry
check 'which can be removed' [ ! -e "$entry" ]

[ "$failures" -eq 0 ] || { echo "$failures failed"; exit 1; }
