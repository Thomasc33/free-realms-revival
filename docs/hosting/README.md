# Rent a server for your realm

This guide is for people who have never rented a server. You need about an hour, a payment card for the provider, and
your own copy of the game, installed by the launcher on a Windows PC.

Do you only want to play with friends for an evening? Use **Host** in the launcher instead: it is free and easier.

This is an unofficial fan project, not affiliated with Daybreak Game Company or Sony.

> **New and only partly tested.** The first installation ran on a real Ubuntu 24.04 system in a virtual machine at home, not
> yet at any provider named here. Updating, going back after a bad update and the nightly backup were only tried in a
> simulation, not on a real rented server. Nobody has played on one from outside yet.
> It needs a server release newer than 0.5.1.

## 1. Choose a provider

You need a computer with **2 GB of memory**, an **Intel or AMD processor (x86-64)**, 20 GB of disk and **Ubuntu 24.04**.
The releases after 0.5.1 also have a server for ARM processors (aarch64), and the installer takes it by itself. Nobody has tried
it yet, so choose Intel or AMD.

| Provider | Choose | About, per month | Good to know |
|---|---|---|---|
| [Hetzner](Hetzner.md) | CX23, 4 GB | €6 + tax | cheapest, but often sold out |
| [DigitalOcean](DigitalOcean.md) | Basic, 2 GB | $12 | simple, one fixed price |
| [AWS](AWS.md) | Lightsail, 2 GB | $12 | fixed price; more steps |
| [Google Cloud](Google-Cloud.md) | e2-small, 2 GB | $18 + traffic | many settings |
| [Oracle Cloud](Oracle-Cloud.md) | E4 Flex, 1 OCPU, 2 GB | $21 | its free computers are too small, or ARM |
| [Azure](Azure.md) | B1ms, 2 GB | $21 + traffic | many settings |

Prices were looked up on 23 December 2026, without tax. Each page names its source. **They change: trust the price that
the provider shows you before you click.** You pay for as long as the computer exists, also when it is switched off.

Do you know Docker? Then see [Docker](Docker.md).

## 2. Get the files from your game

The server needs a few files from your own copy of the game. We may not give them to you, so you bring them.

