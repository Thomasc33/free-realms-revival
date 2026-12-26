"""Which composite effects the client never ends by itself; run with python -I.

Writes the "ids" of prototype/osfr-tools/data/endless_effects.json (read by src/endless_effects.rs)
and keeps its other fields. Only numbers are copied, never rows or names.

    python -I scripts/build_endless_effects.py COMPOSITES EMITTERS FILES

COMPOSITES  the client's Resources/ActorCompositeEffectDefinitions.xml
EMITTERS    its ActorParticleEmitterDefinitions.xml
FILES       a folder with the particle files (*.xml) that table names

An effect is endless when it has no defaultLifeTime and a PARTICLE part that no trigger stops
(eventSlot 1 stops it, 2 ends it) plays a particle file with Continuous set and an EndTime: the
client starts such a file again at its end (0x00872900, 0x00872940, 0x0086bfa9). A part whose file
is missing counts as endless. Looping sounds and lights are not looked at.
"""
import json
import re
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "prototype/osfr-tools/data/endless_effects.json"


def read(path):
    return re.sub(r"<!--.*?-->", "", Path(path).read_text(encoding="utf-8", errors="replace"), flags=re.S)


def attributes(tag):
    return dict(re.findall(r'(\w+)="([^"]*)"', tag))


def number(text):
    try:
        return float(text)
    except ValueError:
        return 0.0


def main(composites, emitters, files):
    named = {file.name.lower(): file for file in Path(files).glob("*.xml")}
    file_of = {row["id"]: row.get("definitionName", "").lower()
               for row in map(attributes, re.findall(r"<EffectDefinition ([^>]*)>", read(emitters)))}
    known = {}

    def goes_on(emitter):
        if emitter not in known:
            file = named.get(file_of.get(emitter, ""))
            entity = re.search(r"<ParticleEntity([^>]*)>", read(file)) if file else None
            row = attributes(entity[1]) if entity else {}
            known[emitter] = file is None or (
                row.get("Continuous", "").lower() in ("true", "yes", "1") and number(row.get("EndTime", "1")) >= 0.01)
        return known[emitter]

    ids = []
    for head, body in re.findall(r"<EffectDefinition ([^>]*)>(.*?)</EffectDefinition>", read(composites), re.S):
        row = attributes(head)
        parts = [(attributes(part), triggers) for part, triggers in re.findall(r"<Effect ([^>]*)>(.*?)</Effect>", body, re.S)]
        if number(row.get("defaultLifeTime", "0")) <= 0 and any(
                part.get("effectType") == "PARTICLE" and not re.search(r'eventSlot="[12]"', triggers)
                and goes_on(part.get("effectId")) for part, triggers in parts):
            ids.append(int(row["id"]))
    table = json.loads(OUT.read_text(encoding="utf-8")) if OUT.exists() else {"known": {}}
    table["ids"] = sorted(set(ids))
    if len(ids) < 100 or any(id not in table["ids"] for row in table["known"].values() for id in row):
        sys.exit(f"{len(ids)} endless effects, or a known row with one that ends: nothing written")
    known = ",\n".join(f"  {json.dumps(row)}: {json.dumps(ids)}" for row, ids in table["known"].items())
    rows = [", ".join(map(str, table["ids"][i:i + 16])) for i in range(0, len(table["ids"]), 16)]
    text = '{\n "source": ' + json.dumps(table.get("source", "")) + ',\n "known": {\n' + known + '\n },\n "instead": ' + json.dumps(table.get("instead", {})) + ',\n "ids": [\n  ' + ",\n  ".join(rows) + "\n ]\n}\n"
    OUT.write_text(text, encoding="utf-8", newline="\n")
    print(f"{len(table['ids'])} endless effects")


if __name__ == "__main__":
    main(*sys.argv[1:])
