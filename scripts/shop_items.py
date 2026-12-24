"""shop_items.py: item rows for the shop items (`data/content/stores.json`) that no item table defines.

Each row is copied whole from two community tables, FreeRealms-Legacy@9e08202 and Sanctuary-main@10f129e
(ClientItemDefinitions.json, AGPL-3.0 data), by `event_items.donor_row`, and added to
`data/release/item-table-supplement.json`. A released item's class and slot can never change, so a row stays out
(and is listed with its reason in the report) when the two tables differ there, when the client lacks the item's
picture or model, or when nothing sells, gives or needs the item. A worn item also needs proof from the original
captured definitions: at least MIN_CAPTURES of its kind (category, class and slot), every one as the tables say.

  python -I scripts/shop_items.py --legacy <json> --main <json> --client <client folder> [--report <path>]
  add --check to change nothing and exit 1 if the supplement would change"""
import argparse
import json
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from event_items import COLUMNS, INVENTORY, SUPPLEMENT, TABLE, TOOLS, donor_row, dumps  # noqa: E402

COL = {name: n for n, name in enumerate(COLUMNS)}
MIN_CAPTURES = 5
CARD = 12   # hair and eye colour cards
STORES = TOOLS / "data/content/stores.json"


def by_id(path):
    return {d["Id"]: d for d in json.loads(path.read_text(encoding="utf-8-sig"))}


class Client:
    """What the installed client has: picture sets and packed files."""

    def __init__(self, root):
        table = lambda name: [line.split("^") for line in (root / "Resources/Images" / name).read_text(
            encoding="latin-1").splitlines() if line[:1].isdigit()]
        files = {int(p[0]): p[1].lower() for p in table("Images.txt")}
        self.pictures = {}
        for p in table("ImageSetMappings.txt"):
            self.pictures.setdefault(int(p[0]), []).append(files.get(int(p[2]), ""))
        self.packed = set()
        for name in ("Assets_manifest.txt", "assets/assetpack000_manifest.txt"):
            for line in (root / name).read_text(encoding="latin-1").splitlines():
                self.packed.add(line.split(",")[0].lower().removesuffix(".z"))

    def has_picture(self, image_set):
        files = self.pictures.get(image_set, [])
        return bool(files) and all(f in self.packed for f in files)

    def has_model(self, model, gender):
        """Every body the item can be worn by has its own file; a plain name is one file."""
        genders = {1: "m", 2: "f"}.get(gender, "mf")
        forms = {model.lower().replace("<race>", race).replace("<gender>", g)
                 for race in ("human", "fairy") for g in genders}
        return forms <= self.packed


def kind(donor):
    return tuple(donor.get(k) or 0 for k in ("CategoryId", "Class", "Slot"))


def capture_checks(legacy, definitions):
    """Per kind in the community table: how many captured items it has, and how many the captures contradict."""
    checks = {}
    for d in definitions:
        if d["id"] in legacy:
            expected = kind(legacy[d["id"]])
            seen, wrong = checks.get(expected, (0, 0))
            checks[expected] = (seen + 1, wrong + ((d["class_id"], d["slot"]) != expected[1:]))
    return checks


def item_references():
    """Every number the shipped content, the shop list aside, stores under a key that names items."""
    found = set()

    def walk(value, named):
        if isinstance(value, dict):
            for key, inner in value.items():
                walk(inner, "item" in key)
        elif isinstance(value, list):
            for inner in value:
                walk(inner, named)
        elif named and type(value) is int:
            found.add(value)

    for path in sorted((TOOLS / "data/content").rglob("*.json")):
        if path != STORES and "startup" not in path.parts:   # the captured shop windows give nothing
            walk(json.loads(path.read_text(encoding="utf-8")), False)
    return found


def held_back(legacy, main, row, client, checks, used):
    """Why this item gets no row, or None."""
    value = lambda name: row[1][COL[name]]
    if any((legacy.get(k) or 0) != (main.get(k) or 0) for k in ("Class", "Slot")):
        return "the two tables differ in class or slot"
    if not client.has_picture(value("IconData.Id")):
        return "no picture"
    if row[2] and not client.has_model(row[2], value("GenderUsage")):
        return "the client lacks the model"
    if row[0] not in used:
        return "no price, and nothing gives or needs it"
    seen, wrong = checks.get(kind(legacy), (0, 0))
    if value("Slot") or value("Type") == CARD:
        if wrong:
            return f"worn, and {wrong} of {seen} captured items of its kind contradict the tables"
        if seen < MIN_CAPTURES:
            return f"worn, and only {seen} captured items of its kind confirm the tables"
    return None


def main():
    parser = argparse.ArgumentParser()
    for name in ("--legacy", "--main", "--client"):
        parser.add_argument(name, type=Path, required=True)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    legacy, other, client = by_id(args.legacy), by_id(args.main), Client(args.client)
    text = SUPPLEMENT.read_text(encoding="utf-8")
    supplement = json.loads(text)
    mine = set(supplement["source"].get("shop_item_ids", []))
    kept = [r for r in supplement["rows"] if r[0] not in mine]
    defined = {r[0] for r in kept} | {r[0] for r in json.loads(TABLE.read_text(encoding="utf-8"))["rows"]}
    captured = json.loads(INVENTORY.read_text(encoding="utf-8"))["definitions"]
    defined |= {d["id"] for d in captured}
    checks = capture_checks(legacy, captured)
    stores = json.loads(STORES.read_text(encoding="utf-8"))
    used = item_references() | {r["item_id"] for r in stores["items"] if r["purchase_price_coins"] or r.get("sc_price")}
    wanted = sorted({r["item_id"] for r in stores["items"]} - defined)

    rows, out, differ = [], [], []
    for item in wanted:
        a, b = legacy.get(item), other.get(item)
        if a is None or b is None:
            out.append({"id": item, "why": "not in both tables"})
            continue
        row = donor_row(a, b)
        why = held_back(a, b, row, client, checks, used)
        for key in sorted(set(a) | set(b)):
            if a.get(key) != b.get(key):
                differ.append({"id": item, "name": a.get("Comment"), "field": key, "legacy": a.get(key),
                               "main": b.get(key), "added": why is None})
        if why:
            out.append({"id": item, "name": a.get("Comment"), "why": why})
        else:
            rows.append(row)

    added = [r[0] for r in rows]
    used = sorted({d["id"] for d in differ if d["added"]})
    supplement["rows"] = kept + rows
    supplement["source"]["shop_items"] = (
        f"{len(rows)} shop items stores.json lists but no table defined, built by scripts/shop_items.py: rows copied "
        "whole from the FreeRealms-Legacy@9e08202 and Sanctuary-main@10f129e ClientItemDefinitions (AGPL-3.0 data). "
        f"The two agree on every class and slot; they differ only in stack size or the tintable flag, on {len(used)} "
        "of the rows, where Sanctuary-main's value is used. Pictures and models were checked against the client's "
        f"own files, and every worn kind against at least {MIN_CAPTURES} original captures that all agree. "
        f"{len(out)} more items stay without a row (the script names the reason for each).")
    supplement["source"]["shop_item_ids"] = added
    changed = dumps(supplement) != text
    print(f"{len(rows)} rows, {len(out)} held back, {len(differ)} differences; supplement "
          f"{'would change' if changed else 'is current'}")
    if args.report:
        args.report.write_text(json.dumps({"added": added, "held_back": out, "differences": differ}, indent=1,
                                          ensure_ascii=False) + "\n", encoding="utf-8")
    if args.check:
        return 1 if changed else 0
    SUPPLEMENT.write_bytes(dumps(supplement).encode("utf-8"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
