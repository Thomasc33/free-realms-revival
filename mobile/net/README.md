# freerealms-net

The half of the mobile client that has no graphics: a solo server inside the app, and a network
client that plays on it or on somebody's realm. Plain blocking Rust with threads; no async runtime
and nothing specific to one system.

It runs the desktop's own code. `osfr-tools` with the feature `embedded` exposes the gateway, the
login server and the headless `osfr-bot` client as modules; `run(args, …)` takes the options the
programs take on a command line, and the programs' `main` is that same call. The solo server is the
gateway alone: its player logs in through the login server's `LoginService`, called directly.

## Playing

```rust
use freerealms_net::*;

let config = SoloConfig {
    content, terrain: Some(terrain), // from the server release, read only
    client,                          // the player's own Resources/, locale/, FreeRealms.exe
    state,                           // the save: the same files as a PC's server/state
    device,                          // this device's keys
};
let solo = Solo::start(&config)?;    // blocks; not on the interface's thread
let new = new_character(&config.client, StartingLook::HumanFemale, "Willow", "Fern")?;
let client = Client::connect(solo.realm(), Character::FirstOrNew(new))?;

// every frame
while let Some(event) = client.next_event(Duration::ZERO) { /* Zone, SelfMoved, Added, … */ }
client.walk(position, heading);
client.interact(npc_guid);
client.chat("hello");
```

The words behind text ids come from the player's locale plus our own rows in `data/release/locale-additions.json`, which
is built in. The launcher writes those into the PC's files; here they join in memory (`load_names`), because a changed
download would count as damaged. A row of the original always wins.

Another realm is a `Realm` value instead of `solo.realm()`:

| Field | From |
|---|---|
| `login`, `broker` | the realm's address; the broker is TCP port 20043 unless it says otherwise |
| `server_id` | its listing, or `server_identity(broker)` once when the player adds it, then kept |
| `handle`, `key` | the account name and this device's Ed25519 seed; the owner enrolls `public_key()` |
| `login_key` | `login_key(bytes of the player's own FreeRealms.exe)` |

The login is the launcher's key-pair login (AUTH2). The protocol key is never in this repository or
in the app: it is taken from the player's client and checked by its SHA-256. `Solo` keeps it in
`device/client-login-key.bin`, after which `FreeRealms.exe` is no longer needed. Without that file, as after a
download on a phone, a solo world uses a key made at each start: its login never leaves the app. Before a
visit to another world, `fr_fetch::program` brings the part of the program that has the key, and
`keep_login_key` keeps it.

### Events

`Zone`, `SelfMoved`, `Own`, `Added`, `Moved`, `Animated`, `Removed`, `Chat`, `System`, `Packet`, `Expired`, `Disconnected`. What a renderer does with each is in the next section.

- `Own` is the player's own body with everything worn. It comes on arrival (perhaps first without
  clothes, a moment later with them) and again after a change of look, job or clothes.
- `Added` carries the name, the model id (`Models.txt`), textures, tints, head, hair, attachments,
  scale, place and heading. The same guid can be added again with a new look.
- `SelfMoved` is the server placing the player. `walk` is not echoed.
- `Zone` ends every actor known so far. The client answers the zone change itself.
- Everything else is a `Packet`. `wire/` reads them, one file per feature with its decoders and requests:
  `wire::talk` has `menu` (26/9), `dialogue` (26/3) and `quest_offer` (49/1). They carry text ids;
  `text(id)` gives the words.
  They can also come unasked, on arrival for example.
- `Expired` or `Disconnected` is the last event. `Expired`: the server ended the session because it
  heard nothing from this client for a minute. It does not say so; the client notices that it stopped
  answering, about 2 s after a suspended app wakes. `Disconnected` is every other end. The client never
  enters again by itself.
- `Packet` is everything not decoded, for example a shop. The messages behind
  `Own` (12, 38/5, 38/6, 38/21) come as `Packet` too, for the interface. `client.send` sends any
  request.
- Names need the player's locale. `Solo` loads it; for a remote realm call `load_names(client)`.

## Joining it with the renderer

