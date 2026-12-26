"""The packs of our own that the launcher offers on its Mods page.

    python3 packaging/packs.py            write launcher/assets/packs.json, after a change to a finished pack (`git add` it first)
    python3 packaging/packs.py --check    fail if that list is not of the packs in the commit; says which pictures it could not check
    python3 packaging/packs.py --out DIR  also write the zips, to try them

packs/finished.txt names the packs that players may get, one id in a line. The others do not exist for them. The launcher
holds the list with every SHA-256, and sign_release.py puts the zips on the release, so both must make the same bytes from the
same files: in order, without dates and without compression. They are Git's own files and, for a pack with lines in
packs/SHA256SUMS, the painted pictures too. Those are not in Git, and not every computer paints the same bytes: take the
folder packs/build from the computer that made the list, or paint there with `python3 packs/tools/build.py`. Each must have the SHA-256 of its line, and none may be missing or left over. Standard library only.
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
# The painted files: their hashes in the commit, and where PAINT puts them.
SUMS, BUILD, PAINT = "packs/SHA256SUMS", ROOT / "packs/build", "python3 packs/tools/build.py"
SUM = re.compile(r"([0-9a-f]{64})  ([^/]+)/(.+)")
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


def hashes(text):
    """{pack: {path in the pack: SHA-256}} of packs/SHA256SUMS."""
    found = {}
    for line in text.splitlines():
        match = SUM.fullmatch(line)
        if not match or match[3] in found.setdefault(match[2], {}):
            raise Wrong(f"{SUMS} has a line that cannot be read, or twice: {line}")
        found[match[2]][match[3]] = match[1]
    return found


def pictures(name, files, sums, look=True):
    """{path in the pack: bytes} of the painted files of a pack, whose files in Git are `files` and whose lines are `sums`.
    Without `look` nothing is read from packs/build, and the bytes are empty."""
    for path, data in files.items():
        if path.split("/")[0] not in OURS and sums.get(path) != hashlib.sha256(data).hexdigest():
            raise Wrong(f"packs/{name}/{path} is not as {SUMS} says. Run {PAINT} --accept and commit the list.")
    painted = dict.fromkeys(sorted(sums.keys() - files.keys()), b"")
    if not look:
        return painted
    for path in painted:
        try:
            painted[path] = (BUILD / name / path).read_bytes()
        except OSError:
            raise Wrong(f"The picture packs/build/{name}/{path} is missing. Run {PAINT} first.") from None
        if hashlib.sha256(painted[path]).hexdigest() != sums[path]:
            raise Wrong(f"The picture packs/build/{name}/{path} is not the one in {SUMS}. Run {PAINT} again.")
    there = (path.relative_to(BUILD / name).as_posix() for path in (BUILD / name).rglob("*") if not path.is_dir())
    for path in sorted(set(there) - sums.keys()):
        raise Wrong(f"packs/build/{name}/{path} is not in {SUMS}. Run {PAINT} again.")
    return painted


def make(commit=None, run=git, unpainted=None):
    """[(row, zip)] of the finished packs at `commit`, or as they are in Git's index. Every picture must be there, except
    when `unpainted` is a list, for a check only: it gets the ids of the packs that are not painted here, whose zips are
    then without their pictures."""
    files = tracked(commit, run)
    if FINISHED not in files:
        raise Wrong(f"There is no {FINISHED}.")
    lines = [line.split("#")[0].strip() for line in files[FINISHED].decode("ascii").splitlines()]
    names = sorted(filter(None, lines))
    sums = hashes(files.get(SUMS, b"").decode("utf-8"))
    made = []
    for at, name in enumerate(names):
        inside = f"packs/{name}/"
        if not ID.fullmatch(name) or name in names[:at]:
            raise Wrong(f"{FINISHED}: {name!r} is not the id of a pack, or stands there twice.")
        ours = {path[len(inside):]: data for path, data in files.items() if path.startswith(inside)}
        if name in sums:
            look = unpainted is None or (BUILD / name).exists()
            if not look:
                unpainted.append(name)
            ours |= pictures(name, ours, sums[name], look)
        made.append(pack(name, ours))
    return made


def listed(made):
    return json.dumps([row for row, _ in made], indent=1) + "\n"


def check(made, unpainted):
    """The launcher's list must be of these packs. For an unpainted one, all but what the pictures decide."""
    text = (ROOT / LIST).read_text("utf-8")
    known = {row["id"]: row for row in json.loads(text)}
    for row, _ in made:
        if row["id"] in unpainted and row["id"] in known:
            row |= {key: known[row["id"]].get(key) for key in ("size", "sha256")}
            row["asset"] = f"pack-{row['id']}-{str(row['sha256'])[:8]}.zip"
    if text != listed(made):
        raise Wrong(f"{LIST} is not of the packs in this commit. Run python3 packaging/packs.py and commit.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--out", type=Path)
    options = parser.parse_args()
    if options.check and options.out:
        parser.error("--check writes no zips.")
    unpainted = [] if options.check else None
    made = make(unpainted=unpainted)
    if options.check:
        check(made, unpainted)
    else:
        (ROOT / LIST).write_text(listed(made), "utf-8", newline="\n")
    for row, data in made:
        print(f"{row['sha256']}  {row['asset']}  {row['size']:,} bytes, {'also the world' if row['world'] else 'only looks'}")
        if options.out:
            options.out.mkdir(parents=True, exist_ok=True)
            (options.out / row["asset"]).write_bytes(data)
    print(f"{len(made)} finished packs.")
    if unpainted:
        print(f"Not checked, because they are not painted here ({PAINT}): the pictures of {', '.join(unpainted)}.")


if __name__ == "__main__":
    try:
        main()
    except Wrong as error:
        sys.exit(f"::error::{error}")
