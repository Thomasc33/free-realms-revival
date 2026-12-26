#!/usr/bin/env python3
"""Whether the phone gets the files a feature reads: `client.plan` against lists of files.

    check_plan.py <installed client folder> <list.tsv>...

A list has a heading. Its column `what`, `entry`, `file` or `name`, else its first, says one of:

    Resources/Models.txt                  a loose file, or the name of a file in the packs, also
    pack: some_picture.dds                with this in front
    some.adr, with its meshes             also the meshes, pictures, movements and sounds it names
    model 476, with its meshes            the same for a number of Resources/Models.txt
    zone (.gzne, its chunks)              everything of a place; ` and some.xml` may follow
    name* (12 entries)                    the files in the packs that begin so, at least so many
    A.txt, B.txt and the pictures they name
    packs: pictures or .adr of ...        everything of that kind in the packs
    server content: a.json, b.json        in `server/content`, all of which the phone gets

Fails if the phone would not get one of them, if a line says something else, and if the original has
no such file, unless the line says "not in the original".
"""
import re, sys
from pathlib import Path
from client_files import Plan, blocks

NAME = r"[^:*(),\t]+\.[A-Za-z]\w{1,4}"
PICTURES = (".dds", ".tga", ".png")


class Client:
    def __init__(self, folder):
        self.folder, plan = folder, Plan()
        self.packed, self.at, self.beside = plan.packed(folder), {}, {}
        for path in sorted(name for name in plan.sizes if name.endswith(".pack")):
            for _, _, files in blocks(folder / path):
                for name, offset, size, _ in files:
                    self.at.setdefault(name, (path, offset, size))
        self.loose = {path.lower() for path in plan.sizes}
        self.loose_names = {path.rsplit("/", 1)[-1] for path in self.loose}
        rows = (folder / "Resources/Models.txt").read_text("latin1").splitlines()
        self.models = {row.split("^")[0]: row.split("^")[1].strip() for row in rows if row.count("^") > 1}

    def gets(self, name):
        """True, False, or None when the original does not have it."""
        name = name.lower()
        base = name.rsplit("/", 1)[-1]
        if name in self.loose or self.packed.get(base) or "/" not in name and name in self.loose_names:
            return True
        return False if base in self.packed or (self.folder / name).is_file() else None

    def named_in(self, name):
        """What a file names, and what those name. The original names many files that it does not have."""
        seen, queue = set(), [name.lower()]
        while queue:
            one = queue.pop()
            if one in seen or one not in self.at:
                continue
            seen.add(one)
            if one.endswith((".adr", ".dma", ".agr")):
                path, offset, size = self.at[one]
                with open(self.folder / path, "rb") as file:
                    file.seek(offset)
                    data = file.read(size)
                # The byte before a name is its length, which may look like a letter.
                for text in re.findall(rb"[\w .#-]+\.[A-Za-z]\w{2,3}(?=\0)", data):
                    text = text.decode("latin1").lower()
                    queue += [text, text[1:]]
        return seen

    def pictures_of(self, table):
        rows = (self.folder / table).read_text("latin1").lower().splitlines()
        cells = {cell for row in rows for cell in row.split("^") if cell.endswith(PICTURES)}
        return cells & self.packed.keys()

    def read(self, says):
        """(files that must be there, files that the original has) of a line, or None if it cannot be read."""
        says = re.sub(r"^pack: *", "", says.strip())
        if re.fullmatch(NAME, says):
            return [says], ()
        if found := re.fullmatch(rf"(?:model (\d+)|({NAME})), with its [\w ,]+", says):
            name = self.models.get(found[1]) if found[1] else found[2]
            return name and ([name], self.named_in(name))
        if found := re.fullmatch(rf"([\w-]+) \(\.gzne, [^)]*\)(?: and ({NAME}))?", says):
            zone = found[1].lower()
            part = re.compile(re.escape(zone) + r"(_-?\d+_-?\d+\.gc\w+|_tile.*|areas\.xml)")
            return [zone + ".gzne"] + [name for name in [found[2]] if name], list(filter(part.fullmatch, self.packed))
        if found := re.fullmatch(r"([\w.-]+)\* \((\d+) entr(?:y|ies)\)", says):
            names = [name for name in self.packed if name.startswith(found[1].lower())]
            return ([], names) if len(names) >= max(int(found[2]), 1) else None
        if found := re.fullmatch(rf"({NAME}(?:, {NAME})*) and the pictures they name", says):
            tables = found[1].split(", ")
            home = tables[0].rpartition("/")
            tables = [table if "/" in table else home[0] + home[1] + table for table in tables]
            if any(self.gets(table) is None for table in tables):
                return tables, ()
            return tables, set().union(*map(self.pictures_of, tables))
        if found := re.match(r"(?:packs|Assets_\*\.pack): (.+)", says):
            kinds = [kind.lower() for kind in re.findall(r"(?<!\w)\.[A-Za-z]\w{1,4}\b", found[1])]
            kinds += PICTURES if "picture" in found[1] else ()
            return kinds and ([], [name for name in self.packed if name.endswith(tuple(kinds))])
        if found := re.fullmatch(rf"server content: ({NAME}(?:, {NAME})*)", says):
            content = self.folder.parent / "server/content"
            missing = [name for name in found[1].split(", ") if not (content / name).is_file()]
            return missing, ()
        return None


def check(client, source):
    lines = [line.split("\t") for line in source.read_text().splitlines()]
    heading = [cell.strip().lower() for cell in lines[0]] if lines else []
    column = next((heading.index(name) for name in ("what", "entry", "file", "name") if name in heading), None)
    if column is None:
        print(f"{source}: has no heading with a column what, entry, file or name")
        return False
    lost, absent, unread, count = set(), set(), [], set()
    for number, cells in enumerate(lines[1:], 2):
        if not any(cell.strip() for cell in cells):
            continue
        found = client.read(cells[column]) if len(cells) > column else None
        if not found:
            unread.append(f"line {number}: {cells[min(column, len(cells) - 1)]}")
            continue
        must, has = found
        for name in [*must, *has]:
            count.add(name.lower())
            if (gets := client.gets(name)) is False:
                lost.add(name)
            elif gets is None and "not in the original" not in "\t".join(cells).lower():
                absent.add(name)
    for title, names in (("the phone does not get", sorted(lost)), ("not in the original", sorted(absent)),
                         ("cannot be read", unread)):
        for name in names[:20]:
            print(f"  {title}: {name}")
        if len(names) > 20:
            print(f"  {title}: {len(names) - 20} more")
    print(f"{source}: {len(count)} files, {len(lost)} not on the phone, {len(absent)} not in the original, "
          f"{len(unread)} lines not understood")
    return not (lost or absent or unread)


client = Client(Path(sys.argv[1]))
# All of them, also after one that fails.
sys.exit(not all([check(client, Path(source)) for source in sys.argv[2:]]))
