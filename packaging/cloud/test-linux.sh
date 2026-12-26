#!/usr/bin/env bash
# Test install.sh for real: systemd, ufw, signals, its own users. It installs a server, breaks it on purpose and
# changes the firewall and SSH, so it runs only on a THROWAWAY Ubuntu or Debian virtual machine that you delete afterwards.
#
#   sudo cp /etc/machine-id /etc/free-realms-throwaway      "yes, this machine may be ruined"
#   sudo bash packaging/cloud/test-linux.sh free-realms-server-linux-x86_64.tar.gz      from build-server.sh
#
#   bash packaging/cloud/test-linux.sh --plant DIR       only make up the game's tables in an empty data folder
#
# No real release and no game file is used. The test signs releases of its own with a key it makes, and a stand-in
# for curl serves them. Two of the shipped scripts are changed for that: the key in install.sh, and where prepare.py downloads.
# Not covered: the real download from GitHub, --game-files (it needs the game's real key), a real reboot, Oracle's firewall.
# SPDX-License-Identifier: AGPL-3.0-or-later
# shellcheck disable=SC2016 # some commands below are for another shell
set -Eeuo pipefail

# Stand-ins for the game's tables, as in prototype/osfr-tools/tests/freerealms_server.rs.
plant() { # DATA-FOLDER
    python3 -I - "$1" <<'PY'
import sys
from pathlib import Path
data = Path(sys.argv[1])
tables = data / "client/Resources"
(tables / "CharacterCreate").mkdir(parents=True)
(data / "client/locale").mkdir()
(data / "keys").mkdir(mode=0o700, exist_ok=True)
model = ["0"] * 17
model[0], model[1], model[5], model[13] = "1", "person.adr", "1", "1"
(tables / "Models.txt").write_text("^".join(model))
for name, row in {"Head": "1^head.adr^", "Hair": "2^hair.adr^", "ModelCustomization": "1^beard.adr^",
                  "FacePaint": "0^none^", "SkinTone": "1^skin.adr^"}.items():
    (tables / f"CharacterCreate/{name}Mappings.txt").write_text(row)
rows = []
for item, slot in ((201, 5), (189, 4), (199, 3)):
    row = ["0"] * 42
    row[0], row[12], row[17], row[16], row[18], row[41] = str(item), str(slot), "1", "item.adr", "cloth", "tint"
    rows.append("^".join(row) + "\n")
(tables / "CharacterCreate/ItemDefinitions.txt").write_text("".join(rows))
(data / "client/locale/en_us_data.dat").write_text("1\tucdt\tBriarwood\n")
(data / "keys/client-login-key.bin").write_bytes(bytes([5] * 16))
PY
}
if [ "${1:-}" = --plant ]; then
    plant "${2:?--plant needs a folder}"
    exit 0
fi

APP=/opt/free-realms-server
DATA=/var/lib/free-realms-server
SERVICE=free-realms-server
T=/srv/free-realms-test

# ---- only on a machine that is clearly throwaway
refuse() {
    printf 'Refused: %s\nThis test ruins the machine it runs on. Use a new virtual machine that you delete afterwards.\n' "$*" >&2
    exit 2
}
[ "$(id -u)" = 0 ] || refuse 'run it with sudo.'
if [ ! -d /run/systemd/system ] || ! command -v apt-get >/dev/null; then refuse 'it needs Ubuntu or Debian with systemd.'; fi
if [ ! -s /etc/machine-id ] || ! cmp -s /etc/machine-id /etc/free-realms-throwaway; then
    refuse 'nobody said that this machine is throwaway. The top of this script says how.'
fi
[ "$(systemd-detect-virt || true)" != none ] || refuse 'this is a real computer, not a virtual machine.'
for path in "$APP" "$DATA" "$T" /etc/free-realms-server.firewall /usr/local/sbin/free-realms-install; do
    [ ! -e "$path" ] || refuse "there is already a server here ($path)."
