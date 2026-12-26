"""Make the home pack: python3 packs/tools/plus_home.py --models PATH/TO/fr-models [--out DIR]

The lists below are the source of every piece, price, text, find and quest of `plus-home-open-door`, so
the numbers cannot drift apart. The drawings are in `plus_home_art.py`, the shapes in
`plus_home_models.py`. `fr-models` (tools/fr-models) turns the shapes into the client's files; without
it the pictures, texts and rows are written and the models in the pack stay as they are.
`scripts/home_pack_check.py` checks the result.
"""

import argparse
import json
import logging
import subprocess
import sys
import tempfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from typing import NamedTuple

import plus_home_art as art
from PIL import Image
from plus_home_models import (
    BOARD,
    CELLS,
    PART_HIGH,
    Model,
    clock,
    cut_out,
    disc,
    gltf,
    picture,
    render,
    sheet,
)

log = logging.getLogger(__name__)
REPOSITORY = Path(__file__).resolve().parents[2]
PACK = REPOSITORY / "packs" / "plus-home-open-door"
# A new file is named after its pack, so that two packs never collide.
PREFIX = PACK.name.replace("-", "_") + "_"
FIRST_TEXT, FIRST_ITEM, FIRST_MODEL, FIRST_ICON, FIRST_SPAWN = 7090000, 3518001, 3518501, 3519001, 3520001
QUEST, DOT = 4106001, 9790070001
TIGER, POE, BORDON = 9500000540, 9000000170, 9000000028  # people of Sanctuary who stand there already
CHEER = 145  # the quick chat "Cheer"
NEW = "(R) Open Door Days: made by this project, not part of the original game."


class Shape(NamedTuple):
    """A model of our own, and the game's model that stands in for it where the pack is missing."""

    model: Model
    like: int
    lying: bool = True


class Piece(NamedTuple):
    key: str
    shape: str  # one of SHAPES, or the number of an item whose shape and drawing the client has
    price: int  # 0: it is earned, not sold
    name: str
    text: str
    frame: tuple[str, str] = ("", "")  # the wood of a picture's frame, dark and light


SHAPES = {
    "picture_wide": Shape(picture(1.7, 1.28), 1869),
    "picture_tall": Shape(picture(1.2, 1.6), 1869),
    "rug": Shape(sheet(3.0, 2.0, 0.012), 1876),
    "rug_round": Shape(disc(1.25, 0.012), 1762),
    "panel": Shape(sheet(3.0, 3.0, 0.02), 1876),
    "welcome_clock": Shape(clock(), 4611, lying=False),
}
GOLD, OAK, PINE, PLUM, SEA = ("#a86a1e", "#f0c56a"), ("#6b4531", "#a9784f"), ("#a9784f", "#ecc995"), ("#4a3560", "#8b6aa6"), ("#2b3558", "#8ea6d8")

