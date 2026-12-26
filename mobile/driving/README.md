# Driving

`fr-driving`: karts and derby cars without graphics and without a network. The phone drives its own car, as the original
client does, and tells the server where it is.

| File | What it is |
|---|---|
| `spec.rs` | A car as the server defines it (33/11, 34/10): masses, springs, grip by ground, gears, boost, hits. |
| `world.rs` | The collision of a track or arena from the player's own packs, with the checkpoints and the edge of the course. |
| `car.rs` | The car: a port of the original's vehicle, in fixed steps of 1/60 s at any frame rate. |
| `rival.rs` | Another car: drawn between the places the server tells, and something to bump into. |
| `race.rs`, `derby.rs` | A race and a match as the player lives them: packets in, requests out, news for the screen. |
| `gates.rs` | Which checkpoints are worth a claim: the server limits their number and does not answer a refused one. |
| `pilot.rs` | A driver for checks. |

Two checks run without a screen:

- `cargo run --example laps -- "<game folder>" <scene> [car] [laps]` drives a track without a server.
- `cargo run --example play -- "<game folder>" "<own work folder>" <row of MiniGameData.txt>` plays a whole race or match
  against the real solo server.

## The life of a race

The phone drives its own kart and says where it is. The server runs the others, the boxes, weapons, laps and results.
Family 33 unless a family is named; the codecs are in `mobile/net/src/wire/kart.rs`.

1. The Games window asks to play a row of its own (`portal::play`). The server offers the race (41/114) and moves the
   player to the track's zone.
2. With the track loaded and 41/107 heard, the phone asks for the karts. Each comes with its definition and its place on
   the grid; the phone answers that it has joined.
3. "Go" (41/108) starts the countdown, 4 to 0. At 0 the karts may drive.
4. While driving, the phone sends its place every 50 ms, every checkpoint it passes (once in a
   lap, see `gates.rs`), every box it touches, and the full
   boost meter. The server checks speed and distance, grants the item, and tells everybody's place and laps.
5. Items are used oldest first. The server owns missiles, mines and blasts; the phone moves its own kart when one hits.
6. Over the line the state becomes finished, and done once the standings are final.
7. Closing the results, or giving up (41/109), ends in 41/121 and the way back to the world.

## The life of a derby

Family 34; the codecs are in `mobile/net/src/wire/derby.rs`.

1. The match is offered with 39/16, and started with 39/5, which 39/17 confirms.
2. The phone registers and gets the cars. It answers each state from 3 to 8, and each number of the countdown.
3. While the match runs, the phone sends its place every 50 ms, its hits on others with their force (at most
   20,000, or the server refuses them), and the power-ups it
   touches. The server counts health and points.
4. A car without health takes no controls until the server puts it back on the grid.
5. After the results state comes the closing state; then the results may be closed. 39/6 gives up earlier.

## The garage

1. The row 1079 of the Games list brings an offer (41/114 of kind 12), which the phone takes at once, and a room of its own.
2. The player's cars come with the own record (family 12) at the entry to the world, and again with 137/3 when they
   change. The car on the stand comes with 139/2, and choosing another brings a new 139/2.
3. A part from the bag is fitted with 139/3 and taken out with 139/6. The server answers with 137/2 and the car again, or
   with nothing when it refuses. A part fits when its class is one of the vehicle's in `VehicleItemClasses.txt`
   (00c2cb80). Only the decal changes how the car looks: the server has one look for each car.
4. 41/109 leaves the room. Who has never raced has no car yet; the server says so in a line of text.

## Where it comes from

Numbers come from the definition the server sends; behaviour from functions of `FreeRealms.exe`, named in the code. The
main ones: 009d7b50 reads the definition, 00feaa30 runs a step, 00fe8160 is the engine, 00ffb510 the springs, 00ffca80
turning and gravity, 00ffe600 the grip, 00fec5a7 the boost, 0076be20 the kinds of ground.

## What is a guess (R)

- The terrain's own grip: the chunks name no material, so it is that of the asphalt meshes.
- A car's body against walls is six spheres in the box of its definition, with no bounce and a little friction.
- Two cars meet as boxes; only the own one is moved, and the server hears how hard it was.
- An explosion throws a kart within 5 m, unless it has a shield or fired the shot.
- Being put back: one second after leaving the course, at the last place well on it, and farther back each time that did not
  help. The server has no message for this. Leaving the course is being far under it, or half a second over nothing. A car
  that does not get on for four seconds of gas or brake counts as stuck and is put back too.
- How far an opponent in a kart race turns the wheel, from how fast the car turns: nobody sends it.
- Two cars push the own one together no farther than a wall can hold in one step.
- Most derby cars carry a rising number where karts have the pace at which a boost's extra speed fades.

The original has no "put back" either, as far as its code shows: the sheets of material 23 around some courses only set a
flag of the vehicle (00feb936) that nothing found reads.
