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
copy="$data/launcher/osfr-launcher"
[ ! -e "$data" ] || { echo "$data exists; this test needs a clean user" >&2; exit 1; }
say() { printf '\n== %s\n' "$*"; }
sealed() { codesign --verify --strict --deep --verbose=2 "$app"; }

say 'the image mounts and holds what it should'
hdiutil verify "$image"
hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$image"
trap 'cat "$data/start.log" 2>/dev/null || true; hdiutil detach "$mount" -force >/dev/null || true' EXIT
ls -l "$mount"
[ "$(readlink "$mount/Applications")" = /Applications ]
[ -f "$mount/Read me first.txt" ]

say 'copied out like a player would: well formed and sealed, for both kinds of Mac'
cp -R "$mount/Free Realms Revival.app" "$apps/"
app="$apps/Free Realms Revival.app"
main="$app/Contents/MacOS/free-realms-revival"
plutil -lint "$app/Contents/Info.plist"
[ "$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist")" = free-realms-revival ]
[ -x "$main" ]
[ -s "$app/Contents/Resources/icon.icns" ]
cmp "$app/Contents/Resources/THIRD-PARTY-LICENSES.txt" packaging/licenses/THIRD-PARTY-LICENSES-launcher.txt
lipo "$app/Contents/Resources/osfr-launcher" -verify_arch arm64 x86_64
sealed
codesign -dv "$app" 2>&1 | tee "$results/codesign.txt"
grep -q 'Signature=adhoc' "$results/codesign.txt"

say 'Gatekeeper as for a downloaded app (it must refuse: there is no Apple developer account)'
xattr -w com.apple.quarantine '0083;00000000;Safari;' "$app"
if spctl --assess --type execute -vv "$app" >"$results/gatekeeper.txt" 2>&1; then echo 'accepted?!'; fi
sw_vers | tee -a "$results/gatekeeper.txt"
cat "$results/gatekeeper.txt"
xattr -d com.apple.quarantine "$app"

say 'an app that the player cannot write to starts; its copy of the launcher makes a login key only the player can read'
chmod -R a-w "$app"
key="$("$main" --new-key packaging-test)"
[[ "$key" =~ ^[0-9a-f]{64}$ ]]
file="$HOME/Library/Application Support/FreeRealmsExpanded/profiles/packaging-test/key.ed25519"
[ "$(stat -f %Lp "$file")" = 600 ]
[ "$("$copy" --version)" = "$(cat "$app/Contents/Resources/VERSION")" ]

say 'opened like from the Finder: the launcher window'
open "$app"
sleep 20
screencapture -x "$results/window.png" || true
pgrep -f "$copy"
if pgrep -x osascript; then echo 'the app shows a dialog instead' >&2; exit 1; fi
pkill -f "$copy"

say 'the app is as it was'
sealed
chmod -R u+w "$app"
echo 'All macOS checks passed.'