done
! id free-realms >/dev/null 2>&1 || refuse 'there is already a user free-realms here.'
[ -f "${1:-}" ] || refuse 'name the server archive that build-server.sh made.'
archive="$(readlink -f "$1")"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

step() { printf '\n######## %s\n' "$*"; }
trap 'code=$?; echo "FAILED in line $LINENO: $BASH_COMMAND" >&2; tail -n 40 "$T"/*.txt >&2 || true
    journalctl -u "$SERVICE" -u free-realms-recover -n 40 --no-pager -o cat >&2 || true; exit $code' ERR
want() { # WHAT IS EXPECTED
    if [ "$1" != "$2" ]; then
        printf 'Got:      %s\nExpected: %s\n' "$2" "$1" >&2
        return 1
    fi
}

# ---- releases made here
step 'Making releases'
apt-get -o DPkg::Lock::Timeout=300 update -q
apt-get -o DPkg::Lock::Timeout=300 install -yq --no-install-recommends curl openssl python3 ufw iproute2 openssh-server
umask 022
mkdir -p "$T/bin" "$T/site" "$T/home"
openssl genpkey -algorithm ed25519 -out "$T/key.pem"
public="$(openssl pkey -in "$T/key.pem" -pubout -outform DER | base64 -w 0)"

release() { # VERSION [broken]: a signed release; its world says the version in two files
    local to="$T/site/v$1" top="$T/build/free-realms-server"
    rm -rf "$T/build"
    mkdir -p "$to" "$T/build"
    tar -xzf "$archive" -C "$T/build" --no-same-owner
    echo "$1" >"$top/VERSION"
    base64 -d <<<"$public" | tail -c 32 | od -An -v -tx1 | tr -d ' \n' >"$top/release-key.pub"
    python3 -I - "$repo/packaging/cloud/install.sh" "$top" "$public" "$T" <<'PY'
import re, sys
from pathlib import Path
script, top, public, test = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3], sys.argv[4]
text, count = re.subn(r"(?m)^KEY='.*'$", f"KEY='{public}'", script.read_text())
assert count == 1
(top / "install.sh").write_text(text)
text = (top / "prepare.py").read_text()
github, open_line = "https://github.com/{repository}/releases/download/", "    with urllib.request.urlopen("
assert text.count(github) == text.count(open_line) == 1
# The last file can be made slow, or missing, so that the world is half new.
text = text.replace(github, f"file://{test}/site/").replace(open_line, f"""\
    if asset.endswith("zz") and Path("{test}/slow").exists():
        __import__("time").sleep(20)
    if asset.endswith("zz") and Path("{test}/offline").exists():
        raise SystemExit("no network")
{open_line}""")
(top / "prepare.py").write_text(text)
PY
    if [ "${2:-}" = broken ]; then
        # It also spoils a file of the players, so that only a real restore passes.
        printf '#!/bin/sh\necho "# spoilt" >>%s/state/whitelist.txt\necho "this version is broken"\nexit 1\n' "$DATA" >"$top/bin/osfr-gateway"
    fi
    tar -czf "$to/free-realms-server-linux-$(uname -m).tar.gz" -C "$T/build" free-realms-server
    python3 -I - "$repo/prototype/osfr-tools/data/content" "$to" "$1" <<'PY'
import hashlib, json, sys
from pathlib import Path
content, to, version = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
world = {f"content/{path.relative_to(content).as_posix()}": path.read_bytes() for path in sorted(content.rglob("*")) if path.is_file()}
world["content/aa-test.txt"] = world["terrain/zz-test.txt"] = version.encode()
files = []
for path, data in world.items():
    digest = hashlib.sha256(data).hexdigest()
    asset = f"{digest[:12]}_{'zz' if 'zz' in path else 'x'}"
    (to / asset).write_bytes(data)
    files.append({"path": path, "asset": asset, "sha256": digest, "size": len(data)})
