"""Writes the Lost Property Room: server/areas, server/npcs and text. Every model, sound and item
is one the player's client already has, named by its number (Resources/Models.txt).
Run it from the repository: python packs/plus-area-lost-property-room/source/make.py

Everything here is invented (R). The scene is the client's sg_npx_cavern_01; the room is its
second cave, a flat floor from x 346 to 371 and z 270 to 336 under a dark ceiling 35 m up.
"""
import json
import math
from pathlib import Path

PACK = Path(__file__).resolve().parents[1]
AREA, SCENE, FIRST_GUID, FIRST_NPC, FIRST_TEXT = 3507000, "sg_npx_cavern_01", 9790030000, 9790031000, 7030000
# A model or a person with heading 0 looks to +z (south), with a quarter turn to +x (east).
SOUTH, EAST, NORTH, WEST = 0.0, math.pi / 2, math.pi, -math.pi / 2

SHELVES = [298, 1825, 2009]
JAR, DESK, CHAIR, TABLE_LAMP, FLOOR_LAMP = 3832, 1840, 1830, 1768, 1846
CLOCK, CHEST, RUG = 4611, 1832, 1875
RABBIT, BUTTERFLY, MONKEY, DOOR = 403, 482, 939, 846
TEDDY, UMBRELLA, SACKS, TRUNK, BIG_TRUNK = 2033, 3040, 3636, 1895, 1896
TOY_TREX, TOY_BEAR, TOY_BICYCLE, TOY_BIXIE, TOY_CHOPPER, TOY_BUGAWUG = 4619, 4632, 4638, 4641, 4645, 4643
DOGGIE_BISCUITS, TEE_HEE = 10505, 422330

actors, texts = [], {}


def text(line):
    number = FIRST_TEXT + len(texts)
    texts[str(number)] = line
    return number


def add(model, x, y, z, heading=0.0, **more):
    place = [round(v, 3) for v in (x, y, z, heading)]
    actors.append({"guid": FIRST_GUID + len(actors) + 1, "model_id": model, "at": place, **more})


def floor(z):
    """The cave floor rises a little to the south."""
    return 29.0 if z < 296 else 29.0 + min(1.0, (z - 296) / 20) * 0.6


def shelf_wall(x, z0, z1, heading, storeys, scale=1.9):
    width, height = 1.62 * scale, 2.75 * scale
    count = int((z1 - z0) / width)
    for storey in range(storeys):
        for n in range(count):
            z = z0 + (n + 0.5) * width
            add(SHELVES[(n * 2 + storey * 3) % len(SHELVES)], x, floor(z) + storey * height, z, heading, scale=scale)


