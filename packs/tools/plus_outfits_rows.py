"""Write the tables of the outfit pack: python3 packs/tools/plus_outfits_rows.py [--out DIR] [--painted DIR]

One list below is the source of every name, description, price, item row, clothing look, small
picture and shop row, so the numbers cannot drift apart. It refuses text numbers that clash with
each other in the client's text table; docs in packs/README.md.
"""

import argparse
import json
import logging
import re
import sys
from pathlib import Path
from typing import NamedTuple

REPOSITORY = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPOSITORY / "scripts"))
from content_check import jenkins_lookup2

log = logging.getLogger(__name__)
PACK = REPOSITORY / "packs" / "plus-outfits-oddjobs"
ITEM_TABLE = REPOSITORY / "prototype/osfr-tools/data/release/item-table.json"
# A new file is named after its pack, so that two packs never collide.
PREFIX = PACK.name.replace("-", "_") + "_"
FIRST_ITEM, FIRST_ICON, FIRST_TEXT, SHOPKEEPER = 3504001, 3505001, 7020001, 9790020001
# The game's own class "All Jobs": its hats and sweaters for everybody have it, and every job's list
# of classes holds it. Never change the class or slot of an item that players may already wear.
ALL_JOBS = 173
SLOT = {"head": 1, "chest": 3, "legs": 4, "feet": 5, "hand": 7}
CATEGORY = {"head": 101, "chest": 103, "legs": 104, "feet": 105, "hand": 12}
BODIES = [f"{race}_{gender}" for race in ("human", "fairy") for gender in "mf"]
# Which skin under the clothes is hidden: the same bits as the game's own clothes of each shape.
HIDES = {
    "chest_shortslvsmallbag": "0309f8",
    "chest_longslvjacketwcape": "037ffc",
    "chest_longsleevecuffed": "033fdc",
    "chest_labcoat": "033ffc",
    "chest_longjacket": "037ffc",
    "chest_layeredshirt": "037ffc",
    "legs_straightlegpants": "3c0000",
    "legs_baggypants": "3c0000",
    "feet_longboots": "c00000",
    "feet_boots": "c00000",
}
# The game's own item that each new one starts from. A player without the pack sees that one.
LIKE = {
    "head_militarycap": 348,
    "head_skipperhat": 16037,
    "head_beanie_floppy": 2608,
    "head_glassesnerd": 2908,
    "head_fisherman": 15723,
    "head_strawhat": 22921,
    "head_bowlerhat": 56341,
    "chest_shortslvsmallbag": 441,
    "chest_longslvjacketwcape": 68879,
    "chest_longsleevecuffed": 419,
    "chest_labcoat": 32122,
    "chest_longjacket": 68879,
    "chest_layeredshirt": 200,
    "legs_straightlegpants": 1175,
    "legs_baggypants": 189,
    "feet_longboots": 266,
    "feet_boots": 68875,
    "misc_ar_ag_weapon_lantern": 55196,
}


class Piece(NamedTuple):
    key: str
    outfit: str
    slot: str
    shape: str
    price: int
    name: str
    text: str


