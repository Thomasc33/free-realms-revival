# Make and use mods

A mod is a small folder that changes the game. It can change two things:

- **How the game looks and sounds**, for whoever has the mod: new pictures and sounds.
- **How a world works**, for everyone on that server: prices, speeds, prizes, enemies.

You need no programming. A mod holds pictures, sounds and text files, never programs. Your game's own files and the
server's own files are never changed, so you can always go back.

This is an unofficial fan project, not affiliated with Daybreak Game Company or Sony.

> **Share only what you made yourself.** The game's pictures and sounds belong to their owners. You may look at them on
> your own computer, but do not put them in a mod you share, not even with small changes. Draw your own.

Mods need version 0.5.0 or newer of the launcher and the server.

- [Quick start](#quick-start)
- [What is in a mod](#what-is-in-a-mod)
- [Pictures and sounds](#pictures-and-sounds)
- [World changes](#world-changes)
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
4. Press **Refresh**. First Autumn is in the list, with a tick: it is on.
5. Play in your own world and look at the grass around you.

To turn a mod off, take its tick away on the Mods page. Close the game first. A change counts from the next time you
press Play.

**To make your own**, copy the folder, give the copy a new name such as `my-first-mod`, and write the same name after
`"id"` in its `mod.json`. Two mods with the same id cannot be on together.

**To add a mod somebody sent you** as a `.zip`, drop the file on the launcher window while the Mods page is open. To
replace a mod you already have, delete its old folder first.

## What is in a mod

```text
my-first-mod/
  mod.json       what the mod is called
  client/        pictures and sounds
  server/        changes to the world
```

`client` and `server` are both optional. Most mods have only one.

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
| `format` | yes | Always `1`, without quotes |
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

Models, movies, menus and scripts cannot be changed. Neither can `.tga` pictures, nor a few files that this project
changes itself. The Mods page tells you when a file was left out, and why.

## World changes

These work in **your own world** (Local realm and Host) and on a server you run. They do nothing when you join someone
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
7. A list cannot become a number, a number cannot become a group, and so on.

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
- JSON is strict: text needs `"quotes"`, and there is no comma after the last item.
- The server checks the finished world as it always does. A value that is too big, or a misspelled field, can keep it
  from starting. Change one thing at a time.
- Some numbers are also inside the game itself, so a menu may still show the old one.
- Try a mod on a copy of your world first. Coins and items that players earn stay when you turn the mod off.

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
- **Play without** starts the game with its normal look. They can play in your world just the same.
- **Escape** goes back to the launcher.

One answer counts for all the packs in the window. The launcher remembers it, and asks again when a pack changes. To
change your mind, open the Mods page and press **Forget my answers and ask me again**.

A server's pictures are used only on servers that offer them. If a download fails, the game starts without that pack
and the Mods page says why.

## When something is wrong

| What you see | What to do |
|---|---|
| Nothing changed | Is the mod on? Did you press Play again? On the Mods page, look under **When you last pressed Play** |
| *There is no mod.json in this folder* | The folder may be inside another folder of the same name. Move it up. Or Windows named the file `mod.json.txt` |
| *the game has nothing called ...* | The name is not exactly the game's. Copy it from **Copy pictures** |
| *is damaged, or not what its name says* | Changing the end of a name does not change the kind of file. Save it again from your drawing program |
| *is one of the few files a mod cannot change* | This project uses that file itself. Choose another |
| *Mods need the game's own file list* | `Assets_manifest.txt` is missing from your game folder. Download the game again with the launcher |
| *You already have ...* | Delete the old folder in the mods folder, then drop the new `.zip` again |
| *does not belong in a mod, so nothing was added* | A `.zip` for the launcher may hold only pictures and sounds in `client`, `.json` files in `server`, and `.json`, `.txt` and `.md` files beside `mod.json` |
| World changes do nothing | Your server may be older than 0.5.0. Update it. On someone else's server they never count |
| Your own world does not start | Turn your world mods off, then on again one at a time |
| *A mod has a mistake, so the server did not start* | The next line names the mod, the file and the place. `freerealms-server mods` shows it too |
| *trailing comma*, *expected ...* | A JSON mistake. The message gives the line |
| *every row needs its "id"* | Add the row's name. See [The rules](#the-rules) |
| *there is no id ... to delete* | The row is not there. Another mod may have taken it out, or the name is wrong |
| *this is a list in the game, not ...* | Use the same kind of value as the game's file |
| *The game server did not start* | The merge was fine, but a value is not allowed. The lines above it, and the end of `logs/osfr-gateway.log`, say more |
| Players are not asked about your pictures | Did you use `mods pack`, `mods link` and start again? Is the folder's name the same as the `id`? Is there a `?` in the address? |
| Players see *could not be downloaded* | Open the address in a private browser window. If it changes on the way, the launcher cannot use it |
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
| Folders inside folders | 6 deep in `client` and `server`, 5 deep in a pack for players |
| A pack for players | 1,999 files and 256 MB before zipping, and 30 seconds to download |
| Packs one server offers | 32, and 16 KB for the whole list with its descriptions |

Names of files and folders in `client` may have the letters a to z, digits, spaces and `_ - . ( )`.

## Is it safe?

Mods are data. Nothing in a mod is run as a program: no scripts, no programs, no movies, no models.

**For players:**

- A server's pack is downloaded only after you say yes, and only over `https`.
- The server says beforehand what the file's fingerprint (SHA-256) is. If the download has another one, it is not used.
  A changed pack is a new question.
- Every file is checked by what is inside it, not only by its name. If anything in a server's pack is not a picture or a
  sound, the whole pack is refused.
- The launcher puts pictures and sounds in a folder of their own, `osfr-mods`, in your game folder, and empties it
  before each start. The game's own files stay as they are.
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
- The same files always give the same `.zip`, so the same SHA-256.
- Row names are compared as JSON values: `1` and `1.0` are two different rows. They are worked out from the list as it
  is after the mods before yours.
- In a file the world does not have, `null`, `$delete` and `$replace` have no meaning and are kept as they are.
