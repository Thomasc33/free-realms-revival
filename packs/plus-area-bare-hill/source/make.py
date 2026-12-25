"""Makes the Bare Hill. The scene: our own ground, our own ground pictures, and trees, rocks and
the sea named from the player's client. The area: who and what is there, by the client's numbers.
Run it from the repository: python packs/plus-area-bare-hill/source/make.py [area | --out DIR]
It writes the scene and the area into the pack, without the sixteen ground pictures for the small map, which are not in Git:
`--out DIR` writes those, and only those (packs/tools/build.py asks for it). `area` writes the area alone."""
import json
import math
import shutil
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve()
sys.path.insert(0, str(HERE.parents[3] / "scripts"))
from scene_writer import Scene

MIDDLE, SEA = 256.0, 0.0


def noise(x, z, size, seed=0):
    """Smooth hills between -1 and 1, the same for everybody."""
    def corner(i, k):
        n = (i * 374761393 + k * 668265263 + seed * 144665) & 0xFFFFFFFF
        n = ((n ^ n >> 13) * 1274126177) & 0xFFFFFFFF
        return (n ^ n >> 16) % 2001 / 1000 - 1
    i, k = math.floor(x / size), math.floor(z / size)
    a, b = x / size - i, z / size - k
    a, b = a * a * (3 - 2 * a), b * b * (3 - 2 * b)
    top = corner(i, k) * (1 - a) + corner(i + 1, k) * a
    low = corner(i, k + 1) * (1 - a) + corner(i + 1, k + 1) * a
    return top * (1 - b) + low * b


def smooth(value):
    value = min(1.0, max(0.0, value))
    return value * value * (3 - 2 * value)


def height(x, z):
    dx, dz = x - MIDDLE, z - MIDDLE
    far = math.hypot(dx, dz)
    shore = 118 + 14 * math.sin(3 * math.atan2(dz, dx) + 0.6) + 8 * noise(x, z, 60, 3)
    land = smooth((shore + 26 - far) / 52)
    meadow = 3.2 + 1.1 * noise(x, z, 34) + 0.35 * noise(x, z, 11, 5)
    # The hill: a gentle side to the south for walking, a flat top for the view.
    hill = 24 * smooth(1.12 - math.hypot(dx, dz * (0.8 if dz > 0 else 1.15)) / 74)
    return -9 + land * (9 + meadow) + min(hill, 21.5) * land


def beach(angle, y=1.6):
    """The place on the shore in this direction (0 = east, a quarter = south) with this height."""
    far = 135.0
    while height(MIDDLE + far * math.cos(angle), MIDDLE + far * math.sin(angle)) < y:
        far -= 0.25
    return round(MIDDLE + far * math.cos(angle), 2), round(MIDDLE + far * math.sin(angle), 2)


def picture(x, z):
    y = height(x, z)
    grain = 9 * noise(x, z, 1.6, 7) + 9 * noise(x, z, 7, 8)
    sand, grass, earth = (224, 202, 142), (112, 158, 62), (150, 112, 74)
    sandy = smooth((2.4 - y + 0.5 * noise(x, z, 6, 9)) / 1.2)
    bare = smooth((y - 8 + 1.6 * noise(x, z, 9, 11)) / 4)
    path = smooth(1.6 - abs(x - MIDDLE - 7 * math.sin(z / 17)) / 2.6) if z > MIDDLE else 0
    out = []
    for s, g, e in zip(sand, grass, earth):
        colour = g + (e - g) * max(bare, 0.75 * path)
        out.append(colour + (s - colour) * sandy + grain)
    return out


