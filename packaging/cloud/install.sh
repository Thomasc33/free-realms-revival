#!/usr/bin/env bash
# Install or update a Free Realms Revival server (unofficial fan project) on a rented Ubuntu or
# Debian computer. Run it again at any time: it updates, repairs, and keeps players and settings.
#
#   sudo bash install.sh --name "My Realm"                 first time; everyone you invite can join
#   sudo free-realms-install --game-files game-files.frgame    add the files from your own game
#   sudo free-realms-install                               update to the newest release
#
#   --name NAME            what the server is called
#   --public               reachable from the internet, for invited players only (the default)
#   --friends --address IP only on a VPN such as Tailscale: IP is this computer's address there
#   --address IP           the internet address, when it is not the one this script finds
#   --game-files FILE      made on your home PC with: freerealms-server export-game
#   --version vX.Y.Z       this release instead of the newest one
#   --no-firewall          leave this computer's own firewall alone
#   --fetch-only DIR       only download and check the release, into DIR (for the container image)
#
# Nothing it downloads is used before the project's release key has vouched for it.
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
umask 022

REPOSITORY='Thomasc33/free-realms-revival'
# launcher/release-key.pub in the form openssl reads; packaging/cloud/cloud_init.py compares them.
KEY='MCowBQYDK2VwAyEAxN0g/fsSB5CURljsoRyzXVPd+g5y95dnr067MJacNg4='
APP=/opt/free-realms-server
DATA=/var/lib/free-realms-server
ACCOUNT=free-realms
SERVICE=free-realms-server

fail() {
    printf '\nStopped: %s\n' "$*" >&2
    exit 1
}
say() { printf '\n== %s\n' "$*"; }

name='' access='' address='' game='' tag='' firewall=yes fetch_only=''
while [ $# -gt 0 ]; do
    case "$1" in
        --public | --friends) access="${1#--}" ;;
        --no-firewall) firewall=no ;;
        --name | --address | --game-files | --version | --fetch-only)
            [ $# -ge 2 ] || fail "$1 needs a value after it."
            case "$1" in
                --name) name="$2" ;;
                --address) address="$2" ;;
                --game-files) game="$2" ;;
                --version) tag="$2" ;;
                --fetch-only) fetch_only="$2" ;;
            esac
            shift
            ;;
        *) fail "There is no option $1. The options are at the top of this script." ;;
    esac
    shift
done

work="$(mktemp -d)"
chmod 711 "$work"
swapped=no was_running=no started=no backup=''
# shellcheck disable=SC2329 # the trap below calls it
# Whatever goes wrong half way, the old programs come back and a server that ran runs again.
finish() {
    local code=$?
    trap - EXIT
    if [ "$code" -ne 0 ] && [ "$swapped" = yes ]; then
        echo 'Bringing the previous version back ...' >&2
        # The new one may still run, or systemd may still be starting it again and again.
        systemctl stop "$SERVICE" || true
        rm -rf "$APP"
        mv "$APP.previous" "$APP"
        install -m 644 "$APP/free-realms-server.service" /etc/systemd/system/ && systemctl daemon-reload || true
        (cd / && runuser -u "$ACCOUNT" -- python3 "$APP/prepare.py" "$DATA" >/dev/null) || true
        # Once the new version ran, only the backup is sure to fit the old one.
        if [ "$started" = yes ] && [ -n "$backup" ]; then
            server restore "$backup" --yes >&2 || true
        fi
    fi
    if [ "$code" -ne 0 ] && [ "$was_running" = yes ]; then
        # After many failed starts systemd refuses to try again until it is told to forget them.
        systemctl reset-failed "$SERVICE" 2>/dev/null || true
        systemctl start "$SERVICE" || true
    fi
    rm -rf "$work"
    exit "$code"
}
trap finish EXIT

download() { # URL FILE MOST-BYTES
    curl --fail --silent --show-error --location --proto '=https' --retry 3 --connect-timeout 20 \
        --max-filesize "$3" --output "$2" "$1" || fail "Cannot download $1"
}

vouched() { # FILE: its hash is in the signed list
    awk -v name="$1" '$2 == name && length($1) == 64' SHA256SUMS.txt >one.txt
    [ "$(wc -l <one.txt)" = 1 ] && sha256sum --check --status one.txt
}