(to / "server-manifest.json").write_text(json.dumps({"tag": f"v{version}", "files": files}))
PY
    (
        cd "$to"
        sign() { openssl pkeyutl -sign -inkey "$T/key.pem" -rawin -in "$1" -out "$1.sig"; }
        sign server-manifest.json
        sha256sum server-manifest.json ./*.tar.gz | sed 's|\./||' >SHA256SUMS.txt
        sign SHA256SUMS.txt
    )
    echo "v$1" >"$T/site/newest"
}

cat >"$T/bin/curl" <<END
#!/usr/bin/env bash
# Stand-in for curl: serves the releases made by the test, and an address of the switched-off 6to4 relays
# (RFC 7526): nobody has it, and the server refuses the addresses for documentation.
set -euo pipefail
out=''
while [ \$# -gt 0 ]; do
    case "\$1" in
        --output) out="\$2"; shift ;;
        --write-out | --retry | --connect-timeout | --max-filesize | --max-time | --proto) shift ;;
        https://*) url="\$1" ;;
    esac
    shift
done
case "\$url" in
    */releases/latest) printf 'https://github.com/x/releases/tag/%s' "\$(cat $T/site/newest)" ;;
    */releases/download/*) cp "$T/site/\${url##*/releases/download/}" "\$out" ;;
    *) echo 192.88.99.7 ;;
esac
END
chmod 755 "$T/bin/curl"
export PATH="$T/bin:$PATH"

# ---- looking at the server
is_running() { [[ "$(freerealms-server status 2>/dev/null || true)" == *' is running.'* ]]; }
status() { # version, world, running, undo left over
    local running=no undo=clean
    if is_running; then running=running; fi
    if ls -d "$APP".undo* "$DATA/run/undo" >/dev/null 2>&1; then undo=undo; fi
    echo "$(cat "$APP/VERSION") $(cat "$DATA/content/aa-test.txt")+$(cat "$DATA/terrain/zz-test.txt") $running $undo"
}
until_running() { # SECONDS
    for _ in $(seq "$1"); do
        if is_running; then return 0; fi
        sleep 1
    done
    return 1
}
update() { # EXPECTED-EXIT-CODE OPTIONS...
    local expected="$1" code=0
    shift
    free-realms-install "$@" >"$T/update.txt" 2>&1 || code=$?
    want "$expected" "$code"
}
identity() { sha256sum "$DATA/keys/server.id" "$DATA/state/whitelist.txt" | cut -c 1-64 | paste -sd ' '; }
rules() { ufw show added | LC_ALL=C sort; }

# ---- the tests
step 'SSH listens on another port, set with ListenAddress'
mkdir -p /etc/ssh/sshd_config.d /run/sshd
printf 'ListenAddress 0.0.0.0:2222\n' >/etc/ssh/sshd_config.d/00-free-realms-test.conf
ssh-keygen -A
systemctl daemon-reload
if systemctl is-active --quiet ssh.socket; then systemctl restart ssh.socket; else systemctl restart ssh; fi
[[ "$(ss -H -ltn)" == *':2222 '* ]]
ufw --force reset >/dev/null

step 'First install by hand, with a relative path and without game files'
release 90.0.0
cp "$T/build/free-realms-server/install.sh" "$T/home/install.sh"
(cd "$T/home" && bash install.sh --name 'Test Realm') | tee "$T/first.txt"
grep -q 'One step is left' "$T/first.txt"
test -x /usr/local/sbin/free-realms-install

step 'Firewall: the port where SSH really is, and the four ports of the game'
ufw status | tee "$T/ufw.txt"
grep -q 'Status: active' "$T/ufw.txt"
for port in 2222/tcp 20041/udp 20042/udp 20043/tcp 17782/tcp; do grep -q "^$port  *ALLOW" "$T/ufw.txt"; done
# On systems where sshd itself opens the port, 22 stays closed.
if [[ "$(ss -H -ltn)" != *':22 '* ]] && grep '^22/tcp' "$T/ufw.txt"; then false; fi

