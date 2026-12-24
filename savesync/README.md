# savesync: one solo world, on your PC and on your phone

A player plays solo on the PC, goes on with the same world on the phone, and comes back. No account, no server of
ours, and no silent loss: when both devices were played, the player chooses, and the other world is kept.

This crate is the core. It has no user interface and is not yet used by the launcher or the phone app;
[Integration](#integration) says exactly what each must add.

| Part | State |
|---|---|
| Snapshot, revisions, import with backup, crash recovery (`snapshot`, `world`) | built, tested |
| Nearby transfer with a QR code (`nearby`) | built, tested between two processes on one PC |
| The player's own cloud folder (`folder`) | built, tested with an ordinary folder. Not in the first release (owner, 2026-12-23): nearby transfer ships first |
| Sync through the optional sign-in service | specified below, not built |
| Launcher and phone screens, QR drawing and scanning | specified below, not built |
| Saves whose game content differs ([design](#when-the-game-content-changes)) | designed, not built |

## What travels

The solo world is `server/` in the launcher's folder (`%LOCALAPPDATA%\FreeRealmsExpanded\server`).

| In `server/` | Size | Travels? |
|---|---|---|
| `state/**/*.json` and `*.json.last-good`: accounts, characters, chat, friends, gifts, mail, guilds, codes | about 0.1 MB for one new character | yes, all of it |
| `state/whitelist.txt`, `whitelist-off.txt` | tiny | **no, stays**: without its list a hosted world is open to anyone, see [Who may join](#who-may-join) |
| `state/admin-audit/`, `admin-backups/`, `savestates/`, `*.corrupt-*` | varies | no, stays: records and copies of this device |
| locks and `.tmp` files | 0 | no |
| `content/`, `terrain/`, `bin/` | 80 MB, 541 MB | no: every install has them |
| `keys/` | 16 bytes in solo play | **no**, see below |

Anything else in `state/` stops the export with the file's name. If a later server adds a new kind of file, this crate
must be told, because leaving it out quietly would lose progress.

### Keys

- **Login keys.** Each device keeps its own private key. The snapshot even leaves out the *public* keys of the player's
  own account. An import enrols the receiving device's public key and keeps any other keys that account already had on
  that device (at most four, the server's own limit). Accounts of friends who joined a hosted world keep their keys.
- **`server.id`** names one server to the launchers that pin it. A solo world is reached only over loopback, and each
  device pins its own. Copying it would put two servers under one name. Not needed, not exported.
- **`listing.key`** proves a server to the public list. Not needed, not exported.
- **`client-login-key.bin`** comes from the player's own game files on each device. **`handoff.key`** lives for one run.

### Who may join

The list stays behind, but the accounts of friends travel. A device that hosts without a list lets anyone make an
account. So when a world with other players in it comes to a device for the first time, or the world here had none until
now, and the device has no list (on or turned off), the import writes an empty one: friends with an account still come
in, nobody new does. `Imported::closed` tells the app to say so. A player who then removes the list keeps it that way.

Moving a *hosted* server is another job, with `freerealms-server backup` and `restore`, which do carry `server.id` and
`listing.key`.

## Changes to the first proposal

1. **The revision lives inside `state/`** (`savesync.json`), so that world and revision move in one rename and cannot
   disagree.
2. **A choice is a revision too.** After "keep the phone's", the new revision names both old ones as ancestors. The other
   device then simply follows. Without this, each device would ask again.
3. **The parent alone is not enough.** A device can be several saves behind, so a revision lists its last 512 ancestors.
   Beyond that, two copies count as separate and the player is asked: a needless question, never a loss.
4. **The QR code holds the whole public key**, not a fingerprint. It fits, and there is nothing to compare by eye.
5. **The phone asks and decides, the PC answers.** One session covers both directions, and only one screen shows a choice.
6. **The service (c) needs no new protocol.** It can be one more folder of sealed files.
7. **Time played did not exist.** The server does not record it. The apps report it with `World::add_play_time`, so it
   counts from the first version that does.

## How it decides

`plan()` looks at both sides, `carry_out()` acts.

| This device | The other side | Result |
|---|---|---|
| no world | one world | receive |
| a world | none, or an ancestor of it | send |
| an ancestor | newer | receive; the old one goes to `state-backups/` |
| the same revision | the same | nothing to do |
| both have something the other lacks, or unrelated worlds | | `Plan::Choose`: nothing happens without a choice |

Worlds are never merged. `carry_out` works the plan out again and stops with `Changed` if anything moved since the
player looked. Playing is noticed by content, not by clock, so a wrong clock cannot cause a loss.

**Import**, in order: check format, checksums, names, sizes and JSON; check the server version; compare revisions; write
all to `state.incoming/` and flush it; let the app's `Check` load it with the server's own loaders; rename to
`state.ready/`; move the old `state/` aside; move the new one in; file the old one under `state-backups/`. Until the old
world moves, any failure leaves everything as it was. After a crash in between, `World::open` finishes the import; if the
power went before all of it was on the disk, its checksums show that and the old world comes back. **The apps must call
`World::open` before they start the local server**, or the server could make a new, empty world in the gap.

**Earlier worlds are never deleted by themselves.** When `state-backups/` holds 256 MB (R), hundreds of ordinary worlds,
the next import is refused with `BackupsFull` and changes nothing. The player then deletes some: `World::forget`, called
only when they press the button. `World::backups()` lists every world in there, `header: None` marks one that cannot be
read. `restore` also takes back one that was played after its last revision, or whose last game was cut off.

**The server must be stopped.** Players, accounts and gifts are separate files, and only then do they belong together.
The crate takes the gateway's own two locks, makes them if they are missing, and holds them from its first look at the
world until the new one is in place, so a server that starts meanwhile refuses with "save lease". Windows does not move a
folder with open files in it, so there the locks go just before the move, which then fails if a server has started (not
tried on Windows yet). `osfr-account` and `osfr-login` do not take these locks: do not run them during an import. If a trade or gift claim was cut off, it asks for one start of the game, which
repairs it.

**Different server versions.** A snapshot carries the server release that last wrote it. An older device refuses it and
says "Update this device first", because the save loaders reject fields they do not know. A newer device accepts it. Once
it has been played there, the older one must update too: say so before the first such import. One existing limit is
the server's own: it refuses a save made with other game content, see
[When the game content changes](#when-the-game-content-changes). A `Check` that loads the characters finds this before
anything is replaced.

**Hostile files.** Sizes are bounded (32 MB unpacked, 4,096 files, 1 MB header), and unpacking stops at the size the
header promised. Only plain names ending in `.json` or `.json.last-good`, at most four levels deep, without Windows device
names and without two names that differ only in case, in lower-case folders without a dot. The crate's own and the
server's special names are recognized in any case. Accounts over 1 MB, the server's own limit, are refused before they are
parsed: 8 MB of them took 818 MB of memory. Links are refused on export.

**No cheated characters on servers.** A snapshot is a whole world. The crate has no function that takes a character out, it
refuses a folder with a `server.conf` (a `freerealms-server` world), and no server accepts a snapshot over the network.
Solo players are admins of their own world, so a server must treat any uploaded character as invented. Keep it that way:
do not add "bring my character" to a server.

## Nearby transfer

Noise `NKpsk0` with 25519, ChaCha20-Poly1305 and SHA-256, from the `snow` crate. The code is text for a QR code:

```text
FRW1/192.168.1.20:51234-100.101.1.2:51235/<public key, 64 hex digits>/<secret, 64 hex digits>
```

- The key pair and the 256-bit secret are made for this one code. The phone knows it reached that PC, and the PC knows
  the phone saw the code. A wrong secret or key ends the connection without a word.
- The first phone that proves the secret uses the code up: the PC stops listening. It also ends after the time the app
  sets (use 3 minutes). If the connection breaks, show a new code.
- Closing the window ends the session within a second, also after a phone has connected; an import that has begun is
  finished first. No session lasts longer than
  15 minutes (R).
- One code brings the PC at most one world, and only after the PC's player said yes to it. The question names the device
  and the characters, and everyone whose account, login keys, role or ban would differ (`Incoming::access`).
- Both sides use only home network, VPN and loopback addresses. A code that points to the internet is refused.
- It is text without a web scheme on purpose: scan it inside the app, so that no other app can register for it.
- Whoever photographs the code within those minutes, is on the same network and is faster than the player can copy the
  world, and can offer a changed one as newer progress. The PC's player sees the device's name and is asked, and the
  earlier world is in the backups. An unrelated world is refused, because that needs a choice the PC side never makes.
- Connections are greeted side by side, at most 32, and one more ends the oldest. So connections that say nothing do not
  keep the right phone out.
- `snow` has had no formal audit that we know of. The Noise protocol is published and widely used, and the primitives are
  the RustCrypto and dalek crates.

## The player's own cloud folder

One file for each revision, `<revision>.frworld`, never written twice. So a "conflicted copy" is only the same file again,
two devices that save at once leave two files (and the player is asked), and a half downloaded file does not open. The
five revisions before the newest stay, and older ones are removed.

Files are sealed with XChaCha20-Poly1305 under a key made with Argon2id (64 MB, 3 passes) from a **sync code** that the app
makes, such as `7K2QF-9XMPA-41RTV-C8ZHD` (100 random bits). The player types it once on each device. The cloud provider
sees sizes, times and random-looking names. Without the code the files cannot be opened by anyone, us included, but the
world on each device is not affected.

`CloudFolder::unreadable()` counts files that may be newer than what opened. Tell the player when it is not 0.

Someone who can write to the folder can also make it useless, by deleting the files or by adding ones with eight made-up
salts, which end in `WrongKey`. No world is lost, and each device still has its own. Trying more salts would only make each
look slower.

## Sync through the optional sign-in service (not built)

The service stores sealed files and never has the sync code. It is one more implementation of `folder::Files`, so
comparing, choosing and sealing are the code above.

| Request (with the sign-in token) | Answer |
|---|---|
| `GET /v1/worlds` | names, sizes, times |
| `GET /v1/worlds/{name}` | the file |
| `PUT /v1/worlds/{name}` with `If-None-Match: *` | 201; 412 if it exists; 413 over 4 MB; 507 over the quota |
| `DELETE /v1/worlds/{name}` | 204 |
| `DELETE /v1/worlds` | everything of this account, at once |

Names must match `[0-9a-f]{32}\.frworld`. Limits: 20 files and 20 MB for each account, 60 writes an hour (all R). The apps
sync before the local server starts and after it stops. They act alone on `Send` and `Receive`, and never on `Choose`.

**Cost.** A real world with one new character made an 8 KB file; allow 50 KB for a played one (R) and six files. Then
10,000 players hold 3 GB. At 30 syncs a month each they make 300,000 writes and about 1.5 million reads and lists. At
typical object storage list prices (about $0.02 for a GB-month, $5 for a million writes, $0.40 for a million reads; from
memory, check before deciding) that is under $5 a month, plus whatever serves the requests. The real costs are support,
privacy duties and abuse handling, so build it last, if at all.

## When the game content changes

Design only. The server part belongs in `prototype/osfr-tools`.

**The problem.** A character's save holds the SHA-256 of three content files, and the server compares it with the installed
file byte by byte. If one differs, that character cannot log in:

| Content | In the save | Refused in | What else is in that part of the save |
|---|---|---|---|
| `opening.json` | `gameplay.opening` | `OpeningEngine::restore` | tutorial steps done and paid, places found |
| `encounters.json` | `gameplay.encounter` | `encounter/load.rs` `restore` | dungeons already rewarded, health, a running fight, world enemies |
| `kart_entry.json` | `gameplay.kart_entry` | `kart_gateway.rs`, "kart entry snapshot content differs" | **the player's karts and derby cars**, last paid race, a running race |

So a changed icon is enough. It happened once: `encounter/load.rs` carries one pair of hashes, `BEFORE_CARD_ICON` and
`WITH_CARD_ICON`, to let those saves in again. With two devices it becomes ordinary: a phone waits for its store while the PC
has already updated, or only one of them has a mod.

**What happens today.** The PC is newer: the phone refuses with "Update this device first", and the phone's older world still
goes to the PC, which then refuses the login if a hash changed. The release is the same but the content is not (mods): nothing
in this crate notices without a full `Check`. No progress is lost in any case, but the player is stuck.

**Not this:** a pair of hashes for each release grows with every release, and must be right for all older ones. Removing the
check is unsafe: the numbers in a save mean something only beside the content that gave them. Rewriting the hash in this
crate would hide the question from the one program that can answer it.

**Proposal: the server adopts a save when the hash differs.** It keeps what is the player's, drops what was only running,
and then applies all its present checks. One function for each of the three, called only on a difference:

1. **Opening.** Start from the new content's empty state. Keep each step whose id still exists. One that was completed stays
   completed *and rewarded*, with its counts set to what the new content asks, so nothing is paid twice. One that was only
   begun keeps its counts if it still has as many goals and none is above its new limit; otherwise it starts again. New steps
   before a completed one count as completed and rewarded, because the order must hold. Keep the places that still exist.
2. **Encounter.** Keep `rewarded` for dungeons that still exist, and `next_instance_id`. World enemies, stage and health
   start fresh. A running fight ends, and the player returns to `return_location`; `dropped_return` already does this for
   overworld battles.
3. **Kart.** Keep `loadouts`, `last_paid_unix` and `next_instance`. A running race ends without pay, and the player gets the
   place and job from before it; `abandon_kart_for_reconnect` already does this.
4. **Keep the old save.** Before the first write, copy the character's file to `characters/savestates/`, which this crate
   leaves on the device. (Another place would be an `UnknownFile` and stop every sync.) Log one line with both hashes.
5. **A rule for content:** an id of a step, dungeon or place is never used again for another one. The release check compares
   the three files with the last release and fails if an id now stands for something else.

If a kept part still fails the checks, refuse as today. Never guess.

**And in this crate**, before the import: compare the three hashes in `characters/*.json` with the files in this device's
`content/`.

| Release of the world | Hashes | Answer |
|---|---|---|
| newer than here | any | "Update this device first", as today |
| same | same | go on |
| same | differ | refuse: "The two devices do not have the same mods." Adopting would drop the mod's own steps for good |
| older than here | differ | go on if this server can adopt (from the release that has it), else refuse |

**Order.** First the server part, in a release that changes none of the three files. Then the check here. Until both are out,
do not change those files; if one must change, use the present way, a reviewed pair of hashes. Let the phone release reach the
stores before the PC release that changes them.

**Tests:** for each part one save from the present content opened with content that has a step, dungeon and track more, less
and changed; nothing is paid twice; cars stay; a fight and a race in progress end at their return place; a wrong save is
still refused.

## The two alternatives

### Play on the PC's world from the phone, while the PC is on

Needs nothing new but a phone app that can join servers: on the launcher's Host page choose "friends" with the PC's home address, or its Tailscale
address from elsewhere, and join from the phone. UDP 20041 and 20042 and TCP 20043 must reach the PC. Nothing is copied and
nothing can fork.

Two gaps. Joining makes a **new account**, so the player does not get their own character. For that, the PC must add the
phone's public key to the account `local` (`osfr-account add-key --account-id 1 --public-key KEY`) and the phone must use
the handle `local`. The nearby session is the natural place to exchange both (a new request beside `STORE`). And the PC
must be hosting at that moment; there is no way to start it from the phone.

### Turn a solo world into an always-on server

`freerealms-server setup --import launcher` already copies accounts, characters, `server.id` and `listing.key` into a new
data folder on the same PC, and refuses one that has accounts. The owner stays admin. For one button, these are missing:

1. **The same character for the same person.** The imported account is called `local`, and its key belongs to the launcher's
   `local-realm` profile, whose address is fixed to this PC. The button must make a join profile for the new server with its
   own new key, add that public key to `local` *in the copy* before the first start, and do the same for the phone. Today the
   player does this by hand with `allow-key local KEY`.
2. **A real account name.** Every solo owner is `local`. A rename in `AccountStore` is needed (there is none).
3. **Another machine.** The import reads a local folder. A cloud setup must send `state/` to the new machine over the
   operator's own admin channel, before the server first starts. Do not add an upload to the running server.
4. **Which server keeps the identity.** If friends already joined the PC's world, move `server.id` and `listing.key` and
   give the PC's solo world new ones. Two servers with one identity must never run.
5. **What happens to the solo world.** It stays and is a separate world from then on. Say so on the button.
6. **Content and terrain** must be on the new machine in the same version (see "Different server versions").

## Integration

Both apps depend on `savesync = { path = "../savesync" }`. All calls block, so run them on a worker thread and repaint on
the answer.

```rust
let world = World::open(&server_folder, Device { name, server, login_key }, Some(check))?; // before every start
world.add_play_time(seconds)?;                                                             // after every end

// The PC's window with the code
let offer = Offer::open(&host_addresses(), Duration::from_secs(180))?;
draw_qr(offer.code());
offer.serve(&world, &stop, &mut |event| show(event), &mut |incoming| ask(incoming))?;

// The phone, after scanning; the same three lines with a CloudFolder
let mut pc = join(&code, &device_name)?;
let seen = plan(&world, &mut pc)?;
let done = carry_out(&world, &mut pc, &seen, choice)?;
```

### Launcher

1. `start_local` (`main.rs`): call `World::open` **first**, before `fresh_store` is read. `name` is the computer name,
   `server` is `local::server_release(root)` parsed as `Version`, `login_key` is the public key of the `local-realm` profile.
   That profile is made in the same function on the first start: move that part into its own function, so that a PC that has
   never played can receive a world too.
2. After an import write `Imported::account` to the marker `realm/enrolled` and create `realm/admin`. Without them the next
   start enrols `local` again, and `osfr-account create` refuses the duplicate. If `Imported::closed`, say on the Host
   page that nobody new can join until the player adds names.
3. `check`: run `osfr-account list --store <staged>/identity.accounts.json`. It loads the accounts only. Checking
   characters needs a new `osfr-account check --state DIR --content DIR` that does what `tests/common/mod.rs` `check()` does.
4. Where the client's exit is noticed (`self.local = None`), add the session's seconds. Take the time when `self.local` is
   set. Drop the realm before calling, since its servers hold the locks.
5. `accept` blocks the worker thread until the player answers: set `stop` when the window closes, and answer `false` then.
   Disable the window while `self.local` or `pending_local` is set, and PLAY while a transfer runs.
6. Draw the code with a QR crate as black on white with a four-module margin. Never write the code to the log or a problem
   report.
7. Windows asks once whether the launcher may use the network, when the code is first shown. The window must prepare the
   player for it. On a network marked "public", Windows may block the phone.
8. Keep the sync code in a private file beside the profile keys (`auth.rs` `write_private`).

### Phone app

1. The same calls around its built-in server. `server` must be the release tag the app was built from: bake it in at build
   time, because the crate version of `osfr-tools` is always 0.1.0. `check` can call the loaders directly.
2. Keep the phone's private login key and the sync code in Keychain or Keystore. Exclude the world folder from system
   backups, or a restored phone starts from an old revision. That is detected and asked about, but surprising.
3. iOS: camera text (`NSCameraUsageDescription`) and local network text (`NSLocalNetworkUsageDescription`). Hold the screen
   awake during a transfer. For the folder: the system folder picker with a saved bookmark, and `NSFileCoordinator` inside an
   implementation of `folder::Files`.
4. Android: camera and network permission, and the local network permission that the targeted Android version asks for. For
   the folder: the system's folder picker and its document API as another `folder::Files`.
5. **Check on real phones first which cloud apps offer whole folders to the picker.** Not all do (Google Drive is the
   doubtful one, unverified). Offer the cloud folder only where it works; nearby transfer works for everyone.

### Screens and words

**PC, on the solo page:** button **Continue on your phone**

> **Continue on your phone**
> Open Free Realms on your phone, tap *Continue from my PC*, and point it at this code.
> [QR code]
> Your phone must be on the same Wi-Fi. If Windows asks, allow the launcher on private networks.
> This code works once, for 3 minutes. Don't share a picture of it.
> [New code] [Close]

Then, in place of the code: *Connected to Anna's phone.* → *Your world is on Anna's phone. You can close this window.* or
*Your PC now has the progress from Anna's phone. Your earlier world is kept under Earlier worlds.* When the time is up:
*This code has run out.* [New code]

Before the PC takes the phone's world (`accept`):

> **Use the world from Anna's phone?**
> Ari Vale, level 9 Brawler. Last played today at 21:05.
> Your present world is kept under Earlier worlds.
> [Use it] [Keep mine]

For each entry of `Incoming::access` add a line, and do not preselect a button: *New player who can join: Kim Reed (admin).* /
*Login, role or ban changed: Kim Reed.* / *No longer in this world: Kim Reed.* An account without a character is *a player
without a character*. End with: *If you do not know them, keep yours.*

**PC, while the game runs:** the button is grey, with *Close the game first. Your world is saved when it closes.*

**Phone, on the first screen:** **New world** · **Continue from my PC** · **Join a server**

> **Continue from my PC**
> On your PC, open the launcher and choose *Continue on your phone*. Then point your phone at the code.
> [camera]

**Phone, before receiving:**

> **Continue this world?**
> Ari Vale, level 7 Brawler. Last played today at 18:20 on ANNAS-PC.
> [Continue] [Cancel]

If the phone has an older copy, add: *The copy on this phone is older. It is kept under Earlier worlds.* If the phone is
ahead, the button is **Send to my PC**, with *Your phone has newer progress.* If they are the same: *Your PC and your phone
are up to date.*

**Both were played** (either device, any way of syncing):

> **You played on both. Which one do you want to continue?**
> The two can't be combined. The other one is kept, and you can go back to it.
>
> | On this phone | On ANNAS-PC |
> |---|---|
> | Ari Vale, level 7 Brawler | Ari Vale, level 9 Brawler |
> | Last played yesterday, 21:05 | Last played today, 18:20 |
> | Played 12 h 40 min | Played 14 h 5 min |
>
> [Continue the phone's] [Continue the PC's] [Not now]

No side is preselected or called "recommended". List all characters if there are several, up to six. If `played_seconds` is 0,
leave that row out.

**Settings, on both: Sync through my cloud folder** (off)

> Keeps a copy of your world in a folder of your own cloud, such as iCloud Drive or OneDrive. The copy is locked with your
> sync code, so only you can open it.
> [Choose folder] Your sync code: 7K2QF-9XMPA-41RTV-C8ZHD [Copy]
> Write it down. You need it once on each device. We can't recover it.

Afterwards one line: *Synced today at 18:20.* / *Waiting for your cloud: one saved copy has not arrived yet.* (`unreadable`) /
*You played on both devices.* [Choose]

**Settings, on both: Earlier worlds:** a list from `World::backups()` with date, device, character and level, and
[Go back to this] and [Delete], which asks once more. *Your present world is kept here too.* One without a `header` is *A
world that cannot be read* and has only [Delete].

Errors: show the text of `savesync::Error`. It is written for players.

## Tests

`cargo test` in this folder. The synthetic world is made, played and read with `osfr-tools` itself. The phone in
`tests/nearby.rs` is a second process. `tests/attacks.rs` holds what a review broke: hostile peers, a server that starts in the
middle of an import, real kills at each step, power loss. `a_real_world_goes_there_and_back` takes a **copy** of a real `server/` folder.