fetch() { # download the release for this kind of computer, check it, unpack it to $work/free-realms-server
    local machine archive releases="https://github.com/$REPOSITORY/releases"
    case "$(uname -m)" in
        x86_64) machine=x86_64 ;;
        aarch64 | arm64) machine=aarch64 ;;
        *) fail "There is no server for this kind of processor ($(uname -m))." ;;
    esac
    archive="free-realms-server-linux-$machine.tar.gz"
    cd "$work"
    if [ -z "$tag" ]; then
        tag="$(curl --fail --silent --show-error --location --proto '=https' --retry 3 --output /dev/null \
            --write-out '%{url_effective}' "$releases/latest")" || fail 'Cannot ask GitHub for the newest release.'
        tag="${tag##*/}"
    fi
    [[ "$tag" =~ ^v[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}$ ]] || fail "This is not a release: $tag"
    say "Checking release $tag"
    for file in SHA256SUMS.txt SHA256SUMS.txt.sig server-manifest.json; do
        download "$releases/download/$tag/$file" "$file" 8000000
    done
    printf -- '-----BEGIN PUBLIC KEY-----\n%s\n-----END PUBLIC KEY-----\n' "$KEY" >key.pem
    openssl pkeyutl -verify -pubin -inkey key.pem -rawin -in SHA256SUMS.txt -sigfile SHA256SUMS.txt.sig >/dev/null 2>&1 ||
        fail 'This release is not signed by the project. Nothing was installed.'
    # The signed manifest names its release, so an old release cannot pose as a new one.
    vouched server-manifest.json || fail 'server-manifest.json is not the signed one. Nothing was installed.'
    python3 -I -c 'import json, sys; sys.exit(json.load(open(sys.argv[1]))["tag"] != sys.argv[2])' server-manifest.json "$tag" ||
        fail "What GitHub gave for $tag is another release. Nothing was installed."
    if ! grep -q "  $archive\$" SHA256SUMS.txt; then
        [ "$machine" = x86_64 ] || fail "Release $tag has no server for ARM processors. Rent a computer with an Intel or AMD processor (x86-64) instead."
        fail "Release $tag has no server for Linux."
    fi
    download "$releases/download/$tag/$archive" "$archive" 200000000
    vouched "$archive" || fail "$archive is not the signed one. Nothing was installed."
    tar -xzf "$archive" --no-same-owner
    [ "v$(cat free-realms-server/VERSION)" = "$tag" ] || fail 'The download holds another version. Nothing was installed.'
    cd /
}

if [ -n "$fetch_only" ]; then
    mkdir -p "$fetch_only"
    fetch_only="$(readlink -f "$fetch_only")"
    fetch
    cp -R "$work/free-realms-server/." "$fetch_only/"
    exit 0
fi

# ---- this computer
[ "$(id -u)" = 0 ] || fail 'Put sudo in front: sudo bash install.sh'
if [ ! -d /run/systemd/system ] || ! command -v apt-get >/dev/null; then
    fail 'This script is for Ubuntu 22.04 or Debian 12, or newer.'
fi
libc="$(getconf GNU_LIBC_VERSION | cut -d ' ' -f 2)"
[ "$(printf '2.35\n%s\n' "$libc" | sort -V | head -n 1)" = 2.35 ] || fail 'This system is too old. Use Ubuntu 22.04 or Debian 12, or newer.'
[ -z "$game" ] || [ -f "$game" ] || fail "There is no file $game here. Copy it from your home PC first."
game="${game:+$(readlink -f "$game")}"
if [ "$access" = friends ] && [ -z "$address" ]; then
    fail '--friends also needs --address with the VPN address of this computer (Tailscale: tailscale ip -4).'
fi
if [ ! -d "$DATA/terrain" ] && [ "$(df --output=avail -m /var/lib | tail -n 1)" -lt 2500 ]; then
    fail 'The server needs 2.5 GB of free disk space.'
fi
exec 9>/run/free-realms-server.lock
flock -w 600 9 || fail 'A backup or another install is still running. Try again later.'

