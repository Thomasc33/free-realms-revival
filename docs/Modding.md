# Make and use mods

A mod is a small folder that changes the game. It can do three things:

- **Change how the game looks and sounds**, for whoever has the mod: new pictures and sounds.
- **Change how a world works**, for everyone on that server: prices, speeds, prizes, enemies.
- **Add new things to a world**, for everyone on that server: items, people and quests, with names of their own.

You need no programming. A mod holds pictures, sounds and text files, never programs. Your game's own files and the
server's own files are never changed, so you can always go back.

This is an unofficial fan project, not affiliated with Daybreak Game Company or Sony.

> **Share only what you made yourself.** The game's pictures and sounds belong to their owners. You may look at them on
> your own computer, but do not put them in a mod you share, not even with small changes. Draw your own.

Mods need version 0.5.0 or newer of the launcher and the server. [New things](#new-things)
need 0.6.0 or newer, and [some of them](#what-needs-format-3) 0.7.0.

- [Quick start](#quick-start)
- [What is in a mod](#what-is-in-a-mod)
- [Pictures and sounds](#pictures-and-sounds)
- [World changes](#world-changes)
- [New things](#new-things)
- [Mods on a community server](#mods-on-a-community-server)
- [When something is wrong](#when-something-is-wrong)
- [Limits](#limits)
- [Is it safe?](#is-it-safe)

## Quick start

Our example, **First Autumn**, puts fallen leaves on the grass and makes everybody walk a little faster.

1. Get the example. On this project's GitHub page choose **Code**, then **Download ZIP**, and unpack it. The example is
   the folder `examples/mods/first-autumn`.
2. In the launcher, open the **Mods** page and press **Open mods folder**.
3. Copy the whole `first-autumn` folder into it.
4. Press **Refresh**. First Autumn is in the list, with a green **ON**. Press it to turn the mod off.
5. Play in your own world and look at the grass around you.

To turn a mod off, press its green **ON** on the Mods page. Close the game first. A change counts from the next time you
press Play.

**To make your own**, copy the folder, give the copy a new name such as `my-first-mod`, and write the same name after
`"id"` in its `mod.json`. Two mods with the same id cannot be on together.

**Packs of this project** are on the same page, under **Made by this project**, once a release has some. Each says how large it is
and whether it changes your own world too. Press **Get** to download one. It is then a mod like any other, switched on. When a new
launcher brings a newer one, the button says **Update**, and the pack stays on or off as it was.

**To add a mod somebody sent you** as a `.zip`, drop the file on the launcher window while the Mods page is open. To
replace a mod you already have, delete its old folder first.

## What is in a mod

```text
my-first-mod/
  mod.json       what the mod is called
  client/        pictures and sounds, and the files of new things
  server/        changes to the world
  text/          names and words of new things
  tables/        numbers for new models and small pictures
  source/        what the files were made from: drawings, scripts. The launcher and the server pass over it
```

Everything but `mod.json` is optional. Most mods have only one or two.

`mod.json` is a text file. Notepad can open it.

```json
{
  "format": 1,
  "id": "my-first-mod",
  "name": "My first mod",
  "version": "1.0.0",
  "author": "Your nickname",
  "description": "What it does, in a sentence or two."
}
```

| Field | Needed | What to write |
|---|---|---|
| `format` | yes | `1`, or `2` for a mod with [new things](#new-things), or `3` for what [needs it](#what-needs-format-3). Without quotes |
| `id` | yes | 2 to 40 small letters, digits and dashes. No dash at the start or end. Use the same name for the folder |
| `name` | yes | What people see, up to 60 characters |
| `version` | yes | Up to 20 characters, such as `1.0.0`. Change it each time you share a new one |
| `author` | no | Up to 60 characters. A nickname, not your real name |
| `description` | no | Up to 500 characters |

A longer text is cut off. A folder whose name ends in `.off` is a mod that is turned off. A folder whose name starts
with a dot is left alone.

**Which mod wins?** Mods go in by folder name, in alphabetical order, and the later one wins. For pictures and sounds
your own mods win over a server's.

## Pictures and sounds

Put a file in `client` with **the same name as the file in the game**. The game then shows yours. You may sort your
files into folders inside `client`: only the file's own name counts. Capital letters do not matter.

### Find a picture's name

1. On the Mods page, find **Making a mod? Copy pictures out of your game to draw over.**
2. Type a part of the name, at least three letters, such as `sg_grass`. With more words, a name must hold them all.
3. Press **Copy**. The pictures open in a folder called `game-pictures`, as `.png` files. You get at most 200 at a time,
   so type more of the name if there are more.

Look at them to learn names and sizes, then draw your own. Save it under the same name in your mod's `client` folder.

### Which files work

| Kind | Files | Good to know |
|---|---|---|
| Pictures | `.png`, `.jpg` | The easy way. At most 4096 pixels a side |
| Pictures | `.dds` | The game's own kind. DXT1 to DXT5, or uncompressed with 8, 16, 24 or 32 bits. At most 4096 pixels a side, and no cube maps |
| Sounds | `.mp3`, `.ogg`, `.wav` | Must be the same kind as in the game |

**You do not need `.dds` files.** Most pictures in the game are `.dds`, but `sg_grass.png` or `sg_grass.jpg` in your mod
takes the place of the game's `sg_grass.dds`. The launcher makes the `.dds` for you, with the smaller copies the game
uses far away. If the game has a real `.png` of that name, yours takes its place and stays a `.png`.

Tips:

- Keep the size of the original picture, or double it.
- Ground such as grass is laid side by side. Make the left edge fit the right edge, and the top fit the bottom.
- See-through parts need `.png`. A `.jpg` has none.
- `.jpeg` does not work. Rename it to `.jpg`.

The Copy row finds only the `.dds` pictures inside your game folder's `Assets_` packs. It leaves out very big ones (over
1 MB) and ones that are not in those packs. Your mod can change those too, if you know the name.

Every name is in one list. To find a sound, or a picture that the Copy row does not have, open `Assets_manifest.txt` in your game folder
and search for `.mp3`, `.ogg`, `.wav` or `.dds`. The name is the part before the first comma, without a `.z` at the end.

The game's models, movies, menus and scripts cannot be changed. Neither can `.tga` pictures, nor a few files that this project
changes itself. The Mods page tells you when a file was left out, and why.

## World changes

These work in **your own world** (**Your own world** on the Play tab, and Host) and on a server you run. They do nothing when you join someone
else's server: there, the host's rules count.

The world is described in text files called JSON. To change one, make a file with the same name in your mod's `server`
folder and write **only what is different**.

### Where to look

| Where | The world's files |
|---|---|
| Launcher | `%LOCALAPPDATA%\FreeRealmsExpanded\server\content` (paste it in the Explorer's address bar) |
| `freerealms-server` | `content` in the server's folder |
| On GitHub | [`prototype/osfr-tools/data/content`](../prototype/osfr-tools/data/content) (most of them) |

Only read these files. Do not edit them: an update would undo your work.

### A first change

The example mod has a file `server/mounts.json`:

```json
{
  "on_foot": { "max_movement_speed": 11.0 }
}
```

The game's own `mounts.json` says `8.0` there. Everything else in that file, such as every ride, stays as it was.

### The rules

1. **Groups `{ }` are joined field by field.** You name a field, it changes. Fields you leave out stay. New fields are
   added.
2. **`null` takes a field away.**
3. **Lists `[ ]` of named rows are joined row by row.** Write the row's name, such as its `id`, and what changes. A row
   with a new name is added at the end.
4. **`"$delete": true` in a row takes the whole row out.** The row must be there.
5. **Every other list is replaced whole.** Write all of it.
6. **`{"$replace": [ ... ]}` in place of a list** replaces it whole, even when its rows have names.
7. **`{"$append": [ ... ]}` in place of a plain list** adds to it what is not there yet. Two mods can both do this. It
   needs a server newer than 0.5.
8. A list cannot become a number, a number cannot become a group, and so on.

**What is a row's name?** The first of these that every row in the list has, with a different value in each:

`id`, `guid`, `key`, `item_id`, `npc_guid`, `npc`, `npc_id`, `profile_id`, `entry_id`, `zone_id`, `name`

So if every row has an `id`, use the `id`, even when there is a `name` too. Write it exactly as the game does: `715` is
a number, `"715"` is not.

### Examples

Each of these was loaded by the server, on top of the real world files.

**Quests pay more Station Cash**, and new characters start with more. `server/sc_rewards.json`:

```json
{
  "quest_complete": 5,
  "welcome_grant": 500
}
```

These were 1 and 50. The most is 10000.

**A faster ride.** The rows in `mounts` have an `id`, and 715 is the Skeletal Dragon. `server/mounts.json`:

```json
{
  "mounts": [
    { "id": 715, "max_movement_speed": 16.0 }
  ]
}
```

It was 12.5. The most is 64.

**Cheaper Spice in the shops.** The rows in `items` have no `id`, so their name is `item_id`. `server/stores.json`:

```json
{
  "items": [
    { "item_id": 2900, "purchase_price_coins": 6, "member_price_coins": 5 }
  ]
}
```

These were 12 and 10. Change both: the server does not start when members pay more than others.

**Fewer snakes.** This takes out one camp, and makes the enemies of another come back after 30 seconds, not 60.
`server/field_camps.json`:

```json
{
  "camps": [
    { "id": "snake-snake", "$delete": true },
    { "id": "anon-snake-snake", "respawn_seconds": 30 }
  ]
}
```

**A new prize wheel.** The Mining wheel has seven prizes. This leaves two, and makes its coin prize 900, not 447. The
rows in `games` are named by `name`. Without `$replace`, the two prizes would be joined with the seven.
`server/minigame_rewards.json`:

```json
{
  "games": [
    {
      "name": "Mining",
      "wheel": {
        "coins": 900,
        "slices": { "$replace": [
          { "item_id": 76144, "name_id": 133152, "icon_id": 5812, "quantity": 1, "gender": 0 },
          { "item_id": 76146, "name_id": 133154, "icon_id": 5498, "quantity": 1, "gender": 0 }
        ] }
      }
    }
  ]
}
```

**A plain list.** `hardest_dungeons` holds only numbers, so what you write is the whole new list.
`server/sc_rewards.json`:

```json
{
  "hardest_dungeons": [12303]
}
```

### Good to know

- Files in folders work the same way: `server/quests/chef.json` changes `quests/chef.json`.
- A file with a name the world does not have is added as it is. It does something only if the server looks for it.
- `server` takes `.json` files only, and nothing in the `startup` folder can be changed.
- The saves of players depend on a few files, so no mod may change them: `kart_entry.json`, `encounters.json`,
  `opening.json`, `cooking.json`, `inventory.json`, `item-table.json` and `item-table-supplement.json`. New items go in
  [`items.json`](#items). In `pets.json` you can change the tricks, and in `profiles.json` the jobs, but not add one or
  take one out.
- JSON is strict: text needs `"quotes"`, and there is no comma after the last item.
- The server checks the finished world as it always does. A value that is too big, or a misspelled field, can keep it
  from starting. Change one thing at a time.
- Some numbers are also inside the game itself, so a menu may still show the old one.
- Try a mod on a copy of your world first. Coins and items that players earn stay when you turn the mod off.

## New things

A mod with `"format": 2` can add things the game never had. This part is a **draft**
until the first server and launcher that know it are out.

Our example, **Storyteller's Cap** (`examples/mods/story-hat`), is a new hat in Crofti's shop in Sanctuary.

### What needs format 3

These need version 0.7.0 or newer of the launcher and the server. A mod that has one of them says `"format": 3`:

- a [place](#places) (`server/areas/`);
- a realm event (`server/realm_events.json`);
- an enemy that speaks (`"how": "speak"` in a `say`);
- [new clothes](#new-clothes) with a model of their own (`models` in `client/clothing.json`);
- a model with sounds of its own (`sounds` in a recipe for `tools/fr-models`);
- a model with several materials, when one of them that is not the last has more than one group of triangles. The
  launcher names such a model.

A launcher or server that is too old for your mod then says so in plain words, and players know what to do. Without
the 3 your mod is refused with a sentence that names what needs it. Do not write 3 when you need nothing of this: 2
works for more players.

### Numbers

The game knows everything by a number, and each new thing needs one that nobody else uses.

| For | Numbers |
|---|---|
| Text | 7000000 to 7899999 |
| Items, models and small pictures | 3500000 to 3999999 |
| Quests | 4100000 to 4199999 |
| People and other things that stand in the world | 9790000000 to 9799999999 |

Choose a stretch of your own, such as 3612300 to 3612399, and stay in it. When two mods use the same number for
different things, the server does not start and says which mods they are. A few text numbers are already taken by the
game, and a few pairs of new ones look the same to it: you are told to take another.

**Once your mod is out, three things are fixed.** Players keep what they own by number.

- Never use a number again for something else.
- Never change the `class` or `slot` of an item. Who wears it finds it in the bag, and something else on.
- Never change the `id` of the mod.

### Text

`text/en_us.json` holds every new name and sentence:

```json
{
  "7000001": "Storyteller's Cap",
  "7000002": "Everybody listens when you wear it. Mostly to ask about the cap."
}
```

- A text has at most 1000 letters, on one line. `<br>` starts a new line. `<b>`, `<i>`, `<u>` and
  `<font color="#FF8800">` work too, each closed again with `</b>` and so on. Other uses of `<` and `>` are refused.
- A `%` cannot stand right before a letter, a digit or another `%`.
- No web addresses.
- `de_de.json`, `es_es.json` and `fr_fr.json` may be there too, but the launcher starts the game in English, so only
  `en_us.json` is used for now.

**Everyone in the world gets the text**, also players who chose to play without your pictures. Their launcher asks the
server for it when they press Play. A player who does not use our launcher sees *STRING NOT FOUND* in its place.

### Items

`server/items.json` holds the new items. Start from an item of the game with `like`, and write only what is different:

```json
{
  "items": [
    { "id": 3500001, "like": 910230, "name": 7000001, "description": 7000002, "price": 40 }
  ]
}
```

| Field | What it is |
|---|---|
| `id` | The new item's own number |
| `like` | An item to start from: everything you leave out is as it is there |
| `name`, `description` | Numbers of texts |
| `icon`, `icon_tint` | The picture in the bag, one of the game's or [your own](#small-pictures-for-items), and its colour |
| `model`, `texture`, `tint` | What it looks like when worn: a model (`.adr`) the game has, its look (one of the game's or [your own](#new-looks-for-clothes)) and its colour group |
| `slot`, `gender`, `type`, `class`, `category`, `job` | Where it is worn, by whom (0 is everyone), and what kind of thing it is |
| `price`, `member_discount`, `stack` | Its value, the members' discount in percent, and how many fit in one place (-1: no limit) |
| `level`, `power`, `rarity`, `ability`, `passive`, `trail`, `effect`, `param1`, `param2` | As in the game's own table |
| `no_trade`, `no_sale`, `members_only`, `single_use`, `tintable`, `no_preview` | `true` or `false` |

The `model` of something worn has to be one that the game has, or [your own](#new-clothes): the server refuses a name it
does not know, because the game would close for whoever wears it.

`class`, `job`, `type` and `category` take only a number that some item of the game has: the client knows no others. The
server does not check `ability`, `passive`, `trail` and `effect`. Try those in the game.

A colour goes with its picture: with an `icon` of its own the new item has no `icon_tint`, and with a `texture` of its
own no `tint`, unless you give them.

Then give players a way to get it. The example sells it: a price in `server/stores.json`, and a place in a shop with
`$append` in `server/vendors.json`. It can also be the reward of a quest.

### New files

A new file goes in `client`, like a changed picture. Its name begins with your mod's `id`, with `_` for each `-`:
`story-hat` has names such as `story_hat_icon_64.png`. The rest is small letters, digits and `_`, at most 64 letters in
all. So a new file never meets the game's or another mod's. When a player has both `story` and `story-hat`, a file
`story_hat_...` counts as one of `story-hat`: give your mod a name that no other mod's name begins with.

A new `.png` or `.jpg` becomes a `.dds` of the same name. Models and places need the tools of this project, which write
them the one way that the launcher lets in: `tools/fr-models` for `.adr`, `.dme`, `.dma`, `.dsk` and `.gr2`.

**Players without your files see something of the game instead.** You choose what, with `like`.

### Small pictures for items

`tables/images.json` gives a new picture its number, which an item then has as its `icon`:

```json
{
  "images": [
    {
      "id": 3500010,
      "files": { "32": "story_hat_icon_32.png", "64": "story_hat_icon_64.png", "128": "story_hat_icon_128.png" },
      "like": 2048
    }
  ]
}
```

- The sizes are pixels a side. A size that you leave out gets the next larger one. `"file": "story_hat_icon.png"` in
  place of `files` is one picture for all three.
- `like` is the number of an icon of the game, such as the one of the item you started from.
- Each picture belongs to one number. The game drops the second one that uses it.

### New looks for clothes

`client/clothing.json` paints clothes the game has in a new way:

```json
{
  "looks": [
    {
      "models": ["freestyle_human_m_head_militarycap.adr", "freestyle_human_f_head_militarycap.adr"],
      "texture_alias": "story-hat-blue",
      "picture": "story_hat_blue.png",
      "tint_mask": null,
      "hides": ""
    }
  ]
}
```

- `models` are the game's own clothes that can wear it. Most have four: boys and girls, humans and pixies.
- `texture_alias` is a name you choose. Write it as the `texture` of your item.
- `tint_mask` is a picture that says where dye shows. `null`: dye changes nothing.
- `hides` is the skin under the clothes that is not drawn. Copy it from a look of the same clothes, or leave it empty.

### New clothes

Clothes with a model of their own need `"format": 3`. Your item's `model` is `your_mod_<race>_<gender>_cap.adr`, and
`client/` holds four files: `your_mod_human_m_cap.adr`, `your_mod_human_f_cap.adr`, `your_mod_fairy_m_cap.adr` and
`your_mod_fairy_f_cap.adr`. Say in `client/clothing.json` which clothes of the game players see who do not have your mod:

```json
{
  "models": [
    {
      "file": "your_mod_<race>_<gender>_cap.adr",
      "like": "freestyle_<race>_<gender>_head_militarycap.adr",
      "textures": ["your-cap"]
    }
  ]
}
```

- `textures` lists the `texture` of each item with this model, at most 16.
- Every item with such a model needs its row here, or the server refuses the mod.
- `like` is the `model` of an item of the game. Players without your files are sent it with that item's look. This
  is not only for looks: the game closes at the login when a file of the player's own clothes is missing. A name in
  the game's own file list is not enough, because the list names files that nobody has any more. Try it in the game on
  a boy and a girl, a human and a fairy. The server
  refuses the few models that are known to lack files for one of the four.
- **One missing file hides the whole player:** whoever wears clothes with a file that a viewer has not got is not
  drawn there at all, no body and no name. So each viewer without your files is sent the `like` clothes on others
  too, and whoever has them sees the real ones.
- One mod has at most 500 rows, and all mods of a world 2000. `looks` may stand in the same file.

### New models

`tables/models.json` gives a new model its number, for people, mounts and things in the world:

```json
{ "models": [ { "id": 3500020, "file": "story_hat_cat.adr", "like": 5, "scale": 1.0 } ] }
```

`like` is the number of a model of the game. Everything the game wants to know about a model is copied from it.

### People and quests

New people go in `server/npcs/your-mod.json` and new quests in `server/quests/your-mod.json`, written like the game's own
files in those folders. A quest also needs a place in a job's list, in `server/jobs.json`:

```json
{ "records": [ { "id": "adventurer", "quest_ids": { "$append": [4100001] } } ] }
```

A person can come and go with a player's own story. Others see them, or not, by their own quests:

| In the person's row | They are there |
|---|---|
| `"quest_gate": { "after_completed": 4100001 }` | once that quest is finished |
| `"quest_gate": { "until_completed": 4100001 }` | until that quest is finished |
| `"quest_gate": { "after_completed": 4100001, "until_completed": 4100002 }` | from the first to the second |
| `"quest_gate": { "quest": 4100001, "objectives": [2, 3] }` | during these steps of a quest |

Whoever is there for the last talk of a quest stays until the player has closed the reward screen and the quest is
finished, so an `after_completed` person can take over without a gap.

### Places

A mod can add a place of its own that players walk into through a door. It needs `"format": 3`. Write it in
`server/areas/your-mod.json`:

```json
{
  "schema_version": 1,
  "areas": [
    {
      "id": 3512345,
      "key": "my_cellar",
      "name": "My Cellar",
      "scene": "sg_npx_cavern_01",
      "sky": "sky_memorial_cavern.xml",
      "arrive": [294, 28.6, 288.5, 1.571],
      "bounds": [[255, 20, 250], [385, 70, 345]],
      "actors": [
        { "guid": 9790999001, "model_id": 846, "at": [-1245.6, -33.6, 500.5, -1.571], "name": "My Cellar", "zone": 0, "to": "my_cellar" },
        { "guid": 9790999002, "model_id": 846, "at": [288, 28, 283.5, 1.571], "name": "Way out", "to": "home" }
      ]
    }
  ]
}
```

| Field | What it is |
|---|---|
| `id` | A number from [the list](#numbers) for items, that nothing else of yours has. It is 100000 or more |
| `key` | A short name for doors, such as `my_cellar`: letters, digits, `_`, `-` and `.` |
| `name` | What players see when they arrive, up to 60 characters |
| `scene`, `sky` | A scene and a sky the game has. Some scenes of the game were never finished, so walk through yours |
| `pack` | Only for a scene of your own: your mod's `id`. Players without its files then stay outside, and read why |
| `arrive` | Where players stand first: x, height, z, and where they look (0 is towards larger z, 1.571 towards larger x) |
| `bounds` | Two opposite corners of the box they may be in. Who leaves it, by a fall or a swim, stands at `arrive` again |
| `actors` | Everything that stands there |

Each thing in `actors` has a `guid`, a `model_id` (a row of `Resources/Models.txt`, or [your own](#new-models)) and a place `at`: x, height,
z and where it faces. The rest is optional:

| Field | What it does |
|---|---|
| `name` | Shows a name over it. This is the text itself, not a number |
| `zone` | `0` puts it in the open world. The way in needs this |
| `to` | Makes it a door: the `key` of a place, or `"home"`, which leads back to where the player came from |
| `click` | Something to take: `{ "item_id": 48302, "regrow_seconds": 300 }`. Each player gets one, and the next after that time |
| `reach` | From how many metres a click counts. Usually 12 |
| `scale`, `texture_alias`, `tint_alias`, `animation_id`, `effect_id` | Its size from 0.1 to 10, and its look, by the game's own names and numbers |
| `path`, `speed` | Points it walks to, one after the other, and back to its place |

- **Always give a place a door with `"to": "home"`.**
- People who talk, sell or give quests are ordinary [people](#people-and-quests), with your place's `id` as their `house_zone_id`.
- A goal of a quest may be to go there: `visit_zone` with your place's `id`.
- As the host you can go there without the door. Type `/realm area my_cellar`, and `/realm area home` to come back.
- Some models of the game have a name and no shape, and stay invisible. Look at each thing in the game.
- Who logs off inside, or comes back when the mod is off, stands outside where they went in.

A **scene of your own** is ground, pictures and things that no other place has. `scripts/scene_writer.py` writes it from a few
lines of Python, and `packs/plus-area-bare-hill/source/make.py` is a whole island made that way.

Ship every file it writes. Beside each `.gcnk` lies a `.gck2`, the same ground as one flat picture: some computers draw that
one, and without it they never leave the loading screen.

Give the scene a name of the form `<pack id>_<something>`, in small letters and with `_` for `-`: the pack
`plus-area-bare-hill` calls its scene `plus_area_bare_hill_isle`. The game makes file names from it, and the launcher
leaves out new files of a mod that do not begin that way.

### When the mod is turned off

Nothing is lost, and everybody can still play. Until the mod is on again:

| What | What players see |
|---|---|
| Items in the bag or the bank | They are not shown, and wait |
| Clothes somebody wears | Something else is worn. The clothes are on again with the mod |
| A house of the mod | It cannot be entered, and waits as it was, with its paint |
| Something half done: a dish on the stove, a race | It is over. The ingredients are still there |
| Things placed in a house | They are not shown, and wait in their place. "Pick up all" leaves them there. They still count for the house's limit |
| Things on the item bar, rides | They wait, with the ride's training |
| Shops and people of the mod | They are gone |
| A place of the mod | Its door is gone. Who was inside stands outside |
| Quests | Finished ones stay finished. Running ones wait, and go on where they were. If the reward was waiting, the end of the last step is done again |

**Going back to a server older than the one with new things needs a copy of the world from before.** It does not start
with a player who owns some.

## Mods on a community server

This part is for hosts who use `freerealms-server`. If it is new to you, read
[Host a server from the command line](Host-from-the-command-line.md) first. It also says how to type the commands.

If you host with the launcher, your world changes work for your friends too, but the launcher does not offer them your
pictures and sounds. Send them the mod as a `.zip`.

### Turn mods on and off

Mods live in the `mods` folder inside the server's folder. Copy a mod there, or start an empty one:

| Command | What it does |
|---|---|
| `freerealms-server mods` or `mods list` | Shows your mods and the files they change, and checks them for mistakes |
| `freerealms-server mods new my-first-mod` | Makes a folder with a `mod.json`, `server` and `client` |
| `freerealms-server mods on my-first-mod` | Turns it on |
| `freerealms-server mods off my-first-mod` | Turns it off (its folder is then called `my-first-mod.off`) |
| `freerealms-server mods pack my-first-mod` | Makes the `.zip` with its pictures and sounds for players |
| `freerealms-server mods link my-first-mod https://...` | Says where players can download that `.zip` |

A new mod is on at once. Changes count from the next start: `freerealms-server stop`, then `freerealms-server run`.

The server plays from a copy of the world in the folder `modded-content`, made new at each start. Do not edit it.

### Give players your pictures and sounds

World changes need nothing from players. Pictures and sounds do: each player's launcher downloads them.

1. `freerealms-server mods pack my-first-mod` makes a `.zip` in the folder `mod-packs` and prints its name. It holds
   `mod.json` and `client`. Your `server` folder is not in it.
2. Put that file on a website, **unchanged**.
3. `freerealms-server mods link my-first-mod https://YOUR-SITE/my-first-mod-1a2b3c4d.zip`
4. Start the server again.

The address must:

- start with `https://`;
- be at most 500 characters, without `?`, `#`, `@` or `\`;
- **lead straight to the file.** The launcher does not follow an address that sends it on to another one. **A download
  link of a GitHub release does that, so it does not work.** GitHub Pages does work, and so does your own website.

Keep it small. A player's launcher gives up after 30 seconds, so 20 MB is a good most.

Before you pack, take everything out of `client` that is not a picture or a sound, also hidden files such as
`Thumbs.db` and `.DS_Store`. One wrong file, and players' launchers refuse the whole pack. Try the mod in your own
launcher first, and look at the Mods page: it names the files that are wrong.

**When you change the mod**, write a new `version` in `mod.json`, then do all four steps again. Until then players are
not offered the pack. If you forget the new version, they still get the old pictures.

### What players see

When someone presses Play, their launcher asks your server which mods it uses. If there is something new, a window
opens: **Use this server's look?** It shows each mod's name, version, author and description, how big it is, and which
website it comes from.

- **Download and use** downloads the packs and starts the game.
- **Play without** starts the game with its normal look. They can play in your world just the same,
  but they do not see what only the mod has.
- **Escape** goes back to the launcher.

One answer counts for all the packs in the window. The launcher remembers it, and asks again when a pack changes. To
change your mind, open the Mods page and press **Forget my answers and ask me again**.

A server's pictures are used only on servers that offer them. If a download fails, the game starts without that pack
and the Mods page says why.

## When something is wrong

| What you see | What to do |
|---|---|
| Nothing changed | Is the mod on? Did you press Play again? On the Mods page, look under **When you last pressed Play** |
| *... changes the same things, so you see that one* | Two mods that are on change the same pictures or sounds, and only one can show. Turn off the one you do not want |
| *There is no mod.json in this folder* | The folder may be inside another folder of the same name. Move it up. Or Windows named the file `mod.json.txt` |
| *the game has nothing called ...* | The name is not exactly the game's. Copy it from **Copy pictures** |
| *is damaged, or not what its name says* | Changing the end of a name does not change the kind of file. Save it again from your drawing program |
| *is one of the few files a mod cannot change* | This project uses that file itself. Choose another |
| *Mods need the game's own file list* | `Assets_manifest.txt` is missing from your game folder. Download the game again with the launcher |
| *You already have ...* | Delete the old folder in the mods folder, then drop the new `.zip` again |
| *does not belong in a mod, so nothing was added* | A `.zip` for the launcher may hold only pictures and sounds in `client`, `.json` files in `server`, and `.json`, `.txt` and `.md` files beside `mod.json` |
| World changes do nothing | Your server may be older than 0.5.0. Update it. On someone else's server they never count |
| *was left out* | The mod has a mistake, and the rest of the line names it. Your world starts without it, and what it has of the mod waits, as if the mod were off |
| Your own world does not start | Turn your world mods off, then on again one at a time |
| *Another launcher window is getting the game ready* | Two launchers were started. Wait until the other one is done |
| *A mod has a mistake, so the server did not start* | The next line names the mod, the file and the place. `freerealms-server mods` shows it too |
| *trailing comma*, *expected ...* | A JSON mistake. The message gives the line |
| *every row needs its "id"* | Add the row's name. See [The rules](#the-rules) |
| *there is no id ... to delete* | The row is not there. Another mod may have taken it out, or the name is wrong |
| *this is a list in the game, not ...* | Use the same kind of value as the game's file |
| *The game server did not start* | The merge was fine, but a value is not allowed. The lines above it, and the end of `logs/osfr-gateway.log`, say more |
| Players are not asked about your pictures | Did you use `mods pack`, `mods link` and start again? Is the folder's name the same as the `id`? Is there a `?` in the address? |
| Players see *could not be downloaded* | Open the address in a private browser window. If it changes on the way, the launcher cannot use it |
| *the name of a new file begins with ...* | See [New files](#new-files) |
| *needs ..., which is not there* | A model needs a picture or another part that is not in your mod |
| Players see *is not the file the server promised* | The file on the website is not the one you packed. Upload it again |

## Limits

| What | Most |
|---|---|
| `mod.json` | 64 KB |
| One picture or sound | 64 MB, and 4096 pixels a side |
| `client`, all together | 2,000 files and 512 MB |
| A `.zip` dropped on the launcher | 256 MB, 2,000 files, and 512 MB unpacked |
| One file in `server` | 32 MB. Many world files have a smaller limit of their own |
| `server`, all together | 2,000 files |
| Quests, people and `jobs.json` | 4 MB in one mod, and 16 MB in all mods together |
| New items | 2,000 in one mod |
| New models, small pictures and looks | 2,000 of each in one mod, and 8,000 in all mods together |
| New text | 1,000 letters each, 5,000 texts and 1 MB in one mod, and 512 KB packed for all mods together, with the numbers of new things |
| Folders inside folders | 6 deep in `client` and `server`, 5 deep in a pack for players |
| A pack for players | 1,999 files and 256 MB before zipping, and 30 seconds to download |
| Packs one server offers | 32, and 16 KB for the whole list with its descriptions |

Names of files and folders in `client` may have the letters a to z, digits, spaces and `_ - . ( )`.

## Is it safe?

Mods are data. Nothing in a mod is run as a program: no scripts, no programs, no movies.
New text is checked letter by letter, and cannot hold links or pictures.

**For players:**

- A server's pack is downloaded only after you say yes, and only over `https`.
- The server says beforehand what the file's fingerprint (SHA-256) is. If the download has another one, it is not used.
  A changed pack is a new question.
- Every file is checked by what is inside it, not only by its name. If anything in a server's pack is something else than
  it says, the whole pack is refused. A model or a place gets in only when our own tools could have written it.
- The launcher puts the files in a folder of their own, `osfr-mods`, in your game folder, and empties it
  before each start. The game's own files stay as they are, but for its lists of texts, models and small pictures
  (`locale/en_us_data`, `Resources/Models.txt` and three in `Resources/Images`): a new thing needs a place there. The
  launcher keeps the originals in `osfr-mods-originals` and puts them back, byte for byte, at the next start.
- At the login your launcher tells the server which of its packs you have, so that it does not send you to a place your
  game cannot show.
- The website you download from sees your internet address.
- **Nobody has looked at a server's pictures for you.** They may show things you do not like.
- The game is from 2014, and a picture made to harm it could still find a flaw in it. The checks and the
  [sandbox](../SECURITY.md#the-sandbox) lower that risk. They do not remove it. Say yes only to servers you trust.

**For hosts:**

- A world mod cannot run anything on your server, but it can change every rule and price. Read its `server` files before
  you use it. They are plain text.
- Only you can add a mod. Players cannot send one to your server.

## For developers

- The merge, the pack format and their tests are in [`mods.rs`](../prototype/osfr-tools/src/mods.rs) of the server. The
  player's side is in [`launcher/src/mods.rs`](../launcher/src/mods.rs) and `launcher/src/mods/`.
- `osfr-gateway` takes `--mod FOLDER`, once for each mod, in order. It needs `--content`. The merged copy goes to
  `modded-content` beside the content folder.
- `osfr-login` takes `--mod-list FILE`: a JSON list of packs with `id`, `name`, `version`, `author`, `description`,
  `sha256`, `size` and `url`. `freerealms-server` writes it to `run/look-packs.json`.
- The launcher asks for that list on the login port for keys (AUTH2 type 4). An older server refuses, and the launcher
  reads that as no mods.
- `osfr-login` also takes `--mod FOLDER`, and sends the new things of those mods (text, and the rows of `tables` and
  `clothing.json`) as deflated JSON (AUTH2 type 9). With type 10 a launcher names the packs it has put in. Both
  sides check it with the same file, [`mods/basics.rs`](../prototype/osfr-tools/src/mods/basics.rs), which has the
  number ranges and limits.
- Later versions: whatever a mod can newly do takes the next `format`, and a mod with a lower one that uses it is
  refused with a sentence. What a server sends to launchers (type 9) grows only by new lists: a launcher that is out
  passes over a list it does not know, but refuses all of it for one unknown field in a row of `models`, `images` or
  `looks`.
- The same files always give the same `.zip`, so the same SHA-256.
- Row names are compared as JSON values: `1` and `1.0` are two different rows. They are worked out from the list as it
  is after the mods before yours.
- In a file the world does not have, `null`, `$delete` and `$replace` have no meaning and are kept as they are.
