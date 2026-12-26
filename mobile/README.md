# The native client

A new Free Realms client in Rust, for the devices the 2014 Windows client cannot run on: iPhone and iPad first, with
Android to follow. It is not an emulator and not a stream. It reads the original game's own files, which you must
already have, and draws them with [wgpu](https://wgpu.rs). It contains none of the game's art or text.

**What it does today:** it runs a solo world inside the app and lets you play in it.

- Your character appears with their own body, clothes and saved place; without a save, a new one is made.
- You walk, run, jump and look around by touch, mouse or keyboard. Walls and ground are the client's own.
- The people, animals and things near you appear, move, animate and leave, with their names.
- Tap somebody and press **TALK** to read what they say, take quests and shop. What is not drawn yet says "not on the
  phone yet".
- What is said shows on the screen.
- Leaving the app saves. Coming back, a lost connection and an ended app all lead back to the same place. It
  also saves every two minutes, and says so on the screen when a save fails.
- When the game's files are incomplete, a place cannot be loaded or the world stops, a message says why, with **Try
  again**, which reads the files again.
- A player with no ground under them, such as one from a damaged save, is taken to the nearest warpstone.

Players of 16 and over can also visit somebody else's world, see "Playing with others".

## Layout

| Folder | What it is |
|---|---|
| `assets/` | `fr-assets`: bounds-checked readers for the client's files. No graphics. |
| `net/` | `freerealms-net`: the solo server inside the app and the network client. No graphics. |
| `fetch/` | `fr-fetch`: downloads the game's files onto the phone, checked and resumable. No graphics. |
| `app/` | `fr-app`: the game. `app.rs` is the game without a window; `window.rs` (winit, on a computer), `ios.rs` and `android.rs` are the shells around it. |
| `sound/` | `fr-sound`: music, ambience and effects from the client's own tables and files. No graphics. |
| `ios/` | The Xcode project: a small Swift shell that gives `ios.rs` a layer, frames, fingers and a folder. |
| `android/` | The same in Java for `android.rs`, and the script that builds the app. |

`session.rs` starts the solo world on a thread of its own and connects again when it must. `cast.rs` turns the server's
actors into bodies.

### Adding a part of the game

Quests, shops, fights and karts are features: `app.rs` runs the world and the walking, and hands everything else to them.

1. `net/src/wire/<name>.rs`: the packets it reads and the requests it sends, made with the server's own code where that
   exists. One line in `wire/mod.rs`.
2. `app/src/features/<name>.rs`: a struct that is `Default` and implements `Feature`. One line in `features/mod.rs`.

`features/talk.rs` is the example. `feature.rs` says what a feature gets and when. It acts through `Game`: send, open a
screen, take the controls for a fight or a vehicle, move the camera, mark an actor or a place, draw in the world.
`ui.rs` has the panels, lists, buttons and text, with the client's fonts and pictures. What a feature took is given
back by itself when its place in the world is gone.

`--do "open gallery.main; shot kit.png"` draws every piece of the interface kit into a picture.

#### Effects

```rust
use crate::stage::On;
let glow = game.cast.effects.play(15117, On::Actor(guid)); // or On::Me, On::Place(at)
game.cast.effects.stop(glow);                              // only for one without an end
```

The number is that of the client's `Resources/ActorCompositeEffectDefinitions.xml`, which is also what the server sends.
`play_timed` adds a delay and a longest time. Loading, bones, sounds and the end are taken care of: an effect goes with
its actor, the place and the connection. `features/effects.rs` shows what the server sends (35/16, 35/41, 35/42, spawns and
departures), so do not play those again. `--do "open effects.main; press Number; type 15117; press On me; wait 0.5;
shot x.png"` shows any effect.

A picture holds at most 4000 quads in 96 draws, and effects cover about 8 screens on a phone and 24 on a computer, one
over another. Above that the largest give up particles first and the player's own last. `effects.txt` beside the save
changes it (`screens 12`). At 160 effects the smallest short one of somebody else ends first. "Fewer flashes" in the
menu's "Effects" dims all effects together, so that they are strong on a tenth of the picture at most, whatever was
there in the last second. It works at once; until the player chooses, it follows the phone's settings (`fr_calm` on
iOS).

