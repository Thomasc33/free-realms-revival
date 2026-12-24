"""Checks a pack of foes and battles (packs/<name>), on top of what scripts/story_pack_check.py knows about its quests.

It adds: foes, camps, fights, the people who offer them, new items, and the numbers and texts all of these use.
The server itself checks the fight files and behaviours when it starts, so this only looks for what it accepts.
Exit code 1 when something is wrong.

Usage: python3 scripts/foes_pack_check.py packs/plus-foes-big-nap [--client DIR]
"""
import argparse
import sys
from pathlib import Path

import story_pack_check as story

CONTENT = story.CONTENT
story.RANGES = {"text": (7070000, 7079999), "small": (3515000, 3517999), "quest": (4105000, 4105999),
                "npc": (9790060000, 9790069999)}
story.MAX_ENEMY_LEVEL = 8  # (R) a quest may ask for the middle foes; it must then say the level
story.GOALS["complete_dungeon"] = {"encounter_id"}
MAX_SAY = 80  # (R) letters in a speech bubble or a notice that must be read during a fight
EMPTY = {"quest_nodes.json": {"node_types": [], "pools": [], "spawns": []}}

MOST_STEPS = 8  # steps of one behaviour rule (brain/program.rs)
NO_PICTURE = 189  # "Undefined Image Set" in the client's ImageSets.txt


def rows(path, key):
    return story.read(path).get(key, []) if path.exists() else []


def numbers(value):
    """Every whole number in a JSON value."""
    if isinstance(value, dict):
        value = value.values()
    if isinstance(value, (list, type({}.values()))):
        return {number for part in value for number in numbers(part)}
    return {value} if isinstance(value, int) and not isinstance(value, bool) else set()


def said(value):
    """Every text id in a `say`, at any depth."""
    if isinstance(value, list):
        return {text for part in value for text in said(part)}
    if not isinstance(value, dict):
        return set()
    here = value.get("say") or {}
    found = set(here.get("text_ids", [])) | ({here["text_id"]} if "text_id" in here else set())
    return found | {text for part in value.values() for text in said(part)}


