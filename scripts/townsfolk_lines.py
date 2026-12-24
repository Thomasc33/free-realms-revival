"""Keep the townsfolk's own lines and the locale rows that carry them in step.

  python -I scripts/townsfolk_lines.py [--write]

`data/content/townsfolk_lines.json` says what each person answers when nothing else is theirs to
say. Its `texts` are ours, under text ids 6300000 to 6309999; the client's locale does not have
them, so `data/release/locale-additions.json` carries one row for each and the launcher writes it
into the player's copy. This script checks the lines and compares those rows; `--write` rewrites
them and leaves every other row alone.

Checked: every text is used, by one person only, and is in the id range; its length; that no line
appears twice; that no opening is worn out. Exits 1 with the list of problems.
"""
import argparse
import collections
import json
import re
import sys
from pathlib import Path

DATA = Path(__file__).resolve().parent.parent / "prototype" / "osfr-tools" / "data"
LINES = DATA / "content" / "townsfolk_lines.json"
ADDITIONS = DATA / "release" / "locale-additions.json"
FIRST_ID, LAST_ID = 6300000, 6309999
MAX_CHARS = 180        # the client's own greetings in this box run to 658
MAX_SAME_OPENING = 8   # people who may start with the same three words


def locale_hash(text_id):
    """Row key of a text id: Jenkins lookup2 of `Global.Text.<id>` (`src/world_text.rs`)."""
    mask = 0xFFFFFFFF
    key = f"Global.Text.{text_id}".encode()
    a = b = 0x9E3779B9
    c = 0

    def mix(a, b, c):
        for x, y, z in ((13, 8, 13), (12, 16, 5), (3, 10, 15)):
            a = (a - b - c & mask) ^ (c >> x)
            b = (b - c - a & mask) ^ (a << y & mask)
            c = (c - a - b & mask) ^ (b >> z)
        return a, b, c

    word = lambda part: int.from_bytes(part, "little")
    rest = key
    while len(rest) >= 12:
        a, b, c = mix(a + word(rest[:4]) & mask, b + word(rest[4:8]) & mask,
                      c + word(rest[8:12]) & mask)
        rest = rest[12:]
    c = c + len(key) + (word(rest[8:]) << 8) & mask
    return mix(a + word(rest[:4]) & mask, b + word(rest[4:8]) & mask, c)[2]


def problems_in(lines):
    texts = {int(key): text for key, text in lines["texts"].items()}
    recovered = {int(key) for key in lines["recovered"]}
    found = []
    used = collections.Counter()
    for person in lines["people"]:
        for text_id in person["string_ids"]:
            used[text_id] += 1
            if text_id not in texts and text_id not in recovered:
                found.append(f"{person['name']}: text {text_id} is neither ours nor recovered")
    for text_id, text in texts.items():
        if not FIRST_ID <= text_id <= LAST_ID:
            found.append(f"{text_id}: outside our range")
        if used[text_id] != 1:
            found.append(f"{text_id}: used {used[text_id]} times")
        if not text.isascii() or text != text.strip() or not 0 < len(text) <= MAX_CHARS:
            found.append(f"{text_id}: empty, too long or not plain text")
    found += [f"recovered text {text_id} is not used" for text_id in recovered - set(used)]
    same = collections.Counter(text.lower() for text in texts.values())
    found += [f"written twice: {text}" for text, count in same.items() if count > 1]
    openings = collections.Counter(
        " ".join(re.findall(r"[a-z']+", text.lower())[:3]) for text in texts.values())
    found += [f"{count} lines open with '{opening}'" for opening, count in openings.items()
              if count > MAX_SAME_OPENING]
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--write", action="store_true", help="rewrite our locale rows")
    args = parser.parse_args()
    lines = json.loads(LINES.read_text(encoding="utf-8"))
    additions = json.loads(ADDITIONS.read_text(encoding="utf-8"))
    found = problems_in(lines)
    ours = {locale_hash(text_id) for text_id in range(FIRST_ID, LAST_ID + 1)}
    others = [row for row in additions["rows"] if row["hash"] not in ours]
    rows = others + [{"hash": locale_hash(int(key)), "tag": "ucdt", "text": text}
                     for key, text in lines["texts"].items()]
    if len({row["hash"] for row in rows}) != len(rows):
        found.append("two texts share a locale row")
    rows.sort(key=lambda row: row["hash"])
    if rows != additions["rows"]:
        if args.write and not found:
            additions["rows"] = rows
            with open(ADDITIONS, "w", encoding="utf-8", newline="\n") as out:
                out.write(json.dumps(additions, indent=1, ensure_ascii=False) + "\n")
        else:
            found.append("locale-additions.json is out of step; run with --write")
    print(f"{len(lines['people'])} people, {len(lines['texts'])} new texts, "
          f"{len(lines['recovered'])} of the client's own")
    for problem in found:
        print("PROBLEM", problem)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
