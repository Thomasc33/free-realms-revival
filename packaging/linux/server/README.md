# Free Realms Revival server for Linux

Unofficial fan project. For people who host a realm on 64-bit Linux (glibc 2.35 or newer: Ubuntu
22.04, Debian 12 or later). Players do not need this. There is one archive for PCs (`x86_64`) and one for 64-bit
ARM (`aarch64`); `uname -m` says which you have.

**Tested** on a PC with Ubuntu 22.04 for every packaging build: install, `setup`, `run`, `status`, `invite`, `stop`,
and the systemd service, with the real world content. The same test exists for ARM and has not run yet. **Not tested:** real players with the real game on a
Linux server. The tests may not have the game, so they use made-up tables in its place.

## Install

You need `python3`, `openssl` 3 and a copy of your own game folder (the one with `FreeRealms.exe`,
from a PC where the launcher installed it). This archive holds no game files.

```sh
sudo tar -xzf "free-realms-server-linux-$(uname -m).tar.gz" -C /opt --no-same-owner
sudo useradd --system --home-dir /var/lib/free-realms-server --shell /usr/sbin/nologin free-realms
sudo install -d -m 700 -o free-realms -g free-realms /var/lib/free-realms-server

cd /opt/free-realms-server
sudo -u free-realms python3 prepare.py /var/lib/free-realms-server
sudo -u free-realms bin/freerealms-server setup --yes --data /var/lib/free-realms-server \
    --name "My Realm" --game /path/to/game/folder
```

`prepare.py` downloads the world content (about 650 MB) and accepts only files the release key signed. `setup`
copies what the server needs from your game, makes the server's secrets and writes `server.conf`. The user
`free-realms` must be able to read the game folder. Without `--yes`, `setup` asks questions instead.

A new server is private: only this computer can join. To change that, stop it and run `setup --friends` or
`setup --public --address YOUR-INTERNET-IP`. Read "Who may join" in the
[hosting guide](https://github.com/Thomasc33/free-realms-revival/blob/main/docs/Host-from-the-command-line.md) first.

## Run

```sh
sudo cp free-realms-server.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now free-realms-server
journalctl -u free-realms-server -f
```

One service runs both the game server and the login server, and starts either again if it crashes. It has no
privileges, sees a read-only system and no home folders, and can write only to `/var/lib/free-realms-server`.
All three programs together may use 2.5 GB of memory.

## Invite and manage

```sh
cd /opt/free-realms-server
sudo -u free-realms bin/freerealms-server status
sudo -u free-realms bin/freerealms-server invite pip
sudo -u free-realms bin/freerealms-server admin add YOUR-NAME
```

`invite` prints what your friend pastes into the launcher. `admin add` works after you have joined once; nobody
is an admin before that. `freerealms-server help` lists all commands.

**Backup:** `sudo systemctl stop free-realms-server`, then `freerealms-server backup` as above. It holds secret keys.

**Update:** stop the service, make a backup (nothing goes back without it), unpack the new archive over the old one, run `prepare.py` again, start the service.
