# freerealms-net

The half of the mobile client that has no graphics: a solo server inside the app, and a network
client that plays on it or on somebody's realm. Plain blocking Rust with threads; no async runtime
and nothing specific to one system.

It runs the desktop's own code. `osfr-tools` with the feature `embedded` exposes the gateway, the
login server and the headless `osfr-bot` client as modules; `run(args, …)` takes the options the
programs take on a command line, and the programs' `main` is that same call.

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

Another realm is a `Realm` value instead of `solo.realm()`:

| Field | From |
|---|---|
| `login`, `broker` | the realm's address; the broker is TCP port 20043 unless it says otherwise |
| `server_id` | its listing, or `server_identity(broker)` once when the player adds it, then kept |
| `handle`, `key` | the account name and this device's Ed25519 seed; the owner enrolls `public_key()` |
| `login_key` | `login_key(bytes of the player's own FreeRealms.exe)` |

The login is the launcher's key-pair login (AUTH2). The protocol key is never in this repository or
in the app: it is taken from the player's client and checked by its SHA-256. `Solo` keeps it in
`device/client-login-key.bin`, after which `FreeRealms.exe` is no longer needed.

### Events

`Zone`, `SelfMoved`, `Added`, `Moved`, `Removed`, `Chat`, `System`, `Packet`, `Disconnected`.

- `Added` carries the name, the model id (`Models.txt`), textures, tints, head, hair, attachments,
  scale, place and heading. The same guid can be added again with a new look.
- `SelfMoved` is the server placing the player. `walk` is not echoed.
- `Zone` ends every actor known so far. The client answers the zone change itself.
- `Packet` is everything not decoded yet, for example animations (35/8), the answer to a click
  (26/9) and the player's own record (12). `client.send` sends any request.
- Names need the player's locale. `Solo` loads it; for a remote realm call `load_names(client)`.

## Saving

`state` is separate from everything else and is the only folder to move between devices.

- `solo.save()` writes what is not on disk yet and keeps running. Only the last seconds of walking
  ever wait; every other change is saved when it happens.
- `solo.save_copy(folder)` also copies the whole save while the world stands still, without lock
  files. This is what to send to another device while the server runs.
- `solo.stop()` ends every session. `Ok` means everything is on disk and `state` is free to be moved
  or replaced; an error means it may not be.

A save from a PC works as it is. This device's key is added to its `local` account (four keys at
most: the newest other device's gives way, never the PC's).

## In the background

**iOS** suspends the app a few seconds after it leaves the screen, may end it at any time after
that without telling it, and may take its sockets. A solo server therefore does not run in the
background.

1. On `didEnterBackground`, inside `beginBackgroundTask`: `solo.save()`. It took 13 to 34 ms on a PC.
2. On return: if the app was away for more than a minute, or `client` reports `Disconnected`, make a
   new `Client`. The server ends sessions that were silent for 60 seconds, and saves them.
3. If `solo.running()` is false the system took a socket: `solo.stop()`, then `Solo::start` again.
   The player was saved when that happened.

To replace `state` (a sync), stop first and start after. To be safe rather than quick, stop on every
move to the background: starting again in the same process took 0.7 s on a PC.

**Android** can keep the process for a long time, freeze it or kill it. Do the same in `onStop`.
Loopback sockets need the `INTERNET` permission too. Other apps can reach loopback ports, but the
login needs this device's key and the gateway a ticket from the login.

None of this section has been tried on a phone yet.

## Limits

- One solo server per process, and one `state` path for the life of the process.
- `Solo::start`, `Client::connect`, `stop` and dropping either value block.
- The app must read events: with 32,768 unread the client disconnects.
- The server trusts the client's position, as with the original client. Speed, ground and walls are
  the renderer's job.
- Characters are created with the client's four starting looks; `NativeCreation` allows any other.
- The solo player is not made an admin, as the PC launcher does.
- The card game's fixed port (17782) is opened when free; the client here does not use it.
- Server events are printed to standard output, as on the desktop.

### Memory, start and size

Release build on a Windows PC, the 0.4.1 server files, one player:

| | Memory | Ready after |
|---|---|---|
| Desktop gateway, whole terrain | 734 MB | 10.6 s |
| Desktop gateway, heights only | 262 MB | 5.5 s |
| `Solo` and `Client`, paged terrain | 272 MB | 2.1 s |

The first two are the gateway alone, on a busier machine. Starting `Solo` a second time peaked at
345 MB for a moment.

The 541 MB of `terrain` are nearly all placed-object collision (`zone_*.obs`, 255 MB for the
overworld alone). The solo server passes `--paged-terrain`: heights are loaded, collision is read
from the file one 8 m cell at a time and a little of it is kept. The answers are the same as with
everything loaded. The files still take their space on the device; without them (`terrain` holding
only `zone_*.hgt`, 70 MB) pets and followers walk through walls and under bridges.

## Tests

```
cargo test --release -- --nocapture
```

`tests/solo.rs` needs `FREEREALMS_NET_FIXTURE`, a folder with copies of an installed game's
`content`, `terrain`, `client` and optionally `state`; it skips without it. It never writes there
and uses free loopback ports. Never point it at files in use: it is meant for copies.
