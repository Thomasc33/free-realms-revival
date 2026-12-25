#!/bin/bash
# Unpack a server zip on the kind of computer it is for, and let the server look itself over. It may
# miss only the host's own game. Runs in bash 3.2 (macOS) and Git Bash (Windows).
# Usage: packaging/tests/server-zip.sh ZIP [COMMAND PREFIX, such as: arch -x86_64]
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
zip="$1"
shift
if [ -n "${SYSTEMROOT:-}" ]; then # a folder that Git Bash makes has rules of its own, so what is made in it is not private in Windows' eyes
    work="$(cygpath -u "${RUNNER_TEMP:-$TEMP}")/server-zip-$$"
    "$SYSTEMROOT/System32/cmd.exe" //d //c mkdir "$(cygpath -w "$work")"
else
    work="$(mktemp -d)"
fi
trap 'rm -rf "$work"' EXIT
if command -v unzip >/dev/null; then
    unzip -q "$zip" -d "$work"
else # Windows' own tar reads zips
    "$SYSTEMROOT/System32/tar.exe" -xf "$zip" -C "$work"
fi
server="$work/free-realms-server/freerealms-server"
[ ! -f "$server.exe" ] || server="$server.exe"
[ -s "$work/free-realms-server/THIRD-PARTY-LICENSES.txt" ] || { echo "the licences of its libraries are missing" >&2; exit 1; }
mkdir "$work/no-launcher"
export LOCALAPPDATA="$work/no-launcher" # do not find a game on this computer
"$@" "$server" setup --yes --name Test --data "$work/realm" ||
    { [ -z "${SYSTEMROOT:-}" ] || "$SYSTEMROOT/System32/icacls.exe" "$(cygpath -w "$work/realm")"; }
said="$("$@" "$server" doctor --data "$work/realm" || true)"
printf '%s\n' "$said"
for line in 'Server programs are there' 'World content is there'; do
    grep -q "$line" <<<"$said" || { echo "the unpacked server does not say: $line" >&2; exit 1; }
done
if grep '^PROBLEM' <<<"$said" | grep -v 'your own copy of the game'; then
    echo 'the unpacked server has another problem' >&2
    exit 1
fi
echo "Server zip checks passed: $(basename "$zip") $*"
