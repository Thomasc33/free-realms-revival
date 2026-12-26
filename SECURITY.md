# Security

## Report a problem privately

Found a way to harm a player or a host? Please do not open a public issue. On this repository's GitHub
page choose **Security**, then **Report a vulnerability**. Only the maintainers see it. Say what you did,
what happened and which version you used. This is a small volunteer project: we read every report, but
we cannot promise a date. Only the newest release gets fixes.

## What a problem report contains

**Report a problem** in the launcher is for everything that is not a security problem. Reports are public, for good.

- Your words and the kind of problem. If you tick **Add technical details**, also: the versions of the launcher, server and
  Windows, the name of your graphics card, how the last game ended, and up to 45 log lines. A log line is rebuilt from
  known, harmless parts: no chat, names or addresses.
- The launcher takes out what looks private: user folders, your Windows account and computer name, email and internet
  addresses, phone numbers, keys, tokens and passwords, your character names, and the servers you joined or host. It works by
  patterns and **can miss some**, so it shows you the exact text first and you can change it. Nothing leaves your PC before
  you press the button.
- **Open on GitHub** opens GitHub's form with your account. If this project runs a report service, the launcher can also send
  the report without an account. The service, at Cloudflare, sees your internet address like every website does; it
  keeps only a scrambled form of it, for a day, to stop floods ([relay/README.md](relay/README.md#what-protects-it)).
- Issues written on GitHub are cleaned after they are public. The old text stays in the issue's edit history until somebody
  deletes it there.

## What the launcher tells anybody by itself

- It asks GitHub for updates and news at each start. GitHub sees your internet address, like every website does.
- Only if you said yes to being counted: on a day you play it asks GitHub for one tiny file. The file's name tells which system you use and
  whether this is the first day we count you, or your first this week or this month. No name, no ID. GitHub sees your internet address here too. **Count me as a player** in Settings changes your answer
  ([docs/Player-Count.md](docs/Player-Count.md)).

## The short version

- Free Realms is a program from 2014 that nobody can repair. Treat every server run by someone you do
  not know as hostile.
- **What you do in the game is not encrypted.** The host, and others on the network, can read your chat.
- **The sandbox lowers the risk. It does not remove it.**
- **Nobody has checked the servers in the list.** Being listed only means a server answered.

## Advice for players

- Play with people you know, or on your own PC.
- Never type a real password, your real name or anything private into the game or into a server's pages.
  The game never needs a password: the launcher logs you in with a key that stays on your PC.
- Get the launcher only from this project's release page. A host never needs to send you a program or
  ask you to turn off your antivirus.
- If the launcher says it could not protect you, choose **Don't play** unless you know the host.
- Keep Windows and your graphics driver up to date. The sandbox depends on them.

## Advice for hosts

- For friends, use **Friends nearby** with a VPN such as Tailscale. Nothing is then open to the internet.
- **Internet** hosting shows your home's IP address to everyone who joins, and to everyone if you list it.
- Forward only the ports the Host page shows: UDP 20041 and 20042, and TCP 20043 and 17782.
  TCP 17782 is for the card game. If it stays closed, players who join cannot play cards; the rest works.
  **Never forward the admin port**, and never put the admin page behind a public proxy.
- Turn on **Only people I approve can join**. The first person to use an approved name keeps it, so tell
  each friend their name privately.
- People who join are plain players. A **test realm** lets everyone give themselves anything, for good.
- Someone determined can still knock a home server offline by flooding your connection.

## What a server can make your PC do

| What | Today |
|---|---|
| Change your game's files | Refused. Game files come only from the launcher's fixed sources. A patch manifest works only when it is served from your own PC, and must match its SHA-256. |
| Offer its own pictures and sounds (mods) | Only after you say yes in the launcher. Then it downloads them over `https` from the website it named, which sees your internet address. The file must match its SHA-256 and hold only pictures and sounds; the launcher checks each one. They go in a folder of their own that is emptied before each start. Nobody has looked at what they show. See [docs/Modding.md](docs/Modding.md#is-it-safe). |
| Send game data | Yes: this is how the game works, and where a flaw in the 2014 client could be used. That is why the sandbox exists. |
| Choose addresses the game connects to | Yes. It hands the game its world address, and the card window connects to the server you joined. |
| Open your web browser | Not through the game's old links: the launcher blanks or redirects them. |
| See your login key | No. It gets a public key and a one-time proof. The session token it issues is on the game's command line. |

## The sandbox

The game runs with a restricted, low-integrity Windows token, inside a job that ends with the launcher
(`launcher/src/sandbox.rs`). If it cannot be set up for someone else's server, the launcher asks you first.
Your own realm uses it too, but may start without it.

A game that has been taken over **cannot**:

- read files that only your Windows account may read, such as Documents, browser data and the launcher's keys;
- change its own program files, or write anywhere but its logs, its settings, its photos
  (`ImageCaptureOutput` in the game folder), the card game's own files, and a private folder that is emptied
  at every start. That also stops the game's own video button; Windows' Game Bar (Win+G) can record instead;
- control other programs, read the clipboard, or keep running after the launcher closes.

It **can still**:

- use the network, including other devices in your home and services on your PC;
- read files that every user of the PC may read. Folders you made outside your user folder, for example
  on a second drive, are often like that;
- take pictures of the screen;
- leave bad data in its settings, logs and photos, which the next start reads (inside the sandbox again);
- use an unknown flaw in Windows or a driver to get out.

## What a host is protected from

- The admin page listens on this PC only and refuses requests from other websites and rebound names.
- Before login the servers accept only small, fixed-size messages, limit connections per address, answer
  with no more bytes than they were sent, and end idle connections when others are waiting.
- Accounts belong to keys, not passwords. Nobody becomes an admin or moderator over the network.
- A crash caused by one player's message ends that player's connection, not the server.

## Known gaps

- No encryption or integrity protection for game traffic. Someone who can change your network traffic can
  read it and act as you while you play.
- At login the launcher compares the server's identity but gets no signature that proves it, so someone in
  control of the network could relay a login. Servers joined from the list also sign a fresh number first.
- An open realm holds 64 accounts. Strangers can fill it; approving people prevents that.
- `--dev-tools` (Studio) is for development. Its page does not check where a request comes from. The
  servers refuse it on anything but this PC; do not use it while browsing the web.
