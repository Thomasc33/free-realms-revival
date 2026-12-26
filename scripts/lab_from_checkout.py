#!/usr/bin/env python3
"""Make the part of the tests' `lab` folder that this checkout can make by itself: lab_from_checkout.py LAB

LAB must be an empty or missing folder; put it beside the checkout and name it `lab`. The content is today's published
content in the shape of the older packages, not those packages: tests that compare with them, or with the game client,
still fail. Reads nothing outside the checkout.
SPDX-License-Identifier: AGPL-3.0-or-later
"""
import hashlib
import json
import shutil
import struct
import sys
from pathlib import Path

HERE = Path(__file__).resolve()
REPO = next(p for p in HERE.parents if (p / "prototype/osfr-tools/data/release").is_dir())
RELEASE, CONTENT = REPO / "prototype/osfr-tools/data/release", REPO / "prototype/osfr-tools/data/content"
HARVEST = "references/opening-harvesting-native-20261009T132512Z/content"
JOURNAL = "references/opening-journal-text-v2/content"
ROUND59, ROUND70 = (f"reports/{name}/content" for name in ("round59-native-20261015T124443Z", "round70-native-20261016T061000Z"))
CAMPAIGNS = [f"references/{name}" for name in ("rust-opening-cooking-original-assets", "opening-anvil-placement-v1/content",
             "rust-gameplay", "rust-opening", "rust-cooking-isolated", "rust-w104-content")]
CAMPAIGNS += [JOURNAL, HARVEST, ROUND59, ROUND70, "reports/native-20261027T2300Z/content"]
TABLES = ["item-table.json", "item-table-supplement.json"]
# In the release today, but not in the older packages; some tests rely on that.
LATER = {*TABLES, "job_xp_curve.json", "journal-text.json", "locale-additions.json", "mystery_chests.json", "trade_locks.json"}
FIRST_KITS = {"14", "16", "43", "45", "11", "35"}  # the jobs that had a starter kit in the campaign folders
BRAWLER = 43


def read(path):
    return json.loads(path.read_text("utf-8"))


def write(path, data):
    path.write_text(json.dumps(data, separators=(",", ":")), "utf-8")


def campaign(folder, name):
    folder.mkdir(parents=True)
    wanted = {HARVEST: {*TABLES}, ROUND59: {*TABLES}, JOURNAL: {"journal-text.json"}}.get(name, set())
    for file in RELEASE.iterdir():
        if file.name not in LATER or file.name in wanted:
            shutil.copyfile(file, folder / file.name)
    extra = ["encounters.json", "encounter-template.bin", "opening-abilities.json"]
    extra += ["harvesting.json"] * (name in (HARVEST, ROUND59, ROUND70)) + ["kart_entry.json"] * (name in (ROUND59, ROUND70)) + ["mining.json"] * (name == ROUND59)
    for file in extra:
        if (CONTENT / file).is_file():
            shutil.copyfile(CONTENT / file, folder / file)
    (folder / "combat-template.bin").write_bytes(bytes.fromhex(read(RELEASE / "combat.json")["template_hex"]))
    (folder / "quest-journal.bin").write_bytes(bytes.fromhex(read(RELEASE / "quests.json")["journal"]["hex"]))


def dress(folder, package):
    """The starter kits, and a new character that owns and wears the Brawler's: the published campaign has neither."""
    pinned = set(read(REPO / "scripts/fixtures/starter_items.json")["starter_items"])
    profiles, data = read(RELEASE / "profiles.json"), read(RELEASE / "inventory.json")
    kits = {job: [i for i in items if i in pinned] for job, items in profiles["starter_items"].items()
            if package or job in FIRST_KITS}
    kits = profiles["starter_items"] = {job: items for job, items in kits.items() if items}
    write(folder / "profiles.json", profiles)
    rows = {row["id"]: row for row in data["definitions"]}
    state = data["initial_state"] = json.loads(json.dumps(data["default_state"]))
    state["coins"], state["items"], worn = 0, [], {(e["profile_id"], e["slot"]): e for e in state["equipment"]}
    for job, items in kits.items():
        slots = next(p for p in data["profiles"] if p["id"] == int(job))["slots"]
        for slot in (rows[i]["slot"] for i in items if i in rows):
            if slot not in slots:
                slots.append(slot)
            if (int(job), slot) not in worn:
                worn[int(job), slot] = {"profile_id": int(job), "slot": slot, "item_id": 0, "category": slot}
                state["equipment"].append(worn[int(job), slot])
    for number, item in enumerate(kits[str(BRAWLER)], 1):
        state["items"].append({"definition_id": item, "tint": rows[item]["default_tint"], "id": number, "count": 1,
                               "consumed_count": 0, "last_cast_time": 2147483647, "rental": None, "ability_count": 0,
                               "activate_enabled": False})
        slot = rows[item]["slot"]
        worn[BRAWLER, slot].update(item_id=number, category=slot)
    write(folder / "inventory.json", data)


def wire(row):
    """An item definition as the server sends it; `wire_sha256` in the table checks this."""
    ident, v, model, texture, alias = row

    def ints(*numbers):
        return struct.pack(f"<{len(numbers)}i", *numbers)

    def text(words):
        return ints(len(words.encode())) + words.encode()

    def flag(*bits):
        return bytes(v[22] >> bit & 1 for bit in bits)
    return b"".join((ints(ident, *v[0:4], 0, 0, *v[4:8]), flag(0, 1), text(model), text(texture), ints(*v[8:11]), flag(2, 3),
                     ints(*v[11:18]), flag(4), ints(v[18]), flag(5), text(alias), flag(6),
                     ints(v[19], 0, 0, 0, 0, v[20], v[21], 0, 0, 0)))


def catalogue():
    items = {}
    for name in TABLES:
        table, whole = read(RELEASE / name), hashlib.sha256()
        for ident, (original, pc) in table.get("pc_name_ids", {}).items():
            data = items.get(int(ident), ({}, b""))[1]
            if data[4:8] == struct.pack("<i", original):
                items[int(ident)] = items[int(ident)][0], data[:4] + struct.pack("<i", pc) + data[8:]
        for row in table["rows"]:
            v, data = row[1], wire(row)
            whole.update(data)
            items.setdefault(row[0], ({
                "id": row[0], "slot": v[7], "class_id": v[5], "default_tint": v[3], "max_stack": v[18], "model": row[2],
                "texture": row[3], "tint_alias": row[4], "effect": v[12], "wield_type": table["wield_by_class"].get(str(v[5]), 0),
            }, data))
        if table.get("wire_sha256", whole.hexdigest()) != whole.hexdigest():
            sys.exit(f"{name} does not agree with its own checksum.")
    return {"schema_version": 1, "definitions": [
        {**item, "serialized_hex": data.hex(), "sha256": hashlib.sha256(data).hexdigest()} for _, (item, data) in sorted(items.items())]}


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    lab = Path(sys.argv[1])
    if lab.exists() and any(lab.iterdir()):
        sys.exit(f"{lab} is not empty.")
    for name in CAMPAIGNS:
        campaign(lab / name, name)
        dress(lab / name, name.startswith("reports/"))
    write(lab / ROUND70 / "item-catalogue.json", catalogue())
    shutil.copytree(lab / ROUND70, lab / "bundles/playtest-20261016T115811Z/content")
    (lab / "content/startup-snapshot").mkdir(parents=True)
    shutil.copyfile(CONTENT / "startup/snapshot.json", lab / "content/startup-snapshot/startup.json")


main()
