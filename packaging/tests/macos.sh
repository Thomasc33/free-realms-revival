#!/bin/bash
# Test of the built .dmg, for a throwaway Mac such as a CI runner.
# Usage: packaging/tests/macos.sh PACKAGE-FOLDER RESULTS-FOLDER
# WITH_WINE=1 also downloads Wine and opens the launcher. FRR_ARM64_WINE=1 tests the way without Rosetta 2 (macOS 27).
set -euo pipefail
image="$1/FreeRealmsRevival.dmg"
mkdir -p "$2"
results="$(cd "$2" && pwd)"
mount="$(mktemp -d)"
apps="$(mktemp -d)/My Applications"
mkdir "$apps"
data="$HOME/Library/Application Support/Free Realms Revival${FRR_ARM64_WINE:+ arm64}"
open_app() { if [ -n "${FRR_ARM64_WINE:-}" ]; then open --env FRR_ARM64_WINE=1 "$app"; else open "$app"; fi; }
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
open_app
for _ in $(seq 20); do
    if pgrep -x osascript >/dev/null; then break; fi
    sleep 1
done
pgrep -x osascript
sleep 3
screencapture -x "$results/dialog.png" || true
pkill -x osascript
sleep 2
[ ! -e "$data/welcomed" ]
[ ! -e "$data/lock" ]

say 'no Wine, player says no: explained, nothing is downloaded'
export FRR_NO_SYSTEM_WINE=1
if printf 'y\nn\n' | FRR_UI=terminal "$main" --setup-only >"$results/no-wine.txt" 2>&1; then echo 'expected a failure' >&2; exit 1; fi
cat "$results/no-wine.txt"
grep -q 'No usable Wine was found' "$results/no-wine.txt"
for left in wine prefix lock; do [ ! -e "$data/$left" ]; done

if [ -n "${WITH_WINE:-}" ]; then
    wine="$data/wine/Contents/Resources/wine/bin/wine"
    [ -z "${FRR_ARM64_WINE:-}" ] || wine="$data/wine/bin/wine"
    save_logs() { cp "$data"/*.log "$results/" 2>/dev/null || true; }
    trap 'save_logs; tail -n 40 "$results"/*.log; hdiutil detach "$mount" -force >/dev/null || true' EXIT

    say 'pinned Wine: download, private Windows folder, 32-bit test'
    printf 'y\n' | FRR_UI=terminal "$main" --setup-only
    # A virtual Mac has no OpenGL hardware. Real ones do, so the app itself does not set this.
    WINEDEBUG=-all WINEPREFIX="$data/prefix" "$wine" \
        reg add 'HKCU\Software\Wine\Mac Driver' /v AllowSoftwareRendering /d y /f
    WINEPREFIX="$data/prefix" "$(dirname "$wine")/wineserver" -w

    say 'the launcher draws its own screenshot'
    FRR_UI=terminal "$main" --screenshot "Z:${results//\//\\}\\launcher.png" &
    job=$!
    for _ in $(seq 120); do
        kill -0 "$job" 2>/dev/null || break
        sleep 1
    done
    kill "$job" 2>/dev/null || true
    file "$results/launcher.png" | tee /dev/stderr | grep -q 'PNG image data'

    say 'opened like from the Finder: the launcher window'
    open_app
    sleep 45
    screencapture -x "$results/window.png"
    pgrep -f osfr-launcher.exe
    if pgrep -x osascript; then echo 'the app shows a dialog instead' >&2; exit 1; fi
    WINEPREFIX="$data/prefix" "$(dirname "$wine")/wineserver" -k || true
    sleep 3
    pkill -x osascript || true
fi
echo 'All macOS checks passed.'