`mobile/app` draws one body from an `.agr` file at a fixed place. This is what replaces that. The two
have not been joined yet: the calls below are this crate's, tried by `tests/solo.rs` and
`examples/phone.rs`; the file rules were checked against the client's packs and tables.

One value lives beside the frame loop: the `Solo`, the `Client`, `own: Option<Actor>`,
`actors: HashMap<u64, Actor>` and the chat lines. Start and connect on a worker thread and hand both
to the frame loop when they are ready (about 2 s).

### Each frame

```rust
while let Some(event) = client.next_event(Duration::ZERO) {
    match event {
        Event::Zone(zone) => { actors.clear(); load_zone(&zone.name, &zone.sky); }
        Event::SelfMoved { position, heading } => player.place(position, yaw(heading)),
        Event::Own(body) => { dress(&body); own = Some(*body); }
        Event::Added(actor) => { actors.insert(actor.guid, *actor); } // also replaces
        Event::Moved { guid, position, heading } => glide(guid, position, yaw(heading)),
        Event::Animated { guid, animation, base } => play(guid, animation, base),
        Event::Removed { guid } => { actors.remove(&guid); }
        Event::Chat { speaker, name, text } => say(speaker, name, text),
        Event::System(text) => note(text),
        Event::Packet(packet) => features.hear(&packet), // by `wire::Op`
        Event::Expired => enter_again(), // both: see "In the background"
        Event::Disconnected(why) => reconnect(why),
    }
}
player.step(…);                                                 // the renderer's own movement
client.walk(player.feet.to_array(), heading(player.yaw));       // only while in the world
```

- **Axes** are the renderer's: x north, y up, z east, in metres, y at the feet. **Angles are not.**
  Here 0 faces +z and the direction is `(sin h, cos h)` in (x, z); the renderer's `Player::yaw`
  turns from x to z. So `yaw = FRAC_PI_2 - heading`, and `heading = FRAC_PI_2 - yaw`.
- **Where to start.** Do not draw or `walk` the player before the first `SelfMoved`. Every later one
  is a teleport: put the player there at once. Snapping to the ground is fine.
- **Moving others.** `Moved` comes in steps, several a second for somebody who walks. Glide from the
  drawn place to the new one over the time since the last step, and choose stand, walk or run from
  that speed. (R)
- **Order.** `Moved`, `Animated` or `Chat` may name a guid that is not known (yet): ignore it, except
  that the player's own guid is `client.guid()` and is never in `Added`.

### From an actor to files

1. **Body.** `model` is a row of the client's `Resources/Models.txt` (`^` between columns): column 2
   is the `.adr`, column 3 the race and column 6 the gender. A player is 1 `human_m.adr`,
   60 `human_f.adr`, 2 `fairy_m.adr` or 61 `fairy_f.adr`. `texture` and `tint` name aliases of that
   `.adr` (empty: its default ones). `scale` multiplies the size.
2. **Head, hair, clothes.** `head`, `hair` and each `attachments[i].model_name` are more `.adr`
   files on the body's skeleton, any of them possibly empty. Fill in the name first:
   `<race>` is `human` or `fairy`, `<gender>` is `m` or `f`, and `<hairtype>` is `full`, or `hat`
   when something is worn in slot 1 (R). Example: `freestyle_<race>_f_feet_heelboots.adr` becomes
   `freestyle_human_f_feet_heelboots.adr`.
3. **Colours.** An attachment's `texture_alias` picks the texture. Its colour is `tint_id`, the `id`
   of a `TintVal` in `Resources/Tints.xml` (r, g, b from 0 to 1), applied to the materials that
   `tint_alias` names. `Library::dress` takes only a name today and needs the colour as well.
   (R) `skin_tone`, `face_paint` and `customization` are alias names too, and `hair_color` and
   `eye_color` are tint ids.
4. **Slots** are rows of `EquipmentSlotDefinitions.txt`: 1 head, 2 hands, 3 chest, 4 legs, 5 feet,
   6 shoulders, 7 weapon, 17 a costume for the whole body.