def scene():
    island = Scene("plus_area_bare_hill_isle", height, chunks=(2, 2), step=4,
                   textures=[("sand", "ss_sand.dds", 8), ("grass", "sg_grass.dds", 10)],
                   texture=lambda x, z: int(math.hypot(x - MIDDLE, z - MIDDLE) < 100))
    # The water of this model lies half a unit above its own middle, and it is 24 times as large here.
    island.add("test_water_03.adr", MIDDLE, SEA - 12.0, MIDDLE, -math.pi / 2, 24.0, radius=600)
    for number in range(26):
        angle = number * 2.399963
        far = 92 + 17 * noise(number * 5.0, 1.0, 1.0, 21)
        x, z = MIDDLE + far * math.cos(angle), MIDDLE + far * math.sin(angle)
        if height(x, z) < 1.2 or abs(x - MIDDLE) < 12 and z > MIDDLE:
            continue
        model = ("ss_palmtree_01.adr", "ss_palmtree_03.adr", "sg_rock_01.adr")[number % 3]
        island.add(model, x, height(x, z) - 0.15, z, angle, 0.9 + number % 4 * 0.12)
    island.sound(3507101, MIDDLE, 0, MIDDLE, 400, music=[11341], sounds=[16164, 16165])
    return island


def area():
    """(R) All of it. Nothing grows on the hill yet; a story may plant something."""
    boat, crab, gull, butterfly, shells, bench, sand_dollar = 1048, 1667, 750, 482, 317, 1731, 48302
    actors = []

    def add(model, x, z, heading=0.0, lift=0.0, **more):
        place = [round(v, 3) for v in (x, height(x, z) + lift, z, heading)]
        actors.append({"guid": 9790035000 + len(actors) + 1, "model_id": model, "at": place, **more})

    actors.append({"guid": 9790034999, "model_id": boat, "at": [-481.0, -47.0, -1322.0, 0.0], "name": "Boat to the Bare Hill",
                   "zone": 0, "to": "bare_hill", "reach": 14})
    x, z = beach(1.5, -1.5)
    actors.append({"guid": 9790034998, "model_id": boat, "at": [x, SEA - 0.2, z, 0.0], "name": "Boat home", "to": "home", "reach": 16})
    add(bench, 259, 252, math.pi)
    for number in range(7):
        angle = 0.5 + number * 0.9
        add(shells, *beach(angle), angle, name="Lost Shells",
            click={"item_id": sand_dollar, "regrow_seconds": 300})
    for path in ([beach(1.8), beach(2.1), beach(1.95, 2.6)], [beach(1.2), beach(0.9), beach(1.05, 2.6)]):
        points = [[px, round(height(px, pz), 3), pz] for px, pz in path]
        add(crab, *path[0], name="Sideways Crab", path=points[1:], speed=1.0)
    for lift, path in ((9, [(200, 300), (310, 310), (300, 200), (205, 210)]), (14, [(330, 256), (256, 335), (180, 256)])):
        points = [[px, round(max(SEA, height(px, pz)) + lift, 3), pz] for px, pz in path]
        add(gull, *path[0], lift=lift, path=points[1:], speed=4.0)
    add(butterfly, 250, 300, lift=1.5, path=[[262, height(262, 292) + 1.5, 292], [252, height(252, 284) + 1.8, 284]], speed=0.8)
    start = beach(1.57, 2.2)
    return {"id": 3507001, "key": "bare_hill", "pack": "plus-area-bare-hill", "name": "The Bare Hill", "scene": "plus_area_bare_hill_isle", "sky": "sky_seaside24.xml",
            "arrive": [start[0], round(height(*start) + 0.5, 3), start[1], math.pi],
            "bounds": [[60, -4, 60], [452, 90, 452]], "actors": actors}


if __name__ == "__main__":
    pack = HERE.parents[1]
    pictures = Path(sys.argv[2]) if sys.argv[1:2] == ["--out"] else None
    if sys.argv[1:] != ["area"]:
        target = pictures or pack / "client" / "scene"
        target.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory() as made:
            scene().write(Path(made), picture)
            files = [f for f in Path(made).iterdir() if (f.suffix == ".dds") == bool(pictures)]
            for file in files:
                shutil.copy(file, target)
            print(sum(f.stat().st_size for f in files), "bytes in", len(files), "files")
    if pictures:
        sys.exit()
    (pack / "server/areas").mkdir(parents=True, exist_ok=True)
    (pack / "server/areas/plus_area_bare_hill.json").write_text(
        json.dumps({"schema_version": 1, "areas": [area()]}, indent=1) + "\n", encoding="utf-8", newline="\n")
