"""Checks the home pack (packs/plus-home-open-door) against the world's own content, without a server or a client.

Quests, people, pick-ups, texts and what mod format 2 refuses are checked by `story_pack_check.py`. This adds what a
pack of furniture needs: every piece has an item, a place in the house, a drawing, a small picture and, when it is sold,
a price and a shelf; every number is in the pack's own ranges; and every file a model asks for is there.
With --client it also checks models and text keys against a client folder (read only). Exit code 1 when something is wrong.

Usage: python3 scripts/home_pack_check.py [packs/plus-home-open-door] [--client DIR]
"""
import argparse
import math
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import story_pack_check as story  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
story.RANGES = {"text": (7090000, 7099999), "small": (3518000, 3520999), "quest": (4106000, 4106999),
                "npc": (9790070000, 9790079999)}
MOST_FIXTURES, MOST_ALIAS = 4096, 64  # housing_service.rs; (R) no name in the game is longer
ELBOW_ROOM = 4  # metres: seen in the client, the X key takes the person beside a pick-up, not the pick-up
STONE_NEAR, STONE_KIND = 20, 7  # metres from a warpstone; its notification_type in travel.json
COMPANY, STEP = 60, 8  # (R) metres to the nearest person of the world, and up or down from there
MOST_COINS = 500  # (R) for one quest; most of the original quests of this size give less
FILE_NAME = re.compile(rb"[a-z0-9_]+\.(?:dds|dme|dma)")