PIECES = [
    Piece("treehouse", "picture_wide", 220, "Treehouse Morning",
          "Three houses, one ladder. They take turns with the ladder.", PINE),
    Piece("supper", "picture_wide", 240, "The Fish Who Stayed for Supper",
          "It only came to ask the way. That was four soups ago.", OAK),
    Piece("lighthouse", "picture_wide", 240, "Goodnight, Lighthouse",
          "The lighthouse says goodnight to every boat. It is a long evening.", SEA),
    Piece("hen", "picture_tall", 260, "Portrait of a Very Good Hen",
          "She sat still for nine days. The painter did not ask her to.", GOLD),
    Piece("teacup", "picture_tall", 210, "Moon in a Teacup",
          "Best served warm, just before bed. Do not add milk. The moon is ticklish.", PLUM),
    Piece("balloon", "picture_tall", 210, "Two Friends, Going Up",
          "One of them has the map. The other one ate it.", PINE),
    Piece("open_door", "picture_tall", 0, "The Open Door",
          "Dot painted this for people who know what a door is for. It cannot be bought.", GOLD),
    Piece("house_rug", "rug", 280, "Come-In Rug",
          "The first thing a guest sees, right before the biscuits."),
    Piece("patch_rug", "rug", 260, "Rug of Leftovers",
          "Twenty-four pieces of other rugs. They have become good friends."),
    Piece("pond_rug", "rug_round", 250, "Indoor Pond Rug",
          "All of the pond, none of the wet. The frog was here first."),
    Piece("sunflower_rug", "rug_round", 230, "Sunflower Rug",
          "It turns to face the window when nobody is looking. The bee turns with it."),
    Piece("boats", "panel", 45, "Paper Boats Wallpaper",
          "One square of wall, three big steps wide. The squares fit together on every side."),
    Piece("lemons", "panel", 45, "Lemon Tree Wallpaper",
          "One square of wall, three big steps wide. Please do not lick the wall."),
    Piece("stars", "panel", 45, "Sleepy Stars Wallpaper",
          "One square of wall, three big steps wide. The stars are already in their nightcaps."),
    Piece("planks", "panel", 40, "Honey Plank Floor",
          "One square of floor, three big steps wide. It creaks in a friendly way."),
    Piece("checks", "panel", 40, "Peppermint Kitchen Floor",
          "One square of floor, three big steps wide. You may only hop on the green ones."),
    Piece("flower_tiles", "panel", 40, "Blue Flower Tiles",
          "One square of floor, three big steps wide. The only flowers you should walk on."),
    Piece("story_chair", "36157", 160, "Chair for a Long Story",
          "Soft enough for the listener. The teller has to stand and do the voices."),
    Piece("lamp", "36142", 190, "Lamp That Waits Up",
          "It stays on until the last guest is home. Then it pretends that it was asleep."),
    Piece("borrowed_books", "36111", 230, "Shelf for Borrowed Books",
          "Hang it on a wall. It is empty, because all the books are out visiting. They will be back."),
    Piece("goodbye_bench", "36165", 140, "Bench for Long Goodbyes",
          "For guests who say 'well, I should go' and then stay another hour."),
    Piece("welcome_clock", "welcome_clock", 0, "The Welcome Clock",
          "All eight parts, home again. It is always just the right time to come in."),
]  # fmt: skip
# Another dye than the game's own piece has, of the ones the game mixes for furniture.
# The shelf is dyed all over, so its dye is the colour of wood: 250 (midnight) made it one dark blue block.
DYES = {"story_chair": 247, "lamp": 253, "borrowed_books": 234, "goodbye_bench": 254}
# The game's own item that each new shape starts from. The clock stands on the floor, so it starts from the wardrobe,
# and its stand-in model above (4611) is the game's own grandfather clock.
LIKE = {"picture_wide": 36170, "picture_tall": 36170, "rug": 36181, "rug_round": 36182, "panel": 36181, "welcome_clock": 36101}


class Find(NamedTuple):
    key: str
    name: str
    goal: str
    position: tuple[float, float, float]
    heading: float
    where: str


# In the order in which Dot asks for them. The quest says that each is close to a different warpstone, and the check holds it to that.
FINDS = [
    Find("big_hand", "Big Hand", "Find the Big Hand by the warpstone in Sanctuary",
         (-1413.2, -28.15, 345.8), -0.24, "beside the warpstone of Sanctuary"),
    Find("little_door", "Little Door", "Find the Little Door by the Cobblestone Village fence",
         (-1907.1, -39.5, 407.4), 0.0, "beside the fence at the warpstone of Cobblestone Village"),
    Find("cuckoo", "Cuckoo", "Find the Cuckoo by the wooden owl in Greenwood Forest",
         (-1583.9, -45.3, -556.0), 0.0, "beside the carved owl at the warpstone of Greenwood Forest"),
    Find("key", "Winding Key", "Find the Winding Key by the pink flowers of Merry Vale",
         (-1184.7, -34.71, -439.4), 1.2, "beside the pink flowers at the warpstone of Merry Vale"),
    Find("pendulum", "Pendulum", "Find the Pendulum by the warpstone at Stillwater Crossing",
         (-1268.0, -49.59, 787.8), 0.0, "beside the warpstone of Stillwater Crossing"),
    Find("little_hand", "Little Hand", "Find the Little Hand by the warpstone in Lakeshore",
         (-722.2, 8.31, 943.0), -1.32, "beside the warpstone of Lakeshore"),
    Find("twelve", "Number Twelve", "Find the Number Twelve near the warpstone in Snowhill",
         (55.4, 30.79, 363.0), -1.0, "in the snow beside the warpstone of Snowhill"),
    Find("chime", "Chime", "Find the Chime by the warpstone at Highroad Junction",
         (-448.6, -4.34, 181.9), 0.76, "beside the warpstone of Highroad Junction"),
]  # fmt: skip


class Texts:
    def __init__(self) -> None:
        self.words: dict[int, str] = {}

    def __call__(self, words: str) -> int:
        number = FIRST_TEXT + len(self.words)
        self.words[number] = words
        return number