class Checker(story.Checker):
    def __init__(self, pack, client):
        plain = story.read
        story.read = lambda path: EMPTY[Path(path).name] if not Path(path).exists() and Path(path).name in EMPTY else plain(path)
        server = pack / "server"
        super().__init__(pack, client)
        self.foes = rows(server / "enemies.json", "definitions")
        self.camps = rows(server / "field_camps.json", "camps")
        self.bodies = {row["spawn_guid"]: row for row in rows(server / "npc_spawns_extra.json", "records")["$append"]}
        self.fights = [plain(path) for path in sorted((server / "fights").glob("*.json"))]
        self.doors = rows(server / "entrances.json", "entrances")
        self.new_items = rows(server / "items.json", "items")
        self.presets = plain(server / "behaviours.json")["presets"]
        kinds = {foe["id"]: foe["actor_kind_id"] for foe in self.foes}
        for camp in self.camps:
            kind = kinds.get(camp["definition"])
            self.in_field[kind] = max(self.in_field.get(kind, 0), camp["level"])
            self.camp_places.setdefault(kind, []).extend(self.bodies[m]["position"] for m in camp["members"] if m in self.bodies)
        self.old_items = set(self.items)
        self.items |= {item["id"] for item in self.new_items}

    def foes_and_camps(self):
        shipped = story.read(CONTENT / "enemies.json")["definitions"]
        taken = {row["id"] for row in shipped} | {row["definition_id"] for row in shipped}
        for foe in self.foes:
            where = f"foe {foe['id']}"
            self.in_range(where, "small", foe["definition_id"])
            self.say(where, foe["name_string_id"], story.MAX_LABEL)
            self.model(where, foe["model_id"])
            if {foe["id"], foe["definition_id"]} & taken:
                self.fail(where, "is already in the world")
        base = {row["spawn_guid"] for row in story.read(CONTENT / "npc_spawns_extra.json")["records"]} | self.base_npcs.keys()
        bands, homes = set(), []
        for camp in self.camps:
            where = f"camp {camp['id']}"
            bands.add(0 if camp["level"] <= 5 else 1 if camp["level"] <= 9 else 2)
            homes += camp["members"]
            if camp["behaviour"] not in self.presets or camp["definition"] not in {foe["id"] for foe in self.foes}:
                self.fail(where, "names a foe or behaviour that is not in this pack")
            if camp.get("attacks_in_overworld", True):
                self.fail(where, "attacks people who walk by; in this world a fight starts with a click")
        for guid in self.bodies:
            self.in_range(f"body {guid}", "npc", guid)
            if guid in base:
                self.fail(f"body {guid}", "is already in the world")
        if sorted(homes) != sorted(self.bodies):
            self.fail("camps", "must use every body exactly once")
        if len(bands) != 3:
            self.fail("camps", "need foes for beginners (to 5), the middle (to 9) and the strong")

    def battles(self):
        shipped = [story.read(path) for path in (CONTENT / "fights").glob("*.json")]
        most = {key: max(fight["rewards"].get(key) or 0 for fight in shipped if fight["kind"] == "battle")
                for key in ("coins", "job_xp", "wheel_coins")}
        doors = {door["fight"]: door for door in self.doors}
        for fight in self.fights:
            where = f"fight {fight['id']}"
            self.in_range(where, "small", fight["id"])
            self.sources(where, fight)
            if fight["id"] in {other["id"] for other in shipped}:
                self.fail(where, "is already in the world")
            door = doors.get(fight["id"])
            if not door:
                self.fail(where, "nobody offers it")
            else:
                self.in_range(where, "small", door["encounter_id"])
                self.in_range(where, "npc", door["guid"])
                self.sources(where, door)
                self.model(where, door["model_id"])
                if door["at"] != fight["entry"]["starter"]["at"]:
                    self.fail(where, "the fight and its entrance name different places")
            for key, value in most.items():
                if (fight["rewards"].get(key) or 0) > value:
                    self.fail(where, f"pays {fight['rewards'][key]} {key}, more than any battle of the game ({value})")
            for name, kind in fight["kinds"].items():
                self.model(f"{where} {name}", kind["model_id"])
                for rule in kind.get("behaviour", {}).get("rules", []):
                    if not 1 <= len(rule["do"]) <= MOST_STEPS:
                        self.fail(f"{where} {name}", f"rule {rule['id']} has {len(rule['do'])} steps, the server takes 1 to {MOST_STEPS}")
            for prize in fight["rewards"]["wheel"]:
                if prize["item_id"] not in self.items:
                    self.fail(where, f"prize {prize['item_id']} does not exist")
                if prize["icon_id"] == NO_PICTURE:
                    self.fail(where, f"prize {prize['item_id']} has the client's \"OOPS\" picture")
            for goal in fight["objectives"]:
                self.say(where, goal["text_id"], story.MAX_GOAL)
            self.say(where, fight["title_id"], story.MAX_LABEL)
            self.say(where, fight["description_id"])
            if "<" in self.text.get(fight["description_id"], ""):
                self.fail(where, "the start card shows <b> and the like as letters")
        for quest in self.quests:
            for goal in quest["objectives"]:
                if goal["kind"] == "complete_dungeon" and goal["encounter_id"] not in doors:
                    self.fail(f"quest {quest['id']}", "asks for a battle nobody offers")

    def things(self):
        shipped = {row["item_definition_id"] for row in story.read(CONTENT / "housing_fixtures.json")["rows"]}
        places = rows(self.pack / "server" / "housing_fixtures.json", "rows")
        ours = {row["item_definition_id"] for row in (places["$append"] if places else [])}
        for item in self.new_items:
            where = f"item {item['id']}"
            self.in_range(where, "small", item["id"])
            if item["id"] in self.old_items or item.get("like") not in self.old_items:
                self.fail(where, "is already in the game, or starts from an item that is not")
            self.say(where, item["name"], story.MAX_LABEL)
            self.say(where, item["description"])
            if item.get("like") in shipped and item["id"] not in ours:
                self.fail(where, "is for a house, but has no row in housing_fixtures.json, so it cannot be put down")

    def other_texts(self):
        """What foes say must be short; every other text these files name must exist."""
        low, high = story.RANGES["text"]
        for path in sorted((self.pack / "server").rglob("*.json")):
            value = story.read(path)
            for text in said(value):
                self.say(path.name, text, MAX_SAY)
            for number in numbers(value):
                if low <= number <= high:
                    self.say(path.name, number)

    def run(self):
        self.foes_and_camps()
        self.battles()
        self.things()
        self.other_texts()
        print(f"{len(self.foes)} foes, {len(self.bodies)} of them out in the world, {len(self.fights)} battles, {len(self.new_items)} items")
        return super().run()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("pack", type=Path)
    parser.add_argument("--client", type=Path)
    args = parser.parse_args()
    errors = Checker(args.pack, args.client).run()
    for error in errors:
        print("WRONG", error)
    print(f"{len(errors)} problems" if errors else "OK")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