def furnish():
    # A dry ledge at the foot of the cliff, north of the waterfall outside Sanctuary.
    add(DOOR, -1245.6, -33.6, 500.5, WEST, name="Lost Property Room", zone=0, to="lost_property_room", reach=12)
    add(DOOR, 288.0, 28.0, 283.5, EAST, name="Way out", to="home", reach=10)
    shelf_wall(369.5, 272, 335, WEST, 4)
    shelf_wall(347.5, 299, 335, EAST, 4)
    for x in (355.0, 362.0):
        shelf_wall(x - 0.35, 300, 330, WEST, 2, 1.6)
        shelf_wall(x + 0.35, 300, 330, EAST, 2, 1.6)
    # The desk, right where one comes in.
    add(RUG, 351.0, 29.05, 286.5, WEST, scale=1.6)
    add(DESK, 353.0, 29.0, 286.5, EAST, scale=1.2)
    add(CHAIR, 354.4, 29.0, 286.5, WEST, scale=1.2)
    add(TABLE_LAMP, 353.0, 30.1, 285.6, WEST)
    add(FLOOR_LAMP, 349.5, 29.0, 281.0, scale=1.2)
    add(CLOCK, 351.0, 29.0, 279.0, SOUTH, name="Slow Clock", click={"say_string_id": text("Tick. Tock. Tick. ...Tock. Sorry. I was thinking about something else.")})
    for n, (x, z) in enumerate([(351.5, 296.0), (358.6, 303.0), (365.8, 311.0), (351.3, 322.0), (365.6, 329.0), (358.5, 318.0)]):
        add(JAR, x, floor(z), z, n * 1.1, scale=1.6, name="Jar of One Giggle", click={"say_string_id": TEE_HEE})
    for n, (x, z) in enumerate([(366.5, 280.0), (351.2, 312.0), (365.8, 322.0), (358.4, 332.0)]):
        add(CHEST, x, floor(z), z, n * 0.9, name="Biscuit Tin (one at a time, please)", click={"item_id": DOGGIE_BISCUITS, "regrow_seconds": 300})
    # Things people lost: model, place, size.
    for n, (model, x, z, scale) in enumerate([
            (SACKS, 366.5, 274.5, 1.0), (UMBRELLA, 348.5, 296.5, 0.45), (TEDDY, 356.8, 286.0, 0.9), (TRUNK, 366.8, 288.5, 1.2),
            (BIG_TRUNK, 366.6, 293.5, 1.2), (TOY_TREX, 356.5, 283.5, 1.3), (TOY_BICYCLE, 364.5, 290.0, 1.6), (TOY_BEAR, 349.4, 306.0, 1.3),
            (TOY_BIXIE, 349.4, 317.0, 1.3), (TOY_CHOPPER, 357.0, 311.0, 1.3), (TOY_BUGAWUG, 360.2, 325.0, 1.3), (TEDDY, 351.5, 331.0, 1.4)]):
        add(model, x, floor(z), z, n * 0.8, scale=scale)
    for n, path in enumerate([[(356, 291), (366, 292), (361, 296)], [(351, 304), (351, 316), (352, 310)],
                              [(358.5, 306), (358.5, 326)], [(366, 300), (366, 318), (365, 309)]]):
        points = [[x, floor(z), z] for x, z in path]
        add(RABBIT, *points[0], name="Dust Bunny", scale=0.9 + n * 0.1, path=points[1:], speed=1.2 + n * 0.2)
    for n, path in enumerate([[(300, 285), (330, 288), (315, 291)], [(352, 292), (367, 296), (358, 276)]]):
        points = [[x, 32.0 + n, z] for x, z in path]
        add(BUTTERFLY, *points[0], path=points[1:], speed=1.6)


def person(name, model, x, y, z, heading, greeting, topics=(), scale=1.0):
    source = [{"kind": "reconstructed", "evidence": "(R) Invented for the Lost Property Room; not part of the original game."}]
    return {"npc_id": FIRST_NPC + len(people) + 1, "name": name, "name_string_id": text(name), "zone": "Lost Property Room",
            "zone_id": 10, "house_zone_id": AREA, "roles": ["ambient"], "model_id": model, "position": [x, y, z],
            "heading": heading, "scale": scale, "placement": "reference_data", "greeting_string_id": text(greeting),
            "explainer_topics": [{"label_string_id": text(a), "body_string_id": text(b)} for a, b in topics],
            "quest_ids_given": [], "quests_given": [], "quests_accepted": [], "vendor_stock": None, "services": [], "source": source}


people = []

if __name__ == "__main__":
    furnish()
    people.append(person(
        "Tick, Stocktaker", MONKEY, 351.0, 29.0, 289.5, WEST,
        "Three thousand and eleven. Three thousand and twelve. Three thousand and... oh, hello! Now I have lost my place. One. Two...",
        [("What is this room?", "Everything anybody ever lost and nobody came to fetch. Umbrellas, songs, the ends of jokes. It all rolls downhill, and this is the bottom."),
         ("May I take something?", "Only if you lost it. The biscuits are an exception. One at a time! I fill the tins again every five minutes. I count them. I count everything."),
         ("What are the bunnies?", "Dust. It gets lonely on a shelf, so it learned to hop. Please do not sneeze near them, they take it personally.")]))
    people.append(person(
        "Wilhelmina Oddsock", 366, 366.0, 29.4, 304.0, SOUTH,
        "I lost my left sock in here while I was looking for my right one. That was on Tuesday. I am not sure which Tuesday.",
        [("Which colour was it?", "Purple, with a duck on it. If you see a duck looking surprised, that is the one.")]))
    area = {"id": AREA, "key": "lost_property_room", "name": "The Lost Property Room", "scene": SCENE, "sky": "sky_memorial_cavern.xml",
            "arrive": [294, 28.6, 288.5, EAST], "bounds": [[255, 20, 250], [385, 70, 345]], "actors": actors}
    for file, body in (("server/areas/plus_area_lost_property_room.json", {"schema_version": 1, "areas": [area]}),
                       ("server/npcs/plus_area_lost_property_room.json", {"schema_version": 1, "records": people}),
                       ("text/en_us.json", texts)):
        (PACK / file).write_text(json.dumps(body, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(len(actors), "actors,", len(people), "people,", len(texts), "texts")
