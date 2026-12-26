# Our own packs

Optional packs drawn for the revival. Everything in them is new: the pictures are painted by the
programs in `packs/tools`, never made from the game's own files. How packs work: `docs/Modding.md`.

| Pack | Format | What it does |
| --- | --- | --- |
| `plus-looks-painted` | 1 | Sanctuary in flat, warm, painted colours |
| `plus-looks-winter` | 1 | Snow on the meadows, roofs, trees and paths |
| `plus-looks-candy` | 1 | Frosting, chocolate paths and cotton candy trees |
| `plus-town-sanctuary` | 1 | Sanctuary with much finer detail (needs more graphics memory) |
| `plus-ui-postcards` | 1 | Seven new loading pictures in place of the old shop adverts |
| `plus-outfits-oddjobs` | 2 | Eight outfits, sold for play money by Odette Oddsock |
| `plus-story-littlest-seed` | 2 | The Littlest Seed: a new story of thirty quests in five chapters, and ten side quests |
| `plus-foes-big-nap` | 2 | Six grumpy new foes, five quests and a battle: help a giant yeti fall asleep |
| `plus-home-open-door` | 2 | Twenty-two things for the home, and a clock that ran away in eight parts |
| `plus-area-lost-property-room` | 3 | A new place to visit: shelves up to a dark ceiling, a stocktaker, giggling jars |
| `plus-area-bare-hill` | 3 | A small island on ground of our own, reached by boat from Seaside |
| `plus-creatures-attic` | 3 | Shapes and sounds only, for other packs to place: the dust bunny, the Hush, the Sprig and three giggle jars |
| `plus-mounts-garage` | 3 | Two new rides for Station Cash in the Marketplace: Nana Gasket's kart and the Express Snail |
| `plus-porters-wardrobe` | 3 | The Night Porter's cap and long cape, sold for coins by Crofti in Sanctuary. Every job can wear the cap. The cape does not fit Postmen, Miners, Blacksmiths, Chefs, Fishermen, Kart Drivers and Demo Derby Drivers, who have no place for one |
| `plus-events-lively-days` | 3 | Five events that come round or that a player starts, and a board of small tasks and goals. Text and pictures of its own: none, so everyone can take part |

Format 1 packs work with today's launcher: drop the pack's `.zip` on the Mods page, or copy its folder
into the launcher's `mods` folder, and switch it on. Use one of the three `plus-looks` packs or
`plus-town-sanctuary` at a time, because they replace the same pictures.

Format 3 packs need a server of version 0.7.0 or newer, which knows places (`server/areas/`); an older one says so.
The events pack is format 3: a server that only knows format 2 has no realm events, and refuses the lines its enemies say.

Format 2 packs need a launcher and a server with format 2. The outfit pack's clothes have the game's own class "All
Jobs" (173), so every job can wear them, boys and girls. One exception: the Portable Night Light is held
in the hand, and the Postman and jobs 48, 49 and 52 have no place for a thing in the hand. While held,
it takes the place of the weapon. **Never change the class or slot of a released item:** the save still
loads, but whoever wore the item finds it in the bag and something else on.

The painted pictures are not in this repository, nor are the ground pictures of the Bare Hill; the next part makes them.
The home pack's own pictures and shapes are small, so they are in Git (`packs/tools/plus_home.py` makes them).

Pictures for other packs: 3505023 glowing jar, 3505024 and 3505025 torn note (left, right),
3505026 hand-drawn duck.

After a change to a pack with quests, foes or furniture run its check, best with `--client` and a client folder:
`scripts/story_pack_check.py`, `scripts/foes_pack_check.py`, `scripts/home_pack_check.py`.

## Painting and zipping them

```
pip install -r packs/tools/requirements.txt
python3 packs/tools/build.py
```

This paints the first six packs of the list and the Bare Hill's ground into `packs/build`, compares each file with `packs/SHA256SUMS`, and makes one
`.zip` per pack for a release. It takes two to three minutes and up to 7 GB of memory. The list was made
with Python 3.14.2, numpy 2.4.2, scipy 1.17.0 and Pillow 12.1.1 on an Apple processor. If files differ, the
program names them and any version that is not the one above, and zips nothing.

**Another kind of computer paints other pictures.** On a Windows PC with the same versions 38 of the 252 files differed (tried
with 0.6.0), in up to 2 % of their pixels. They look the same, but the launcher accepts only the listed bytes. So for a release copy `packs/build`
from the computer that made the list, and never run `--accept` only because a second computer disagrees.

After a change to a drawing, look at the result, then run `build.py --accept` and commit the new list.
After a change to `plus_outfits_rows.py`, run that program first: it writes the outfit pack's tables.
Each painting program also runs alone, with `--only NAME` and `--out DIR`.

`paint.py` holds the shared brushes; `detail.py` enlarges a drawing, adds small brush marks and writes
compressed `.dds`.

**Judge colours with HDR off.** On a Mac with an HDR screen the graphics layer (mtld3d) brightens the
whole game, menus included, and screenshots burn out. A file `mtld3d.conf` beside the game's
program with the line `color.hdr.enable = false` shows the colours that everyone else sees.

## What the looks replace

The same 29 names in each pack:

- **Ground:** `sg_grass`, `sg_grass_dark`, `sg_dirt`, `sg_stone`, `sg_cobblestone`,
  `sg_sidewalk_01`, `sg_shop_sidewalk_trim`
- **Rocks and trees:** `sg_rock_01`, `sg_waterfall_rocks01`, `sg_tree_medium_01`,
  `sg_tree_medium_02`, `sg_ayani_01`, `sg_ayani_02`, `sg_ayani_leaves`, `sg_tree_stump_01`,
  `sg_tree_palm_long_01`, `ss_tree_palm_01`
- **Small plants:** `flora_sg_grass`, `flora_sg_grass_dark`, `flora_sg_orange`,
  `flora_sg_purple`, `flora_sg_purple_dark`
- **Buildings and furniture:** `sg_shop_facades_01`, `sg_shop_facades_02`, `sg_job_center_01`,
  `sh_corral_01`, `sg_bixie_fence_01`, `sh_crate_barrel_combo_01`, `sh_bench_02`

Still in the old style beside them: the big fairy flowers, signposts and street lamps, the doors
and windows in the great trees, lily pad bridges, planters, string lights, water, the fairy mansion,
the post office, the pet centre, the Changeling caves and the minimap. Other zones that share a
picture (Merry Vale uses the same grass) change with it.

## The town in high detail

The same 29 names, and in addition the things that the looks leave alone: `sg_fairy_flora_01`, `_02`
and `_03`, `sg_signpost_01`, `sg_ayani_04` (doors and windows in the great trees),
`sg_lilypad_bridge_01`, each with its picture of what glows, `ss_deco_gr_01`, `sh_scaffolding`,
`gl_planter_01` and `gl_planter_flowers`.

Grass, dirt, cobbles and stone are 2048 pixels wide (the game's own: 512), all else two to four times
as wide as the game's own. The files are compressed `.dds` with all smaller sizes inside, because the
game is a 32-bit program: as `.png` the same pack would take four to eight times the memory. The
three looks (14 MB each) and the postcards (5 MB) are made the same way.

## What the postcards replace

The seven large pictures of the loading movies. The mascot, the game's name, the loading bar and
any words that the movie itself draws on top stay as they are.
