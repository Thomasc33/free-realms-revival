# Rent a server for your realm

This guide is for people who have never rented a server. You need about an hour, a payment card for the provider, and
your own copy of the game, installed by the launcher on a Windows PC.

Do you only want to play with friends for an evening? Use **Host** in the launcher instead: it is free and easier.

This is an unofficial fan project, not affiliated with Daybreak Game Company or Sony.

> **New and only partly tested.** The setup ran on a real Ubuntu 24.04 system in a virtual machine at home, not yet at
> any provider named here. It needs a server release newer than 0.5.1.

## 1. Choose a provider

You need a computer with **2 GB of memory**, an **Intel or AMD processor (x86-64)**, 20 GB of disk and **Ubuntu 24.04**.
There is no version for ARM processors yet.

| Provider | Choose | About, per month | Good to know |
|---|---|---|---|
| [Hetzner](Hetzner.md) | CX23, 4 GB | €6 + tax | cheapest, but often sold out |
| [DigitalOcean](DigitalOcean.md) | Basic, 2 GB | $12 | simple, one fixed price |
| [AWS](AWS.md) | Lightsail, 2 GB | $12 | fixed price; more steps |
| [Google Cloud](Google-Cloud.md) | e2-small, 2 GB | $18 + traffic | many settings |
| [Oracle Cloud](Oracle-Cloud.md) | E4 Flex, 1 OCPU, 2 GB | $21 | its free computers do not fit yet |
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

This makes `game-files.frgame` (about 3 MB). Your game is not changed. The file is for your own server: do not pass it on.

If the game is not found, add its folder: `--game "D:\Games\Free Realms"`.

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

Send each friend what it prints. They paste it in the launcher under **Join**.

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
| make a backup now | `sudo free-realms-backup` |
| stop, start | `sudo systemctl stop free-realms-server`, or `start` |
| see what it says | `journalctl -u free-realms-server -f` |
| change the name | `sudo free-realms-install --name "New Name"` |

All other commands are in [Host a server from the command line](../Host-from-the-command-line.md).

**Update it often.** An update downloads the new version, checks our signature, makes a backup, and keeps your players and
settings. If the new version does not start, the old one comes back.

**Backups.** Every night at 04:30 (the server's clock, usually UTC) the server stops for a moment and copies its players, settings and keys. Players who are online
are told one minute before. It keeps the newest 14 copies, but on the same computer. **If that is gone, they are gone too.** So
fetch a copy now and then. On the server:

```sh
sudo tar -czf my-backup.tar.gz -C /var/lib/free-realms-server/backups .
sudo chown "$USER" my-backup.tar.gz
```

and on your PC `scp ubuntu@203.0.113.7:my-backup.tar.gz .` Keep it private: it holds your server's secret keys. To bring a copy
back, stop the server and use `freerealms-server restore FOLDER`.

**The address changed?** Send new invites after `sudo free-realms-install --address NEW-ADDRESS`.

## Staying safe

- Only three ports are for everyone: **UDP 20041**, **UDP 20042** and **TCP 20043**. Port 22 (SSH) is for you alone: allow
  only your own home address. If your home address changes, change that rule.
- Only people you invited can make an account.
- What the game sends is not scrambled: others on the way could read the chat. See
  [Who may join](../Host-from-the-command-line.md#who-may-join).
- Turn on two-step sign-in for your provider account. Someone who gets in there can spend your money.
- **Set a budget alert on the first day.** Each provider page says where. An alert only sends a mail: it does not stop
  the costs.

**For friends only, without open ports:** put [Tailscale](https://tailscale.com) on the server and on every friend's PC, then run
`sudo free-realms-install --friends --address TAILSCALE-ADDRESS`. Then you can remove the three game ports from the provider's
firewall.

## How much it needs

Measured on 23 December 2026 with server 0.5.0 and the real world content:

| | |
|---|---|
| Memory | about 750 MB with nobody playing. That is why 1 GB is too small and 2 GB is right |
| Disk | about 0.7 GB for the server and its world, plus Ubuntu |
| Processor | with nobody playing, less than 1% of one core of a desktop PC |

This was on Windows. It was not measured with players yet.

## Stop paying

Fetch a last backup, then follow **Delete everything** on the page of your provider. Switching the computer off is not
enough. Look at the bill again a few days later: it must stay at zero.