missing=()
for tool in curl openssl python3; do command -v "$tool" >/dev/null || missing+=("$tool"); done
[ -s /etc/ssl/certs/ca-certificates.crt ] || missing+=(ca-certificates)
[ "$firewall" = no ] || command -v ufw >/dev/null || command -v netfilter-persistent >/dev/null || missing+=(ufw)
if [ ${#missing[@]} -gt 0 ]; then
    say "Installing ${missing[*]}"
    export DEBIAN_FRONTEND=noninteractive
    apt-get -o DPkg::Lock::Timeout=300 update -q
    apt-get -o DPkg::Lock::Timeout=300 install -yq --no-install-recommends "${missing[@]}"
fi

# ---- download before anything stops
fetch
old="$(cat "$APP/VERSION" 2>/dev/null || true)"
new="${tag#v}"
if [ -n "$old" ] && [ "$(printf '%s\n%s\n' "$old" "$new" | sort -V | tail -n 1)" != "$new" ]; then
    fail "Version $old is installed, and $new is older. A server never goes back: its saves may not fit."
fi

# ---- the programs, under their own user
id "$ACCOUNT" >/dev/null 2>&1 || useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin "$ACCOUNT"
install -d -m 700 -o "$ACCOUNT" -g "$ACCOUNT" "$DATA"
server() { (cd "$DATA" && runuser -u "$ACCOUNT" -- "$APP/bin/freerealms-server" "$@" --data "$DATA" 9>&-); }

if systemctl is-active --quiet "$SERVICE"; then
    say 'Stopping the server (it saves everything first)'
    was_running=yes
    systemctl stop "$SERVICE"
fi
if [ "$old" != "$new" ]; then
    if [ -n "$old" ] && [ -f "$DATA/server.conf" ]; then
        say 'Making a backup before the update'
        server backup >"$work/backup.txt"
        cat "$work/backup.txt"
        backup="$(sed -n 's/^Backup made: //p' "$work/backup.txt")"
    fi
    say "Installing version $new"
    rm -rf "$APP.new" "$APP.previous"
    cp -R "$work/free-realms-server" "$APP.new"
    chown -R root:root "$APP.new"
    if [ -n "$old" ]; then
        mv "$APP" "$APP.previous"
        swapped=yes
    fi
    mv "$APP.new" "$APP"
fi

say 'The world (about 650 MB the first time)'
(cd / && runuser -u "$ACCOUNT" -- python3 "$APP/prepare.py" "$DATA" >"$work/prepare.txt") || fail 'The world could not be downloaded. Run this script again.'
tail -n 1 "$work/prepare.txt"

cat >/usr/local/bin/freerealms-server <<END
#!/bin/sh
# Runs a server command as the server's own user.
[ "\$(id -u)" = 0 ] || exec sudo /usr/local/bin/freerealms-server "\$@"
cd $DATA && FREEREALMS_SERVER_DATA=$DATA exec runuser -u $ACCOUNT -- $APP/bin/freerealms-server "\$@"
END
cat >/usr/local/sbin/free-realms-backup <<END
#!/usr/bin/env bash
# Stop the server, copy players, settings and keys, start it again. Keeps the newest 14 copies.
set -euo pipefail
exec 9>/run/free-realms-server.lock
flock -w 600 9
if systemctl is-active --quiet $SERVICE; then
    trap 'systemctl start $SERVICE' EXIT
    if [[ "\$(freerealms-server players 9>&-)" != *'Nobody is playing'* ]]; then
        freerealms-server say 'The server makes a backup in one minute. Please log in again after that.' 9>&- || true
        sleep 60
    fi
    systemctl stop $SERVICE
fi
freerealms-server backup 9>&-
runuser -u $ACCOUNT -- sh -c 'find $DATA/backups -mindepth 1 -maxdepth 1 -type d -name "freerealms-backup-*" | sort | head -n -14 | xargs -r rm -r --'
END
chmod 755 /usr/local/bin/freerealms-server /usr/local/sbin/free-realms-backup
cat >/etc/systemd/system/free-realms-backup.service <<END
[Unit]
Description=Back up the Free Realms Revival server

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/free-realms-backup
END
cat >/etc/systemd/system/free-realms-backup.timer <<END
[Unit]
Description=Back up the Free Realms Revival server every night

[Timer]
OnCalendar=*-*-* 04:30:00

[Install]
WantedBy=timers.target
END
install -m 644 "$APP/free-realms-server.service" /etc/systemd/system/
systemctl daemon-reload
# A release that carries this script updates it too.
for script in "$APP/install.sh" "$0"; do
    if [ -f "$script" ]; then
        [ "$script" -ef /usr/local/sbin/free-realms-install ] || install -m 755 "$script" /usr/local/sbin/free-realms-install
        break
    fi
done

# ---- settings
say 'Settings'
setting() { sed -n "s/^$1 = //p" "$DATA/server.conf" 2>/dev/null || true; }
flags=(--yes)
[ -z "$name" ] || flags+=(--name "$name")
before="$(setting access)"
[ -n "$access" ] || access="${before:-public}"
if [ "$access" = public ]; then
    found="$address"
    for site in https://checkip.amazonaws.com https://api.ipify.org; do
        [ -n "$found" ] || found="$(curl --ipv4 --fail --silent --max-time 10 --proto '=https' "$site" | tr -dc '0-9.' | head -c 15 || true)"
    done
    # A rented computer often gets its lasting address only after its first start. So until the game
    # files are there the address is looked up again; after that only you change it.
    if [ -n "$address" ] || [ "$before" != public ] || [ ! -d "$DATA/client" ]; then
        [ -n "$found" ] || fail "The internet address was not found. Add: --address IP"
        address="$found"
    elif [ -n "$found" ] && [ "$found" != "$(setting address)" ]; then
        echo "Note: players are told the address $(setting address), but this computer now seems to be $found."
        echo "If that is right, run: sudo free-realms-install --address $found   and send new invites."
    fi
fi
[ "$access" = private ] || [ -z "$address" ] || flags+=("--$access" --address "$address")
if [ -n "$game" ]; then
    install -m 600 -o "$ACCOUNT" -g "$ACCOUNT" "$game" "$work/game-files.frgame"
    flags+=(--game "$work/game-files.frgame")
fi
ready=yes
if ! server setup "${flags[@]}"; then
    [ -f "$DATA/server.conf" ] && [ ! -d "$DATA/client" ] && [ -z "$game" ] || fail 'The server is not ready. What to do is written above.'
    ready=no
fi

# ---- only the ports players need, and SSH
if [ "$firewall" = yes ]; then
    say 'Firewall'
    game_port="$(setting game_port)" login_port="$(setting login_port)" account_port="$(setting account_port)"
    if command -v netfilter-persistent >/dev/null && [[ "$(ufw status 2>/dev/null)" != 'Status: active'* ]]; then
        # Oracle Cloud's images: their own rules also protect the disk connection, so only add to them.
        for rule in "udp $game_port" "udp $login_port" "tcp $account_port"; do
            read -r kind port <<<"$rule"
            iptables -C INPUT -p "$kind" --dport "$port" -j ACCEPT 2>/dev/null || iptables -I INPUT 1 -p "$kind" --dport "$port" -j ACCEPT
        done
        netfilter-persistent save
    else
        ssh_ports="$(sshd -T 2>/dev/null | awk '$1 == "port" { print $2 }' || true)"
        for port in ${ssh_ports:-22}; do ufw allow "$port/tcp" >/dev/null; done
        ufw allow "$game_port/udp" >/dev/null
        ufw allow "$login_port/udp" >/dev/null
        ufw allow "$account_port/tcp" >/dev/null
        ufw --force enable
    fi
fi

if [ "$ready" = no ]; then
    swapped=no
    cat <<'END'

Almost done. One step is left: the server needs a few files from your own copy of the game.
  1. On your home PC:   freerealms-server export-game
  2. Copy the file game-files.frgame to this server (scp).
  3. On this server:    sudo free-realms-install --game-files game-files.frgame
END
    exit 0
fi

say 'Starting'
systemctl enable --quiet --now free-realms-backup.timer
systemctl enable --quiet "$SERVICE"
systemctl reset-failed "$SERVICE" 2>/dev/null || true
started=yes
systemctl start "$SERVICE"
for _ in $(seq 150); do
    server status >"$work/status.txt" 2>&1 || true
    if grep -q ' is running\.$' "$work/status.txt"; then
        swapped=no
        cat "$work/status.txt"
        cat <<'END'

Your server runs, also after a restart, and is backed up every night at 04:30.
  Invite a friend:      freerealms-server invite NAME
  Is it all right?      freerealms-server status      freerealms-server doctor
  Update it:            sudo free-realms-install
END
        [ -z "$game" ] || echo "You can delete $game now."
        exit 0
    fi
    sleep 1
done
journalctl -u "$SERVICE" -n 30 --no-pager -o cat >&2 || true
fail 'The server did not start. What it said is above.'