One frame goes `input.rs` → `actor.rs` (walking and the skeleton) → `scene.rs` (what is drawn) → `shader.wgsl`.
`library.rs` turns files into textures and meshes on worker threads; `ground.rs` is collision; `sky.rs` is the time of
day. The light follows the client's highest quality setting, and the head of `shader.wgsl` names the original shaders.
Guesses are marked `(R)`.

`limits.rs` cuts what a server sends before anything keeps it. `sight.rs` shortens the view when the system is short of
memory and lets it grow back. The log has model numbers, never names that a server sent.

## Run it on a computer

You need Rust and the folder of an installed game, with the original client in `client` and our server release's
`content` and `terrain` in `server`.

```sh
cd mobile
cargo run --release -p fr-app --bin free-realms -- "<game folder>" --save "<folder for the save>"
```

The save folder gets `state`, laid out as a PC's `server/state`, and `device`, this device's keys. To play a save from a
PC, put a copy of it there as `state` before the first start. The game folder is only read.

Without `--save` there is no world, only a place to look at; the client folder alone is enough for that.

WASD or arrows walk, Shift walks slowly, Space jumps, E acts (it talks when somebody is selected, else it
dances), a click selects, dragging turns the camera and the wheel zooms.
`--help` lists the options. `--screenshot out.png` draws one picture without a window, which is the quickest way to
check a change: add `--walk 1.3 --turn 90` to see the character from the side.

### Let it play by itself

```sh
free-realms "<game folder>" --size 874x402 --do "goto Majorie; select Majorie; act; wait talk.menu; shot talk.png"
free-realms "<game folder>" --script way.txt --window   # the same from a file, to look at
```

A script plays in a new world of its own, or with `--save` in a copy of that save, and never in the save itself. It may
use the server's staff commands (`staff level 10`). A step that cannot be done in time ends it with an error that says
what was on the screen. `--script-help` lists the steps. The simulator's app takes the same
as launch arguments: `--script <file> --shots <folder for the pictures>`. The app for a phone has none of this: it is
behind the cargo feature `scripts`, which is off, and which a build for a real iPhone refuses.

## Run it on an iPhone or iPad

```sh
ios/build.sh simulator                     # for the simulator
FR_TEAM_ID=<your team> ios/build.sh device # signed with your own Apple team
FR_BUILD_NUMBER=2 ios/build.sh archive     # for TestFlight, then xcodebuild -exportArchive with ios/ExportOptions.plist
```

`ios/ExportOptions.plist` makes a build for the team's own testers. For testers from outside, export with
`ios/ExportOptions-external.plist`; `TESTFLIGHT.md` has the texts for them and for Apple's review.

The script prints the path of `FreeRealms.app`. It needs Xcode and the Rust targets `aarch64-apple-ios-sim` and
`aarch64-apple-ios`. The team is only ever read from the environment, so it stays out of the project.

The app has no game files in it. At the first start it offers to download them. Whoever has them already can:

- copy the `client` and `server` folders into the app's own folder (Files → On My iPhone → Free Realms, or Finder over a
  cable);
- or press **I have the files** and pick the folder that has both.

When something is missing in that copy, the app names it and offers to download only that, into the same folder. Files that
the player has are never written to. First the app sees which release the copy is of: the content files that are there must
be those of the release in `client.plan`, by size and hash. If one is not, nothing is put into that folder, because the server
refuses a mixture. The app then offers to download files of its own.

The save is kept apart from the files, in the app's private folder.

Phones without BC texture support get the textures decoded, at most 512 texels a side. `--no-bc` shows on a computer
what that looks like.

## Run it on Android

`android/README.md` says how to build the app. No real device has run it yet, only the emulator.