5. **Animations.** `Animated::animation` is the `id` of an `AnimationSlot` in
   `Resources/AnimationTypes.xml`; its `name` (`loc_stand` is 1) is the slot name in the body's
   `.adr`. `base` loops; the other kind plays once and returns to the last base or to standing.

An actor whose files are missing should still stand there as a name: some rows of the original have
no model in the packs.

### Names, chat and touch

- Draw `name` over an actor when it is not empty. Props such as wells and anvils are actors too.
- `Chat::name` is empty for an NPC: take it from `actors[&speaker]`. The player's own line comes back
  as a `Chat` with `speaker == client.guid()`, so do not print it when sending.
- Send with `client.chat(text)`.
- A tap on an actor with `interactable`: `client.interact(guid)`. The server wants the player near it.
  The answer is a menu (`wire::talk::menu`); NPCs may also speak at once. Send the player's answer
  with `client.send`: `talk::select(guid, id)` for a menu, `talk::answer(id)` for a dialogue and
  `talk::answer_quest(quest, yes)` for an offer.

  Numbers are little-endian. The server closes a dialogue with the `Packet` `26, 0, 4, 0`.

## Saving

`state` is separate from everything else and is the only folder to move between devices.

- `solo.save()` writes what is not on disk yet and keeps running. Only the last seconds of walking
  ever wait; every other change is saved when it happens.
- `solo.save_copy(folder)` also copies the whole save while the world stands still, without lock
  files. This is what to send to another device while the server runs.
- `solo.stop()` ends every session. `Ok` means everything is on disk and `state` is free to be moved
  or replaced; an error means it may not be.

**Locks.** `Solo::start` takes the save's locks with `osfr_tools::save_lease::take`, as the desktop
gateway and `savesync` do, before it writes anything. All are exclusive file locks, kept until `stop`
returns:

1. `state.lock`, beside the `state` folder;
2. `state/characters/.osfr-gateway.lock`;
3. `state/character.json.gateway.lock`.

Whoever comes second, another server or a transfer, gets an error and changes nothing. Only under all
three it takes `state.accounts.lock` (beside the folder, shared, for a moment) and
`identity.accounts.json.lock`, to add this device's key. If that file is left over from a
killed app, it is removed after staying unchanged for half a second. A login that creates a character
takes it too. The folder must be called `state`, or a transfer would use other locks; `Solo::start`
refuses another name. Use one `device` folder for one `state`.

**A transfer that was cut off** waits as `state.ready` or `state.replaced` beside `state`. Every gateway
refuses to start then and makes nothing, and `Solo::start` returns `StartError::Unfinished`: call
`savesync::World::open` on the folder that holds `state`, then start again. `savesync` asks for this
device's public key (`Device::login_key`): `device_key(&config.device)` gives it, and makes the key if
there is none yet.

A save from a PC works as it is. This device's key is added to its `local` account (four keys at
most: the newest other device's gives way, never the PC's).

## In the background

**iOS** suspends the app a few seconds after it leaves the screen, may end it at any time after
that without telling it, and may take its sockets. A solo server therefore does not run in the
background.

1. On `didEnterBackground`, inside `beginBackgroundTask`: `solo.save()`. It took 13 to 34 ms on a PC.
2. On return, keep reading events. When `client` reports `Expired` or `Disconnected`, make a new
   `Client`; the app need not watch the clock. The server ends sessions that were silent for 60
   seconds, and saves them. A frozen app froze its server too, so the old session may also have
   survived: then nothing is reported and play goes on. Try `Client::connect` again for a few seconds
   before showing an error, as long as `running()`.
3. If `solo.running()` is false the system took a socket: `solo.stop()`, then `Solo::start` again.
   The player was saved when that happened. The server may notice up to 0.2 s after the client.

To replace `state` (a sync), stop first and start after. To be safe rather than quick, stop on every
move to the background: starting again in the same process took 0.7 s on a PC and 0.2 to 0.3 s on a Mac.

**Android** can keep the process for a long time, freeze it or kill it. Do the same in `onStop`.
Loopback sockets need the `INTERNET` permission too.

