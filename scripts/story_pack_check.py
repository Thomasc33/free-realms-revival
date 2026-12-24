"""Checks a story pack (packs/<name>) against the world's own content, without a server or a client.

It reads the pack's quests, NPCs, pick-ups, job list and text, lays them over data/content, and reports:
missing NPCs, items, enemies, minigames, pick-ups and texts; ids used twice or outside the pack's ranges; quests nobody
can reach; talks that cannot end; texts nothing uses. With --client it also checks models and text-id clashes against a
client folder (read only). Exit code 1 when something is wrong.

Usage: python3 scripts/story_pack_check.py packs/plus-story-littlest-seed [--client DIR]
"""
import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from content_check import jenkins_lookup2  # noqa: E402

TOOLS = Path(__file__).resolve().parents[1] / "prototype" / "osfr-tools" / "data"
CONTENT = TOOLS / "content"
RANGES = {"text": (7300000, 7499999), "small": (3512000, 3514999), "quest": (4110000, 4119999),
          "npc": (9790100000, 9790199999)}
MAX_TOTAL_BYTES = 32 << 20  # quest_engine.rs: quests, NPCs and jobs.json together
MAX_LINES, MAX_CHOICES, MAX_DEPTH = 16, 5, 2  # quest_dialogue.rs
MAX_LABEL, MAX_BODY = 60, 540  # (R) labels stay on a button; the longest original quest text has 534 letters
QUEST_FIELDS = {
    "id", "title_string_id", "giver_npc_id", "prerequisite_quest_ids", "prerequisite_any_quest_ids",
    "excludes_quest_ids", "min_level", "job", "members_only", "enabled", "live_event", "repeatable", "repeat_hours",
    "prerequisite_completions", "acceptance", "intro_text_string_id", "description_string_id", "end_text_string_id",
    "objectives", "rewards", "source"}
# Goal kind -> fields it needs. Only kinds a story pack uses so far; visit_zone is left out because nothing raises it.
GOALS = {
    "talk_to_npc": {"npc_id"}, "visit_position": {"zone_id", "position", "radius"},
    "emote_at": {"phrase_id", "zone_id", "position", "radius"}, "collect_node": {"node_type", "quantity"},
    "defeat": {"kinds", "count"}, "finish_minigame": {"minigame_id", "count"}, "deliver_item": {"npc_id", "item_id", "quantity"},
}


