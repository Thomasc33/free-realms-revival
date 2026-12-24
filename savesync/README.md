# savesync: one solo world, on your PC and on your phone

A player plays solo on the PC, goes on with the same world on the phone, and comes back. No account, no server of
ours, and no silent loss: when both devices were played, the player chooses, and the other world is kept.

This crate is the core. It has no user interface and is not yet used by the launcher or the phone app;
[Integration](#integration) says exactly what each must add.

| Part | State |
|---|---|
| Snapshot, revisions, import with backup, crash recovery (`snapshot`, `world`) | built, tested |
| Nearby transfer with a QR code (`nearby`) | built, tested between two processes on one PC |
| The player's own cloud folder (`folder`) | built, tested with an ordinary folder |
| Sync through the optional sign-in service | specified below, not built |
| Launcher and phone screens, QR drawing and scanning | specified below, not built |

## What travels

The solo world is `server/` in the launcher's folder (`%LOCALAPPDATA%\FreeRealmsExpanded\server`).

| In `server/` | Size | Travels? |
|---|---|---|
| `state/**/*.json` and `*.json.last-good`: accounts, characters, chat, friends, gifts, mail, guilds, codes | about 0.1 MB for one new character | yes, all of it |
| `state/whitelist.txt`, `whitelist-off.txt` | tiny | **no, stays**: without its list a hosted world is open to anyone |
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
world moves, any failure leaves everything as it was. After a crash in between, `World::open` finishes the import. **The
apps must call `World::open` before they start the local server**, or the server could make a new, empty world in the gap.
Nothing is ever deleted from `state-backups/`; the app may offer that.

**The server must be stopped.** Players, accounts and gifts are separate files, and only then do they belong together.
The crate checks the gateway's own locks. If a trade or gift claim was cut off, it asks for one start of the game, which
repairs it.

**Different server versions.** A snapshot carries the server release that last wrote it. An older device refuses it and
says "Update this device first", because the save loaders reject fields they do not know. A newer device accepts it. Once
it has been played there, the older one must update too: say so before the first such import. One existing limit is
the server's own: `opening.rs`, `encounter/load.rs` and `kart_gateway.rs` refuse a save whose content hash differs from the
installed content. So a release that changes those files needs a migration on the PC as well. A `Check` that loads the
characters finds this before anything is replaced. World-changing mods have the same effect: both devices need the same ones.

**Hostile files.** Sizes are bounded (32 MB unpacked, 4,096 files, 1 MB header), and unpacking stops at the size the
header promised. Only plain names ending in `.json` or `.json.last-good`, at most four levels deep, without Windows device
names and without two names that differ only in case. Links are refused on export.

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
  sets (use 3 minutes) or when the window closes. If the connection breaks, show a new code.
- Both sides use only home network, VPN and loopback addresses. A code that points to the internet is refused.
- It is text without a web scheme on purpose: scan it inside the app, so that no other app can register for it.
- Whoever photographs the code within those minutes, is on the same network and is faster than the player can copy the
  world, and can send back a changed one, which the PC takes as newer progress. The PC shows the device's name, and the
  earlier world is in the backups. An unrelated world is refused, because that needs a choice the PC side never makes.
- Someone on the home network can keep the PC busy for 3 seconds at a time with empty connections. That delays the
  transfer and reveals nothing.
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
offer.serve(&world, &stop, &mut |event| show(event))?;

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
   start enrols `local` again, and `osfr-account create` refuses the duplicate.
3. `check`: run `osfr-account list --store <staged>/identity.accounts.json`. It loads the accounts only. Checking
   characters needs a new `osfr-account check --state DIR --content DIR` that does what `tests/common/mod.rs` `check()` does.
4. Where the client's exit is noticed (`self.local = None`), add the session's seconds. Take the time when `self.local` is
   set. Drop the realm before calling, since its servers hold the locks.
5. Disable the window while `self.local` or `pending_local` is set, and PLAY while a transfer runs.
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
[Go back to this]. *Your present world is kept here too.*

Errors: show the text of `savesync::Error`. It is written for players.

## Tests

`cargo test` in this folder. The synthetic world is made, played and read with `osfr-tools` itself. The phone in
`tests/nearby.rs` is a second process. `a_real_world_goes_there_and_back` takes a **copy** of a real `server/` folder.
