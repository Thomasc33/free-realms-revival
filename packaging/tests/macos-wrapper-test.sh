#!/bin/bash
# Tests of the Mac app's script with stand-ins for Wine, the dialogs and the Mac itself: which Wine is chosen,
# that neither opens the other's Windows folder, copying the characters, and closing a new folder.
# Needs macOS (shlock, clonefile). Touches only a temporary folder. SPDX-License-Identifier: AGPL-3.0-or-later
set -u
repo="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
export FAKE="$work/fake" HOME PATH="$work/bin:$PATH"
unset FRR_UI FRR_WINE WINEDLLOVERRIDES
export FRR_NO_SYSTEM_WINE=1
app="$work/app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$work/bin" "$FAKE"
cp "$repo/packaging/macos/free-realms-revival.sh" "$app/MacOS/free-realms-revival"
cp "$repo/packaging/common/core.sh" "$app/Resources/"
echo 0.6.0 >"$app/Resources/VERSION"
echo 'MZ launcher' >"$app/Resources/osfr-launcher.exe"

stub() { # NAME: the script on standard input
    { echo '#!/bin/bash'; cat; } >"$work/bin/$1"
    chmod +x "$work/bin/$1"
}
stub sysctl <<'S'
cat "$FAKE/arm64"
S
stub sw_vers <<'S'
cat "$FAKE/macos"
S
stub arch <<'S'
[ ! -e "$FAKE/no-rosetta" ]
S
# The game "runs" as often as there are lines in the file.
stub pgrep <<'S'
[ -s "$FAKE/running" ] || exit 1
sed -i '' 1d "$FAKE/running"
S
stub curl <<'S'
while [ $# -gt 1 ]; do [ "$1" != -o ] || out="$2"; shift; done
echo "fetched $1" >>"$FAKE/log"
cp "$FAKE/${1##*/}" "$out"
S
stub file <<'S'
case "${!#}" in *arm*) echo 'Mach-O 64-bit executable arm64' ;; *) echo 'Mach-O 64-bit executable x86_64' ;; esac
S
# Each question takes the next line of the file "answers"; it must be one of its buttons. No line: closed.
stub osascript <<'S'
case "$*" in *'Hide this window'*) exit 0 ;; esac
text=''
while [ $# -gt 0 ]; do if [ "$1" = -e ]; then shift 2; else text="$text|$1"; shift; fi; done
printf 'dialog %s\n' "$text" | tr '\n' ' ' >>"$FAKE/log"
echo >>"$FAKE/log"
case "$text" in *'|OK|'*) echo OK; exit 0 ;; esac
answer="$(head -n 1 "$FAKE/answers")"
sed -i '' 1d "$FAKE/answers"
[ -n "$answer" ] || exit 1
case "$text" in *"|$answer|"*) printf '%s\n' "$answer" ;; *) echo "NO BUTTON $answer" >>"$FAKE/log"; exit 1 ;; esac
S

fake_wine() { # ARCHIVE BIN-FOLDER: an archive with a Wine that makes the links the real one makes
    local top="$work/build/$1"
    mkdir -p "$top/$2"
    cat >"$top/$2/wine" <<'S'
#!/bin/bash
if [ "$1" = --version ]; then echo wine-11.0; exit; fi
echo "wine $0 prefix=$WINEPREFIX overrides=$WINEDLLOVERRIDES run $*" >>"$FAKE/log"
user="$WINEPREFIX/drive_c/users/$(id -un)"
case "$*" in
    'wineboot -i')
        mkdir -p "$WINEPREFIX/dosdevices" "$WINEPREFIX/drive_c/windows/syswow64" "$user/AppData/Roaming/Microsoft/Windows"
        ln -s ../drive_c "$WINEPREFIX/dosdevices/c:"
        ln -s / "$WINEPREFIX/dosdevices/z:"
        ln -s "$HOME/Desktop" "$user/Desktop"
        ln -s "$HOME/My Documents" "$user/Documents"
        ln -s "$HOME/Templates" "$user/AppData/Roaming/Microsoft/Windows/Templates"
        : >"$WINEPREFIX/drive_c/windows/syswow64/cmd.exe"
        : >"$WINEPREFIX/system.reg"
        ;;
    *cmd.exe*) [ -e "$FAKE/no-32bit" ] || printf 'frr-32bit-ok\r\n' ;;
esac
S
    printf '#!/bin/bash\n' >"$top/$2/wineserver"
    chmod +x "$top/$2/wine" "$top/$2/wineserver"
    tar -cJf "$FAKE/$1" -C "$work/build" "$1"
}
fake_wine intel.tar.xz Contents/Resources/wine/bin
fake_wine mach9.tar.xz bin
sha() { shasum -a 256 <"$1" | cut -d ' ' -f 1; }
cat >"$app/Resources/pins.sh" <<EOF
WINE_MACOS_URL=https://example.invalid/intel.tar.xz WINE_MACOS_SHA256=$(sha "$FAKE/intel.tar.xz") WINE_MACOS_MB=185
WINE_MACOS_ARM64_URL=https://example.invalid/mach9.tar.xz WINE_MACOS_ARM64_SHA256=$(sha "$FAKE/mach9.tar.xz") WINE_MACOS_ARM64_MB=115
EOF

