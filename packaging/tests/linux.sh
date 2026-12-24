#!/usr/bin/env bash
# End-to-end test of the built Linux packages, for a throwaway Ubuntu machine such as a CI runner.
# Usage: packaging/tests/linux.sh PACKAGE-FOLDER RESULTS-FOLDER
# Needs xvfb, xdotool, imagemagick and zenity. Installs and removes the .deb with sudo.
set -euo pipefail
packages="$(readlink -f "$1")"
mkdir -p "$2"
results="$(readlink -f "$2")"
export LC_ALL=C.UTF-8
unset XDG_DATA_HOME
data="$HOME/.local/share/free-realms-revival"
launcher="$data/prefix/drive_c/FreeRealmsRevival"
[ ! -e "$data" ] || { echo "$data exists; this test needs a clean user" >&2; exit 1; }

screen() { xvfb-run -a -s '-screen 0 1280x1024x24' "$@"; }
say() { printf '\n== %s\n' "$*"; }
# Wine's background server keeps the screen it was started on, and here every start has another one.
stop_wine() { WINEPREFIX="$data/prefix" "$data/wine/bin/wineserver" -k || true; }
show_logs() { tail -n 60 "$data/setup.log" "$data/launcher.log" 2>/dev/null || true; }
trap 'show_logs' ERR

say 'install the .deb'
sudo apt-get install -yq "$packages/free-realms-revival_amd64.deb"
[ "$(command -v free-realms-revival)" = /usr/bin/free-realms-revival ]
desktop-file-validate /usr/share/applications/free-realms-revival.desktop
[ -f /usr/share/icons/hicolor/256x256/apps/free-realms-revival.png ]

say 'no Wine, player says no: nothing is downloaded'
if printf 'y\nn\n' | FRR_UI=terminal free-realms-revival --setup-only >"$results/no-wine.txt"; then false; fi
cat "$results/no-wine.txt"
grep -q 'sudo apt install wine' "$results/no-wine.txt"
[ ! -e "$data/wine" ]
[ ! -e "$data/prefix" ]

say 'every distribution gets its own command'
while IFS='|' read -r text want; do
    printf '%s\n' "$text" | tr ',' '\n' >"$results/os-release"
    answer="$(printf 'n\n' | FRR_OS_RELEASE="$results/os-release" FRR_UI=terminal free-realms-revival --setup-only || true)"
    grep -qF "$want" <<<"$answer"
    echo "$text: $want"
done <<'LIST'
ID=debian|wine32:i386
ID=linuxmint,ID_LIKE="ubuntu debian"|wine32:i386
ID=fedora|sudo dnf install wine
ID=manjaro,ID_LIKE=arch|sudo pacman -S wine
ID="opensuse-tumbleweed",ID_LIKE="opensuse suse"|sudo zypper install wine
ID=slackware|wikis/Download
LIST
rm "$results/os-release"

say 'graphical first start with zenity: press the buttons, get the private Wine and the launcher'
rm -rf "$data"
cat >"$results/click.sh" <<'CLICK'
#!/usr/bin/env bash
# Each question has its "yes" button as default: Return presses it.
free-realms-revival &
job=$!
for name in welcome wine; do
    for _ in $(seq 60); do
        window="$(xdotool search --onlyvisible --name '^Free Realms Revival$' 2>/dev/null | head -n 1)"
        [ -z "$window" ] || break
        sleep 1
    done
    sleep 2
    import -window root "$1/dialog-$name.png"
    xdotool windowfocus "$window" key Return
    sleep 3
done
sleep 3
import -window root "$1/dialog-progress.png"
for _ in $(seq 240); do
    xdotool search --onlyvisible --name 'Free Realms .* - Launcher' >/dev/null 2>&1 && break
    sleep 1