def source(more: str = "") -> list[dict[str, str]]:
    return [{"kind": "reconstructed", "evidence": f"{NEW} {more}".strip()}]


def talk(say: Texts, number: int, npc: int, goal: str, lines: list[tuple[str, str]]) -> dict[str, object]:
    row = {"kind": "talk_to_npc", "id": number, "text_string_id": say(goal), "npc_id": npc, "source": source()}
    if lines:
        row["lines"] = [{"text_id": say(line), "response_text_id": say(answer)} for line, answer in lines]
        row["complete_after_dialogue"] = True
    return row


def quests(say: Texts, items: dict[str, int]) -> list[dict[str, object]]:
    def quest(number: int, title: str, description: str, intro: str, end: str, coins: int, prize: str) -> dict[str, object]:
        return {
            "id": number, "title_string_id": say(title), "giver_npc_id": DOT,
            "prerequisite_quest_ids": [number - 1] if number > QUEST else [],
            "description_string_id": say(description), "intro_text_string_id": say(intro), "end_text_string_id": say(end),
            "objectives": [],
            "rewards": [{"coins": coins, "items": [{"definition_id": items[prize], "count": 1, "source": source()}],
                         "job_xp": {}, "source": source("Coins follow the small sums of the original quests.")}],
            "source": source(), "enabled": True,
        }  # fmt: skip

    first = quest(
        QUEST, "Somebody at the Door",
        "Dot Hearthwick has made far too many biscuits. She needs guests. Invite two people who stand close by in Sanctuary: Poe Tatters, who plays cards, and Bordon Cloo, the chef.",
        "Oh! A visitor! Come in, come in. Well, almost in. I sell things for homes, you see, and I sell them on the doorstep. But I baked for twelve and nobody has come. Would you ask Poe Tatters and Bordon Cloo to tea? Bordon is by the cooking table, and Poe is near the banker. I will find you something nice for your floor.",
        "They are both coming! I must find more chairs. Here, this rug is for your own house. Put it by the door, and somebody will step on it sooner or later. That is how friends begin.",
        25, "house_rug")
    first["objectives"] = [
        talk(say, 1, POE, "Invite Poe Tatters, near the banker, to tea", [
            ("Tea at Dot's? I would love to. I can show my card trick. You pick a card, and I find it in my hat.", "Bring the cards!"),
            ("And the hat. Tell her that I will come. Tell her too that her clock is late. It has not chimed all week.", "I will tell her."),
        ]),
        talk(say, 2, BORDON, "Invite Bordon Cloo, by the cooking table, to tea", [
            ("Dot has biscuits? How many? No, do not tell me. I will bring a very small soup, to be polite.", "How small is small?"),
            ("One bathtub.", "See you at tea!"),
        ]),
        talk(say, 3, DOT, "Go back to Dot and tell her that they are coming", []),
    ]  # fmt: skip

    second = quest(
        QUEST + 1, "The Clock That Went Out",
        "Dot's Welcome Clock got tired of waiting for guests. Its eight parts travelled by warpstone to look for some. Each part is close to a different warpstone. Bring them all home.",
        "Poe is right. The clock is late, because the clock is gone! It used to chime whenever somebody came in. Nobody came for so long that its eight parts went out to look for guests. They travelled by warpstone. The Big Hand got no further than our own. It loves to point at the others. Would you follow them? None of them went far from a warpstone. They have very short legs.",
        "Listen! It is chiming! That means somebody came in, and that is you. Take the clock home with you. No, really. It wants to see guests, and I think that your house will have more of them.",
        60, "welcome_clock")
    second["objectives"] = [
        {"kind": "collect_node", "id": n, "text_string_id": say(find.goal), "node_type": node_key(find), "quantity": 1, "source": source("Made for this quest.")}
        for n, find in enumerate(FINDS, 1)
    ] + [
        talk(say, len(FINDS) + 1, DOT, "Bring all eight parts back to Dot", [
            ("Eight! Let me count them again. Two hands, a door, a key, a bird. The pendulum, the twelve and the chime. Did they find any guests?", "They found me."),
            ("So they did. Hold this. No, that end. Now push, until it says cuckoo.", "Cuckoo!"),
        ]),
    ]  # fmt: skip

    third = quest(
        QUEST + 2, "Open Door Day",
        "Dot wants every house in Sanctuary to have guests. Cheer for the people who arrive at the warpstone. Then ask Tiger the Party Animal how to give a good party.",
        "Now we do it properly. An Open Door Day! Everybody opens the house, everybody visits somebody. First, go to the warpstone and type /cheer for whoever steps out. People who are cheered at come back. Then ask Tiger the Party Animal about parties. He stands by the Spot the Difference game, and he has never been to a boring one.",
        "You are ready. This picture is not for sale. I painted it for people who know what a door is for. Hang it up, open your house, and then go and see what the others have made.",
        40, "open_door")
    third["objectives"] = [
        {"kind": "emote_at", "id": 1, "text_string_id": say("Type /cheer beside the warpstone of Sanctuary"), "phrase_id": CHEER, "zone_id": 0,
         "position": [-1406.0, -27.8, 356.0], "radius": 20, "source": source("Quick chat Cheer.")},
        talk(say, 2, TIGER, "Ask Tiger the Party Animal in Sanctuary about parties", [
            ("A good party needs three things. A door, somebody to come through it, and music. The door is the part that people forget.", "What do I do first?"),
            ("Put out your best pieces, so that there is something to look at. Then tell your friends. Friends can visit you even when a house is new.", "And then?"),
            ("Then dance, badly, so that everybody else feels brave.", "I can do that!"),
        ]),
        talk(say, 3, DOT, "Go back to Dot and tell her what Tiger said", [
            ("Quite right. Now, your house. Go home and press Submit. That puts your home in the Housing Directory. Then everybody can find your door, and leave you a vote.", "What if nobody comes?"),
            ("Then you go first! Pick a house from the Housing Directory, walk in, look at everything and leave a kind vote. The one you visit may well visit you back.", "I will go visiting."),
        ]),
    ]  # fmt: skip
    return [first, second, third]


