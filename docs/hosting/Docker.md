# Run the server with Docker

For people who already use Docker, on an x86-64 Linux computer with 2 GB of memory. If Docker is new to you, the
[normal way](README.md) is easier.

> **Not tested yet.** Nobody has built this image or started it. Only its start script was tried, outside a container.

This always makes a **public** server, for invited players only. For friends on a VPN, use the normal way.

1. Get a copy of this repository on the server, and make the file with your game's data as in
   [step 2 of the guide](README.md#2-get-the-files-from-your-game).
2. Prepare the folder:

   ```sh
   cd packaging/cloud/docker
   mkdir import
   cp ~/game-files.frgame import/
   chmod 644 import/game-files.frgame
   printf 'ADDRESS=%s\nSERVER_NAME=%s\n' 203.0.113.7 'My Realm' > .env
   ```

   `ADDRESS` is the internet address of this computer.
3. Start it. The first start downloads the world, about 650 MB.

   ```sh
   docker compose up -d --build
   docker compose logs -f
   ```

4. Invite people. Other commands go the same way:

   ```sh
   docker compose exec server freerealms-server invite pip
   docker compose exec server freerealms-server status
   ```

Open **UDP 20041**, **UDP 20042**, **TCP 20043** and **TCP 17782** (the card game) in your provider's firewall, and nothing else. Docker goes around `ufw`, so a rule there
does not close a port that Docker opened.

**Backup:** there is none by itself. The server must be stopped for it:

```sh
docker compose stop
docker compose run --rm server backup
docker compose up -d
docker compose cp server:/data/backups ./my-backups
```

**"Two worlds are in /data"?** A restore was cut off, and you choose the world. The server starts again and again until then, so
stop it, and open a shell in its folder:

```sh
docker compose logs --tail 30
docker compose stop
docker compose run --rm --entrypoint sh server
```

The log shows the steps for each world. In that shell, `freerealms-server doctor` shows them again. Type the `mv` lines for the
world you want, then `exit`, then `docker compose up -d`.

**Update:** always make a backup first, because nothing goes back by itself here. Note the version you have:

```sh
docker compose exec server cat /opt/free-realms-server/VERSION
docker compose stop
docker compose run --rm server backup
docker compose build --pull --no-cache
docker compose up -d
docker compose logs -f
```

The build takes only a release that our key signed. We do not publish a ready image, and yours must not be published with your `import` folder or
volume: they hold game files and secret keys.

**The new version does not work?** Go back to the old one and to the backup that you made before the update. An old version may not understand newer saves,
so do both. Write the old version in the file `.env`, for example `VERSION=v0.6.0`, and use the folder that `backup` named:

```sh
docker compose stop
docker compose build --no-cache
docker compose run --rm server restore /data/backups/freerealms-backup-2026-12-23-120000
docker compose up -d
```

What happened in the game since that backup is lost. Later, remove the line `VERSION=` to update again.

**Stop:** `docker compose stop` saves every character. It may take 90 seconds: do not use `kill`.

**Delete everything:** `docker compose down --volumes` also deletes your players.