1. On your Windows PC, get `free-realms-server-windows-x86_64.zip` from our
   [download page](https://thomasc33.github.io/free-realms-revival/download.html) and unpack it.
2. Open the folder with `freerealms-server.exe`, right-click an empty spot, and choose **Open in Terminal**.
3. Type:

   ```powershell
   .\freerealms-server export-game
   ```

This makes `game-files.frgame` (about 5 MB). Your game is not changed. The file is for your own server: do not pass it on.

If the game is not found, add its folder: `--game "D:\Games\Free Realms"`.

**Card duels between two players** need the card scripts of your game, and `game-files.frgame` brings them. If yours was
made by an older version, players are told that card duels are not open on this realm yet, and the server's log says why
once at the start (`card_rules_unavailable`). Make the file again and install it as before. You can also copy the folder
`tcg/data/archetypes` from your game (six files, under 2 MB) to any place the server may read, and name that place in the
server's environment: `FREEREALMS_CARD_SCRIPTS=/path/to/archetypes`.

## 3. Make your key

You sign in to your server with a key file, not with a password. In the same window:

```powershell
ssh-keygen -t ed25519
Get-Content $HOME\.ssh\id_ed25519.pub
```

Press Enter at the first question, and choose a password for the key at the second. If it says that the file already
exists, answer `n`: you have a key. The last command shows one line that starts with `ssh-ed25519`. This is the
**public** half. The provider asks for it. Never give anyone the file without `.pub`.

## 4. Rent the computer

Open the page of your provider from the table and follow it. Then come back with the **address** of your server, four
numbers like `203.0.113.7`.

Most providers have a box called "user data" or "cloud-init". There you paste all of
[cloud-init.yaml](../../packaging/cloud/cloud-init.yaml) (use the copy button on GitHub). It installs the server for you.

## 5. Start your realm

Wait ten minutes after you made the computer. Then, in the window from step 2, with your own address:

```powershell
scp game-files.frgame ubuntu@203.0.113.7:
ssh ubuntu@203.0.113.7
```

At DigitalOcean and Hetzner, write `root` in place of `ubuntu`. The first time it asks whether you trust the computer:
type `yes`. You are now typing on your server:

```sh
cloud-init status --wait
sudo free-realms-install --game-files game-files.frgame
```

When it says **Your server runs**, invite yourself and your friends, each with their own name:

```sh
freerealms-server invite pip
```

Send each friend what it prints. They paste it in the launcher under **Join**. Do more than three friends share one internet
connection? If only invited names can join, which is the usual setting here, all of them get in. Ten failed tries
with new names, such as mistyped ones, make that connection wait: then one more try every 20 minutes.

**No box for cloud-init?** Then install it by hand in the window on your server, in place of the two commands above:

```sh
curl -fLO https://raw.githubusercontent.com/Thomasc33/free-realms-revival/main/packaging/cloud/install.sh
sudo bash install.sh --name "My Realm" --game-files game-files.frgame
```

## Looking after it

| You want to | Type on the server |
|---|---|
| see whether it runs | `freerealms-server status` |
| find out what is wrong | `freerealms-server doctor` |
| become the admin, after you joined once | `freerealms-server admin add YOUR-NAME` |
| update to the newest version | `sudo free-realms-install` |
| read what players reported about others | `freerealms-server reports` |
| make a backup now | `sudo free-realms-backup` |
| stop, start | `sudo systemctl stop free-realms-server`, or `start` |
| see what it says | `journalctl -u free-realms-server -f` |
| change the name | `sudo free-realms-install --name "New Name"` |

If anyone may join (`accounts = anyone` in `server.conf`), three new accounts can be made from one internet connection at
once, then one more every 20 minutes. The next player reads how long to wait, and your server window says that somebody
had to. For a large family or a club, change the number in `server.conf`, 1 to 50, and start the server again:

```
new_accounts_per_address = 10
```

A file without this line means three. Players who already have an account never wait. If you ever go back to version
0.7.1 or older by hand, delete this line first: those versions do not know it and do not start with it.

All other commands are in [Host a server from the command line](../Host-from-the-command-line.md).

**Update it often.** An update downloads the new version, checks our signature, makes a backup, and keeps your players and
settings. If the new version does not start, or the update is cut off by a lost connection or a restart, the old one comes back with your players.
One case needs you: if the power fails in the first minutes after a new version was started, and that version never runs, it stays. Your players are safe
in the backup, and the next release repairs it.
An update never changes this computer's firewall. If you want it set up again, add `--firewall`.

**Backups.** Every night at 04:30 (the server's clock, usually UTC) the server stops for a moment and copies its players, settings and keys. Players who are online
are told one minute before. It keeps the newest 14 copies, but on the same computer. **If that is gone, they are gone too.** So
fetch a copy now and then. On the server:

```sh
sudo tar -czf my-backup.tar.gz -C /var/lib/free-realms-server/backups .
sudo chown "$USER" my-backup.tar.gz
```

and on your PC `scp ubuntu@203.0.113.7:my-backup.tar.gz .` Keep it private: it holds your server's secret keys.

**To bring a copy back**, look up its name and use it in place of the one below:

```sh
sudo ls /var/lib/free-realms-server/backups
sudo systemctl stop free-realms-server
freerealms-server restore backups/freerealms-backup-2026-12-23-043000
sudo systemctl start free-realms-server
```

Is it on your PC, and the server is a new one? Set the new server up first, copy the file there with `scp`, and unpack it with
`sudo tar -xzf my-backup.tar.gz -C /var/lib/free-realms-server/backups`. The copy also brings back the old address, so finish with
`sudo free-realms-install --address NEW-ADDRESS` and send new invites.

**The address changed?** Send new invites after `sudo free-realms-install --address NEW-ADDRESS`.

## Staying safe

- Only four ports are for everyone: **UDP 20041**, **UDP 20042**, **TCP 20043** and **TCP 17782** (the card game). Port 22 (SSH) is for you alone: allow
  only your own home address. If your home address changes, change that rule.
- Was your server set up with version 0.6.1 or older? Then TCP 17782 is still closed, and the players who join cannot play cards. Open it in
  your provider's firewall, and on the server with `sudo ufw allow 17782/tcp` (not on Oracle Cloud: see [its page](Oracle-Cloud.md)).
- Only people you invited can make an account.
- What the game sends is not scrambled: others on the way could read the chat. See
  [Who may join](../Host-from-the-command-line.md#who-may-join).
- Turn on two-step sign-in for your provider account. Someone who gets in there can spend your money.
- **Set a budget alert on the first day.** Each provider page says where. An alert only sends a mail: it does not stop
  the costs.
- A free trial ends. The AWS, Google and Oracle pages say when, and what happens to your server then.

**For friends only, without open ports:** put [Tailscale](https://tailscale.com) on the server and on every friend's PC, then run
`sudo free-realms-install --friends --address TAILSCALE-ADDRESS`. Then you can remove the three game ports from the provider's
firewall.

## How much it needs

Measured on 23 December 2026 with this version and the real world content, **on a Mac with an M4 Pro, not on a rented computer**. The
players were ten test programs that walked and chatted for nine minutes. They did not fight or play minigames, and real players may need more.

| | Nobody playing | Ten players |
|---|---|---|
| Memory | about 800 MB, and 940 MB for a moment at the start | about 850 MB |
| Processor | at most a few percent of one core | about 20% of one core |
| Traffic to the players | almost none | about 20 to 40 MB per player for each hour |

- **Memory:** 1 GB is too small. 2 GB is right, also for ten players: the system needs its part too.
- **Processor:** the core of a cheap rented computer is several times slower than the one we measured on. Such computers also share their
  processor, and slow down when they are busy for hours. We expect them to be fine for a few friends (this is a guess, not a measurement). If the game
  stutters with ten players, change to a type with 2 full processors. Your players and settings stay.
- **Traffic:** ten players for three hours every day come to about 20 to 40 GB per month. That fits in what most providers include.
- **Disk:** about 0.7 GB for the server and its world, plus Ubuntu and the backups.

## Stop paying

Fetch a last backup, then follow **Delete everything** on the page of your provider. Switching the computer off is not
enough. Look at the bill again a few days later: it must stay at zero.