def node_key(find: Find) -> str:
    return f"plus-home-{find.key.replace('_', '-')}"


def look_name(piece: Piece) -> str:
    return (PREFIX + piece.key).replace("_", "-")


def rows() -> dict[str, object]:
    """Every file of the pack that is a table, by its path."""
    say = Texts()
    table = {row[0]: row for row in json.loads((REPOSITORY / "prototype/osfr-tools/data/release/item-table.json").read_text("utf-8"))["rows"]}
    fixtures = json.loads((REPOSITORY / "prototype/osfr-tools/data/content/housing_fixtures.json").read_text("utf-8"))["rows"]
    placed = {row["item_definition_id"]: row for row in fixtures}
    items, places, shelf, icons = [], [], [], []
    models = [{"id": FIRST_MODEL + n, "file": f"{PREFIX}{key}.adr", "like": shape.like, "scale": 1.0} for n, (key, shape) in enumerate(SHAPES.items())]
    models += [{"id": FIRST_MODEL + len(SHAPES) + n, "file": f"{PREFIX}part_{find.key}.adr", "like": 1926, "scale": 1.0} for n, find in enumerate(FINDS)]
    model_of = {m["file"][len(PREFIX):-4]: m["id"] for m in models}
    number_of = {piece.key: FIRST_ITEM + n for n, piece in enumerate(PIECES)}

    def icon(key: str, like: int) -> int:
        number = FIRST_ICON + len(icons)
        icons.append({"id": number, "files": {str(s): f"{PREFIX}icon_{key}_{s}.dds" for s in SIZES}, "like": like})
        return number

    for piece in PIECES:
        number, own = number_of[piece.key], piece.shape in SHAPES
        like = LIKE[piece.shape] if own else int(piece.shape)
        base, row = table[like], placed[like]
        if own:
            model, picture_id, dye = f"{PREFIX}{piece.shape}.adr", icon(piece.key, base[1][2]), 0
            model_id, texture, tint = model_of[piece.shape], look_name(piece), ""
            why = f"{NEW} Shape and drawing are the pack's own."
        else:
            model, picture_id, dye = base[2], base[1][2], DYES[piece.key]
            model_id, texture, tint = row["model_id"], row["texture_alias"], row["tint_alias"]
            why = f"{NEW} Shape and drawing are those of the client's item {like}, with another dye."
        items.append({
            "id": number, "like": like, "name": say(piece.name), "description": say(piece.text), "icon": picture_id,
            "icon_tint": dye, "price": piece.price, "model": model, "texture": texture, "tint": tint,
            "no_trade": not piece.price, "no_sale": not piece.price, "members_only": False, "tintable": False,
        })  # fmt: skip
        places.append({
            "fixture_definition_id": number, "item_definition_id": number, "model_id": model_id, "category": row["category"],
            "lua_call": "", "texture_alias": texture, "tint_alias": tint, "default_tint_id": dye, "provenance": why,
        })  # fmt: skip
        if piece.price:
            shelf.append({
                "item_id": number, "category_id": int(row["category"]), "tint_group_id": None, "purchase_price_coins": piece.price,
                "member_discount_percent": 0, "member_price_coins": piece.price, "sell_price_coins": piece.price // 10, "no_sale": False,
            })  # fmt: skip

    kinds, pools, spawns = [], [], []
    for n, find in enumerate(FINDS):
        key, name = node_key(find), say(find.name)
        tag = {"source_tag": "reconstructed", "source_tags": {"key": NEW}}
        kinds.append({
            "key": key, "name": find.name, "name_id": name, "model_id": model_of[f"part_{find.key}"], "scale": 1.0,
            "composite_effect_id": 5386, "interact_range": 6, "cursor_id": 17, "hide_nameplate": False,
            "notifications": [{"image_id": 6, "name_id": name, "hide_overhead": True}],
            "placement_y_offset": 0.0, "drop_table": [], **tag,
        })  # fmt: skip
        pools.append({"key": key, "node_type": key, "zone_definition_id": 1, "max_active_nodes": 1, "respawn_seconds": 5, **tag})
        spawns.append({
            "id": FIRST_SPAWN + n, "pool_key": key, "zone_definition_id": 1, "position": list(find.position), "heading": find.heading,
            "source_tag": "reconstructed",
            "source_tags": {"position": f"(R) Chosen by us, {find.where}; on the ground and reachable by the server's own terrain files."},
        })  # fmt: skip

    story = quests(say, number_of)
    npc = {
        "npc_id": DOT, "name": "Dot Hearthwick", "name_string_id": say("Dot Hearthwick"), "zone": "Sanctuary", "zone_id": 10,
        "roles": ["quest_giver", "vendor"], "model_id": 24, "position": [-1265.2, -15.0, 374.5], "heading": 1.57, "scale": 1.0,
        "placement": "reference_data", "placement_source": "plus-home", "placement_confidence": "low",
        "position_reason": "(R) Chosen by us, at the houses of Sunrise Street; on the ground, clear of walls and people by the server's own terrain files.",
        "greeting_string_id": say("Come in, come in! It is only a doorstep, but everybody is welcome on it. Would you like something for your wall, your floor, or for somebody to sit on?"),
        "quest_ids_given": [q["id"] for q in story], "quests_given": [], "quests_accepted": [],
        "vendor_stock": "Pictures, rugs, wallpaper, floors and furniture", "services": [], "source": source(),
    }  # fmt: skip
    return {
        "mod.json": {
            "format": 2, "id": PACK.name, "name": "Open Door Days", "version": "0.1.0", "author": "Free Realms Revival",
            "description": "Twenty-two new things for your home, drawn for the revival, and a clock that ran away in eight parts. Three small quests. Not part of the original game.",
        },
        "tables/models.json": {"models": models},
        "tables/images.json": {"images": icons},
        "server/items.json": {"items": items},
        "server/housing_fixtures.json": {"rows": {"$append": places}},
        "server/stores.json": {"items": shelf},
        "server/vendors.json": {"vendors": [{"npc_id": DOT, "npc_name": npc["name"], "item_ids": [row["item_id"] for row in shelf]}]},
        "server/quest_nodes.json": {"node_types": kinds, "pools": pools, "spawns": spawns},
        f"server/npcs/{PACK.name}.json": {"schema_version": 1, "records": [npc]},
        f"server/quests/{PACK.name}.json": {"schema_version": 1, "records": story},
        "server/jobs.json": {"records": [{"id": "adventurer", "quest_ids": {"$append": [q["id"] for q in story]}}]},
        "text/en_us.json": {str(k): v for k, v in say.words.items()},
    }  # fmt: skip


