#!/bin/bash
# Test of the built .dmg, for a throwaway Mac such as a CI runner.
# Usage: packaging/tests/macos.sh PACKAGE-FOLDER RESULTS-FOLDER
# WITH_WINE=1 also downloads Wine and opens the launcher: Mach9 on Apple Silicon with macOS 27, else Wine 11.0.
set -euo pipefail
image="$1/FreeRealmsRevival.dmg"
mkdir -p "$2"
results="$(cd "$2" && pwd)"
mount="$(mktemp -d)"
apps="$(mktemp -d)/My Applications"
mkdir "$apps"
base="$HOME/Library/Application Support/Free Realms Revival"
data="$base"
wine="$data/wine/Contents/Resources/wine/bin/wine"
mach9=''
major="$(sw_vers -productVersion)"
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] && [ "${major%%.*}" -ge 27 ]; then
    mach9=1
    data="$base arm64"
    wine="$data/wine/bin/wine"
fi
say() { printf '\n== %s\n' "$*"; }

say 'the image mounts and holds what it should'
hdiutil verify "$image"
hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$image"
trap 'hdiutil detach "$mount" -force >/dev/null || true' EXIT
ls -l "$mount"
[ "$(readlink "$mount/Applications")" = /Applications ]
[ -f "$mount/Read me first.txt" ]

say 'copied out like a player would: well formed and sealed'
cp -R "$mount/Free Realms Revival.app" "$apps/"
app="$apps/Free Realms Revival.app"
main="$app/Contents/MacOS/free-realms-revival"
plutil -lint "$app/Contents/Info.plist"
[ "$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist")" = free-realms-revival ]
[ -x "$main" ]
[ -s "$app/Contents/Resources/icon.icns" ]
codesign --verify --strict --deep --verbose=2 "$app"
codesign -dv "$app" 2>&1 | tee "$results/codesign.txt"
grep -q 'Signature=adhoc' "$results/codesign.txt"

say 'Gatekeeper as for a downloaded app (it must refuse: there is no Apple developer account)'
xattr -w com.apple.quarantine '0083;00000000;Safari;' "$app"
if spctl --assess --type execute -vv "$app" >"$results/gatekeeper.txt" 2>&1; then echo 'accepted?!'; fi
sw_vers | tee -a "$results/gatekeeper.txt"
cat "$results/gatekeeper.txt"
xattr -d com.apple.quarantine "$app"

say 'opened like from the Finder: the first dialog appears, and closing it changes nothing'
open "$app"
for _ in $(seq 20); do
    if pgrep -x osascript >/dev/null; then break; fi
    sleep 1
done
pgrep -x osascript
sleep 3
screencapture -x "$results/dialog.png" || true
pkill -x osascript
sleep 2
[ ! -e "$base/welcomed" ]
[ ! -e "$base/lock" ]

say 'no Wine, player says no: explained, nothing is downloaded'
export FRR_NO_SYSTEM_WINE=1
if [ -n "$mach9" ]; then
    printf 'y\nq\n' | FRR_UI=terminal "$main" --setup-only >"$results/no-wine.txt" 2>&1
    want='[1] Download Mach9'
else
    if printf 'y\nn\n' | FRR_UI=terminal "$main" --setup-only >"$results/no-wine.txt" 2>&1; then echo 'expected a failure' >&2; exit 1; fi
    want='No usable Wine was found'
fi
cat "$results/no-wine.txt"
grep -qF "$want" "$results/no-wine.txt"
for left in wine prefix; do [ ! -e "$data/$left" ]; done
[ ! -e "$base/lock" ]

if [ -n "${WITH_WINE:-}" ]; then
    save_logs() { cp "$data"/*.log "$results/" 2>/dev/null || true; }
    trap 'save_logs; tail -n 40 "$results"/*.log; hdiutil detach "$mount" -force >/dev/null || true' EXIT

    say 'pinned Wine: download, private Windows folder, 32-bit test'
    if [ -n "$mach9" ]; then answer=1; else answer=y; fi
    printf '%s\n' "$answer" | FRR_UI=terminal "$main" --setup-only
    [ -x "$wine" ]
    [ -d "$data/prefix/drive_c/users/$(id -un)/Documents" ]
    [ ! -L "$data/prefix/dosdevices/z:" ]
    [ -z "$(find "$data/prefix/drive_c/users" -type l -lname '/*')" ]
    # A virtual Mac has no OpenGL hardware. Real ones do, so the app itself does not set this.
    WINEDEBUG=-all WINEPREFIX="$data/prefix" "$wine" \
        reg add 'HKCU\Software\Wine\Mac Driver' /v AllowSoftwareRendering /d y /f
    WINEPREFIX="$data/prefix" "$(dirname "$wine")/wineserver" -w

    say 'the launcher draws its own screenshot'
    FRR_UI=terminal "$main" --screenshot 'C:\launcher.png' &
    job=$!
    for _ in $(seq 120); do
        kill -0 "$job" 2>/dev/null || break
        sleep 1
    done
    kill "$job" 2>/dev/null || true
    cp "$data/prefix/drive_c/launcher.png" "$results/"
    file "$results/launcher.png" | tee /dev/stderr | grep -q 'PNG image data'

    say 'opened like from the Finder: the launcher window'
    open "$app"
    sleep 45
    screencapture -x "$results/window.png"
    pgrep -f osfr-launcher.exe
    if pgrep -x osascript; then echo 'the app shows a dialog instead' >&2; exit 1; fi
    WINEPREFIX="$data/prefix" "$(dirname "$wine")/wineserver" -k || true
    sleep 3
    pkill -x osascript || true
fi
echo 'All macOS checks passed.'
