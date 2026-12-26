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
#   --no-firewall          leave this computer's own firewall alone, now and at every update
#   --firewall             set it up again; without this an update never changes it
#   --fetch-only DIR       only download and check the release, into DIR (for the container image)
#   --recover              only undo an update that was cut off (systemd does this before a start)
#
# Nothing it downloads is used before the project's release key has vouched for it.
# SPDX-License-Identifier: AGPL-3.0-or-later
# shellcheck disable=SC2016 # some commands below are for another shell
set -euo pipefail
umask 022
export LC_ALL=C.UTF-8

REPOSITORY='Thomasc33/free-realms-revival'
# launcher/release-key.pub in the form openssl reads; packaging/cloud/cloud_init.py compares them.
KEY='MCowBQYDK2VwAyEAxN0g/fsSB5CURljsoRyzXVPd+g5y95dnr067MJacNg4='
APP=/opt/free-realms-server
DATA=/var/lib/free-realms-server
ACCOUNT=free-realms
SERVICE=free-realms-server
COMMAND=/usr/local/sbin/free-realms-install
# There while an update is under way: what brings the old version back, also after a power cut.
# It is outside $DATA, because root must never trust what the server's own user can change.
UNDO=$APP.undo
FIREWALL_CHOICE=/etc/free-realms-server.firewall

fail() {
    printf '\nStopped: %s\n' "$*" >&2
    exit 1
}
say() { printf '\n== %s\n' "$*"; }

self="$(readlink -f "$0")"
name='' access='' address='' game='' tag='' firewall='' fetch_only='' recover=no
while [ $# -gt 0 ]; do
    case "$1" in
        --public | --friends) access="${1#--}" ;;
        --no-firewall) firewall=no ;;
        --firewall) firewall=yes ;;
        --recover) recover=yes ;;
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
locked=no was_running=no

as_account() { (cd "$DATA" && runuser -u "$ACCOUNT" -- "$@" 9>&-); }
server() { as_account "$APP/bin/freerealms-server" "$@" --data "$DATA"; }

# The world is hundreds of MB, so it is kept as hard links: prepare.py replaces files, it never changes one.
remember() { # BACKUP-FOLDER or ''
    rm -rf "$UNDO.new"
    mkdir "$UNDO.new"
    cp -al "$APP" "$UNDO.new/program"
    printf '%s\n' "$1" >"$UNDO.new/backup"
    as_account sh -ec 'rm -rf run/undo; mkdir -p run/undo; for part in content terrain; do [ ! -d $part ] || cp -al $part run/undo/; done'
    sync
    mv "$UNDO.new" "$UNDO"
    sync
}

forget() { # the update is finished, or undone
    [ -d "$UNDO" ] || return 0
    rm -rf "$UNDO.old"
    mv "$UNDO" "$UNDO.old" || return 1
    rm -rf "$UNDO.old"
    as_account rm -rf run/undo
}

# Every step can be done again, so this may be cut off as well. The server must be stopped.
roll_back() {
    local backup
    echo 'Bringing the previous version back ...' >&2
    rm -f "$UNDO/started"
    backup="$(cat "$UNDO/backup")"
    if [ -d "$UNDO/program" ]; then
        { rm -rf "$APP" && mv "$UNDO/program" "$APP"; } || return 1
    fi
    install -m 644 "$APP/free-realms-server.service" /etc/systemd/system/ || return 1
    systemctl daemon-reload
    as_account sh -ec 'for part in content terrain; do [ ! -d run/undo/$part ] || { rm -rf $part; mv run/undo/$part $part; }; done' || return 1
    # The new version may have changed settings and saves, and only the backup is sure to fit the old one.
    if [ -n "$backup" ] && [ -d "$backup" ]; then
        server restore "$backup" --yes >&2 || return 1
    fi
    sync # what came back must be on the disk before the way back is gone
    forget
}