# The shape is a clothing model the player's client already has.
PIECES = [
    Piece("clerk_cap", "Lost Property Clerk", "head", "freestyle:head_militarycap", 120,
          "Lost Property Cap", "The label on it says '?'. It has been waiting for its owner since before hats were invented."),
    Piece("clerk_shirt", "Lost Property Clerk", "chest", "courier:chest_shortslvsmallbag", 260,
          "Lost Property Shirt and Satchel", "The satchel holds one umbrella, nineteen left socks and a rubber duck. Nobody has asked for the duck. The duck is hurt."),
    Piece("clerk_trousers", "Lost Property Clerk", "legs", "freestyle:legs_straightlegpants", 180,
          "Lost Property Trousers", "Found on a bench. Handed in. Never collected. Patched at the knees from looking under things."),
    Piece("night_light", "Night Light", "hand", "misc_ar_ag_weapon_lantern", 240,
          "Portable Night Light", "Held in the hand, in place of a weapon, so you cannot fight with it. Some jobs, such as the Postman, cannot carry it. Keeps away the dark and two moths. The moths have complained."),
    Piece("porter_hat", "Night Porter", "head", "freestyle:head_skipperhat", 160,
          "Night Porter's Hat", "The stars on it really shine, if you squint, and if you are already quite sleepy."),
    Piece("porter_jacket", "Night Porter", "chest", "freestyle:chest_longslvjacketwcape", 420,
          "Night Porter's Cape", "For carrying suitcases heroically. It swishes. Please do not swish indoors, there are vases."),
    Piece("porter_trousers", "Night Porter", "legs", "freestyle:legs_straightlegpants", 200,
          "Night Porter's Trousers", "The gold stripe shows guests which way is up."),
    Piece("napper_cap", "Professional Napper", "head", "freestyle:head_beanie_floppy", 110,
          "Champion's Nightcap", "Worn by the winner of the Great Sanctuary Nap. Nobody saw the finish. Everybody was asleep."),
    Piece("napper_top", "Professional Napper", "chest", "freestyle:chest_longsleevecuffed", 210,
          "Business Pyjamas, Top Half", "The pocket is for important papers, such as a list of naps."),
    Piece("napper_bottoms", "Professional Napper", "legs", "freestyle:legs_baggypants", 190,
          "Business Pyjamas, Bottom Half", "Wide enough for you and a small dream."),
    Piece("marmalade_glasses", "Marmalade Inspector", "head", "freestyle:head_glassesnerd", 130,
          "Marmalade Spectacles", "Everything looks a bit more like breakfast."),
    Piece("marmalade_coat", "Marmalade Inspector", "chest", "freestyle:chest_labcoat", 380,
          "Marmalade Inspector's Coat", "It used to be all white. Then came the inspection. Then came toast."),
    Piece("marmalade_trousers", "Marmalade Inspector", "legs", "freestyle:legs_straightlegpants", 190,
          "Marmalade Inspector's Trousers", "The squares are for counting the bits of peel. So far: many."),
    Piece("puddle_hat", "Puddle Captain", "head", "freestyle:head_fisherman", 170,
          "Quack-Weather Hat", "Looks forward, so you can look down at the puddles."),
    Piece("puddle_coat", "Puddle Captain", "chest", "freestyle:chest_longjacket", 400,
          "Puddle Captain's Raincoat", "There is a duck on the back. It is second in command."),
    Piece("puddle_boots", "Puddle Captain", "feet", "freestyle:feet_longboots", 220,
          "Puddle Captain's Boots", "Tested in every puddle in Sanctuary. One of them was soup."),
    Piece("cloud_hat", "Cloud Gardener", "head", "freestyle:head_strawhat", 150,
          "Cloud Gardener's Hat", "Keeps the sun off. The clouds were jealous, so they got a ribbon."),
    Piece("cloud_shirt", "Cloud Gardener", "chest", "freestyle:chest_layeredshirt", 230,
          "Cloud Gardener's Shirt", "Water your clouds twice a week. They will water you back."),
    Piece("cloud_trousers", "Cloud Gardener", "legs", "freestyle:legs_baggypants", 180,
          "Cloud Gardener's Trousers", "Grass stains included. They are not stains. They are lawn."),
    Piece("sock_hat", "Sock Detective", "head", "freestyle:head_bowlerhat", 160,
          "Sock Detective's Hat", "A sock in the hatband means the case is open. So does the hole in the sock."),
    Piece("sock_coat", "Sock Detective", "chest", "freestyle:chest_longjacket", 420,
          "Sock Detective's Coat", "Every sock on it is a clue. Together they are laundry."),
    Piece("sock_boots", "Sock Detective", "feet", "freestyle:feet_boots", 210,
          "Sock Detective's Boots", "Silent, sturdy, and worn with two different socks on each foot, so that nobody suspects anything."),
]  # fmt: skip
# With the game's nearest picture: a night light, a torn page, a duck.
STORY_ICONS = {
    "glowing_jar": 3141,
    "note_left": 967,
    "note_right": 967,
    "drawn_duck": 6084,
}
SHOP = {
    "name": "Odette Oddsock",
    "greeting": "Odd Jobs Outfitters! Every job needs a costume, and every costume needs somebody silly enough to wear it. You look perfect.",
}


