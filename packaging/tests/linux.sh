#!/usr/bin/env bash
# End-to-end test of the built Linux packages, for a throwaway Ubuntu machine such as a CI runner, on a PC or on ARM.
# Usage: packaging/tests/linux.sh PACKAGE-FOLDER RESULTS-FOLDER VERSION
# Needs xvfb, xdotool, x11-utils, imagemagick, python3-gi and Mesa. Installs and removes the .deb with sudo. The game is not started.
set -euo pipefail
packages="$(readlink -f "$1")"
mkdir -p "$2"
results="$(readlink -f "$2")"
version="$3"
export LC_ALL=C.UTF-8
unset XDG_DATA_HOME XDG_CONFIG_HOME WAYLAND_DISPLAY
data="$HOME/.local/share/free-realms-revival"
copy="$data/launcher/osfr-launcher"
appimage="FreeRealmsRevival-$(uname -m).AppImage"
[ ! -e "$data" ] || { echo "$data exists; this test needs a clean user" >&2; exit 1; }

say() { printf '\n== %s\n' "$*"; }
show_logs() { tail -n 60 "$data/start.log" "$results"/*.txt 2>/dev/null || true; }
trap 'show_logs' ERR

# opens NAME COMMAND...: the command shows the launcher's window; keep a picture, then close it
cat >"$results/window.sh" <<'WINDOW'
#!/usr/bin/env bash
set -u
picture="$1"
shift
"$@" >"$picture.txt" 2>&1 &
job=$!
for _ in $(seq 60); do
    window="$(xdotool search --onlyvisible --name '^Free Realms Revival$' 2>/dev/null | head -n 1)"
    [ -z "$window" ] || break
    sleep 1
done
sleep 10
import -window root "$picture.png"
# Ubuntu 24.04's xdotool cannot tell the class yet: WM_CLASS = "instance", "class". Asked while the window is still there.
[ -z "$window" ] || xprop -id "$window" -notype WM_CLASS | sed -n 's/^WM_CLASS = .*, "\(.*\)"$/\1/p'
kill "$job" 2>/dev/null
[ -n "$window" ] || { echo 'the launcher window did not open' >&2; cat "$picture.txt" >&2; exit 1; }
WINDOW
chmod +x "$results/window.sh"
opens() {
    local name="$1"
    shift
    timeout 180 xvfb-run -a -s '-screen 0 1280x1024x24 +extension GLX' "$results/window.sh" "$results/$name" "$@" | tee "$results/class.txt"
    grep -qx free-realms-revival "$results/class.txt" # so that the desktop shows our menu entry's icon
    for _ in $(seq 10); do # the AppImage's launcher ends only after its screen is gone
        pgrep -f "$copy" >/dev/null || return 0
        sleep 1
    done
    pgrep -af "$copy" >&2 || return 0
    echo 'the launcher did not close' >&2
    return 1
}

say 'install the .deb'
sudo apt-get install -yq "$packages/free-realms-revival_$(dpkg --print-architecture).deb"
[ "$(command -v free-realms-revival)" = /usr/bin/free-realms-revival ]
desktop-file-validate /usr/share/applications/free-realms-revival.desktop
[ -f /usr/share/icons/hicolor/256x256/apps/free-realms-revival.png ]

say 'the licences of its libraries are there'
dpkg-deb --fsys-tarfile "$packages/free-realms-revival_$(dpkg --print-architecture).deb" |
    tar -xO ./usr/share/doc/free-realms-revival/THIRD-PARTY-LICENSES.txt | cmp - packaging/licenses/THIRD-PARTY-LICENSES-launcher.txt

say 'every library is there, and the launcher makes a login key only the player can read'
if ldd /usr/lib/free-realms-revival/osfr-launcher | grep 'not found'; then exit 1; fi
key="$(free-realms-revival --new-key packaging-test)"
[[ "$key" =~ ^[0-9a-f]{64}$ ]]
[ "$(stat -c %a "$HOME/.config/FreeRealmsExpanded/profiles/packaging-test/key.ed25519")" = 600 ]
[ "$("$copy" --version)" = "$version" ]
cmp "$copy" /usr/lib/free-realms-revival/osfr-launcher

say 'the launcher window, from the .deb'
opens deb free-realms-revival

say 'AppImage: the same launcher, its own menu entry, a path with difficult characters'
folder="$HOME/My \$Games \"fun\""
mkdir -p "$folder"
cp "$packages/$appimage" "$folder/"
chmod +x "$folder/$appimage" # a download loses the mark; players set it by hand too
export APPIMAGE_EXTRACT_AND_RUN=1
rm "$copy"
opens appimage "$folder/$appimage"
[ "$("$copy" --version)" = "$version" ]
entry="$HOME/.local/share/applications/free-realms-revival.desktop"
desktop-file-validate "$entry"
grep '^Exec=' "$entry"
/usr/bin/python3 - "$entry" "$folder/$appimage" <<'PY'
import sys
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib
info = Gio.DesktopAppInfo.new_from_filename(sys.argv[1])
assert info, "the desktop does not accept the menu entry"
line = info.get_commandline()
assert GLib.shell_parse_argv(line)[1] == [sys.argv[2]], line
PY
"$folder/$appimage" --remove-menu-entry
[ ! -e "$entry" ]

say 'remove the .deb: the player keeps the data'
sudo apt-get remove -yq free-realms-revival >/dev/null
[ ! -e /usr/lib/free-realms-revival ]
[ -x "$copy" ]
rm "$results/window.sh"
echo 'All Linux checks passed.'