check() { # NAME COMMAND...
    local name="$1"
    shift
    if "$@"; then echo "ok    $name"; else echo "FAIL  $name"; failures=$((failures + 1)); sed 's/^/      /' "$FAKE/log"; fi
}
not() { ! "$@"; }
said() { grep -qF -- "$1" "$FAKE/log"; }
mac() { # NAME ARM64 MACOS: a new Mac with a new player
    printf '\n== %s\n' "$1"
    rm -f "$FAKE/no-rosetta" "$FAKE/running" "$FAKE/no-32bit"
    echo "$2" >"$FAKE/arm64"
    echo "$3" >"$FAKE/macos"
    HOME="$work/homes/$1"
    base="$HOME/Library/Application Support/Free Realms Revival"
    arm="$base arm64"
    mkdir -p "$HOME/Desktop" "$HOME/My Documents"
    echo mine >"$HOME/My Documents/letter"
}
start() { # ANSWERS [ARGUMENTS]: one start of the app; answers are separated by /
    tr '/' '\n' <<<"$1" >"$FAKE/answers"
    shift
    : >"$FAKE/log"
    /bin/bash "$app/MacOS/free-realms-revival" "$@"
    result=$?
}
user_in() { printf '%s/prefix/drive_c/users/%s' "$1" "$(id -un)"; }
player_data() { # FOLDER: what the launcher and a realm leave there
    mkdir -p "$(user_in "$1")/AppData/Local/FreeRealmsExpanded/server/state" "$(user_in "$1")/AppData/Roaming/FreeRealmsExpanded"
    echo hero >"$(user_in "$1")/AppData/Local/FreeRealmsExpanded/server/state/characters"
    echo key >"$(user_in "$1")/AppData/Roaming/FreeRealmsExpanded/key"
}
is_closed() { # FOLDER
    [ ! -L "$1/prefix/dosdevices/z:" ] && [ -L "$1/prefix/dosdevices/c:" ] &&
        [ -z "$(find "$1/prefix/drive_c/users" -type l)" ] && [ -d "$(user_in "$1")/Documents" ] &&
        [ "$(cat "$HOME/My Documents/letter")" = mine ]
}

mac 'Apple Silicon, macOS 27, new player' 1 27.3
: >"$FAKE/no-rosetta" # Mach9 must not ask for it
start 'Set up/Quit'
check 'Mach9 is the default' said '|Quit|Wine 11.0|Download Mach9|'
check '  quitting downloads nothing' not said fetched
check '  and remembers nothing' test ! -e "$base/which-wine"
: >"$FAKE/no-32bit"
start 'Download Mach9'
check 'a Mach9 that does not work is not remembered' test "$result" -ne 0 -a ! -e "$base/which-wine"
check '  and leaves no half-made folder' test ! -e "$arm/prefix"
rm "$FAKE/no-32bit"
start 'Use Mach9'
check 'Mach9 starts the launcher in its own folder' said "prefix=$arm/prefix overrides=winemenubuilder.exe=d;d3dx9_31=n,b run C:\\FreeRealmsRevival\\osfr-launcher.exe"
check '  the normal folder gets no Windows folder' test ! -e "$base/prefix"
check '  it is remembered' test "$(cat "$base/which-wine")" = mach9
check '  the new folder is closed' is_closed "$arm"
ln -s / "$arm/prefix/dosdevices/z:"
start ''
check 'the next start asks nothing' not said dialog
check '  and closes the folder again' is_closed "$arm"
player_data "$arm"
rm "$FAKE/no-rosetta"
start 'Wine 11.0/Download Wine/Copy' --choose-wine
check 'changing to Wine 11.0 brings the characters along' grep -q hero "$(user_in "$base")/AppData/Local/FreeRealmsExpanded/server/state/characters"
check '  Mach9 did not run' not said "wine $arm/"

