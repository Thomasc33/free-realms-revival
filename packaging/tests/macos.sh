#!/bin/bash
# Test of the built .dmg, for a throwaway Mac such as a CI runner.
# Usage: packaging/tests/macos.sh PACKAGE-FOLDER RESULTS-FOLDER
set -euo pipefail
image="$1/FreeRealmsRevival.dmg"
mkdir -p "$2"
results="$(cd "$2" && pwd)"
mount="$(mktemp -d)"
apps="$(mktemp -d)/My Applications"
mkdir "$apps"
data="$HOME/Library/Application Support/Free Realms Revival"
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
[ ! -e "$data/welcomed" ]
[ ! -e "$data/lock" ]

say 'no Wine, player says no: explained, nothing is downloaded'
export FRR_NO_SYSTEM_WINE=1
if printf 'y\nn\n' | FRR_UI=terminal "$main" --setup-only >"$results/no-wine.txt" 2>&1; then echo 'expected a failure' >&2; exit 1; fi
cat "$results/no-wine.txt"
grep -q 'No usable Wine was found' "$results/no-wine.txt"
for left in wine prefix lock; do [ ! -e "$data/$left" ]; done

if [ -n "${WITH_WINE:-}" ]; then
    say 'pinned Wine: download, prefix, launcher. Reported, not required'
    if printf 'y\n' | FRR_UI=terminal "$main" --setup-only; then
        echo 'setup: worked' | tee "$results/wine.txt"
        # A virtual Mac has no OpenGL hardware. Real ones do, so the app itself does not set this.
        WINEDEBUG=-all WINEPREFIX="$data/prefix" "$data/wine/Contents/Resources/wine/bin/wine" \
            reg add 'HKCU\Software\Wine\Mac Driver' /v AllowSoftwareRendering /d y /f
        "$main" --screenshot "Z:${results//\//\\}\\launcher.png" &
        job=$!
        for _ in $(seq 90); do
            kill -0 "$job" 2>/dev/null || break
            sleep 1
        done
        screencapture -x "$results/screen.png" || true
        kill "$job" 2>/dev/null || true
        if [ -s "$results/launcher.png" ]; then echo 'launcher screenshot: worked'; else echo 'launcher screenshot: FAILED'; fi | tee -a "$results/wine.txt"
    else
        echo 'setup: FAILED' | tee "$results/wine.txt"
    fi
    cp "$data/setup.log" "$results/" || true
    cp "$data/launcher.log" "$results/" 2>/dev/null || true
    tail -n 40 "$results"/*.log || true
fi
echo 'All macOS checks passed.'