step 'With the (made up) game files it starts'
plant "$DATA"
chown -R free-realms:free-realms "$DATA/client" "$DATA/keys"
update 0
want '90.0.0 90.0.0+90.0.0 running clean' "$(status)"
systemctl is-enabled "$SERVICE" free-realms-backup.timer
systemd-analyze verify "/etc/systemd/system/$SERVICE.service" /etc/systemd/system/free-realms-{recover,backup}.service
freerealms-server invite pip >/dev/null
who="$(identity)"

step 'Update; the firewall stays as the owner changed it'
ufw delete allow 2222/tcp
ufw allow from 192.0.2.1 to any port 2222 proto tcp
before="$(rules)"
release 90.0.1
update 0
want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"
want "$who" "$(identity)"
want "$before" "$(rules)"

step 'An older version is refused'
update 1 --version v90.0.0
want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"

step 'Signed by another key: refused, and the server runs on'
release 90.0.2
cp "$T/site/v90.0.1/SHA256SUMS.txt.sig" "$T/site/v90.0.2/"
update 1
grep -q 'not signed by the project' "$T/update.txt"
want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"

step 'The world download breaks half way'
release 90.0.3
touch "$T/offline"
update 1
rm "$T/offline"
until_running 60
want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"

step 'A new version that does not start (this takes some minutes)'
release 90.0.4 broken
update 1
until_running 60
want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"
want "$who" "$(identity)"
[[ "$(journalctl -u "$SERVICE" -o cat)" == *'this version is broken'* ]] # so it did spoil the file

