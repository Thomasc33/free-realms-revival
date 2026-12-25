#!/bin/bash
# Test of the built .dmg. It writes to the home folder: outside CI, give it an empty one with HOME=/some/empty/folder.
# It ends only the launcher that it opened itself, and never looks for programs by name.
# Usage: packaging/tests/macos.sh PACKAGE-FOLDER RESULTS-FOLDER
set -euo pipefail
image="$1/FreeRealmsRevival.dmg"
mkdir -p "$2"
results="$(cd "$2" && pwd)"
mount="$(mktemp -d)"
folder="$(cd "$(mktemp -d)" && pwd -P)"
apps="$folder/My Applications"
mkdir "$apps"
HOME="$(cd "$HOME" && pwd -P)"
data="$HOME/Library/Application Support/Free Realms Revival"
copy="$data/launcher/osfr-launcher"
[ ! -e "$data" ] || { echo "$data exists; this test needs a clean user" >&2; exit 1; }
say() { printf '\n== %s\n' "$*"; }
pid=''
ours() { [ -n "$pid" ] && [ "$(ps -p "$pid" -o comm=)" = "$copy" ]; } # the number is still that of the launcher opened below
end_launcher() {
    if ours; then kill "$pid"; fi
    for _ in $(seq 20); do ours || return 0; sleep 0.5; done
    echo "the launcher ($pid) did not close" >&2
    return 1
}
clean_up() { # the two temporary folders; never a disk image that is still mounted
    rmdir "$mount" || true
    chmod -R u+w "$folder" && rm -rf "$folder"
}
sealed() { codesign --verify --strict --deep --verbose=2 "$app"; }

say 'the image mounts and holds what it should'
hdiutil verify "$image"
hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$image"
trap 'end_launcher || true; cat "$data/start.log" 2>/dev/null || true; hdiutil detach "$mount" -force >/dev/null || true; clean_up' EXIT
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
kinds=" $(lipo -archs "$app/Contents/Resources/osfr-launcher") "
[[ "$kinds" = *' arm64 '* && "$kinds" = *' x86_64 '* ]]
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
open -n -g --env "HOME=$HOME" "$app"
sleep 20
[ -z "${CI:-}" ] || screencapture -x "$results/window.png" || true # never a picture of somebody's own screen
# macOS knows which process it started for this very app folder (it leaves out /private). The number must stand in that
# app's own entry, or another program's is taken. macOS 27.0 writes it only as "token=[... pid=1532 ...", others "pid = 1532" too.
for _ in $(seq 20); do
    apps_open="$(lsappinfo list)"
    pid="$(awk -v app="${app#/private}\"" '/^ *[0-9]+\) "/ { found = 0 } index($0, app) { found = 1 } found && match($0, /[ []pid ?= ?[0-9]+/) { pid = substr($0, RSTART, RLENGTH); gsub(/[^0-9]/, "", pid); print pid; exit }' <<<"$apps_open")"
    if ours; then break; fi
    sleep 2
done
ours || {
    echo "the app did not become the launcher, it may show a dialog and is not closed: ${pid:-no process}" >&2
    grep -B 3 -A 8 -F "${app#/private}" <<<"$apps_open" >&2 || echo 'macOS lists no such app' >&2
    exit 1
}
end_launcher

say 'the app is as it was'
sealed
chmod -R u+w "$app"
echo 'All macOS checks passed.'
