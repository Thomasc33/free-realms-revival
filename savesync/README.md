# savesync: one solo world, on your PC and on your phone

A player plays solo on the PC, goes on with the same world on the phone, and comes back. No account, no server of
ours, and no silent loss: when both devices were played, the player chooses, and the other world is kept.

This crate is the core. It has no user interface. The launcher (`launcher/src/moving.rs`) and the phone app
(`mobile/app/src/transfer.rs`) use it. The phone app's source is here; there is no public download of the app.
[Integration](#integration) says exactly what each must add.

| Part | State |
|---|---|
| Snapshot, revisions, import with backup, crash recovery (`snapshot`, `world`) | built, tested |
| One sealed file for the phone's own backup (`sealed`) | built, tested; not with a real backup yet |
| Nearby transfer with a QR code (`nearby`) | built, tested between two processes on one PC |
| The player's own cloud folder (`folder`) | built, tested with an ordinary folder. Not in the first release (owner, 2026-12-23): nearby transfer ships first |
| Sync through the optional sign-in service | specified below, not built |
| Launcher screens and QR drawing | built, without the cloud folder |
| Phone screens on iOS, QR scanning | built, tested in the simulator; the camera not yet |
| Saves whose game content differs ([design](#when-the-game-content-changes)) | designed, not built |

## What travels

The solo world is `server/` in the launcher's folder (`%LOCALAPPDATA%\FreeRealmsExpanded\server`).

| In `server/` | Size | Travels? |
|---|---|---|
| `state/**/*.json` and `*.json.last-good`: accounts, characters, chat, friends, gifts, mail, guilds, codes | about 0.1 MB for one new character | yes, all of it |
| `state/whitelist.txt`, `whitelist-off.txt` | tiny | **no, stays**: without its list a hosted world is open to anyone, see [Who may join](#who-may-join) |
| `state/admin-audit/`, `admin-backups/`, `savestates/`, `*.corrupt-*` | varies | no, stays: records and copies of this device |
| locks and `.tmp` files, `state.lock` beside `state/` | 0 | no |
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
7. **When a world was last played is a hint, how long is not shown.** The server records neither, so the snapshot's
   `last_played` and `played_seconds` are only what the other device says, and nothing can check them. Nothing
   is decided by them. Characters and levels come from the save files.

## How it decides

`plan()` looks at both sides, `carry_out()` acts.

| This device | The other side | Result |
|---|---|---|
| no world | one world | receive |
| a world | none, or an ancestor of it | send |
| an ancestor | newer | receive; the old one goes to `state-backups/` |
| the same revision | the same | nothing to do |
| a world that cannot be read | any | `Plan::Choose` without `mine`: the player may take the other one, and this one goes to `state-backups/`. With nothing there, the error |
| a world | a PC whose world cannot be read | send; the PC's player decides, and `Incoming::unreadable` says why |
| a world saved by a newer app | any | "Update this device first": once replaced, it could not come back before that either |
| both have something the other lacks, or unrelated worlds | | `Plan::Choose`: nothing happens without a choice |

Worlds are never merged. `carry_out` works the plan out again and stops with `Changed` if anything moved since the
player looked. Playing is noticed by content, not by clock, so a wrong clock cannot cause a loss.

**Import**, in order: check format, checksums, names, sizes and JSON; check the server version; compare revisions; write
all to `state.incoming/` and flush it; let the app's `Check` load it with the server's own loaders; rename to
`state.ready/`; move the old `state/` aside; move the new one in; file the old one under `state-backups/`. Until the old
world moves, any failure leaves everything as it was. What the last steps need is tried before that: whether
`state-backups/` can be written to, and the folders that something moves out of, `state/` itself included. Folders of the
player that are read-only are made writable; one of another user refuses the import by its name. If a later step fails all the
same, the old world comes back by itself and the call says why. After a crash `World::open` finishes the import. If the crash
came just before the old world moved aside, that one stays, since it may have been played after it, and the new one is found
under the earlier worlds. If the
power went before all of it was on the disk, its checksums show that and the old world comes back. **The apps must call
`World::open` before they start the local server**: until it has finished the import, the server refuses to start with "a
world is still being moved in" (`save_lease::Unfinished`). A server from before that rule could make a new, empty world in
the gap; then the next `World::open` puts the empty one in the backups and finishes the import.

This device's staff logs, savestates and damaged copies are not copied into the new world. They move on from the replaced
one at the end, so no backup holds another copy of them.

**Earlier worlds are never deleted by themselves.** When `state-backups/` holds 256 MB (R), hundreds of ordinary worlds,
the next import is refused with `BackupsFull` and changes nothing. The player then deletes some: `World::forget`, called
only when they press the button. `World::backups()` lists every folder in there with its size, and each can be restored
or deleted. Only what is left of a refused world without accounts, saves or a file the server may need is kept unlisted.
`header: None` marks one that cannot be read, or that nobody had played. `restore` puts such a one back file by
file, since the server may be able to repair it. Such a world comes back without its revision, since after a repair it may
look like one that the other device has gone on from; so the next sync asks the player. For a readable one `restore` asks the
app's `Check` first, as an import does.

**Saves are never taken for "no world".** If the accounts file is missing, everything here stops with an error. If the
launcher has made a new one, the saves are still there but belong to nobody: that counts as a world of its own, related to
no other, so the player chooses.

**Nor is a half deleted world taken for a whole one.** If a character is still listed and had a save in an earlier revision,
but has neither that nor its last good copy now, the player is asked before that world takes another's place, and the
character is named: `Incoming::without` on the PC, `World::without` for a world that was fetched, `Backup::without` before
`restore`. All three are empty when all is well, and an app that does not look at them still works. Not refused, because the
receiver cannot tell a lost save from the player's own choice of a world in which that character never entered. Only a world in
which nobody has a save any more, though one had, is refused, with `SaveMissing`. A character who never entered has none in any
revision and passes. Between worlds that are not revisions of one another, as after one lost its history, a character counts as
the same one by number and name. With no readable world here nothing tells who had a save, so everyone listed without one is
named. The app's own `Check` sees one folder only, so it cannot tell.

**The server must be stopped.** Players, accounts and gifts are separate files, and only then do they belong together.
One file, `state.lock` beside `state/`, stands for the whole world and never moves. The gateway holds it while it runs
(`osfr_tools::save_lease`), and this crate holds it for the whole of every operation. A server that starts meanwhile
refuses with "save lease", also during a first import, when there is no `state/` yet. So every call answers `Running` while
the game runs, the list of earlier worlds included. If `state.lock` belongs to another user, as after a command with `sudo`,
the server and this crate open it only for reading and lock that. The server goes on without this lock only where the file
is missing and cannot be made.

The order of the locks is the same on both sides:

| | Lock | This crate |
|---|---|---|
| 0 | `savesync.lock` | its own: one operation at a time |
| 1 | `state.lock` | held for the whole operation |
| 2 | `state.accounts.lock` | held for the whole operation. Every change of the accounts takes it for a moment, shared |
| 3 | `state/characters/.osfr-gateway.lock` | held for the whole operation, in the new world too; on Windows looked at and let go |
| 4 | `state/character.json.gateway.lock` | the same |
| 5 | `state/identity.accounts.json.lock`, and the same beside `shop-stock.json`, `marketplace-sales.json` and `redeem-codes.json` | never taken, and it does not travel. It is a file whose existence is the lock, and one left by a crash would refuse every login, or every limited shop item or code. **`World::open` removes one that is more than a minute old**, while it holds 1 to 4: whoever has such a lock holds 2 as well |

Windows moves no folder in which a file is open, so 3 and 4 alone could not protect a move there. Elsewhere they keep out a
server that does not know `state.lock`, but for one moment: between the two moves there is no `state/`. If such a server
starts right then, it has an empty world, the import answers `Running`, and the next operation after it has stopped finishes
the import. Nothing is lost, but the player sees an empty world until then. **So the apps must offer a transfer only with
servers that take `state.lock`,** the phone's own included: `Solo::start` must get its locks from `save_lease::take`.

`freerealms-server` holds 1 to 4 as well while it imports (in both worlds), backs up or restores (`save_lease::hold`),
so it never copies half of a transfer. It too refuses while an import waits to be finished. `osfr-account` and
`osfr-login` take 2 and 5 for each change of the accounts, also while the game runs. During an import, or while one waits,
they refuse. If a `state/` without any saves is there beside a waiting world all the same, the next `World::open` puts it in
the backups and brings the waiting world in.
If a trade or gift claim was cut off, the crate asks for one start of the game, which repairs it.

**Different server versions.** A snapshot carries the server release that last wrote it. A device whose
release has a lower major or minor number refuses it and says "Update this device first", because the save loaders reject
fields they do not know. The patch number does not count (`Version::plays`): 0.6.0 plays a world of 0.6.1, because a patch
release never changes the save format, see `packaging/RELEASE.md`. A newer device accepts it. Once
it has been played there, the older one must update too: say so before the first such import. One existing limit is
the server's own: it refuses a save made with other game content, see
[When the game content changes](#when-the-game-content-changes). A `Check` that loads the characters finds this before
anything is replaced.

**Hostile files.** Sizes are bounded (32 MB unpacked, 4,096 files, 1 MB header), and unpacking stops at the size the
header promised. Only plain names ending in `.json` or `.json.last-good`, at most four levels deep, without Windows device
names and without two names that differ only in case, in lower-case folders without a dot. The crate's own and the
server's special names are recognized in any case. Accounts over 1 MB, the server's own limit, are refused before they are
parsed: 8 MB of them took 818 MB of memory. Links are refused on export. The characters in a header must be what the save
files say, or the world is refused.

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
- The phone tries for about 20 seconds (R), at every address in the code, because one attempt can be crowded out. It stops
  at once when every address says that nobody listens: the code was used or has run out.
- The first phone that proves the secret uses the code up: the PC stops listening. It also ends after the time the app
  sets (use 3 minutes). If the connection breaks, show a new code.
- Closing the window ends the session within a second, also after a phone has connected; an import that has begun is
  finished first. No session lasts longer than 15 minutes (R).
- One code brings the PC at most one world, and only after the PC's player said yes to it. All that the question shows is
  worked out on the PC from the files it would use: the characters with job and level, those of the present world beside
  them, and everyone whose account, login keys, role, mute or ban would differ, the player's own account included. Only the
  device's name and `times` are the sender's word. `times` says when that world was last played and saved. No save file holds
  that, so it can be made up: show it as what the phone says. `None` is *unknown*, also for a time that has not come yet.
  The time played is not handed over.
- The question also comes when the files are the same and only the history is new (`only_history`), as after a choice made
  on the phone. History decides later which world replaces which.
- An error goes to the other device as a plain reason, at most with a path inside the world folder. Where that folder is, often
  with the player's name in it, only the message on the own device says.
- Both sides use only home network, VPN and loopback addresses. A code that points to the internet is refused.
- It is text without a web scheme on purpose: scan it inside the app, so that no other app can register for it.
- Whoever photographs the code within those minutes, is on the same network and is faster than the player can copy the
  world, and can offer a changed one as newer progress. The PC's player sees the device's name and is asked, and the
  earlier world is in the backups. An unrelated world is refused, because that needs a choice the PC side never makes.
- Connections are greeted side by side, at most 32, and one more ends the oldest. So connections that say nothing do not
  keep the right phone out, and a flood only delays it.
- Sockets never block. Windows leaves a socket whose read or write ran into a time limit in no known state.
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

**Proposal, the smallest that helps: when a hash differs, the server ends what was running, checks the rest as today, and
writes the new hash. It does so for all characters at its start, before anyone can log in.** Not at each login: a character
that nobody has played since a content change would keep the old hash, and then the comparison between two devices below would
blame mods and stop the transfer. Only where a hash differs, once for each character:

1. **Keep the old save.** Copy the character's file to `characters/savestates/`, which this crate leaves on the device.
   (Another place would be an `UnknownFile` and stop every sync.) Log one line with both hashes.
2. **End a running fight.** The player goes to its `return_location` at full health, as `dropped_return` already does for
   overworld battles. World enemies start fresh.
3. **End a running race**, without pay, and give back the place and job from before it. This must come before the kart
   loader's own checks: they compare a running race with the installed content and refuse it, so
   `abandon_kart_for_reconnect`, which runs after them, is too late.
4. **Run all of today's checks on the rest** against the installed content: steps and their counts, places, dungeons, cars.
5. **Write the new hash** only if they pass. Otherwise leave the file as it was, start for the others, and refuse only this
   character, as today.

**Added or removed steps are refused** until someone handles them, and so is a removed place or dungeon. The obvious
shortcuts lose or invent progress:

- An added step before a finished one must not simply count as done. Jobs unlock when a step is *accepted*
  (`unlock_profiles` in `opening.rs`), so its job would never come.
- A removed id must not be dropped from the save. When it returns, as with a mod turned off and on, it would pay again.
  Whoever adds this must keep such ids with their state in a list of their own, which the checks skip and which comes back
  with the id. The present loader drops unknown ids from `rewarded`, so that must come after this step.

This covers the ordinary cases, a changed text, icon or place on the map. Four changes pass today's checks wrongly or fail them
needlessly, so **the release check, which compares the three files with the last release, must forbid them**:

- an id of a step, dungeon or place used again for another one;
- **the goals of a step in another order.** A save holds only their counts, by position (`OpeningEngine::restore`), so two
  goals with the same count would swap their credit unseen;
- **a higher count for a goal.** Whoever has finished that step has the old count, and the save is refused as inconsistent;
- a lower count, or a goal more or less: the same.

**And in this crate**, before the import: compare the three hashes in `characters/*.json` with the files in this device's
`content/`.

| Release of the world | Hashes | Answer |
|---|---|---|
| newer than here | any | "Update this device first", as today |
| same | same | go on |
| same | differ | refuse: "The two devices do not have the same mods." True only because the server converts every character at its start; one that it had to refuse is named instead |
| older than here | differ | go on if this server can do the above (from the release that has it), else refuse |

**Order.** First the server part, in a release that changes none of the three files. Then the check here. Until both are out,
do not change those files; if one must change, use the present way, a reviewed pair of hashes. Let the phone release reach the
stores before the PC release that changes them.

**Tests it needs:**

- a changed icon in each of the three files: the character logs in with the same jobs, levels, coins, cars and loadouts;
- two characters and one changed icon: after one start both have the new hash, though only one of them logged in, and the
  transfer to a device of the same release goes on;
- the release check: swapped goals, a raised and a lowered count, and an id used again each fail it;
- a mod off and on again: refused or kept, and in no case does a step, place or dungeon pay twice;
- a save in the middle of a fight, and one in the middle of a race: the player stands at the return place with the job from
  before, healthy, unpaid, and can start both again;
- an added and a removed step, place and dungeon: refused, and the file is unchanged to the byte;
- a corrupt save (counts above the limit, a paid step that is not done, two cars with one id) with an old hash: still
  refused, never repaired by the new hash;
- a kill between the copy, the check and the write: the old or the new save, whole;
- a second start does nothing more.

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
let account = world.account()?;                                                            // for the launcher's markers

// The PC's window with the code
let offer = Offer::open(&host_addresses(), Duration::from_secs(180))?;
draw_qr(offer.code());
offer.serve(&world, &stop, &mut |event| show(event), &mut |incoming| ask(incoming))?;

// The phone, after scanning; the same three lines with a CloudFolder
let mut pc = join(&code, &device_name)?;
let seen = plan(&world, &mut pc)?;
let done = carry_out(&world, &mut pc, &seen, choice)?;
```

`World::characters(&header)` gives name, job and level for a screen, from this device's content. That is `content/` beside
`state/`, or the folder given to `World::with_content`. `World::access(&theirs)` says who could do more or less in another
world, for the device that decides; the PC gets the same in `Incoming`. Ask the same before `World::restore`, with
`World::access_to(&name)`: an earlier world may be the other device's, which was kept but never played here.

### Launcher

1. `start_local` (`main.rs`): call `World::open` **first**, before `own_login` reads `fresh_store`. `name` is the computer name,
   `server` is `local::server_release(root)` parsed as `Version`, `login_key` is the public key of the `local-realm` profile.
   `own_login` makes that profile, but also the accounts: split the two, so that a PC that has never played can receive a
   world too.
2. After **every** `World::open` and every import or restore, ask `world.account()?`. If it is `Some`, write the number to the
   marker `realm/enrolled` and create `realm/admin`. `open` counts too: it may just have finished a first import that a crash
   cut off, and then nobody saw `Imported::account`. Without the markers the next start enrols `local` again, and
   `osfr-account create` refuses the duplicate. If `Imported::closed`, say on the Host
   page that nobody new can join until the player adds names.
3. `check`: run `osfr-account list --store <staged>/identity.accounts.json`. It loads the accounts only. Checking
   characters needs a new `osfr-account check --state DIR --content DIR` that does what `tests/common/mod.rs` `check()` does.
4. Drop the realm before any call: its gateway holds the lock. `World::add_play_time` is optional, since no screen shows it.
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
   backups, which copy it file by file, and give them the one file of `Sealed` instead. A phone that comes from a backup
   needs a new login key and `World::forget_history` for a live world that came along (`mobile/app/src/backup.rs`).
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
> There: Ari Vale, level 9 Brawler.
> Here now: Ari Vale, level 7 Brawler.
> Your present world is kept under Earlier worlds.
> [Use it] [Keep mine]

For each entry of `Incoming::access` add a line, and do not preselect a button. `before` is `None`: *New player who can
join: Kim Reed (admin).* `after` is `None`: *No longer in this world: Kim Reed.* Otherwise what differs: *Kim Reed: admin, was
player.* / *Kim Reed can log in with another key.* / *A mute or ban of Kim Reed changes.* With `you`: *You would be player, not
admin.* An account without a character is *a player without a character*. End with: *If you do not know them, keep yours.*

If `unreadable` is set, there is a world but none of its characters can be named. Say instead of *Here now*: *The world on this
PC cannot be read:* and the reason. It may ask for one start of the game, which repairs the world, so [Keep mine] comes first.

For each name in `without`, here and before going back to an earlier world: *Bo Reed has no save in it and would start anew.*

If `only_history` is set, say instead: *Anna's phone goes on with the world of this PC. Your progress stays as it is.* No
characters at all, on any screen: *Saves without a player.*

**PC, while the game runs:** the button is grey, with *Close the game first. Your world is saved when it closes.*

**Phone, on the first screen:** **New world** · **Continue from my PC** · **Join a server**

> **Continue from my PC**
> On your PC, open the launcher and choose *Continue on your phone*. Then point your phone at the code.
> [camera]

**Phone, before receiving:**

> **Continue this world?**
> Ari Vale, level 7 Brawler. From ANNAS-PC.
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
>
> [Continue the phone's] [Continue the PC's] [Not now]

No side is preselected or called "recommended". List all characters if there are several, up to six. Do not add "last
played" or "played": the snapshot has both, but only as the other device's word.

**Settings, on both: Sync through my cloud folder** (off)

> Keeps a copy of your world in a folder of your own cloud, such as iCloud Drive or OneDrive. The copy is locked with your
> sync code, so only you can open it.
> [Choose folder] Your sync code: 7K2QF-9XMPA-41RTV-C8ZHD [Copy]
> Write it down. You need it once on each device. We can't recover it.

Afterwards one line: *Synced today at 18:20.* / *Waiting for your cloud: one saved copy has not arrived yet.* (`unreadable`) /
*You played on both devices.* [Choose]

**Settings, on both: Earlier worlds:** a list from `World::backups()` with date, device, character and level, and
[Go back to this] and [Delete], which asks once more. *Your present world is kept here too.* One without a `header` is *A
world that cannot be read* with its date and size, and has the same two buttons. The list needs the game closed.

Errors: show the text of `savesync::Error`. It is written for players.

## Tests

`cargo test` in this folder. The synthetic world is made, played and read with `osfr-tools` itself. The phone in
`tests/nearby.rs` is a second process. `tests/attacks.rs` holds what reviews broke: hostile peers, a server that starts in the
middle of an import, real kills at each step, power loss.

Some tests ask for more and run only by name:

| Test | Needs |
|---|---|
| `a_real_world_goes_there_and_back` | `SAVESYNC_COPY`, a **copy** of a real `server/` folder, and `SAVESYNC_CONTENT`, its `content` |
| `a_real_gateway_and_an_import` | `GATEWAY`, a built `osfr-gateway`; `GAME`, a `server/` folder with content and terrain; `AT`, a free loopback address |
| `the_largest_world_and_a_player_who_thinks` | nothing; `SAVESYNC_WAIT=290` makes the player think that many seconds |

**Not tried on Windows yet.** The same tests cover what Windows does differently: moving folders, locks and sockets. In
PowerShell, from the repository, with `cargo` standing for the project's toolchain and an installed game:

```powershell
cargo build --locked --manifest-path prototype/osfr-tools/Cargo.toml --bin osfr-gateway
cargo test --locked --manifest-path prototype/osfr-tools/Cargo.toml --lib save_lease
cd savesync
cargo test --locked
$env:GATEWAY = (Resolve-Path ..\prototype\osfr-tools\target\debug\osfr-gateway.exe).Path
$env:GAME = "$env:LOCALAPPDATA\FreeRealmsExpanded\server"
$env:AT = "127.0.0.1:24400"
cargo test --locked --test attacks -- --ignored --nocapture a_real_gateway_and_an_import
$env:SAVESYNC_WAIT = "290"
cargo test --locked --test nearby -- --ignored --nocapture the_largest_world_and_a_player_who_thinks

# Your own world, there and back. Close the game first. The test works only on a copy, without the big folders.
$copy = Join-Path $env:TEMP "savesync-copy"
New-Item -ItemType Directory $copy | Out-Null
Copy-Item -Recurse "$env:GAME\state" "$copy\state"
$env:SAVESYNC_COPY = $copy
$env:SAVESYNC_CONTENT = "$env:GAME\content"
cargo test --locked --test world -- --ignored --nocapture a_real_world_goes_there_and_back
```

By hand, with the launcher and a phone, once the screens exist:

1. Put both on the same Wi-Fi, and set that network to "private" in Windows. Show the code. Windows should ask about the
   network now, not at the launcher's start. Allow private networks only, and scan: the world arrives.
2. In the Windows firewall settings remove the launcher's rules, show a new code and choose *Cancel* when Windows asks. The
   phone must give up with a clear message, and no world may change.
3. Allow it again, but set the network to "public". The phone should fail the same way.
4. Put the phone on mobile data or a guest Wi-Fi: the same.

The tests only read the game's folder. If the build goes elsewhere (`CARGO_TARGET_DIR`), change `GATEWAY`. The copy
holds your players: delete it afterwards.