family() { # PID: it and everything it started, each as PID:START-TIME. A number that is used again has another time.
    local child
    echo "$1:$(started "$1")"
    # shellcheck disable=SC2013 # words are what is wanted
    for child in $(cat "/proc/$1"/task/*/children 2>/dev/null); do family "$child"; done
}
started() { sed 's/.*) //' "/proc/$1/stat" 2>/dev/null | cut -d ' ' -f 20; }

cut_off() { # SIGNAL: start an update and send this to it, and to all it started, during the world download
    touch "$T/slow"
    # A new session, and signals as in a terminal: a shell lets its background jobs ignore Ctrl-C.
    python3 -I -c 'import os, signal, sys
os.setsid()
signal.signal(signal.SIGINT, signal.SIG_DFL)
os.execv(sys.argv[1], sys.argv[1:])' /usr/local/sbin/free-realms-install >"$T/cut.txt" 2>&1 &
    local job=$! all one
    for _ in $(seq 60); do
        if grep -q 90.0.5 "$DATA/content/aa-test.txt"; then break; fi
        sleep 1
    done
    want '90.0.5 90.0.5+90.0.1 no undo' "$(status)" # half a world
    all="$(family "$job")"
    kill "-$1" -- "-$job"
    wait "$job" || true
    for one in $all; do # what runs in a session of its own did not get the signal
        if [ -n "${one#*:}" ] && [ "$(started "${one%%:*}")" = "${one#*:}" ]; then kill -KILL "${one%%:*}" || true; fi
    done
    rm "$T/slow"
}
release 90.0.5
for signal in HUP INT TERM; do
    step "An update cut off by SIG$signal goes back at once"
    cut_off "$signal"
    until_running 60
    want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"
    want "$who" "$(identity)"
done

step 'The connection is lost without a terminal, while the server stops'
{ free-realms-install || true; } 2>&1 | sed '/Stopping the server/q' >/dev/null
until_running 60
want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"
want "$who" "$(identity)"

step 'SIGKILL, then a start as after a power cut'
cut_off KILL
want '90.0.5 90.0.5+90.0.1 no undo' "$(status)"
systemctl start "$SERVICE"
until_running 60
want '90.0.1 90.0.1+90.0.1 running clean' "$(status)"
want "$who" "$(identity)"

step 'SIGKILL, then the update again'
cut_off KILL
test -d "$APP.undo"
update 0
want '90.0.5 90.0.5+90.0.5 running clean' "$(status)"
want "$who" "$(identity)"

step 'Two installs at once'
release 90.0.6
free-realms-install >"$T/one.txt" 2>&1 & one=$!
free-realms-install >"$T/two.txt" 2>&1 & two=$!
wait "$one"
wait "$two"
want '90.0.6 90.0.6+90.0.6 running clean' "$(status)"

step 'Nightly backup: the server comes back, 14 copies stay, and a copy can be restored'
for day in $(seq 10 29); do
    runuser -u free-realms -- mkdir -p "$DATA/backups/freerealms-backup-2020-01-$day-043000"
done
systemctl start free-realms-backup.service
until_running 60
want 14 "$(find "$DATA/backups" -mindepth 1 -maxdepth 1 -name 'freerealms-backup-*' | wc -l)"
newest="$(find "$DATA/backups" -mindepth 1 -maxdepth 1 -name 'freerealms-backup-*' -printf '%f\n' | sort | tail -n 1)"
systemctl stop "$SERVICE"
echo '# lost' >"$DATA/state/whitelist.txt"
freerealms-server restore "backups/$newest" --yes
want "$who" "$(identity)"

step 'Restart of the computer, as far as this can be had without one: everything of ours stopped, then started by systemd'
systemctl stop free-realms-backup.timer
[[ "$(systemctl list-dependencies --plain multi-user.target)" == *"$SERVICE.service"* ]]
systemctl start "$SERVICE" free-realms-backup.timer
until_running 60
[[ "$(systemctl list-timers --no-pager)" == *free-realms-backup* ]]

step 'Friends only: the VPN address comes two minutes after the start'
ip address add 100.64.0.9/32 dev lo
update 0 --friends --address 100.64.0.9
[[ "$(ss -H -lun)" == *'100.64.0.9:20041'* ]]
systemctl stop "$SERVICE"
ip address del 100.64.0.9/32 dev lo
systemctl start "$SERVICE"
sleep 120
if is_running; then echo 'it runs without its address' >&2; false; fi
ip address add 100.64.0.9/32 dev lo
until_running 60

step 'Firewall: a port that is not a port never reaches it'
# setup itself refuses such settings, so a stand-in spoils them right after it, as a broken-in server user could.
systemctl stop "$SERVICE"
before="$(rules)"
cp -p "$DATA/server.conf" "$T/server.conf"
mv "$APP/bin/freerealms-server" "$APP/bin/freerealms-server.real"
cat >"$APP/bin/freerealms-server" <<END
#!/usr/bin/env bash
"$APP/bin/freerealms-server.real" "\$@" || exit
[ "\$1" != setup ] || python3 -I -c 'import re, sys
conf, key, value = sys.argv[1:]
text, count = re.subn(rf"(?m)^{key} = .*\$", lambda _: f"{key} = {value}", open(conf).read())
assert count == 1
open(conf, "w").write(text)' "$DATA/server.conf" "\$(cat $T/key)" "\$(cat $T/port)"
END
chmod 755 "$APP/bin/freerealms-server"
for key in game_port login_port account_port; do
    for port in '' 22 1023 65536 99999999999999999999 08080 -1 20041/tcp '20041 from 192.0.2.1' $'20041\n'"$key = 22"; do
        cp -p "$T/server.conf" "$DATA/server.conf"
        echo "$key" >"$T/key"
        printf '%s' "$port" >"$T/port"
        update 1 --firewall
        grep -q "^Stopped: $key in .* must be a whole number from 1024 to 65535" "$T/update.txt"
        want "$before" "$(rules)"
    done
done
mv "$APP/bin/freerealms-server.real" "$APP/bin/freerealms-server"
cp -p "$T/server.conf" "$DATA/server.conf"
update 0
until_running 60

step 'Firewall: --no-firewall is remembered, and without a known SSH port it stays off'
ufw --force reset >/dev/null
update 0 --no-firewall
update 0
[[ "$(ufw status)" == *'Status: inactive'* ]]
systemctl stop ssh.socket ssh 2>/dev/null || systemctl stop ssh
update 0 --firewall
grep -q 'not clear which port' "$T/update.txt"
[[ "$(ufw status)" == *'Status: inactive'* ]]

step 'All cloud tests passed. Delete this machine now.'