def read(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def records(folder):
    return [row for path in sorted(folder.glob("*.json")) for row in read(path)["records"]]


class Checker:
    def __init__(self, pack, client):
        self.pack, self.client, self.errors, self.used = pack, client, [], set()
        self.text = {int(k): v for k, v in read(pack / "text" / "en_us.json").items()}
        self.quests, self.npcs = records(pack / "server" / "quests"), records(pack / "server" / "npcs")
        self.nodes = read(pack / "server" / "quest_nodes.json")
        self.base_quests = {q["id"]: q for q in records(CONTENT / "quests")}
        self.base_npcs = {n["npc_id"]: n for n in records(CONTENT / "npcs")}
        self.base_nodes = read(CONTENT / "quest_nodes.json")
        self.items = {row[0] for row in read(TOOLS / "release" / "item-table.json")["rows"]}
        enemies = read(CONTENT / "enemies.json")
        self.enemies = {row["id"]: row["actor_kind_id"] for value in enemies.values() if isinstance(value, list)
                        for row in value if isinstance(row, dict) and "actor_kind_id" in row}
        self.in_field = {self.enemies.get(camp["definition"]) for camp in read(CONTENT / "field_camps.json")["camps"]}
        self.minigames = {goal["minigame_id"] for quest in self.base_quests.values() if quest.get("enabled", True)
                          for goal in quest["objectives"] if goal["kind"] == "finish_minigame"}
        self.npc_ids = {**self.base_npcs, **{n["npc_id"]: n for n in self.npcs}}
        self.client_keys, self.models = self.read_client() if client else (None, None)

    def read_client(self):
        keys = set()
        with (self.client / "locale" / "en_us_data.dat").open(encoding="utf-8-sig", errors="replace") as lines:
            for line in lines:
                head = line.split("\t", 1)[0]
                if head.isdigit():
                    keys.add(int(head))
        models = {int(line.split("^", 1)[0]) for line in
                  (self.client / "Resources" / "Models.txt").read_text(errors="replace").splitlines()
                  if line[:1].isdigit()}
        return keys, models

    def fail(self, where, what):
        self.errors.append(f"{where}: {what}")

    def in_range(self, where, kind, value):
        low, high = RANGES[kind]
        if not low <= value <= high:
            self.fail(where, f"{value} is outside the {kind} range {low} to {high}")

    def say(self, where, text_id, most=MAX_BODY):
        """A text this pack shows: it must exist here, or in the client."""
        self.used.add(text_id)
        if text_id in self.text:
            if len(self.text[text_id]) > most:
                self.fail(where, f"text {text_id} has {len(self.text[text_id])} letters, more than {most}")
        elif self.client_keys is None or jenkins_lookup2(f"Global.Text.{text_id}") not in self.client_keys:
            self.fail(where, f"text {text_id} does not exist")

    def sources(self, where, row):
        tags = row.get("source") or []
        if not tags or any(tag["kind"] != "reconstructed" or not tag["evidence"].startswith("(R)") for tag in tags):
            self.fail(where, "needs a source marked (R)")

    def lines(self, where, lines, depth=0):
        """Counts the lines; every question needs an answer that goes on."""
        if depth > MAX_DEPTH:
            self.fail(where, "answers are nested too deep")
        total = len(lines)
        for line in lines:
            self.say(where, line["text_id"])
            choices = line.get("choices", [])
            if "response_text_id" in line:
                self.say(where, line["response_text_id"], MAX_LABEL)
            if choices and all(choice.get("retry") for choice in choices):
                self.fail(where, "no answer leads on")
            if len(choices) > MAX_CHOICES:
                self.fail(where, "too many answers")
            for choice in choices:
                self.say(where, choice["response_text_id"], MAX_LABEL)
                total += self.lines(where, choice.get("then", []), depth + 1)
        return total

    def goal(self, where, goal, node_types):
        kind = goal["kind"]
        if kind not in GOALS:
            return self.fail(where, f"goal kind {kind} is not one this check knows to work")
        if missing := GOALS[kind] - goal.keys():
            self.fail(where, f"{kind} lacks {sorted(missing)}")
            return None
        self.sources(where, goal)
        self.say(where, goal["text_string_id"], 100)
        if "npc_id" in goal:
            npc = self.npc_ids.get(goal["npc_id"])
            if not npc or not npc.get("model_id") or not npc.get("position") or npc.get("placement") == "instance":
                self.fail(where, f"NPC {goal['npc_id']} does not stand in the world")
            elif npc.get("live_event"):
                self.fail(where, f"NPC {goal['npc_id']} is there only during an event")
        if "item_id" in goal and goal["item_id"] not in self.items:
            self.fail(where, f"item {goal['item_id']} does not exist")
        if "position" in goal and (goal["zone_id"] != 0 or len(goal["position"]) != 3 or not 0 < goal["radius"] <= 50):
            self.fail(where, "place is not a point in the open world with a sensible radius")
        if kind == "talk_to_npc":
            if self.lines(where, goal.get("lines", [])) > MAX_LINES:
                self.fail(where, "conversation is too long")
        if kind == "collect_node" and node_types.get(goal["node_type"], 0) < goal["quantity"]:
            self.fail(where, f"{goal['node_type']}: {node_types.get(goal['node_type'], 0)} places for {goal['quantity']}")
        if kind == "defeat" and not self.in_field & set(goal["kinds"]):
            self.fail(where, "none of these enemies stands in the open world")
        if kind == "finish_minigame" and goal["minigame_id"] not in self.minigames:
            self.fail(where, f"minigame {goal['minigame_id']} is in no quest that works today")
        return None

    def check_nodes(self):
        base = self.base_nodes
        taken = {row["key"] for part in ("node_types", "pools") for row in base[part]}
        ids = {row["id"] for row in base["spawns"]}
        types, pools, places = {}, {}, {}
        for row in self.nodes["node_types"]:
            types[row["key"]] = row
            self.say(row["key"], row["name_id"], MAX_LABEL)
            self.model(row["key"], row["model_id"])
            if row["key"] in taken:
                self.fail(row["key"], "is already in the world")
        for row in self.nodes["pools"]:
            pools[row["key"]] = row
            if row["node_type"] not in types:
                self.fail(row["key"], "has no pick-up type")
        for row in self.nodes["spawns"]:
            self.in_range(f"spawn {row['id']}", "small", row["id"])
            if row["id"] in ids:
                self.fail(f"spawn {row['id']}", "id used twice")
            ids.add(row["id"])
            if row["pool_key"] not in pools:
                self.fail(f"spawn {row['id']}", "has no pool")
                continue
            key = pools[row["pool_key"]]["node_type"]
            places[key] = min(places.get(key, 0) + 1, pools[row["pool_key"]]["max_active_nodes"])
        return places

    def model(self, where, model):
        if self.models is not None and model not in self.models:
            self.fail(where, f"model {model} is not in the client")

    def reach(self):
        """Quests a new player can get to, by following prerequisites; and the ones nothing follows."""
        quests, done = {q["id"]: q for q in self.quests}, set()
        while more := {i for i, q in quests.items() if i not in done and all(
                p in done or (p not in quests and self.base_quests.get(p, {}).get("enabled"))
                for p in q["prerequisite_quest_ids"])}:
            done |= more
        for lost in sorted(quests.keys() - done):
            self.fail(f"quest {lost}", "nobody can reach it")
        followed = {p for q in self.quests for p in q["prerequisite_quest_ids"]}
        return sorted(quests.keys() - followed)

    def run(self):
        places, seen = self.check_nodes(), set(self.base_quests)
        for npc in self.npcs:
            where = f"npc {npc['npc_id']}"
            self.in_range(where, "npc", npc["npc_id"])
            self.sources(where, npc)
            self.model(where, npc["model_id"])
            if npc["npc_id"] in self.base_npcs:
                self.fail(where, "is already in the world")
            self.say(where, npc["name_string_id"], MAX_LABEL)
            self.say(where, npc["greeting_string_id"])
            if self.text.get(npc["name_string_id"]) != npc["name"]:
                self.fail(where, "name and name text differ")
            given = {q["id"] for q in self.quests if q["giver_npc_id"] == npc["npc_id"]}
            if set(npc["quest_ids_given"]) != given:
                self.fail(where, "quest_ids_given and the quests' givers disagree")
        for quest in self.quests:
            where = f"quest {quest['id']}"
            self.in_range(where, "quest", quest["id"])
            if quest["id"] in seen:
                self.fail(where, "id used twice")
            seen.add(quest["id"])
            if odd := quest.keys() - QUEST_FIELDS:
                self.fail(where, f"unknown fields {sorted(odd)}")
            if not quest.get("enabled") or not quest["objectives"]:
                self.fail(where, "is off or has no goals")
            if quest["giver_npc_id"] not in self.npc_ids:
                self.fail(where, "giver does not exist")
            self.sources(where, quest)
            self.say(where, quest["title_string_id"], MAX_LABEL)
            for field in ("description_string_id", "intro_text_string_id", "end_text_string_id"):
                self.say(where, quest[field])
            if [g["id"] for g in quest["objectives"]] != list(range(1, len(quest["objectives"]) + 1)):
                self.fail(where, "goals are not numbered 1, 2, 3")
            for goal in quest["objectives"]:
                self.goal(f"{where} goal {goal['id']}", goal, places)
            if quest["objectives"] and quest["objectives"][-1]["kind"] != "talk_to_npc":
                self.fail(where, "must end with a talk, or the player is not told where to go")
            for reward in quest["rewards"]:
                self.sources(where, reward)
                for item in reward["items"]:
                    self.sources(where, item)
                    if item["definition_id"] not in self.items or item["count"] < 1:
                        self.fail(where, f"reward item {item['definition_id']} does not exist")
        listed = read(self.pack / "server" / "jobs.json")["records"][0]["quest_ids"]["$append"]
        if sorted(listed) != sorted(q["id"] for q in self.quests):
            self.fail("jobs.json", "must list every quest of the pack, or the server does not start")
        ends = self.reach()
        for text_id in sorted(self.text):
            self.in_range(f"text {text_id}", "text", text_id)
            if text_id not in self.used:
                self.fail(f"text {text_id}", "is never shown")
            if self.client_keys and jenkins_lookup2(f"Global.Text.{text_id}") in self.client_keys:
                self.fail(f"text {text_id}", "its key is taken by a text of the client")
        files = [*(CONTENT / "quests").glob("*.json"), *(CONTENT / "npcs").glob("*.json"), CONTENT / "jobs.json",
                 *(self.pack / "server" / "quests").glob("*.json"), *(self.pack / "server" / "npcs").glob("*.json")]
        size = sum(path.stat().st_size for path in files)
        if size > MAX_TOTAL_BYTES:
            self.fail("size", "quests, NPCs and jobs together are over 32 MB")
        print(f"{len(self.quests)} quests, {len(self.npcs)} NPCs, {len(self.nodes['spawns'])} pick-ups, {len(self.text)} texts")
        print(f"quests nothing follows yet (ends of a chapter or side quests): {ends}")
        print(f"room left for all packs together: {MAX_TOTAL_BYTES - size:,} bytes")
        print("models and text keys checked against the client" if self.client else "no --client: models and text keys not checked")
        return self.errors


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