## Giving it out

Before an app goes to anybody else, by a store or by hand:

1. Build it from a commit with no changes beside it: `android/build.py --release`, `ios/build.sh device`. The screen
   "Licences" names that commit, and must not say "with changes that are not in it" or "development build".
2. **That commit must be public first**, in the repository that the screen names. The AGPL gives every player the source of
   the very app they have.
3. **Keep the `FreeRealms.app.dSYM`** of every iPhone release, which the build puts beside the app. Only with it can a
   crash report be read, and a later build does not make the same one.

## Playing with others

Players under 16 play their own world only. `app/src/age.rs` keeps other servers closed: `age::enter`,
`age::server_identity` and `age::characters` are the only ways to one, and they refuse until the question
below was answered by somebody old enough. The rule, the words and the saved field are the launcher's
(`launcher/src/age.rs`).

Before anything here contacts another server (joining, pasted details, invite links, asking for a
server's identity or its characters, making a key for it, signing in, hosting, listing), check
`age::gate`:

- `Open`: go on. `OwnWorld`: show the third window. `Ask`: show the first two, then
  `Answer::new(..).save(..)`, then check again.
- **One question first**: "Which month and year were you born?", a month and a year (checked with
  `birth_year`), "The month and year are not saved and not sent to anyone.", buttons Next and Not now.
  Not now saves nothing. Do not name the limit or say what an answer leads to.
- **Please check**: "You entered March 2009. Is that right?", buttons Yes and Change it.
- **Your own world is open to you**: "You can play your own world on this device, with everything in it.
  Your characters and all they have stay as they are." and "Playing with others is not open here for
  now. To play, choose your own world and press Play.", button OK.

Only the outcome and its day are kept, in `settings.json` beside the save:
`"play_with_others":{"allowed":false,"day":"2026-12-23"}`. Never keep, log or send the month or year. A
refusal is asked again after a year.

After the gate, `features/social` asks for the join details that the launcher copies, warns of strangers, asks
the server who it is and stops when that is not what the details or an earlier visit say. `worlds.rs` keeps the
visited worlds and one key for each server in `device/worlds.json`, which never leaves the device. `session.rs`
goes there: the own world is saved and stopped, and starts again when the player leaves, or when the other
world cannot be reached. Chat, friends, groups, guilds, trades and gifts (one-sided trades) are in the same
feature and open only in somebody else's world.

Every other world asks for the original client's login key, which is in its `FreeRealms.exe`. When the player connects to a
server and `device/client-login-key.bin` is not there, `worlds::need_key` fetches it: see "The download".

A player can report another one. A server that was started with `--player-reports` says so to the app and keeps the
report for its owner. With any other, the page says that nothing was sent, and what helps instead.

Not there yet: a shared sign-in.

## The download

| From | What | Download | On the phone |
|---|---|---|---|
| The community host, the launcher's own source | 299 client files in 573 chunks | 2.87 GB | 4.68 GB |
| This project's signed release `v0.7.3` | the server's `content` and `terrain`, 456 files | 0.65 GB | 0.65 GB |
| The community host, when the player first joins another world | the third of `FreeRealms.exe` that has the login key | 2.5 MB | 16 bytes |

The first two together: 3.52 GB to download and 5.33 GB on the phone, which must have 5.64 GB free: 0.31 GB stay for the
system. The app counts these itself, from the plan.

That is all of the packs, music and sounds included, except five chunks (42 MB) of sounds that no table of the game
names: the trading card game's narrator and a few unused pieces. They are holes in the pack files and take no space. Also
left out: every Windows program (but see the login key below), the trading card game, other languages, and the interface
files outside the packs but for three fonts. `fetch/groups.tsv` is the one place that says what is taken and why; add a line there and make a new plan.
`make_plan.py` prints what each group comes to.

**A feature is tested on a phone's files, not on the full client**, which has files the phone does not get. This makes
such a game folder in some seconds; its `<new folder>` is then played instead of the full one, with any build:

```sh
python3 fetch/phone_folder.py "<game folder>" "<work folder>" "<new folder>"
free-realms "<new folder>" ... 2>&1 | grep "NOT ON THE PHONE"
```

The second line names each file that the app asked for, the original has and the phone lacks. It sees what goes through
`Packs`; code that opens a file of the client itself finds nothing there and has to say so. Only what was played is
checked. For the rest there are lists. The script says
which forms of a line it knows, and fails on any other, and on a name that the original does not have either:

```sh
python3 fetch/check_plan.py "<installed client folder>" <list.tsv>
```

- **Everything comes over HTTPS**, and nothing is used before it matches a SHA-256. For the client those are in
  `fetch/client.plan`, inside the app, made from the index the launcher pins; for the server they are in the release's
  list, which must carry the release key's Ed25519 signature and the tag the plan names. No weaker checksum is relied on.
- **It goes on where it was** after a lost connection, a pause, a restart or a killed app. At most three unfinished
  chunks (8 MB each) come again; release files go on in the middle. Nothing compressed is stored.
- **A version is complete or not there.** An update is built in a folder of its own, from the old one plus what changed,
  and read back whole before it is played. On an iPhone, taking over is a copy without cost. On Android, files that stay the
  same are moved, so an update needs room only for what changed. The room is counted before anything is touched, and the
  app names what is missing. A note of the moves is written first, so they can go back whenever the app is ended.
- **The older files** play only with an app whose release differs in the patch number (`packaging/RELEASE.md`): **Not now**
  then moves everything back and starts the game. Otherwise the server in the app is newer than those files and could spoil
  the save, so the world waits, and the player is told so.
- **Damaged later?** "Check the files", under "World", reads everything again and brings only what is wrong. The save is
  not touched. `GameController.checkFiles()` does it from any other screen. When the player brought the files it offers the app's own.
- **The world does not start?** The game says why, also when the server lets the player in and then ends the visit without a
  word (after half a minute). "Try again" is there, "Your world" with the backup and the earlier worlds, and "Check the files",
  or "Download the files" for a player who brought their own.
- **The login key** is no game file. The plan's line `program` names the one chunk that holds it. `fr_fetch::program` fetches
  and checks that like any other, but only into memory: the program is never on the phone's disk and never runs. Just the
  key is kept, with the device's own keys, so it is in no backup and goes with no world. A phone that was set up from a
  backup, or an install from before, gets it at the next first contact with a server. The line does not count for the plan's
  name, so it makes no install fetch or check its files again. "Check the files" does not touch the key.
- **Wi-Fi only**, unless the player agrees to mobile data (the login key's 2.5 MB come over whatever the player plays
  over). The app asks the system before each request, and the system
  enforces it. The files are left out of backups.
- **The older HTTP of the system** (`CFReadStreamCreateForHTTPRequest`) carries it. `NSURLSession` unpacks a compressed
  answer before the app can refuse it, and one megabyte can become a gigabyte in memory. This one unpacks nothing and
  gives bytes only when asked. It is deprecated; certificates are checked as anywhere else.
- **Polite to the hosts:** three connections, longer and longer waits after failures (only bytes that were not there before end them), and no cookies, language or
  device details.
- iOS stops the download some seconds after the app leaves the screen. A background `URLSession` could go on, but it
  hands over whole files at times the system picks, and each would still wait for the app to check and unpack it.

A new version of the app brings a new plan and names the release its own server was built from; an old app never picks up
content its server does not know. To make a plan after either or `groups.tsv` changed (for a release, set `RELEASE` in the script first):

```sh
python3 fetch/make_plan.py "<installed client folder>" "<work folder>" > new.plan && mv new.plan fetch/client.plan
```

`cargo run -p fr-fetch -- "<folder>"` runs the same download on a Mac. In that folder, or in the simulator's, a file
`test-sources` with the line `host http://127.0.0.1:<port>` points it at a test server; `plan <file>` and
`free <bytes>` set another plan and pretended free space. A build for a real phone ignores the file.

## The world between a PC and the phone

Without a world the app first asks: a new one, or the one on the player's PC. Later "World" in the menu leads to the same
choice and to the earlier worlds. The rules, the protocol and the words are in [`savesync`](../savesync/README.md).

- `app/src/transfer.rs` does the work on a thread of its own, on any system. `transfer_ios.rs` has the C functions, and in
  `ios/FreeRealms/`, `World.swift` has the screens and `Scanner.swift` the camera. The code can also be pasted.
- The solo server is stopped, and has saved, before anything looks at the world. `transfer::start` finishes or undoes a
  cut-off import before every start of the server.
- Nothing here changes before the player has answered. Cancelling works until the new world is being moved in, which takes
  a moment.
- In the background a transfer stops after 15 seconds, and the PC is told. If the app is ended, the next start clears up.
- The release that the server in the app belongs to is named in `fetch/client.plan` only; `app/build.rs` gives it
  to every build as `FREEREALMS_SERVER_RELEASE`.
- The code and the names in a world are never logged.

### In the phone's own backup

`app/src/backup.rs` and `savesync::Sealed`. The folder `solo`, with the live world and this phone's private key, is marked
to be left out of backups, and so are the downloaded files and, at every start and return, `client` and `server` in the app's
own folder. The backup gets the folder `backup` instead: the world as one
checked file, the one before it, and the earlier worlds.

- The file is made when the player leaves the app, and at every start, so also after a transfer. It is read back before it
  replaces the last one. If that fails, for a full disk say, the last one stays, the game goes on, and the player reads
  one line with the reason in the world.
- Only listed files and account fields go in (`savesync/src/sealed.rs`). When the server gains a kind of save file, add it
  there, or **nothing new is sealed**. A test looks for new names in the server's code.
- **Before a server of a new minor release has the world for the first time**, `backup::before_upgrade` puts a copy of it with
  the earlier worlds. Without that copy the server does not start, and the player reads why. Going back means the older app
  too: this one plays the copy with its own server. `tests/old_world.rs` does all this with a world that the app with the server 0.6.0 made.
- A keychain item that never leaves the phone tells whether a world was played here. Without it, or with another, the phone
  makes a new key, and the live world, if one came along, loses its history. So no world passes for newer than it is.
  An app from before there were backups left no mark: its world keeps both.
- The player then hears that the world is from the backup, and from when. With a different one in `solo` too they choose, and
  the other goes to the earlier worlds: a new phone and one that lost its keychain item look the same. Both sides say when
  they were last played, as far as their files know. One is called newer only when both know their history.
- When the live world cannot be read, **Your world** offers the sealed one. A sealed one that this app cannot use, because it
  is damaged or of a newer app, is in nobody's way: the live world or the PC's goes on, and it waits as `aside-*` until an
  app can read it. Then it is under **Earlier worlds**.
- If a character has a save here and none in the world that would be played, they are named before that one is taken. If the
  save got lost here, the player hears it once, and the last sealed world that had it goes to the earlier ones.
- A world is sealed only when the server's own loaders take it with the content that is here. One that they refuse leaves the
  sealed files as they are, and **Your world** offers the sealed one. The loaders run at a start whose world is not the
  sealed one, and after a refusal also when the player leaves (`solo/refused`).
- The loaders look at less than the server does when a character enters. So `backup/entered` names the sealed revision that a
  character last really stood in, and that file stays until a later one was entered. When the server refuses to load the
  character, **Your world** offers that one, and a copy goes to the earlier worlds, because another character may still
  enter and move the note on. A server that is only slow changes nothing of that. The note is in the backup: a new phone
  where the newest world is refused offers the entered one at the next try.
- `solo/sealed` notes which file was sealed last. If `backup` has a newer one, an older `solo` came back, and the player is
  asked. When only some files are older, nothing tells that from an app that was cut off: the sealed world then goes to the
  earlier ones.
- A backup of a world that others played in holds their characters' names, chat and mail, their hashed login names and
  their public keys, as the world itself does. Nobody's private key is in it.

`cargo test --release -p fr-app --test backup` plays the restored phone, two phones from one backup, a torn one and a
damaged one. A real backup and restore, and what the keychain does then, can only be seen on a real phone.

`cargo test --release -p fr-app --test transfer` plays both sides on one computer.

## Formats

`cargo run --release -p fr-assets -- coverage "<client folder>"` reads every file and reports what fails. On the
installed client:

| Format | Read | | Format | Read |
|---|---|---|---|---|
| `.dme` models | 7116 / 7116 | | `.gzne` zones | 193 / 193 |
| `.dma` materials | 8806 / 8806 | | `.dsk` skeletons | 873 / 874 |
| `.adr` actors | 8666 / 8666 | | `.gr2` animations | 9109 / 9109 |
| `.gcnk` terrain | 3188 / 3196 | | `.dds` textures | 71994 / 71994 |
| `.gck2` baked ground | 2740 / 2748 | | `.cdt` collision | 2957 / 2957 |

The eight missing terrain chunks are `sh_snowball_battle_*` stubs with nothing in them.

`cargo run --release -p fr-assets -- effects "<client folder>"` does the same for the effects (`assets/src/effects.rs`):

| Part | Read |
|---|---|
| Particle files (`<ParticleEntity>`) | 3263 / 3263, of them 2853 with nothing left over |
| Composite effects | 1988 |
| Their parts that find their row | 2309 / 2319 particles, 2838 / 2843 sounds, and all 225 others |

Left over in the files: `HideFlatness` (524 times), 75 instances of emitters that do not exist, `<Variable>` (28), bump
maps (18) and `Scattering` (17). 27 triggers have a slot 2, whose meaning is not known.

A sound is one call for a feature: `game.cast.sound.play(number, At::Actor(guid))`, or `At::Point` or `At::Everywhere`.
A loop or an effect ends with `stop(handle)`, and by itself when the player leaves the place or loses the server; one that
is to go on in the new place is started again at `Event::Zone`. The places, steps and voices sound by themselves
(`features/sound.rs`). A fight has the place's fight music while its feature holds `Mode::Fight`, or between
`game.cast.sound.fight(true)` and `fight(false)`.

On a phone the silent switch silences the game, and another app's music takes the place of ours. When headphones are pulled out it stays silent until
some are back, a volume is changed or "Turn on" is pressed in the Sound screen. Birds and owls follow `--hour`, as the light
does; it stands still at 13:00, because the server sends no time of day.

## Hearing it without a speaker

```sh
cargo run --release -p fr-sound --example render -- "<client folder>" walk out.wav
```

This walks from Snowhill to its mine through a fight and into the night, writes what is heard to a file and prints its
level, clipped samples and holes. `play`, `check` (decodes every sound file), `list` and `device` (the real output,
muted) are the other commands; see the head of `sound/examples/render.rs`. The game itself is
heard when somebody plays it; with `--script`, `--do` and `--screenshot` it is silent, unless `--sound file.wav`
writes what would be heard. A script on the simulator takes the same option.

## Checking against the server

`FREEREALMS_GAME="<game folder>" cargo test --release -p fr-app --lib server_rules -- --nocapture` walks a few hundred
random ways through Cobblestone Village and asks the server's own terrain and collision about every step.

## What is missing for a full game, in order

1. Quests, then shops and the inventory: the server has them, the phone has no windows for them.
2. The game's own interface, which is Scaleform `.gfx`. Today's windows and buttons are plain ones in its place.
3. A character creator. A new player is always Willow Fern.
4. Fighting, mounts, pets, and moving between zones by door and map.
5. Minigames.
6. The rest of the sound: echo in caves.
7. The rest of the picture: shadows of who walks about, grass and flowers, bloom, and the client's real water.
8. Android: a real device; only the emulator has run it (`android/README.md`).