def rows() -> dict[str, object]:
    """Every file of the pack that is a table, by its path."""
    text: dict[int, str] = {}
    items, looks, icons, shelf = [], [], [], []
    table = json.loads(ITEM_TABLE.read_text("utf-8"))["rows"]
    icon_of = {row[0]: row[1][2] for row in table if row[0] in LIKE.values()}

    def say(words: str) -> int:
        number = FIRST_TEXT + len(text)
        text[number] = words
        return number

    def icon(key: str, like: int) -> int:
        number = FIRST_ICON + len(icons)
        files = {str(s): f"{PREFIX}icon_{key}_{s}.dds" for s in (32, 64, 128)}
        icons.append({"id": number, "files": files, "like": like})
        return number

    for n, piece in enumerate(PIECES):
        family, _, shape = piece.shape.rpartition(":")
        alias = f"{PREFIX}{piece.key}".replace("_", "-")
        model = f"{family}_<race>_<gender>_{shape}.adr" if family else f"{shape}.adr"
        models = [f"{family}_{b}_{shape}.adr" for b in BODIES] if family else [model]
        looks.append({"models": models, "texture_alias": alias, "picture": f"{PREFIX}{piece.key}.dds", "tint_mask": None, "hides": HIDES.get(shape, "")})  # fmt: skip
        like = LIKE[shape]
        items.append({
            "id": FIRST_ITEM + n, "like": like, "name": say(piece.name), "description": say(piece.text),
            "icon": icon(piece.key, icon_of[like]), "icon_tint": 0, "price": piece.price,
            "model": model, "texture": alias, "tint": "", "slot": SLOT[piece.slot], "gender": 0,
            "class": ALL_JOBS, "category": CATEGORY[piece.slot], "job": 0, "level": 1, "power": 0,
            "rarity": 2, "ability": 0, "passive": 0, "stack": -1, "trail": 0, "effect": 0,
            "no_trade": False, "no_sale": False, "members_only": False, "tintable": False,
        })  # fmt: skip
        shelf.append({
            "item_id": FIRST_ITEM + n, "category_id": CATEGORY[piece.slot], "tint_group_id": None,
            "purchase_price_coins": piece.price, "member_discount_percent": 0,
            "member_price_coins": piece.price, "sell_price_coins": max(1, piece.price // 10),
            "no_sale": False,
        })  # fmt: skip
    for key, like in STORY_ICONS.items():
        icon(key, like)
    npc = {
        "npc_id": SHOPKEEPER, "name": SHOP["name"], "name_string_id": say(SHOP["name"]),
        "zone": "Sanctuary", "zone_id": 10, "roles": ["vendor"], "model_id": 4583,
        "position": [-1257.0, -15.0, 420.0], "heading": 1.2, "scale": 1.0,
        "placement": "reference_data", "placement_source": "plus-outfits", "placement_confidence": "high",
        "position_reason": "A player stood here in the client; the ground is at -15.0. The model is (R).",
        "greeting_string_id": say(SHOP["greeting"]), "quest_ids_given": [], "quests_given": [],
        "quests_accepted": [], "vendor_stock": "Odd jobs outfits", "services": [],
        "source": [{"kind": "reconstructed", "evidence": "(R) New in this pack, not part of the original game."}],
    }  # fmt: skip
    return {
        "text/en_us.json": {str(k): v for k, v in text.items()},
        "client/clothing.json": {"looks": looks},
        "tables/images.json": {"images": icons},
        "server/items.json": {"items": items},
        "server/npcs/plus_outfits_oddjobs.json": {"schema_version": 1, "records": [npc]},
        "server/stores.json": {"items": shelf},
        "server/vendors.json": {"vendors": [{"npc_id": SHOPKEEPER, "npc_name": SHOP["name"], "item_ids": [i["id"] for i in items]}]},
    }  # fmt: skip


def check(files: dict[str, object], painted: Path | None, locale: Path | None) -> list[str]:  # fmt: skip
    """What is wrong: missing pictures, texts too long, text numbers the client cannot tell apart."""
    wrong = []
    looks, icons = files["client/clothing.json"]["looks"], files["tables/images.json"]["images"]  # fmt: skip
    names = [look["picture"] for look in looks]
    names += [name for i in icons for name in i["files"].values()]
    if painted:
        there = {p.stem for p in painted.glob("*.png")}
        wrong += [f"no picture {n}" for n in names if Path(n).stem not in there]
        wrong += [f"unused picture {n}" for n in there - {Path(n).stem for n in names}]
    hashes = {}
    for number, words in files["text/en_us.json"].items():
        if len(words) > 160:
            wrong.append(f"text {number} has {len(words)} letters")
        if re.search(r"%[A-Za-z0-9]|\n|https?:|www\.", words):
            wrong.append(f"text {number} holds something the format refuses")
        key = jenkins_lookup2(f"Global.Text.{number}")
        if key in hashes:
            wrong.append(f"texts {number} and {hashes[key]} clash")
        hashes[key] = number
    if locale:
        for line in locale.read_text(encoding="utf-8-sig", errors="replace").splitlines():  # fmt: skip
            key = line.split("\t", 1)[0]
            if key.isdigit() and int(key) in hashes:
                wrong.append(f"text {hashes[int(key)]} clashes with the game's own")
    return wrong


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ask.add_argument("--out", type=Path, default=PACK)
    ask.add_argument(
        "--painted", type=Path, help="folder of the painted pictures, to compare names"
    )
    ask.add_argument("--locale", type=Path, help="a client's en_us_data.dat, only read")
    args = ask.parse_args()
    files = rows()
    for name, table in files.items():
        path = args.out / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(table, indent=1, ensure_ascii=False) + "\n", "utf-8")
    wrong = check(files, args.painted, args.locale)
    for line in wrong:
        log.error(line)
    log.info("%d files, %d items, %d texts, %d faults", len(files), len(PIECES), len(files["text/en_us.json"]), len(wrong))  # fmt: skip
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
