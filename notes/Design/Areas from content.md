---
type: design
updated: 2026-12-24
status: SERVER WRITTEN; NOT YET SEEN IN THE CLIENT
---
# Areas from content

A place of its own that a player walks into through a door, as data. No Rust for each area. Everything here is ours (R);
the original kept its places in one continent and its battle instances. Loader: `src/areas.rs`, session: `src/gameplay/areas.rs`.

A pack with an area says `"format": 3` in `mod.json`: a server of format 2 takes the file, but shows nothing of it.

## The file `server/areas/<pack id>.json`

`{"schema_version": 1, "areas": [ {...} ]}`

| Field | Meaning |
|---|---|
| `id` | Number of the place and its zone; 100000 or more, from the lane's own range |
| `key` | Its name for doors and for `realm area <key>` |
| `name` | Shown on screen on arrival |
| `scene`, `sky` | A scene and a sky of the client by name, or a scene of the pack |
| `pack` | The pack a player must have installed (its scene files). Leave out when the client's own files are enough |
| `arrive` | x, y, z and heading in radians: 0 looks to +z, a quarter turn (1.571) to +x, minus a quarter to -x |
| `bounds` | Two corners. Whoever leaves the box (a fall, a climb) is put back at `arrive` |
| `actors` | Below |

An actor has `guid`, `model_id` (`Resources/Models.txt`) and `at` (x, y, z, heading), and may have:

- `name`: a nameplate; without it there is none. Plain text, no text number needed.
- `scale`, `texture_alias`, `tint_alias`, `animation_id`, `effect_id` (a lasting effect of the client: glow, sparkles, music).
- `zone`: 0 puts it in the open world. That is how the way in stands outside.
- `to`: a door. The key of an area, or `home`: back to where the player came from.
- `click`: `item_id` with `regrow_seconds` (one for each player each time) and/or `say_string_id`.
- `reach`: metres in which a click counts (12). `path` with `speed`: a round it walks, the same for everybody.

`Models.txt` also names models whose mesh the client does not have (318, 483, 3142). They stay invisible: look at each one
in the game. A model may be much larger than its name says (482 is 24 m wide before the client scales it).

People with talk, quests or shops are ordinary `server/npcs/` rows with `house_zone_id` = the area's `id`.
A quest goal `visit_zone` may name that `id`; so may `visit_position` as its `zone_id`.

## What is safe

- The save keeps the place in the world where the player went in. Log off inside, lose the connection, or start again
  without the pack: the player stands there again.
- Without the pack its door is gone as well. A door to an area that is not loaded is not shown.

## Ground of our own

`scripts/scene_writer.py` writes a scene: ground from a height function, collision, painted ground pictures, objects of the
player's client by name, music and sounds by number (`Music(Background)` and `Sound(Background)`, ids of the client's
`ActorSoundEmitterDefinitions.xml`). The surface of the sea model `test_water_03.adr` lies half its scale above its place. Example: `packs/plus-area-bare-hill/source/make.py`. What a scene file may look
like before a client loads it: `src/scene_files.rs`.