# shellcheck disable=SC2317,SC2329 # the trap below calls it
# Whatever goes wrong half way, the old programs come back and a server that ran runs again.
finish() {
    local code=$?
    trap '' HUP INT TERM PIPE # first, so that a second signal cannot skip the rest
    trap - EXIT
    set +e
    if [ "$code" -ne 0 ] && [ "$locked" = yes ]; then
        # The window may be gone, for example after a lost connection.
        { echo && echo >&2; } || exec >>/var/log/free-realms-install.log 2>&1
        if [ -d "$UNDO" ]; then
            # The new one may still run, or systemd may still be starting it again and again.
            systemctl stop "$SERVICE"
            if ! roll_back; then
                echo 'That did not work, so the server stays off. Is the disk full? Then run: sudo systemctl start free-realms-server' >&2
                was_running=no
            fi
        fi
        if [ "$was_running" = yes ]; then
            # After many failed starts systemd may refuse to try again until it is told to forget them.
            systemctl reset-failed "$SERVICE" 2>/dev/null
            systemctl start "$SERVICE"
        fi
    fi
    rm -rf "$work"
    exit "$code"
}
trap finish EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
trap '' PIPE # a closed connection without a terminal: the next message fails, and that ends in finish

update_command() { # the script of the installed release, for the next update
    [ ! -f "$APP/install.sh" ] || install -m 755 "$APP/install.sh" "$COMMAND"
}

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
[ -f "$self" ] || fail 'Save this script to a file first, then run: sudo bash install.sh'
# Only one install or backup at a time. A start of the server cannot wait for the install that causes it.
exec 9>/run/free-realms-server.lock
flock -w "$([ "$recover" = yes ] && echo 0 || echo 600)" 9 || fail 'A backup or another install is still running. Try again later.'
if [ -d "$UNDO" ]; then
    if [ -f "$UNDO/started" ]; then
        # Everything was in place. Players may have played since, so there is no way back.
        forget
    else
        say 'An update was cut off'
        [ "$recover" = yes ] || systemctl stop "$SERVICE"
        roll_back || fail 'The previous version could not be brought back. Is the disk full?'
        ! systemctl is-enabled --quiet "$SERVICE" 2>/dev/null || was_running=yes
    fi
fi
[ "$recover" = no ] || exit 0
locked=yes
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

[ -n "$firewall" ] || [ -f "$FIREWALL_CHOICE" ] || firewall=yes
missing=()
for tool in curl openssl python3; do command -v "$tool" >/dev/null || missing+=("$tool"); done
[ -s /etc/ssl/certs/ca-certificates.crt ] || missing+=(ca-certificates)
[ "$firewall" != yes ] || command -v ufw >/dev/null || command -v netfilter-persistent >/dev/null || missing+=(ufw)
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

# ---- the commands and services around it, before anything can be cut off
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
[ ! -d $UNDO ] || [ -f $UNDO/started ] || $COMMAND --recover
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
cat >/etc/systemd/system/free-realms-recover.service <<END
[Unit]
Description=Undo an update of the Free Realms Revival server that was cut off
ConditionPathExists=$UNDO
ConditionPathExists=!$UNDO/started

[Service]
Type=oneshot
ExecStart=$COMMAND --recover
END
# So the server never starts on half an update, whoever starts it.
mkdir -p "/etc/systemd/system/$SERVICE.service.d"
cat >"/etc/systemd/system/$SERVICE.service.d/recover.conf" <<END
[Unit]
Requires=free-realms-recover.service
After=free-realms-recover.service
END
[ "$self" -ef "$COMMAND" ] || install -m 755 "$self" "$COMMAND"
systemctl daemon-reload
if systemctl is-active --quiet "$SERVICE"; then
    say 'Stopping the server (it saves everything first)'
    was_running=yes
    systemctl stop "$SERVICE"
fi
if [ "$old" != "$new" ]; then
    backup=''
    if [ -n "$old" ] && [ -f "$DATA/server.conf" ]; then
        say 'Making a backup before the update'
        server backup >"$work/backup.txt"
        cat "$work/backup.txt"
        backup="$(sed -n 's/^Backup made: //p' "$work/backup.txt")"
    fi
    say "Installing version $new"
    rm -rf "$APP.new"
    cp -R "$work/free-realms-server" "$APP.new"
    chown -R root:root "$APP.new"
    if [ -n "$old" ]; then
        remember "$backup"
        rm -rf "$APP"
    fi
    mv "$APP.new" "$APP"
fi

say 'The world (about 650 MB the first time)'
as_account python3 "$APP/prepare.py" "$DATA" >"$work/prepare.txt" || fail 'The world could not be downloaded. Run this script again.'
tail -n 1 "$work/prepare.txt"

