# fr-flash: the original Flash movies in the native client

The original client drew its windows, HUD and arcade minigames with 591 Scaleform movies (`.gfx`), all ActionScript 2.
This crate plays them from the player's packs with [Ruffle](https://ruffle.rs), in the client's own wgpu device and frame.
No movie, picture or text of the game is in this repository.

```rust
let stage = Stage::new(&instance, &adapter, &device, &queue, format, samples, depth); // once
let mut movie = Movie::open(&stage, files, "game_mining.gfx", (width, height))?;       // `files`: the packs
movie.advance(seconds, &mut bridge);   // every frame: runs scripts, hands their commands to the bridge
movie.render();                        // before the frame's own passes; draws only when something changed
movie.draw(&stage, &mut pass, rect);   // every frame, last
```

What the host has to do, as the original client's Lua did:

- **A minigame** (`MiniGameFlash.commands`): give every text of a 39/14 packet to `_root.OnMessage`, and send the text in
  `FR_event` `SendMsg( "...")` back as 39/14. Answer `ShowTutorial(n)` with `_root.OnTutorialClosed()` once its window is
  closed; `ReadyToStartGame()` of the spot-the-difference movie waits for the same call. `StringBatch(...)` needs no answer. Sounds, music, score, stars and timer are plain commands.
- **A window or HUD part:** call the functions the Lua calls, such as `_root.setTarget(name)`, and act on `FR_event`.
- **Texts:** `Files::text` gets the name behind `S##`. `Resources/CodeStringMappings.txt` has its number, the language file
  its words. The same function answers a minigame's `StringByName(name)`, and `Files::text_by_id` its `StringById(number)`,
  at once: the script reads the text in its next line. The bridge hears of it too, and answers with
  `_root.OnString(name or number, text)`: Treasure War waits for that.
- **Pictures:** `Files::image` gets `ii://<image id>`, `si://<image set>,<type>` and `imgps://...` (player portraits). The tables
  are `Resources/Images/Images.txt` and `ImageSetMappings.txt`.

Try a movie: `cargo run -p fr-flash --example movie -- <client dir> target.gfx 800x300 <out dir> wait=0.5
"call=_root.setTarget|Robgoblin" "call=_root.setHealth|35|100" wait=1 shot=target`.

## When a movie stops

After every `advance`, ask `movie.stopped()`. `Some(reason)` means that it does nothing any more and only keeps its last
picture: close the game as if the player had quit. `Stopped` says why:

- `Scripts`: Ruffle ended them (a script of a frame ran for 2 seconds, functions called each other too deep, or an
  instruction is damaged), or a call of the game was left half done after 2 seconds, or the movie held up the game for 2
  seconds twice within 20. A single slow step does not end it, so a slow phone may have one.
- `Panic`: the player's, caught.
- `Commands`: a flood of them.
- `Message`: a server's board size or power that no movie can count up to.

`open` returns an error for the same reasons, and for a movie that would load more than 512 MB or 4,000 files.

Some things cannot be caught. A stack overflow ends the app (clips nested a thousand deep by scripts, or an object that
contains itself, if a movie hands it over; what the game asks for is cut at 8 deep), and so does running out of memory by
script (endless pictures or texts). A slow function of the player itself hangs it: Ruffle looks at the clock every 2,000
script steps, and a loop of `BitmapData.perlinNoise` on a large picture makes few steps in minutes. Only a changed movie does
any of that, so the app must

- choose the movie by the game's number, never by a name from a server;
- read movies from the checked download only;
- be built with `panic = "unwind"`, the default.

## Building

`render/` is a changed copy of Ruffle's renderer; its README says why.

`asc/` stands in for Ruffle's crate of that name, which runs Java to compile Ruffle's ActionScript 3 library. These movies
never use that library, but Ruffle does not build without it. `asc/playerglobal.abc` is the compiled library: made by
Ruffle's own tool from Ruffle's own sources (MIT or Apache-2.0), with nothing of the game. A workspace of its own that uses
`fr-flash` needs the same `[patch]` as `mobile/Cargo.toml`, or Java. When Ruffle's revision changes and its library with it,
the build says so. Then, with Java and in the checkout of Ruffle, make it again, and put the number from the build's message
into `asc/src/lib.rs`:

```sh
java -classpath tools/asc/asc.jar macromedia.asc.embedding.ScriptCompiler -optimize -builtin -apiversioning -version 9 \
  -outdir <empty folder> -out playerglobal core/src/avm2/globals/Toplevel.as core/src/avm2/globals/globals.as
```