**Other apps on the device** can reach loopback ports. The solo server opens the world's UDP port and
nothing else; there is no login port or key broker, whose limits every program on the device would share. The world wants a ticket that only the login inside the app gives. A program
that kept opening connections to the world's port did not keep the player out.

**Tried** with `examples/phone.sh`, on a Mac and in an iPhone simulator (iOS 27): the process frozen
for 65 s; frozen for 65 s after its sockets were taken with the system call iOS itself uses; and
killed right after `save()`. The player was back at the same spot each time. The client noticed lost
sockets at once, `running()` 0.05 to 0.16 s later. One of the first simulator runs with lost sockets could not
reach the login after the restart, probably because starting a simulator stalls loopback TCP on the
whole Mac; solo play no longer uses TCP to log in. **Not tried:** a real iPhone or iPad, the app states of a real app
(`beginBackgroundTask`, memory warnings), battery use, and Android.

## Limits

- A realm may send 4,096 messages in one group, groups 4 deep, and 32,768 messages or 32 MB between
  two reads; 64 MB of events may wait for the app. More ends the connection. (R) Entering the six most
  crowded places of the world sent at most 193 messages, 1.03 MB in all, and our server groups none.
- One solo server per process, and one `state` path for the life of the process.
- `Solo::start`, `Client::connect`, `stop` and dropping either value block.
- The app must read events: with 32,768 unread the client disconnects.
- The server trusts the client's position, as with the original client. Speed, ground and walls are
  the renderer's job.
- Characters are created with the client's four starting looks; `NativeCreation` allows any other.
- The solo player is not made an admin, as the PC launcher does.
- The card game's port (17782) is not opened, because the client here has no card game (`Solo::start`).
- Server events are printed to standard output, as on the desktop.

### Memory, start and size

Release build on a Windows PC, the 0.4.1 server files, one player:

| | Memory | Ready after |
|---|---|---|
| Desktop gateway, whole terrain | 734 MB | 10.6 s |
| Desktop gateway, heights only | 262 MB | 5.5 s |
| `Solo` and `Client`, paged terrain | 272 MB | 2.1 s |

The first two are the gateway alone, on a busier machine.

`examples/phone.rs`, release build on an M4 Pro, memory as the system counts it against an app:

| `Solo` and `Client` | Playing | After restarts | Ready after | In the world after |
|---|---|---|---|---|
| Mac | 266 to 277 MB | 311 MB, steady over six | 0.7 to 1.4 s | 0.8 s |
| iPhone simulator | 149 to 161 MB | up to 257 MB | 1.1 s; 4.9 s the very first time | 0.8 s |

A phone is slower than either, and the renderer's memory comes on top.

The 541 MB of `terrain` are nearly all placed-object collision (`zone_*.obs`, 255 MB for the
overworld alone). The solo server passes `--paged-terrain`: heights are loaded, collision is read
from the file one 8 m cell at a time and a little of it is kept. The answers are the same as with
everything loaded, and a damaged file is refused as a whole too: each is read through once at the
start, which took 0.22 s for all 494 MB from a Mac's disk and 0.04 s when they were in its cache. The files still take their space on the device; without them (`terrain` holding
only `zone_*.hgt`, 70 MB) pets and followers walk through walls and under bridges.

## Tests

```
cargo test --release -- --nocapture
```

`tests/solo.rs` needs `FREEREALMS_NET_FIXTURE`, a folder with copies of an installed game's
`content`, `terrain`, `client` and optionally `state`; it skips without it. It never writes there
and uses free loopback ports. Never point it at files in use: it is meant for copies.

`examples/phone.rs` plays the ways a phone treats an app, with the same fixture. In a simulator it
needs no screen and no app:

```
cargo build --release --example phone --target aarch64-apple-ios-sim
examples/phone.sh <target folder>/aarch64-apple-ios-sim/release/examples/phone <fixture> <work folder> <simulator id>
```

Leave out the simulator id (and `--target`) to run it on the Mac itself.

The server needs nothing from the build machine: `tests/solo.rs` also passes with this repository
made unreadable to it.