install -m 644 "$APP/free-realms-server.service" /etc/systemd/system/
systemctl daemon-reload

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
    if [ ! -f "$DATA/server.conf" ] || [ -d "$DATA/client" ] || [ -n "$game" ]; then fail 'The server is not ready. What to do is written above.'; fi
    ready=no
fi

# ---- only the ports players need, and SSH
# Only the first time, or when asked: after that the firewall is the owner's.
not_on() {
    echo "This computer's own firewall was left as it is: $1"
    echo "Your provider's firewall still guards the server. Open there only UDP $game_port, UDP $login_port, TCP $account_port and TCP $CARD_PORT."
    firewall='' # so that the next update looks again
}
ssh_ports() { # where SSH really listens; sshd's settings can say something else
    ss -H -ltnp | awk '/"sshd"/ && $4 !~ /^(127\.|\[::1\])/ { sub(/.*:/, "", $4); print $4 }'
    ! systemctl is-active --quiet ssh.socket || systemctl show --property=Listen --value ssh.socket | grep -oE '[0-9]+ \(Stream\)' | cut -d ' ' -f 1
}
# The server's own user can write server.conf, so root takes nothing but a port from it: the same range as in config.rs.
port_setting() { # KEY
    local value
    value="$(setting "$1")"
    if ! [[ "$value" =~ ^[1-9][0-9]{3,4}$ ]] || [ "$value" -lt 1024 ] || [ "$value" -gt 65535 ]; then
        fail "$1 in $DATA/server.conf must be a whole number from 1024 to 65535. The firewall was not changed. Correct it, then run this again."
    fi
    printf '%s' "$value"
}
CARD_PORT=17782 # the game goes there for the card game, whatever the other ports are: CARD_PORT in launcher/src/lib.rs
if [ "$firewall" = yes ]; then
    say 'Firewall'
    game_port="$(port_setting game_port)" # one line each: only then does a refusal stop the script
    login_port="$(port_setting login_port)"
    account_port="$(port_setting account_port)"
    ufw="$(ufw status 2>/dev/null || true)"
    if command -v netfilter-persistent >/dev/null && [[ "$ufw" != 'Status: active'* ]]; then
        # Oracle Cloud's images: their own rules also protect the disk connection, so only add to them.
        for rule in "udp $game_port" "udp $login_port" "tcp $account_port" "tcp $CARD_PORT"; do
            read -r kind port <<<"$rule"
            iptables -C INPUT -p "$kind" --dport "$port" -j ACCEPT 2>/dev/null || iptables -I INPUT 1 -p "$kind" --dport "$port" -j ACCEPT
        done
        netfilter-persistent save
    elif [[ "$ufw" != 'Status: active'* ]] && [[ "$(ufw show added)" == *$'\nufw '* ]]; then
        not_on 'it is off, but has rules of yours. Turn it on yourself with: sudo ufw enable'
    else
        ssh=''
        if [[ "$ufw" != 'Status: active'* ]]; then
            ssh="$(ssh_ports | sort -un || true)"
        fi
        if [ -n "$ssh" ] || [[ "$ufw" == 'Status: active'* ]]; then
            # A port that is set but not used yet would lock the owner out at the next restart.
            [ -z "$ssh" ] || ssh="$ssh $(sshd -T 2>/dev/null | awk 'tolower($1) == "listenaddress" && $2 !~ /^(127\.|\[::1\])/ { sub(/.*:/, "", $2); print $2 }' | sort -un || true)"
            for port in $ssh; do ufw allow "$port/tcp"; done
            ufw allow "$game_port/udp"
            ufw allow "$login_port/udp"
            ufw allow "$account_port/tcp"
            ufw allow "$CARD_PORT/tcp"
            ufw --force enable
        else
            not_on 'it is not clear which port you use for SSH, and you must not be locked out.'
        fi
    fi
fi
[ -z "$firewall" ] || echo "$firewall" >"$FIREWALL_CHOICE"

if [ "$ready" = no ]; then
    forget
    update_command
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
if [ -d "$UNDO" ]; then
    touch "$UNDO/started"
    sync
fi
systemctl start "$SERVICE"
for _ in $(seq 150); do
    server status >"$work/status.txt" 2>&1 || true
    if grep -q ' is running\.$' "$work/status.txt"; then
        forget
        update_command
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
