# Host a server from the command line

`freerealms-server` runs a Free Realms Revival server without the launcher, on Windows, Linux or a Mac. It is for a
computer that stays on, such as a spare PC or a rented server. To play with friends for an evening, use **Host** in
the launcher: that is easier.

**Never rented a server before?** [Rent a server for your realm](hosting/README.md) goes through it step by step.

This is an unofficial fan project, not affiliated with Daybreak Game Company or Sony.

> This is new. It was tested on Windows, on one computer, without friends on other computers. On Linux automatic tests
> run it on Ubuntu, but nobody has played on it with the real game yet. On a Mac it was
> started and stopped on one computer with Apple Silicon. The same game servers, started there by the launcher, carried
> one player with the real game for a few minutes. Nobody has joined a Mac server from another computer, and no Intel Mac
> has run it.

## What you need

- **The server download** for your system, from our
  [download page](https://thomasc33.github.io/free-realms-revival/download.html). Unpack all of it and keep its files
  together: the programs only work with others from the same version.
- **Your own copy of the game**, installed by the launcher. The server copies a few things out of it: some
  tables from the `Resources` folder, the English text and a login key. We may not give you these. Your game is never changed.
- **The world content.** The Windows and Mac downloads have it. On Linux, `prepare.py` in the server download fetches it (about
  650 MB).

## Windows

Unpack `free-realms-server-windows-x86_64.zip`, then open PowerShell in the folder with the programs.

```powershell
.\freerealms-server setup
.\freerealms-server run
```

`setup` asks what your server is called and who may join. It finds the launcher's game by itself. If your game is
somewhere else, add `--game "D:\Games\Free Realms"`.

Keep the window open while people play. **Ctrl+C** saves everything and stops. Type other commands in a second window.

The download leaves out the shape of the land (570 MB). Without it creatures may walk through hills. If the launcher on
this computer has played once, `setup` copies the land from it. Otherwise copy the folder
`%LOCALAPPDATA%\FreeRealmsExpanded\server\terrain` from a computer that has it into your server folder.

**To update:** stop the server and make a backup first. Once somebody has played on the new version, the old one no longer
opens their character, so this backup is the only way back.

```powershell
.\freerealms-server stop
.\freerealms-server backup
```

Then unpack the new download over the old one, and bring in the new world content. Your players and settings stay.

```powershell
.\freerealms-server setup --yes --content content
```

## Mac

The download is `free-realms-server-macos-universal.zip`, for Apple Silicon and Intel, macOS 11 or later. It needs no Wine
and no Rosetta 2. It is new: v0.5.1 and older versions have no Mac server.

Apple has not checked these programs, so macOS stops them the first time. `READ-ME-FIRST.txt` in the download says how
to check the file and how to allow the programs. Nobody has tried those steps with a downloaded file yet. In Terminal,
in the unpacked folder:

```sh
./freerealms-server setup --game "/path/to/your/game/folder"
./freerealms-server run
```

The game folder is the one with `FreeRealms.exe`; `setup` does not find it by itself on a Mac. The land is left out, as
in the Windows download. A Mac that sleeps stops the realm; `caffeinate -i ./freerealms-server run` keeps it awake.

## Linux

Unpack the server download in `/opt`, and copy your game folder (the one with `FreeRealms.exe`) to the server. Then:

```sh
sudo useradd --system --home-dir /var/lib/free-realms-server --shell /usr/sbin/nologin free-realms
sudo install -d -m 700 -o free-realms -g free-realms /var/lib/free-realms-server

cd /opt/free-realms-server
sudo -u free-realms python3 prepare.py /var/lib/free-realms-server
sudo -u free-realms bin/freerealms-server setup --data /var/lib/free-realms-server --game /path/to/game/folder
sudo -u free-realms bin/freerealms-server run --data /var/lib/free-realms-server
```

It refuses to run as root. To start it with the computer, use the systemd service from the download. It runs without
any privilege and can write only to the server's own folder:

```sh
sudo cp free-realms-server.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now free-realms-server
journalctl -u free-realms-server -f
```

`sudo systemctl stop free-realms-server` saves everything first. If you write your own service, keep its
`KillMode=mixed` and `TimeoutStopSec=90`: they give the server time to save.

## How to type the commands

The examples below are short. On Windows, in PowerShell, put `.\` in front: `.\freerealms-server status`. On a
Mac, put `./` in front. On Linux, with the setup above, run them as the server's own user:

```sh
sudo -u free-realms /opt/free-realms-server/bin/freerealms-server status
```

## Who may join

A new server is private: only this computer can join. Stop the server, change it with `setup`, and run it again.

| Command | Who can reach it |
|---|---|
| `freerealms-server setup --private` | only this computer |
| `freerealms-server setup --friends` | your home network, or a VPN such as Tailscale. **Best for friends** |
| `freerealms-server setup --public --address YOUR-INTERNET-IP` | everyone on the internet |

Before you go public, know this:

- Everyone who joins can see your internet address.
- Strangers and bots will try the ports, day and night, and someone can flood your connection.
- What the old game sends is not scrambled.
- Use a rented server or a spare computer, not the one with your photos and passwords.

Open only these ports, and nothing else: **UDP 20041**, **UDP 20042**, **TCP 20043** and **TCP 17782**. The last one is for the
card game: if it stays closed, players who join cannot play cards, and the rest works.

On a public server only people you invited can make an account. `setup --anyone` changes that.

## Invite a friend

```sh
freerealms-server invite pip
```

This lets someone make an account with the name `pip`, and prints what to send them. They paste it in the launcher.
The launcher then shows a fingerprint. It must be the same as the one you see.

## While it runs

```sh
freerealms-server status
freerealms-server players
freerealms-server say "Party at the castle!"
freerealms-server kick "Robin Tester"
freerealms-server ban "Robin Tester" --minutes 60 --reason "Be kind"
freerealms-server unban "Robin Tester"
freerealms-server stop
```

`freerealms-server help` lists every command. If your server is not in the usual folder (see the end of this page),
add `--data FOLDER` to each one, or set `FREEREALMS_SERVER_DATA` once.

## Be the admin

Nobody is an admin at first. Join your server once, then:

```sh
freerealms-server admin add YOUR-NAME
freerealms-server cheat "coins 1000"
```

An admin can do everything, so do not give this to people you do not know well. `cheat` works on your own character,
and only while you are playing.

## Choose the rules

`setup` asks whether you want to change the rules. You can also name single ones, with the server stopped:

```sh
freerealms-server setup --yes --cheats on --starting-coins 500 --starting-station-cash 100 --xp-rate 200
```

| In `server.conf` | Flag | What it does |
|---|---|---|
| `cheats` | `--cheats on` or `off` | `off` (the start): only admins can cheat. `on`: see below. |
| `starting_coins` | `--starting-coins N` | Coins of a new character, 0 to 1000000. Empty, or `game`: the usual game (none). |
| `starting_station_cash` | `--starting-station-cash N` | The same for Station Cash. Empty, or `game`: the usual small welcome. |
| `coin_rate`, `xp_rate` | `--coin-rate N`, `--xp-rate N` | Coins and XP earned by playing, in percent: 100 is the usual game, 200 is double, 1000 is the most. Trades, sales, refunds and codes stay as they are. |

A character gets its start once, when it first enters the world. That includes a character made before you set the
numbers that never entered. A character that already played never gets it, also when its old save holds only pets or
houses, and changing the numbers later changes nothing for it. A player who deletes a
character and makes a new one gets a new start, so large numbers can be collected that way.

**With cheats on,** every player can type these in the chat, for their own character only:

- `realm level 10` sets the level of the job they are using
- `realm coins 500` gives coins
- `realm give 5` or `realm give 5 2` gives an item by its number
- `realm goto NAME`, `realm goto X Z` or `realm goto X Y Z` moves them within the zone, to a character of the game
  or a place

They cannot do anything to another player, find or follow one, or use an admin's or moderator's powers. They can
still trade or give away what they made this way, as with anything they own.

**Cheats leave a mark that stays.** From the first start with cheats on, `status` and your entry in the public list
say "cheats have been used" about this world, also after you turn them off, restore an older backup or
import a world. A character that used a cheat is marked too, admins included: see the last column of `players --all`. The marks are
plain files on your computer. They help an honest host tell players the truth; they are not proof, because anyone
can change their own server and its files.

## Rude words

New characters and guilds cannot have a rude name. In chat, letters, guild messages and the texts of listed houses, rude
words become stars: the message still arrives, and nobody is punished. To add words, or to allow one, make a text file
`name-filter.txt` in the `state` folder of your server folder, with one word on each line:

```text
turnip
*turnip
!scunthorpe
```

`turnip` counts when it stands alone, `*turnip` also inside other words, and `!` allows a word. Digits for letters and
doubled letters make no difference, nor do spaces between single letters. The file counts at once, without a restart.
Names and texts that are already saved stay as they are. The words that are always there are in
`prototype/osfr-tools/data/name_filter.txt`.

## Player reports

A player can report another one: in the old game with a click on the name in the chat, or with `/report NAME`. The phone
app has a page for it. The player is told whether the report was kept. The other one is not told, and nobody is punished
by a report: you decide.

```sh
freerealms-server reports
freerealms-server reports --all
```

It shows who reported whom, when and why, and the last lines that person wrote to the reporter lately: up to 30 private
ones and 30 others, as they were written, without stars. The lines come from the server, not from the reporter, so
nobody can make them up. What a player wrote always stands behind a `>`, and `[...]` in it means that the middle of a
line of more than 500 characters is left out. "The server remembers no lines" does not mean that nothing was written: it
forgets them an hour after the last one, and when it restarts.

To keep somebody out, use the account number from the report. It stays right when the character was deleted or renamed; a
name may belong to somebody else by now.

```sh
freerealms-server ban --account 12
```

`mute`, `kick`, `unban` and `unmute` take `--account` too. A number in a report is never given to somebody else, also when
you restore an old backup. An account made after that backup is gone then, and so is a ban on it.

- Look now and then: the server does not tell you about a new report.
- Each account can send five reports an hour.
- A report is deleted after 90 days while the server runs, or earlier when there are very many: then the oldest of whoever
  sent the most. A clock that jumps ahead deletes nothing at once.
- "Reports cannot be read" means that lines in the file are damaged or from a newer version. They stay in the file, also
  after 90 days, until you repair or delete them. If they fill the file (8 MB), new reports are lost; the list says so.
- To delete all reports, stop the server and delete everything in the `reports` folder in your server folder.
- **Keep them to yourself.** They hold private messages, perhaps of children, and account numbers. They are in no backup,
  no log and not in the public list.
- If somebody asks a child for pictures, an address or a meeting, keep a copy of the report and tell the police.

A server that you host with the launcher takes reports too. Read them on its **Host** page: the button there says how many
there are, also while your realm does not run.

## Mods

Mods change your world, and can give players new pictures and sounds. They go in the `mods` folder of your server
folder and count from the next start.

```sh
freerealms-server mods
freerealms-server mods new my-first-mod
freerealms-server mods off my-first-mod
freerealms-server mods on my-first-mod
```

[Make and use mods](Modding.md) explains how to make one, and how players get its pictures.

## Backups

Stop the server first.

```sh
freerealms-server stop
freerealms-server backup
freerealms-server restore FOLDER
```

`backup` prints the folder it made. It holds the server's secret keys: keep it to yourself.
`restore` deletes nothing: the world that was here moves into `backups`, and it says where. If it is cut off, for
example by a power cut, `run` or `setup` finishes it or puts the earlier world back. If two worlds are then in the
folder, it changes nothing and prints the steps to keep either. `doctor` only looks: it never moves a world.
Do not go back to an older version while a restore is unfinished: its `restore` deletes the earlier world in `state.previous`.

## Bring your launcher world along (Windows)

Close the game, then import into a new server:

```powershell
.\freerealms-server setup --import launcher
```

The launcher's world stays as it is; this makes a copy. On your new server you sign in with another key. Join it with
the name `local`, copy the public key the launcher shows, and allow it:

```powershell
.\freerealms-server allow-key local KEY
```

A server made here cannot be turned into a launcher world.

## When something is wrong

```sh
freerealms-server doctor
```

It checks the programs, the game data, the ports, the folder's permissions and the clock, and says what to do. More
details are in the `logs` folder.

| Where | Server folder |
|---|---|
| Windows | `%LOCALAPPDATA%\FreeRealmsServer` |
| Mac | `~/Library/Application Support/FreeRealmsServer` |
| Linux | `/var/lib/free-realms-server` if you made it there, else `~/.local/share/free-realms-server` |

`server.conf` in that folder holds your settings, in plain text. **Never send anyone the `keys`, `state` or `reports` folder.**

## Get on the public list

Only for public servers. Your address and your GitHub name become public.

First read the [server operator terms](Server-operator-terms.md): you sell nothing, and donations go only towards
the real hosting costs and bring no benefit in the game. They are a condition of the list, not of the program.
`--accept-terms` says that you accept them.

```sh
freerealms-server registry-entry --owner YOUR-GITHUB-NAME --region EU --accept-terms --description "Everyone is welcome"
```

It prints a file for the `servers` folder of this repository. Add it with a pull request.

The file also says your rules: cheats, the start and the rates. Players see them in the launcher as "The host says".
When you change the rules, make the file again and send the change.
