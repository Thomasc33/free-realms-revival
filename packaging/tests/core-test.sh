#!/bin/bash
# Tests of packaging/common/core.sh that need no Wine. Runs on Linux and macOS (bash 3.2).
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
DATA="$work/a folder with 'quotes' and \$signs"
PACKAGE="$work/package"
mkdir -p "$DATA" "$PACKAGE"
# shellcheck disable=SC2034 # used by core.sh
WINE_CANDIDATES=(/nonexistent) PRIVATE_WINE_BIN=/nonexistent WINE_WHAT=''
# shellcheck source=packaging/common/core.sh
. "$here/../common/core.sh"
failures=0

check() { # NAME COMMAND...
    local name="$1"
    shift
    if "$@"; then echo "ok    $name"; else echo "FAIL  $name"; failures=$((failures + 1)); fi
}

program() { # FILE BUILD-TIME TEXT: a stub with a Windows program's header
    python3 - "$@" <<'PY'
import struct, sys
path, time, text = sys.argv[1:]
with open(path, "wb") as file:
    file.write(b"MZ".ljust(60, b"\0") + struct.pack("<I", 120) + bytes(56) + b"PE\0\0" + struct.pack("<HHI", 0x8664, 1, int(time)) + text.encode())
PY
}

package() { # VERSION BUILD-TIME TEXT
    printf '%s\n' "$1" >"$PACKAGE/VERSION"
    program "$PACKAGE/osfr-launcher.exe" "$2" "$3"
}

runs() { tail -c "${#1}" "$LAUNCHER" | grep -qx "$1"; } # TEXT
expect() { # NAME TEXT: after a start, the launcher in use is TEXT
    sync_launcher || { echo 'sync_launcher failed'; failures=$((failures + 1)); }
    check "$1" runs "$2"
}

check '0.10.0 is newer than 0.9.9' newer_version 0.10.0 0.9.9
check '1.0.0 is newer than 0.99.99' newer_version 1.0.0 0.99.99
check 'the same version is not newer' eval '! newer_version 0.4.0 0.4.0'
check 'no version is not newer' eval '! newer_version "" 0.4.0'
check 'text is not newer' eval '! newer_version "9.9.9;reboot" 0.4.0'

package 0.4.0 1800000000 four
expect 'first start installs the packaged launcher' four
package 0.5.0 1800000100 five
expect 'a newer package replaces an older package' five
package 0.4.0 1800000000 four
expect 'an older package does not' five

program "$LAUNCHER" 1800000300 seven # the launcher updates itself to 0.7.0
package 0.6.0 1800000200 six
expect 'a newer package keeps a launcher that updated itself further' seven
package 0.5.0 1800000100 five
expect 'the same package keeps a launcher that updated itself' seven
package 0.8.0 1800000400 eight
expect 'a package built after the self-update replaces it' eight
program "$LAUNCHER" 0 unknown
package 0.9.0 1800000500 nine
expect 'a launcher without a build time is kept' unknown

rm "$LAUNCHER"
mkdir "$LAUNCHER.osfr-update"
program "$LAUNCHER.osfr-update/previous-for-abc.exe" 1800000900 before
expect 'an unfinished self-update is undone' before
check 'its backup is not left behind' test ! -e "$LAUNCHER.osfr-update/previous-for-abc.exe"

printf 'hello\n' >"$work/file"
curl() { while [ $# -gt 1 ]; do [ "$1" != -o ] || cp "$work/file" "$2"; shift; done; }
check 'a download with the pinned hash is kept' fetch https://example.invalid/ "$(sha256_of "$work/file")" "$work/good"
check 'and is there' cmp "$work/file" "$work/good"
# shellcheck disable=SC2016 # eval expands them
check 'any other download is refused' eval '! fetch https://example.invalid/ 0000 "$work/bad"'
# shellcheck disable=SC2016
check 'and leaves nothing behind' eval '[ ! -e "$work/bad" ] && [ ! -e "$work/bad.part" ]'

[ "$failures" -eq 0 ] || { echo "$failures failed"; exit 1; }
