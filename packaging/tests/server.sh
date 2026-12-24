#!/usr/bin/env bash
# Install the server archive as its README says, and run it by hand and under systemd, on a
# throwaway machine. The world content comes from the public upstream release v0.1.52, checked with
# upstream's key. No test may have the real game, so its tables and login key are made up here.
# Usage: packaging/tests/server.sh PACKAGE-FOLDER
set -euo pipefail
archive="$(readlink -f "$1")/free-realms-server-linux-$(uname -m).tar.gz"
upstream_key=998a7468c421bdad44991972d3a01a906100e1aa863bb908bf448a13facb37cd
data=/var/lib/free-realms-server
from=(--repository FadedSociety/free-realms-expanded --tag v0.1.52)
unit=free-realms-server
scratch="$(mktemp -d)"
licences="$(readlink -f packaging/licenses/THIRD-PARTY-LICENSES-server.txt)"

say() { printf '\n== %s\n' "$*"; }
server() { sudo -u free-realms ./bin/freerealms-server "$@"; }
journal() { sudo journalctl -u "$unit" -o cat --no-pager; }
show_logs() {
    cat "$scratch"/*.txt 2>/dev/null || true
    journal | tail -n 40 || true
    sudo tail -n 20 "$data"/logs/*.log || true
}
trap show_logs ERR

until_ready() { # COMMAND...: prints what the server said so far
    for _ in $(seq 90); do
        if "$@" | grep 'Ready on this computer' >/dev/null; then return 0; fi
        sleep 1
    done
    echo 'the server did not get ready' >&2
    return 1
}

listening() {
    sudo ss -lunp | grep '127.0.0.1:20041 .*osfr-gateway'
    sudo ss -lunp | grep '127.0.0.1:20042 .*osfr-login'
    sudo ss -ltnp | grep '127.0.0.1:20043 .*osfr-login'
}

nothing_left() {
    if pgrep -a 'osfr-|freerealms'; then
        echo 'a server is still running' >&2
        return 1
    fi
}

say 'install'
sudo tar -xzf "$archive" -C /opt --no-same-owner
cd /opt/free-realms-server
ls -l . bin
cmp THIRD-PARTY-LICENSES.txt "$licences"
sudo useradd --system --home-dir "$data" --shell /usr/sbin/nologin free-realms
sudo install -d -m 700 -o free-realms -g free-realms "$data"

say 'world content: refused with the wrong key, installed with the right one'
if sudo -u free-realms python3 prepare.py "$data" "${from[@]}"; then
    echo 'content signed by another key was accepted' >&2
    exit 1
fi
[ -z "$(sudo ls -A "$data")" ]
sudo -u free-realms python3 prepare.py "$data" "${from[@]}" --key "$upstream_key" | tail -n 3

say 'root is refused'
if sudo ./bin/freerealms-server setup --yes --data "$data" 2>"$scratch/root.txt"; then
    echo 'it ran as root' >&2
    exit 1
fi
grep 'do not run this as root' "$scratch/root.txt"
if sudo test -e "$data/server.conf"; then exit 1; fi

say 'setup: says what is missing, and starts nothing without it'
if server setup --yes --name 'CI Realm' --invited-only --data "$data" >"$scratch/setup.txt"; then exit 1; fi
cat "$scratch/setup.txt"
grep -q 'Data from your own copy of the game is missing' "$scratch/setup.txt"
if server run >"$scratch/early.txt" 2>&1; then exit 1; fi
grep 'cannot start yet' "$scratch/early.txt"

# Stand-ins for the game's tables, as in prototype/osfr-tools/tests/freerealms_server.rs.
sudo -u free-realms python3 - "$data" <<'PY'
import sys
from pathlib import Path
data = Path(sys.argv[1])
tables = data / "client/Resources"
(tables / "CharacterCreate").mkdir(parents=True)
(data / "client/locale").mkdir()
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
server setup --yes
server doctor

say 'run by hand: status, invite, stop'
server run >"$scratch/run.txt" 2>&1 &
job=$!
until_ready cat "$scratch/run.txt"
listening
server status | tee "$scratch/status.txt"
grep -q 'CI Realm is running' "$scratch/status.txt"
server invite tester | grep -A 1 'Realm address: 127.0.0.1:20042'
server stop
wait "$job"
cat "$scratch/run.txt"
grep -q 'Everything is saved' "$scratch/run.txt"
if server status; then exit 1; fi
nothing_left

say 'as a systemd service'
sudo cp "$unit.service" /etc/systemd/system/
sudo systemctl daemon-reload
systemd-analyze verify "/etc/systemd/system/$unit.service"
sudo systemctl start "$unit"
until_ready journal
listening
server status
sudo systemctl status --no-pager "$unit" | cut -c 1-160
systemd-analyze security --no-pager "$unit" | tail -n 1

say 'systemctl stop lets it save'
sudo systemctl stop "$unit"
journal | tail -n 5
journal | grep 'Everything is saved' >/dev/null
[ "$(systemctl show -p Result --value "$unit")" = success ]
nothing_left

say 'freerealms-server stop is no failure, so systemd does not start it again'
sudo journalctl --rotate >/dev/null 2>&1
sudo journalctl --vacuum-time=1s >/dev/null 2>&1
sudo systemctl start "$unit"
until_ready journal
server stop
sleep 17 # longer than RestartSec in the service
[ "$(systemctl is-active "$unit" || true)" = inactive ]
nothing_left

say 'other users of the computer cannot get in'
for folder in "$data" "$data/keys" "$data/state"; do
    [ "$(sudo stat -c %a "$folder")" = 700 ]
done
for secret in server.id listing.key console.json; do
    [ "$(sudo stat -c %a "$data/keys/$secret")" = 600 ]
    if sudo -u nobody cat "$data/keys/$secret" >/dev/null 2>&1; then exit 1; fi
done
echo 'Server checks passed.'