done
sleep 25
import -window root "$1/launcher-live.png"
xdotool search --name 'Free Realms .* - Launcher' >"$1/window.txt"
xdotool search --name 'Free Realms .* - Launcher' windowclose 2>/dev/null
sleep 5
kill "$job" 2>/dev/null
exit 0
CLICK
chmod +x "$results/click.sh"
WINEDEBUG=+winhttp timeout 600 xvfb-run -a -s '-screen 0 1280x1024x24' "$results/click.sh" "$results"
rm "$results/click.sh"
[ -s "$results/window.txt" ] || { echo 'the launcher window did not open' >&2; show_logs; exit 1; }
[ -x "$data/wine/bin/wine" ]
cmp "$launcher/osfr-launcher.exe" /usr/lib/free-realms-revival/osfr-launcher.exe
# The Windows folder is closed: no Z: drive, no links to the player's own folders.
[ -d "$data/prefix/drive_c/users/$(id -un)/Documents" ]
[ ! -L "$data/prefix/dosdevices/z:" ]
[ -z "$(find "$data/prefix/drive_c/users" -type l -lname '/*')" ]
cp "$data/launcher.log" "$results/winhttp.log"
# HTTPS through WinHTTP: the launcher asks GitHub for news and updates when it starts. Any answer
# proves the connection: it is 404 while the repository is private or has no release.
grep -a -m 3 'WinHttpConnect.*api.github.com' "$data/launcher.log"
grep -a -m 3 -o 'HTTP/1.1 [2-4][0-9][0-9] [A-Za-z ]*' "$data/launcher.log"
stop_wine

say 'the launcher draws its own screenshot'
rm -f "$results/launcher.png"
screen timeout 180 free-realms-revival --screenshot 'C:\launcher.png'
cp "$data/prefix/drive_c/launcher.png" "$results/"
file "$results/launcher.png" | tee /dev/stderr | grep -q 'PNG image data'

say 'a login key can be made, and only its owner can read it'
key="$(umask 077; WINEPREFIX="$data/prefix" WINEDEBUG=-all "$data/wine/bin/wine" "$launcher/osfr-launcher.exe" --new-key packaging-test | tr -d '\r')"
[[ "$key" =~ ^[0-9a-f]{64}$ ]]
file="$(find "$data/prefix/drive_c/users" -name key.ed25519)"
stat -c '%a %n' "$(dirname "$file")" "$file"
[ "$(stat -c %a "$file")" = 700 ] # Wine maps "full access" to rwx
[ "$(stat -c %a "$(dirname "$file")")" = 700 ]
stop_wine

say 'AppImage: same data, own menu entry, a path with difficult characters'
folder="$HOME/My \$Games \"fun\""
mkdir -p "$folder"
cp "$packages/FreeRealmsRevival-x86_64.AppImage" "$folder/"
sum="$(sha256sum <"$launcher/osfr-launcher.exe")"
export APPIMAGE_EXTRACT_AND_RUN=1
"$folder/FreeRealmsRevival-x86_64.AppImage" --setup-only
[ "$(sha256sum <"$launcher/osfr-launcher.exe")" = "$sum" ]
entry="$HOME/.local/share/applications/free-realms-revival.desktop"
desktop-file-validate "$entry"
grep '^Exec=' "$entry"
python3 - "$entry" "$folder/FreeRealmsRevival-x86_64.AppImage" <<'PY'
import sys
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib
info = Gio.DesktopAppInfo.new_from_filename(sys.argv[1])
assert info, "the desktop does not accept the menu entry"
line = info.get_commandline()
assert GLib.shell_parse_argv(line)[1] == [sys.argv[2]], line
PY
rm -f "$results/appimage.png"
screen timeout 180 "$folder/FreeRealmsRevival-x86_64.AppImage" --settings-page --screenshot 'C:\appimage.png'
cp "$data/prefix/drive_c/appimage.png" "$results/"
[ -s "$results/appimage.png" ]
"$folder/FreeRealmsRevival-x86_64.AppImage" --remove-menu-entry
[ ! -e "$entry" ]

stop_wine

say 'DirectX option (Microsoft download, checked by winetricks): reported, not required'
sudo apt-get install -yq cabextract >/dev/null
if screen timeout 400 env FRR_UI=terminal free-realms-revival --directx; then
    echo 'directx: installed' | tee "$results/directx.txt"
    ls -l "$data/prefix/drive_c/windows/syswow64/d3dx9_31.dll"
else
    echo 'directx: FAILED' | tee "$results/directx.txt"
    tail -n 30 "$data/setup.log"
fi

say 'remove the .deb: the player keeps the data'
sudo apt-get remove -yq free-realms-revival >/dev/null
[ ! -e /usr/lib/free-realms-revival ]
[ -f "$launcher/osfr-launcher.exe" ]
cp "$data/setup.log" "$results/"
echo 'All Linux checks passed.'
