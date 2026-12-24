"""The packs of our own that the launcher offers on its Mods page.

    python3 packaging/packs.py            write launcher/assets/packs.json, after a change to a finished pack (`git add` it first)
    python3 packaging/packs.py --check    fail if that list is not of the packs in the commit
    python3 packaging/packs.py --out DIR  also write the zips, to try them

packs/finished.txt names the packs that players may get, one id in a line. The others do not exist for them. The launcher
holds the list with every SHA-256, and sign_release.py puts the zips on the release, so both must make the same bytes on every
computer: Git's own files, in order, without dates and without compression. Standard library only.
"""
import argparse
import hashlib
import io
import json
import re
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FINISHED, LIST = "packs/finished.txt", "launcher/assets/packs.json"
# What players get. Beside it a pack may have `source/` and a README.md, which stay here.
PARTS, OURS = ("client", "server", "text", "tables"), ("source", "README.md")
# The launcher's own limits (launcher/src/mods.rs).
MAX_FILES, MAX_FILE, MAX_ZIP = 2_000, 64 << 20, 256 << 20
LENGTHS = {"name": 60, "version": 20, "author": 60, "description": 500}
ID = re.compile(r"[a-z0-9][a-z0-9-]{0,38}[a-z0-9]")
NAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_ .()-]*")


class Wrong(Exception):
    """A pack that players must not get as it is."""


def git(*command, binary=False, stdin=None):
    done = subprocess.run(command, cwd=ROOT, capture_output=True, input=stdin)
    if done.returncode:
        raise Wrong(f"{' '.join(command[:3])} failed: {done.stderr.decode(errors='replace').strip()}")
    return done.stdout if binary else done.stdout.decode().strip()


def tracked(commit, run):
    """{path: bytes} of everything in packs/ at `commit`, or in Git's index without one."""
    command = ("git", "ls-tree", "-r", "-z", "--full-tree", commit, "--", "packs") if commit else ("git", "ls-files", "-s", "-z", "--", "packs")
    found = {}
    for line in filter(None, run(*command).split("\0")):
        info, path = line.split("\t", 1)
        mode, *rest = info.split()
        if not mode.startswith("100"):
            raise Wrong(f"{path} is not an ordinary file.")
        found[path] = rest[1] if commit else rest[0]
    data = run("git", "cat-file", "--batch", binary=True, stdin="".join(f"{blob}\n" for blob in found.values()).encode())
    at = 0
    for path in found:
        end = data.index(b"\n", at)
        size = int(data[at:end].split()[2])
        found[path] = data[end + 1:end + 1 + size]
        at = end + size + 2
    return found


def about(name, files):
    """The fields of mod.json that the launcher shows, as it will show them."""
    try:
        said = json.loads(files["mod.json"])
    except (KeyError, ValueError):
        raise Wrong(f"{name} has no mod.json that can be read.") from None
    if not isinstance(said, dict) or said.get("id") != name:
        raise Wrong(f'The "id" in mod.json is not {name}, the name of its folder.')
    fields = {key: said.get(key, "") for key in LENGTHS}
    for key, most in LENGTHS.items():
        text = fields[key]
        if not isinstance(text, str) or text != text.strip() or not text.isprintable() or not 1 <= len(text) <= most:
            raise Wrong(f'{name}: "{key}" in mod.json takes 1 to {most} letters.')
    return fields


def pack(name, files):
    """The zip and its row in the list. `files` are {path in the pack: bytes}."""
    ours = {}
    for path, data in sorted(files.items()):
        parts = path.split("/")
        if parts[0] in OURS:
            continue
        if path != "mod.json" and (parts[0] not in PARTS or len(parts) < 2):
            raise Wrong(f"{name}: {path} belongs nowhere in a pack.")
        if not all(NAME.fullmatch(part) and part[-1] not in " ." for part in parts):
            raise Wrong(f"{name}: {path} has a name that not every computer takes.")
        if len(data) > MAX_FILE:
            raise Wrong(f"{name}: {path} is too large.")
        ours[path] = data
    row = {"id": name, **about(name, ours)}
    if len(ours) < 2 or len(ours) > MAX_FILES or len({path.lower() for path in ours}) != len(ours):
        raise Wrong(f"{name} is empty, or holds too many files, or two whose names differ only in capitals.")
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as archive:
        for path, data in ours.items():
            entry = zipfile.ZipInfo(path, (1980, 1, 1, 0, 0, 0))
            entry.create_system, entry.external_attr = 3, 0o100644 << 16
            archive.writestr(entry, data)
    data = out.getvalue()
    if len(data) > MAX_ZIP:
        raise Wrong(f"{name} is larger than launchers take.")
    digest = hashlib.sha256(data).hexdigest()
    # Without a world part it only changes looks, for the player who has it.
    row |= {"world": any(path.startswith("server/") for path in ours), "size": len(data), "sha256": digest,
            "asset": f"pack-{name}-{digest[:8]}.zip"}
    return row, data


def make(commit=None, run=git):
    """[(row, zip)] of the finished packs at `commit`, or as they are in Git's index."""
    files = tracked(commit, run)
    if FINISHED not in files:
        raise Wrong(f"There is no {FINISHED}.")
    lines = [line.split("#")[0].strip() for line in files[FINISHED].decode("ascii").splitlines()]
    names = sorted(filter(None, lines))
    made = []
    for at, name in enumerate(names):
        inside = f"packs/{name}/"
        if not ID.fullmatch(name) or name in names[:at]:
            raise Wrong(f"{FINISHED}: {name!r} is not the id of a pack, or stands there twice.")
        made.append(pack(name, {path[len(inside):]: data for path, data in files.items() if path.startswith(inside)}))
    return made


def listed(made):
    return json.dumps([row for row, _ in made], indent=1) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--out", type=Path)
    options = parser.parse_args()
    made = make()
    if options.check:
        if (ROOT / LIST).read_text("utf-8") != listed(made):
            raise Wrong(f"{LIST} is not of the packs in this commit. Run python3 packaging/packs.py and commit.")
    else:
        (ROOT / LIST).write_text(listed(made), "utf-8", newline="\n")
    for row, data in made:
        print(f"{row['sha256']}  {row['asset']}  {row['size']:,} bytes, {'also the world' if row['world'] else 'only looks'}")
        if options.out:
            options.out.mkdir(parents=True, exist_ok=True)
            (options.out / row["asset"]).write_bytes(data)
    print(f"{len(made)} finished packs.")


if __name__ == "__main__":
    try:
        main()
    except Wrong as error:
        sys.exit(f"::error::{error}")
