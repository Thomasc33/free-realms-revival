"""Checks a story pack (packs/<name>) against the world's own content, without a server or a client.

It reads the pack's quests, NPCs, pick-ups, job list and text, lays them over data/content, and reports:
missing NPCs, items, enemies, minigames, pick-ups and texts; ids used twice or outside the pack's ranges; quests nobody
can reach; people who are away when a quest needs them, or in two places at once; offers a declined quest would hide; goals
that do not say how (the emote's command, the game's name in the Games window, the kind of pet a trick asks for); what mod format 2 refuses; talks that cannot end; texts nothing uses; texts too long for the window or too hard to read; and anything a
level 1 player alone cannot do: levels, jobs, strong enemies, long walks. It lists the STAND-IN rows. With --client it also checks models and text-id clashes against a
client folder (read only). Exit code 1 when something is wrong.

Usage: python3 scripts/story_pack_check.py packs/plus-story-littlest-seed [--client DIR]
"""
import argparse
import json
import math
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from content_check import jenkins_lookup2  # noqa: E402

TOOLS = Path(__file__).resolve().parents[1] / "prototype" / "osfr-tools" / "data"
CONTENT = TOOLS / "content"
RANGES = {"text": (7300000, 7499999), "small": (3512000, 3514999), "quest": (4110000, 4119999),
          "npc": (9790100000, 9790199999)}
# Mod format 2 (prototype/osfr-tools/src/mods.rs and mods/basics.rs hold a pack to the same numbers).
MAX_STORY_BYTES = 4 << 20  # quests, NPCs and jobs.json of one pack, apart from the world's own
MAX_TEXTS, MAX_LETTERS, MAX_TEXT_BYTES = 5000, 1000, 1 << 20
TAKEN_TEXT = {7009498, 7063109, 7081077, 7164032, 7204182, 7238629, 7257356, 7285976, 7360431, 7389062, 7398415, 7430430,
              7533989, 7552530, 7617981, 7649613, 7681115, 7791623, 7810730}
TAG = re.compile(r'</?[biu]>|<br>|<font color="#[0-9a-fA-F]{6}">|</font>')
ODD = re.compile("[\x00-\x1f\x7f-\x9f\u2028-\u202e\u2066-\u2069\ufffe-\U0010ffff]")
GATES = ({"after_completed"}, {"until_completed"}, {"after_completed", "until_completed"}, {"quest", "objectives"})
MAX_LINES, MAX_CHOICES, MAX_DEPTH = 16, 5, 2  # quest_dialogue.rs
# The longest texts the shipped quests and trainers show: an answer has 26 letters, a line 420, an introduction 534.
MAX_ANSWER, MAX_LINE, MAX_BODY, MAX_LABEL, MAX_GOAL = 26, 420, 534, 49, 60
MAX_SENTENCE = 25  # (R) words; for readers of ten years
MAX_ENEMY_LEVEL = 5  # (R) a level 1 Brawler has 500 health and needs about three blows
MAX_LEG = 2600  # (R) metres in a straight line from one step to the next; five and a half minutes on foot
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
    "use_item": {"item_id", "count"}, "perform_pet_trick": {"trick_id", "count"},
}
UNPROVEN = {"perform_pet_trick"}  # a quest with one of these must be skippable
# What a player may not want, or not be able, to do; a giver offers only the first open quest, so these stand last.
EFFORT = {"finish_minigame": 1, "use_item": 1, "defeat": 2, "perform_pet_trick": 3}
EMOTES = TOOLS.parent / "src" / "restoration" / "piece_093.rs"
# Where a named place is, as (x, z): +x is north and +z is east, by the client's own directions. A mine and a field are camps or people there.
MAP = {"Sanctuary": (-1283, 375), "Queensfields": (-1495, 395), "Wildwood": (-2254, 583), "Wugachug": (54, -418), "Seaside": (-520, -1165),
       "Snowhill": (58, 364), "Blackspore": (-2099, 1071), "old mine": (-2590, 1005), "soccer field": (-146, 259)}