mac 'Apple Silicon, macOS 27, with an older game folder' 1 27.0
mkdir -p "$base/prefix/dosdevices" "$base/prefix/drive_c/windows/syswow64" "$(user_in "$base")/AppData"
ln -s / "$base/prefix/dosdevices/z:"
ln -s "$HOME/My Documents" "$(user_in "$base")/Documents"
: >"$base/prefix/system.reg"
: >"$base/prefix/drive_c/windows/syswow64/cmd.exe"
: >"$base/welcomed"
player_data "$base"
mkdir -p "$work/arm"
cp "$work/build/mach9.tar.xz/bin/wine" "$work/arm/wine"
before="$(cd "$base/prefix" && find . | sort)"
export FRR_WINE="$work/arm/wine"
start 'Keep as it is/Download Wine'
unset FRR_WINE
check 'keeping it is the default' said '|Quit|Download Mach9|Keep as it is|'
check '  an ARM Wine does not open it' not said "wine $work/arm/wine"
check '  Wine 11.0 does' said "wine $base/wine/"
check '  an older folder is not closed' test -L "$base/prefix/dosdevices/z:" -a -L "$(user_in "$base")/Documents"
start ''
check '  asked only once' not said dialog
printf 'x\nx\n' >"$FAKE/running"
start 'Download Mach9/Copy/Try again/Quit' --choose-wine
check 'no copy while the game runs' test ! -e "$(user_in "$arm")/AppData/Local/FreeRealmsExpanded"
start 'Copy'
check 'the characters are copied' cmp "$(user_in "$base")/AppData/Local/FreeRealmsExpanded/server/state/characters" "$(user_in "$arm")/AppData/Local/FreeRealmsExpanded/server/state/characters"
check '  with the login key' grep -q key "$(user_in "$arm")/AppData/Roaming/FreeRealmsExpanded/key"
check '  no half copy is left' test -z "$(find "$arm" -name '*.copying')"
check '  Wine 11.0 did not run' not said "wine $base/"
after="$(cd "$base/prefix" && find . -not -path './drive_c/FreeRealmsRevival*' -not -name made-by-wine | sort)"
check '  the older folder is unchanged' test "$before" = "$after"
echo changed >"$(user_in "$arm")/AppData/Local/FreeRealmsExpanded/server/state/characters"
start ''
check 'characters that are there are never overwritten' grep -q changed "$(user_in "$arm")/AppData/Local/FreeRealmsExpanded/server/state/characters"
check '  and nothing is asked' not said dialog

mac 'A copy that is cut off or fails' 1 27.0
mkdir -p "$base/prefix/drive_c"
: >"$base/prefix/system.reg"
: >"$base/welcomed"
player_data "$base"
stub mv <<'S'
/bin/mv "$@" || exit
case "$2" in */Roaming/FreeRealmsExpanded) kill -9 $PPID ;; esac
S
start 'Download Mach9/Copy' 2>/dev/null
sleep 2 # shlock keeps the lock of a dead process for about a second
stub mv <<'S'
case "$2" in */Local/FreeRealmsExpanded) exit 1 ;; esac
/bin/mv "$@"
S
local_data="$(user_in "$arm")/AppData/Local/FreeRealmsExpanded" roaming_data="$(user_in "$arm")/AppData/Roaming/FreeRealmsExpanded"
echo 'newer key' >"$roaming_data/key"
start 'Copy/Quit'
check 'a copy that was cut off is offered again' said '|Start without them|Copy|'
check '  what was there stays when it fails again' grep -q newer "$roaming_data/key"
rm -r "$roaming_data"
start 'Copy/Quit'
check 'after a failure nothing is kept, as the message says' test ! -e "$local_data" -a ! -e "$roaming_data"
check '  and it says so' said 'nothing was kept of it'
rm "$work/bin/mv"
start 'Copy'
check '  the next copy is complete' test -e "$local_data/server/state/characters" -a -e "$roaming_data/key"

mac 'Apple Silicon, macOS 26' 1 26.4
start 'Set up/Download Wine'
check 'no choice: Wine 11.0 in the normal folder, closed' is_closed "$base"
check '  Mach9 is not mentioned' not said Mach9
rmdir "$(user_in "$base")/Documents"
start ''
check 'a folder that a cut-off start left missing is put back' test -d "$(user_in "$base")/Documents"
player_data "$base"
mkdir "$HOME/big disk"
mv "$(user_in "$base")/AppData" "$HOME/big disk/"
ln -s "$HOME/big disk/AppData" "$(user_in "$base")/AppData"
start ''
check 'an AppData that the player moved with a link stays' test -e "$(user_in "$base")/AppData/Local/FreeRealmsExpanded/server/state/characters"
: >"$FAKE/no-rosetta"
start ''
check 'without Rosetta 2 it says how to get it' said 'softwareupdate --install-rosetta'

mac 'Intel, macOS 27' 0 27.0
start 'Set up/Download Wine'
check 'no choice on Intel' not said Mach9
check '  the launcher starts' said 'run C:\FreeRealmsRevival\osfr-launcher.exe'

mac 'Two Wines' 0 27.0
mkdir -p "$work/first" "$work/second"
cp "$work/build/intel.tar.xz/Contents/Resources/wine/bin/wine" "$work/first/wine"
cp "$work/first/wine" "$work/second/wine"
export FRR_WINE="$work/first/wine"
start 'Set up'
check 'a Wine of the player makes the folder' test "$(cat "$base/prefix/made-by-wine")" = "$FRR_WINE"
export FRR_WINE="$work/second/wine"
start ''
check '  another one does not open it, and no download is offered' not said "wine $work/second/wine"
check '  and the player is told which one made it' said "was not found or does not work now: $work/first/wine"
rm "$base/prefix/made-by-wine"
start ''
check '  also in a folder from before that was written down' not said "wine $work/second/wine"
export FRR_WINE="$work/first/wine"
start ''
check '  the first one still does' said 'run C:\FreeRealmsRevival\osfr-launcher.exe'
unset FRR_WINE

[ "$failures" -eq 0 ] || { echo "$failures failed"; exit 1; }