class HomeChecker(story.Checker):
    def __init__(self, pack, client):
        super().__init__(pack, client)
        read = lambda name: story.read(pack / name)  # noqa: E731
        self.table = {row[0]: row for row in story.read(story.TOOLS / "release" / "item-table.json")["rows"]}
        self.pieces = {row["id"]: row for row in read("server/items.json")["items"]}
        self.fixtures = read("server/housing_fixtures.json")["rows"]["$append"]
        self.goods = {row["item_id"]: row for row in read("server/stores.json")["items"]}
        self.vendors = read("server/vendors.json")["vendors"]
        self.own_models = {row["id"]: row for row in read("tables/models.json")["models"]}
        self.icons = {row["id"]: row for row in read("tables/images.json")["images"]}
        self.files = {path.name for path in (pack / "client").iterdir()}
        base = story.read(story.CONTENT / "housing_fixtures.json")["rows"]
        self.categories = {row["category"] for row in base}
        self.dyes = {row["default_tint_id"] for row in base}
        self.looks = {tuple(row[2:5]) for row in self.table.values()}
        self.items |= self.pieces.keys()
        if self.models is not None:
            self.models |= self.own_models.keys()

    def picture(self, where, name):
        """The tables name the .dds that the client opens; the pack carries the .png it is made from."""
        if name.replace(".dds", ".png") not in self.files:
            self.fail(where, f"no picture {name}")

    def drawings(self):
        """Files: named after the pack, all used, none missing."""
        prefix, asked = self.pack.name.replace("-", "_") + "_", set()
        for path in sorted((self.pack / "client").iterdir()):
            if not path.name.startswith(prefix):
                self.fail(path.name, "must begin with the pack's name")
            if path.suffix != ".png":
                asked |= {name.decode() for name in FILE_NAME.findall(path.read_bytes())}
        for icon in self.icons.values():
            self.in_range("icon", "small", icon["id"])
            asked |= set(icon["files"].values())
        for model in self.own_models.values():
            self.in_range("model", "small", model["id"])
            self.model(f"stand-in of model {model['id']}", model["like"])
            asked.add(model["file"])
        for name in sorted(asked):
            if name.endswith(".dds"):
                self.picture("client", name)
            elif name not in self.files:
                self.fail("client", f"no file {name}")
        for name in sorted(self.files - {name.replace(".dds", ".png") for name in asked}):
            self.fail(name, "nothing uses it")

    def furniture(self):
        placed = {row["item_definition_id"]: row for row in self.fixtures}
        base = story.read(story.CONTENT / "housing_fixtures.json")["rows"]
        if len(base) + len(self.fixtures) > MOST_FIXTURES or len(placed) != len(self.fixtures):
            self.fail("housing_fixtures.json", "too many rows, or an item twice")
        names = {row["file"]: row["id"] for row in self.own_models.values()}
        if len(self.pieces) != len(story.read(self.pack / "server" / "items.json")["items"]):
            self.fail("items.json", "has a number twice")
        for number, item in self.pieces.items():
            where, row = f"item {number}", placed.pop(number, None)
            self.in_range(where, "small", number)
            self.say(where, item["name"], story.MAX_LABEL)
            self.say(where, item["description"], 160)
            if item["like"] not in self.table:
                self.fail(where, f"there is no item {item['like']} to be like")
            elif item["icon"] not in self.icons and item["icon"] != self.table[item["like"]][1][2]:
                self.fail(where, "its small picture is neither ours nor that of the item it is like")
            if not row:
                self.fail(where, "has no place in housing_fixtures.json, so it cannot be put down")
                continue
            if row["fixture_definition_id"] != number:
                self.fail(where, "its place in the house has another number")
            if row["model_id"] in self.own_models and names.get(item["model"]) != row["model_id"]:
                self.fail(where, "shows one model in the bag and another in the house")
            if (row["texture_alias"], row["tint_alias"], row["default_tint_id"]) != (item["texture"], item["tint"], item["icon_tint"]):
                self.fail(where, "drawing or dye differ between the bag and the house")
            if row["category"] not in self.categories:
                self.fail(where, f"the house has no category {row['category']}")
            if row["default_tint_id"] and row["default_tint_id"] not in self.dyes:
                self.fail(where, f"no piece of the game has dye {row['default_tint_id']}")
            if row["model_id"] not in self.own_models:
                if (item["model"], item["texture"], item["tint"]) not in self.looks:
                    self.fail(where, f"the game's {item['model']} has no look called {item['texture']} with {item['tint']}")
            else:
                body = (self.pack / "client" / item["model"]).read_bytes()
                if item["texture"].encode() + b"\0" not in body:
                    self.fail(where, f"its model has no look called {item['texture']}")
            self.model(where, row["model_id"])
        for lost in placed:
            self.fail(f"fixture {lost}", "has no item")

    def shop(self):
        shelf = [number for vendor in self.vendors for number in vendor["item_ids"]]
        prizes = {item["definition_id"] for quest in self.quests for reward in quest["rewards"] for item in reward["items"]}
        for number, item in self.pieces.items():
            where, good = f"item {number}", self.goods.get(number)
            if (good is not None) != (number in shelf) or good is None and number not in prizes:
                self.fail(where, "needs a price and a shelf, or a quest that gives it")
            if good and not good["sell_price_coins"] < good["purchase_price_coins"] == item["price"]:
                self.fail(where, "prices differ, or it sells for more than it costs")
            if number in prizes and good is None and not (item.get("no_sale") and item.get("no_trade")):
                self.fail(where, "is a prize, so it needs no_sale and no_trade")
        for quest in self.quests:
            if (coins := sum(reward["coins"] for reward in quest["rewards"])) > MOST_COINS:
                self.fail(f"quest {quest['id']}", f"gives {coins} coins, more than {MOST_COINS}")
        for vendor in self.vendors:
            if "vendor" not in self.npc_ids.get(vendor["npc_id"], {}).get("roles", []):
                self.fail(f"npc {vendor['npc_id']}", "sells, but is no shopkeeper")

    def room(self):
        """Pick-ups and people are where somebody is near and on the same ground; a pick-up has room and a warpstone of its own."""
        files = sorted((story.CONTENT / "npcs").glob("*.json")) + sorted((self.pack / "server" / "npcs").glob("*.json"))
        people = [row for path in files for row in story.read(path)["records"]
                  if row.get("position") and row.get("model_id") and row.get("placement") != "instance"]  # the rest never stand in the world
        # Rows at the origin are people whose place nobody knows.
        world = [row for row in people if row["npc_id"] in self.base_npcs and math.hypot(*row["position"]) > 10]
        stones = [row for row in story.read(story.CONTENT / "travel.json")["points"] if row["notification_type"] == STONE_KIND]
        spawns, used = self.nodes["spawns"], set()
        for where, place in [(f"pick-up {row['id']}", row["position"]) for row in spawns] + [(f"npc {row['npc_id']}", row["position"]) for row in self.npcs]:
            near = min(world, key=lambda row: math.dist(row["position"][::2], place[::2]))["position"]
            if (gap := math.dist(near[::2], place[::2])) > COMPANY or abs(near[1] - place[1]) > STEP:
                self.fail(where, f"stands {gap:.0f} m from the nearest person, and {place[1] - near[1]:+.0f} m up or down")
        for spawn in spawns:
            stone = min(stones, key=lambda row: math.dist(row["position"], spawn["position"]))
            if math.dist(stone["position"], spawn["position"]) > STONE_NEAR or stone["name"] in used:
                self.fail(f"pick-up {spawn['id']}", "is not close to a warpstone of its own, as the quest says")
            used.add(stone["name"])
            near = min(people, key=lambda row: math.dist(row["position"], spawn["position"]))
            if (gap := math.dist(near["position"], spawn["position"])) < ELBOW_ROOM:
                self.fail(f"pick-up {spawn['id']}", f"only {gap:.1f} m from npc {near['npc_id']}")

    def run(self):
        self.drawings()
        self.room()
        self.furniture()
        self.shop()
        errors = super().run()
        print(f"{len(self.pieces)} pieces for the home, {len(self.goods)} of them sold, {len(self.own_models)} models, {len(self.files)} files")
        return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("pack", type=Path, nargs="?", default=ROOT / "packs" / "plus-home-open-door")
    parser.add_argument("--client", type=Path)
    args = parser.parse_args()
    errors = HomeChecker(args.pack, args.client).run()
    for error in errors:
        print("WRONG", error)
    print(f"{len(errors)} problems" if errors else "OK")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