SIZES = (32, 64, 128)


def texture(piece: Piece) -> Image.Image:
    """The drawing of a piece as its model wants it."""
    drawing = getattr(art, piece.key)().done(seed=len(piece.key))
    if not piece.shape.startswith("picture"):
        return drawing.resize((512, 512), Image.Resampling.LANCZOS)
    whole = Image.new("RGBA", (512, 512))
    whole.paste(drawing.resize((512, 448), Image.Resampling.LANCZOS), (0, 0))
    wood = art.Sheet(512, 64, piece.frame[0])
    wood.box(0, 12, 512, 40, piece.frame[1])
    wood.box(0, 26, 512, 5, piece.frame[0], alpha=0.55)
    wood.box(0, 14, 512, 4, "#ffffff", alpha=0.3)
    whole.paste(wood.done(0.09), (0, 448))
    return whole


def board() -> Image.Image:
    size = 256
    whole = Image.new("RGBA", (size * CELLS, size * CELLS))
    for n, name in enumerate(BOARD):
        drawing = art.part(name) if name in art.OUTLINES else getattr(art, name)()
        whole.paste(drawing.done(), (n % CELLS * size, n // CELLS * size))
    return whole


def paint(job: tuple[Path, str]) -> str:
    """One texture and its small pictures. Opaque ones say so in no uncertain terms: alpha 0 is no shine."""
    client, key = job
    if key == "clock":
        whole = board()
        whole.putalpha(0)
        whole.save(client / f"{PREFIX}clock.png", optimize=True)
        whole.putalpha(255)
        small(client, "welcome_clock", render(SHAPES["welcome_clock"].model, whole, 128, -0.45, 0.12))
        return key
    piece = next(p for p in PIECES if p.key == key)
    whole, shape = texture(piece), SHAPES[piece.shape]
    see_through = piece.shape == "rug"
    solid = whole.copy()
    if not see_through:
        solid.putalpha(0)
    solid.save(client / f"{PREFIX}{key}.png", optimize=True)
    if not see_through:
        whole.putalpha(255)
    shape.model.see_through = see_through
    lay = {"rug": (0.5, 0.95, False), "rug_round": (0.0, 1.0, False)}.get(piece.shape, (0.35, 0.12, True))
    small(client, key, render(shape.model, whole, 128, *lay))
    return key


def small(client: Path, key: str, drawing: Image.Image) -> None:
    for size in SIZES:
        drawing.resize((size, size), Image.Resampling.LANCZOS).save(client / f"{PREFIX}icon_{key}_{size}.png", optimize=True)


def build_models(tool: Path, client: Path) -> None:
    """Hand every shape and its looks to fr-models."""
    jobs: dict[str, tuple[Model, dict[str, object]]] = {}
    for key, shape in SHAPES.items():
        looks = [p for p in PIECES if p.shape == key]
        clocklike = key == "welcome_clock"
        files = {p.key: f"{PREFIX}{'clock' if clocklike else p.key}.dds" for p in looks}
        jobs[key] = (shape.model, {
            "materials": {"art": {"definition": "SimpleRigidAlphaTest" if key == "rug" else "SimpleRigid", "diffuse": files[looks[0].key], "double_sided": False}},
            "looks": [{"name": look_name(p), "material": "art", "diffuse": files[p.key], "default": n == 0} for n, p in enumerate(looks)],
        })  # fmt: skip
    for find in FINDS:
        jobs[f"part_{find.key}"] = (cut_out(find.key, PART_HIGH[find.key], 0.16), {
            "materials": {"art": {"definition": "SimpleRigid", "diffuse": f"{PREFIX}clock.dds", "double_sided": False}}, "looks": [],
        })  # fmt: skip
    with tempfile.TemporaryDirectory() as folder:
        for key, (model, recipe) in jobs.items():
            name = PREFIX + key
            (Path(folder) / f"{name}.gltf").write_text(gltf(model, "art"), "utf-8")
            job = Path(folder) / f"{name}.model.json"
            job.write_text(json.dumps({"name": name, "gltf": f"{name}.gltf", **recipe}), "utf-8")
            subprocess.run([tool, "build", job, client], check=True, stdout=subprocess.DEVNULL)


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ask.add_argument("--out", type=Path, default=PACK)
    ask.add_argument("--models", type=Path, help="the fr-models program")
    ask.add_argument("--no-art", action="store_true", help="only texts and rows")
    args = ask.parse_args()
    for name, content in rows().items():
        path = args.out / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(content, indent=1, ensure_ascii=False) + "\n", "utf-8", newline="\n")
    client = args.out / "client"
    client.mkdir(exist_ok=True)
    if not args.no_art:
        keys = [p.key for p in PIECES if p.shape in SHAPES and p.key != "welcome_clock"] + ["clock"]
        with ProcessPoolExecutor(4) as pool:
            for key in pool.map(paint, [(client, key) for key in keys]):
                log.info("painted %s", key)
    if args.models:
        build_models(args.models.resolve(), client)
    log.info("%d files in %s", sum(1 for p in args.out.rglob("*") if p.is_file()), args.out.name)
    return 0


if __name__ == "__main__":
    sys.exit(main())