WINDS = ("north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west")


def read(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def records(folder):
    return [row for path in sorted(folder.glob("*.json")) for row in read(path)["records"]]


class Checker:
    def __init__(self, pack, client, show=False):
        self.show = show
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
        self.in_field, self.camp_places = {}, {}
        bodies = {row["spawn_guid"]: row["position"] for value in read(CONTENT / "npc_spawns_extra.json").values()
                  if isinstance(value, list) for row in value if isinstance(row, dict) and "spawn_guid" in row}
        for camp in read(CONTENT / "field_camps.json")["camps"]:
            kind = self.enemies.get(camp["definition"])
            self.in_field[kind] = max(self.in_field.get(kind, 0), camp["level"])
            self.camp_places.setdefault(kind, []).extend(bodies[m] for m in camp.get("members", []) if m in bodies)
        self.minigames = self.open_games()
        self.tricks = [(model["adr"].split("_")[0], {trick["id"] for trick in model.get("tricks", [])})
                       for model in read(CONTENT / "pets.json")["models"]]
        self.emotes = re.findall(r'\("([a-z]+)", (\d+)\)', EMOTES.read_text(encoding="utf-8").split("EMOTE_COMMANDS", 1)[1].split("];", 1)[0])
        self.rows, self.names = self.games_window(), {}
        self.races = {row["game_id"] for row in read(CONTENT / "kart_rows.json")["rows"]}
        self.stand_ins, self.legs = [], []
        self.npc_ids = {**self.base_npcs, **{n["npc_id"]: n for n in self.npcs}}
        self.client_keys, self.models = self.read_client() if client else (None, None)

    @staticmethod
    def open_games():
        """Minigames anybody may start alone without a job (gameplay/portal_games.rs): not mail, farms, ore or recipes."""
        found = {20, 21}  # chess and checkers
        for name, part in (("kart_rows", "rows"), ("derby_rows", "rows"), ("music_game", "games"), ("soccer", "games"),
                           ("tower_defense", "games"), ("fishing_spots", "spots")):
            content = read(CONTENT / f"{name}.json")
            for row in content.get(part) or content.get("games") or []:
                found.update(row[k] for k in ("game_id", "id") if isinstance(row.get(k), int))
        found.add(read(CONTENT / "artifact_hunt.json")["game_id"])
        return found

    @staticmethod
    def games_window():
        """Minigame -> name texts of the Games window rows that start it and count for it, as the server joins them."""
        listed = [row for row in read(CONTENT / "activity_catalogue.json")["rows"] if row["category"] not in (10, 99)]
        found = {}
        for row in listed:
            if row["category"] != 22:
                found.setdefault(row["content_id"], set()).add(row["name_id"])
        for game in read(CONTENT / "soccer.json")["games"]:  # joined by name
            found[game["id"]] = {row["name_id"] for row in listed if row["category"] == 22 and row["name_id"] == game["name_id"]}
        tracks = {row["game_id"]: row.get("track") for row in read(CONTENT / "kart_rows.json")["rows"]}
        for game, track in tracks.items():  # an open quest's race stands in for the speedway's own row
            if game not in found and track:
                found[game] = {name for other, names in list(found.items()) if tracks.get(other) == track for name in names}
        return found

    def read_client(self):
        keys, wanted = set(), {jenkins_lookup2(f"Global.Text.{name}"): name for names in self.rows.values() for name in names}
        with (self.client / "locale" / "en_us_data.dat").open(encoding="utf-8-sig", errors="replace") as lines:
            for line in lines:
                head = line.split("\t", 1)[0]
                if head.isdigit():
                    keys.add(int(head))
                    if int(head) in wanted:
                        self.names[wanted[int(head)]] = line.rstrip("\r\n").rsplit("\t", 1)[-1]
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
            for sentence in re.split(r"[.!?]+['\")]*\s|\(", self.text[text_id]):
                if len(sentence.split()) > MAX_SENTENCE:
                    self.fail(where, f"text {text_id} has a sentence of {len(sentence.split())} words: {sentence[:50]}")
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
            self.say(where, line["text_id"], MAX_LINE)
            choices = line.get("choices", [])
            if "response_text_id" in line:
                self.say(where, line["response_text_id"], MAX_ANSWER)
            if choices and all(choice.get("retry") for choice in choices):
                self.fail(where, "no answer leads on")
            if len(choices) > MAX_CHOICES:
                self.fail(where, "too many answers")
            for choice in choices:
                self.say(where, choice["response_text_id"], MAX_ANSWER)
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
        self.say(where, goal["text_string_id"], MAX_GOAL)
        self.stand_ins += [f"{where}: {tag['evidence'].split('STAND-IN ')[1]}" for tag in goal["source"] if "STAND-IN" in tag["evidence"]]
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
        if kind == "defeat":
            levels = [self.in_field[enemy] for enemy in goal["kinds"] if enemy in self.in_field]
            if not levels:
                self.fail(where, "none of these enemies stands in the open world")
            elif max(levels) > MAX_ENEMY_LEVEL:
                self.fail(where, f"enemies of level {max(levels)} are too strong for a new player")
        self.says_how(where, goal, kind)
        if kind == "finish_minigame" and goal["minigame_id"] not in self.minigames:
            self.fail(where, f"minigame {goal['minigame_id']} does not exist, or needs a job a new player lacks")
        return None

    def says_how(self, where, goal, kind):
        text = self.text.get(goal["text_string_id"], "")
        if kind == "emote_at" and not any(re.search(rf"/{name}\b", text) for name, phrase in self.emotes if int(phrase) == goal["phrase_id"]):
            self.fail(where, "does not say which command does the emote")
        if kind == "finish_minigame":
            names = self.rows.get(goal["minigame_id"], set())
            if not names:
                self.fail(where, f"no row of the Games window starts minigame {goal['minigame_id']}")
            if "(Games" not in text:
                self.fail(where, "does not say that the game starts in the Games window")
            if self.names:
                words = {name: set(re.findall(r"\w+", self.names.get(name, "?").lower())) for name in names}
                if names and not any(need <= set(re.findall(r"\w+", text.lower())) for need in words.values()):
                    self.fail(where, f"does not name the Games window row: {sorted(self.names.get(n, '?') for n in names)}")
                twins = {other for other, rows in self.rows.items() if other != goal["minigame_id"] and rows - names
                         and {self.names.get(r) for r in rows} & {self.names.get(n) for n in names}}
                same = {other for other, rows in self.rows.items() if other != goal["minigame_id"] and other not in self.races and rows & names}
                if twins | same:
                    self.fail(where, f"another row of the Games window has the same name and does not count: {sorted(twins | same)}")
        if kind == "perform_pet_trick":
            can = {species for species, tricks in self.tricks if goal["trick_id"] in tricks}
            if not can:
                self.fail(where, f"trick {goal['trick_id']} does not exist")
            elif can != {species for species, tricks in self.tricks if tricks} and not all(re.search(rf"\b{species}\b", text) for species in can):
                self.fail(where, f"only some pets have this trick, and the goal does not say so: {sorted(can)}")

    def compass(self, where, text_id, giver):
        """A direction in a text must fit the map: 'south of X' is seen from X, any other from the place named first or from the giver."""
        for sentence in re.split(r"(?<=[.!?])\s", self.text.get(text_id, "")):
            for word in re.findall(rf"\b({'|'.join(sorted(WINDS, key=len, reverse=True))})\b", sentence.lower()):
                named = [name for name in MAP if name in sentence]
                start = next((name for name in named if f"{word} of {name}" in sentence), None)
                target = next((name for name in named if name != start), None)
                if not target:
                    self.fail(where, f"says {word}, but names no place that is on the checker's map: {sentence[:70]!r}")
                    continue
                here = MAP[start] if start else giver
                north, east = MAP[target][0] - here[0], MAP[target][1] - here[1]
                off = abs((math.degrees(math.atan2(east, north)) - 45 * WINDS.index(word) + 180) % 360 - 180)
                if off > 30:
                    real = WINDS[round(math.degrees(math.atan2(east, north)) / 45) % 8]
                    self.fail(where, f"says {word}, but {target} is {real}")

    def together(self, first, second, done_before):
        """Whether two people with these gates can stand in the world at the same time."""
        for one, other in ((first, second), (second, first)):
            end, start = one.get("until_completed"), other.get("after_completed", other.get("quest"))
            if end and start and (start == end or end in done_before(start)):
                return False
            if "quest" in one and other.get("after_completed") and (
                    other["after_completed"] == one["quest"] or one["quest"] in done_before(other["after_completed"])):
                return False
        return True

    def two_places(self, done_before):
        """One person seen twice needs a line that says so; the row names it."""
        for n, first in enumerate(self.npcs):
            for second in self.npcs[n + 1:]:
                if first["name"] != second["name"] or not self.together(first.get("quest_gate", {}), second.get("quest_gate", {}), done_before):
                    continue
                told = [int(i) for row in (first, second) for i in re.findall(r"TWO PLACES: text (\d+)", row["position_reason"])]
                if not any(text_id in self.used and re.search(r"\b(too|as well)\b", self.text.get(text_id, "")) for text_id in told):
                    self.fail(f"npc {first['npc_id']}", f"{first['name']} is also npc {second['npc_id']} at the same time, and no text says so")

    def offers(self):
        """A declined quest is offered for ever, and hides everything behind it at the same giver."""
        quests = {q["id"]: q for q in self.quests}
        needed = {need for q in self.quests for need in q["prerequisite_quest_ids"]}  # something waits for these
        for npc in self.npcs:
            ranks = [(False, 0) if i in needed else (True, max(EFFORT.get(g["kind"], 0) for g in quests[i]["objectives"]))
                     for i in npc["quest_ids_given"] if i in quests and quests[i]["objectives"]]
            if ranks != sorted(ranks):
                self.fail(f"npc {npc['npc_id']}", f"a quest a player may decline hides an easier one or the story: {npc['quest_ids_given']}")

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

    def format(self):
        """What the server and the launcher ask of a format 2 pack."""
        pack, manifest = self.pack, read(self.pack / "mod.json")
        if manifest["format"] != 2 or manifest["id"] != pack.name:
            self.fail("mod.json", "needs format 2, and the folder's name as its id")
        story = [pack / "server" / "jobs.json"]
        for part in ("quests", "npcs"):
            found = sorted((pack / "server" / part).glob("*.json"))
            story += found
            if [path.name for path in found] != [f"{pack.name}.json"]:
                self.fail(part, f"must be one file called {pack.name}.json, so that it never meets another pack's")
        self.size = sum(path.stat().st_size for path in story)
        if self.size > MAX_STORY_BYTES:
            self.fail("size", "quests, NPCs and jobs.json are over 4 MB")
        if len(self.text) > MAX_TEXTS or (pack / "text" / "en_us.json").stat().st_size > MAX_TEXT_BYTES:
            self.fail("text", "is too much for one pack")
        for text_id, text in self.text.items():
            where = f"text {text_id}"
            if text_id in TAKEN_TEXT:
                self.fail(where, "the game already uses this number")
            if not text.strip() or len(text) > MAX_LETTERS:
                self.fail(where, f"is empty, or longer than {MAX_LETTERS} letters")
            if ODD.search(text):
                self.fail(where, "has a line break or a sign the game cannot show")
            if re.search("[<>]", TAG.sub("", text)):
                self.fail(where, "uses a tag the format does not allow")
            if re.search(r"%[%A-Za-z0-9]", text):
                self.fail(where, "has a % before a letter, a digit or another %")
            if "://" in text or "www." in text.lower():
                self.fail(where, "has a web address")

    def gates(self):
        """Everybody a quest needs must be there whenever a player can be doing it, however late."""
        quests, before = {q["id"]: q for q in self.quests}, {}

        def done_before(quest_id):  # every quest that is surely finished before this one can start
            if quest_id not in before:
                before[quest_id] = set()  # also ends a circle, which `reach` reports
                for need in quests[quest_id]["prerequisite_quest_ids"] if quest_id in quests else []:
                    before[quest_id] |= {need} | done_before(need)
            return before[quest_id]

        gates = {n["npc_id"]: n["quest_gate"] for n in self.npcs if "quest_gate" in n}
        for npc, gate in list(gates.items()):
            named = {gate[k] for k in ("after_completed", "until_completed", "quest") if k in gate}
            goals = {goal["id"] for goal in quests.get(gate.get("quest"), {}).get("objectives", [])}
            if set(gate) not in GATES or not named <= quests.keys() or not set(gate.get("objectives", [])) <= goals:
                self.fail(f"npc {npc}", "has a quest_gate the format does not know, or one for a quest or goal that is not here")
                del gates[npc]
        for quest in self.quests:
            needs = [(quest["giver_npc_id"], None)] + [(g["npc_id"], g["id"]) for g in quest["objectives"] if "npc_id" in g]
            for npc, goal in needs:
                gate = gates.get(npc, {})
                if "quest" in gate and (gate["quest"] != quest["id"] or goal not in gate["objectives"]):
                    self.fail(f"quest {quest['id']}", f"npc {npc} is not there for it")
                if "after_completed" in gate and gate["after_completed"] not in done_before(quest["id"]):
                    self.fail(f"quest {quest['id']}", f"npc {npc} may not have come yet")
                if "until_completed" in gate and (quest.get("repeatable") or quest["id"] not in done_before(gate["until_completed"])):
                    self.fail(f"quest {quest['id']}", f"npc {npc} may already have left")
        self.two_places(done_before)
        self.next_offer(done_before)
        return len(gates)

    def next_offer(self, done_before):
        """After the reward the server opens the next quest of the giver, wherever the player stands by then."""
        for quest in self.quests:
            last = quest["objectives"][-1].get("npc_id") if quest["objectives"] else None
            for other in self.quests if last != quest["giver_npc_id"] else []:
                if other["giver_npc_id"] != quest["giver_npc_id"] or other is quest or other["id"] in done_before(quest["id"]):
                    continue
                if not any(quest["id"] in done_before(need) for need in done_before(other["id"])):
                    self.fail(f"quest {quest['id']}", f"ends at npc {last}, but quest {other['id']} of its absent giver may open there")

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

    def places(self, quest):
        """Where the player has to be for each step of a quest, the giver first."""
        spots = [self.npc_ids[quest["giver_npc_id"]].get("position")] if quest["giver_npc_id"] in self.npc_ids else []
        pools = {row["key"]: row["node_type"] for row in self.nodes["pools"]}
        for goal in quest["objectives"]:
            if "npc_id" in goal:
                spots.append(self.npc_ids.get(goal["npc_id"], {}).get("position"))
            elif "position" in goal:
                spots.append(goal["position"])
            elif goal["kind"] == "collect_node":
                spots += [s["position"] for s in self.nodes["spawns"] if pools.get(s["pool_key"]) == goal["node_type"]][:1]
            elif goal["kind"] == "defeat":
                spots += [place for kind in goal["kinds"] for place in self.camp_places.get(kind, [])][:1]
        return [spot for spot in spots if spot]

    def new_player(self):
        """What a level 1 player alone could not do, or would not know how to go on from."""
        quests = {q["id"]: q for q in self.quests}
        for quest in self.quests:
            where = f"quest {quest['id']}"
            if spots := [(spot[0], spot[2]) for spot in self.places(quest)]:
                self.compass(where, quest["intro_text_string_id"], spots[0])
                self.compass(where, quest["end_text_string_id"], spots[-1])
                for goal in quest["objectives"]:
                    self.compass(where, goal["text_string_id"], spots[0])
                    here = self.npc_ids.get(goal.get("npc_id"), {}).get("position")
                    for text_id in re.findall(r'"text_id": (\d+)', json.dumps(goal.get("lines", []))):
                        self.compass(where, int(text_id), (here[0], here[2]) if here else spots[0])
            if quest.get("job") or quest.get("members_only") or quest.get("min_level", 1) > 1 or quest.get("live_event"):
                self.fail(where, "is closed to a new player")
            if quest.get("repeatable", False) != ("repeat_hours" in quest):
                self.fail(where, "repeatable and repeat_hours go together")
            for item in quest.get("acceptance", {}).get("items", []):
                self.sources(where, item)
                if item["definition_id"] not in self.items:
                    self.fail(where, f"item {item['definition_id']} does not exist")
            waited_for = any(quest["id"] in q["prerequisite_quest_ids"] for q in self.quests)
            for need in quest["prerequisite_quest_ids"]:
                before = quests.get(need)
                if not before or not before["objectives"]:
                    continue
                if any(goal["kind"] in UNPROVEN for goal in before["objectives"]):
                    self.fail(where, f"waits for quest {need}, which must stay skippable")
                name = self.npc_ids.get(quest["giver_npc_id"], {}).get("name", "?")
                last, end = before["objectives"][-1].get("npc_id"), self.text.get(before["end_text_string_id"], "")
                if waited_for and quest["id"] == need + 1 and last != quest["giver_npc_id"] and not any(
                        word in end for word in name.split() if word not in ("Mister", "Nana")):
                    self.fail(where, f"quest {need} does not say that {name} is next")
                if quest["id"] == need + 1 and last in self.npc_ids:
                    self.leg(where, self.npc_ids[last]["position"], self.npc_ids[quest["giver_npc_id"]]["position"])
            spots = self.places(quest)
            for start, stop in zip(spots, spots[1:]):
                self.leg(where, start, stop)

    def leg(self, where, start, stop):
        metres = round(math.dist(start[::2], stop[::2]))
        self.legs.append((metres, where))
        if metres > MAX_LEG:
            self.fail(where, f"{metres} metres from one step to the next")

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
        self.format()
        gated = self.gates()
        self.offers()
        self.new_player()
        self.stand_ins += [f"spawn {row['id']}: {row['source_tags']['position'].split('STAND-IN ')[1]}"
                           for row in self.nodes["spawns"] if "STAND-IN" in row["source_tags"]["position"]]
        for text_id in sorted(self.text):
            self.in_range(f"text {text_id}", "text", text_id)
            if text_id not in self.used:
                self.fail(f"text {text_id}", "is never shown")
            if self.client_keys and jenkins_lookup2(f"Global.Text.{text_id}") in self.client_keys:
                self.fail(f"text {text_id}", "its key is taken by a text of the client")
        print(f"{len(self.quests)} quests, {len(self.npcs)} NPCs ({gated} come or go with the story), {len(self.nodes['spawns'])} pick-ups, {len(self.text)} texts")
        print(f"quests nothing follows yet (ends of a chapter or side quests): {ends}")
        print(f"longest walks in metres: {sorted(self.legs, reverse=True)[:4]}")
        print(f"rows that stand in for another lane: {len(self.stand_ins)}")
        if self.show:
            print(*self.stand_ins, sep="\n")
        print(f"quests, NPCs and jobs.json: {self.size:,} of {MAX_STORY_BYTES:,} bytes")
        print("models and text keys checked against the client" if self.client else "no --client: models and text keys not checked")
        return self.errors


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("pack", type=Path)
    parser.add_argument("--client", type=Path)
    parser.add_argument("--stand-ins", action="store_true", help="list every row that waits for another lane")
    args = parser.parse_args()
    errors = Checker(args.pack, args.client, args.stand_ins).run()
    for error in errors:
        print("WRONG", error)
    print(f"{len(errors)} problems" if errors else "OK")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
