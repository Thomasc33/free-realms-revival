#!/usr/bin/env python3
"""Make a game folder that has only what a phone gets, to find what a feature reads beyond it.

    phone_folder.py <game folder> <work folder of make_plan.py> <new folder>

The game folder has `client` and `server`. The new one is played instead of it, with any build. What
the phone does not get is not there, and its name in the packs is spoiled. `client/not-on-phone.txt`
lists it: `assets/src/pack.rs` prints "NOT ON THE PHONE: <name>" when the app asks for one of these.

Every byte is compared with the plan and the release's list, and what the launcher or a test changed
is put back. On a Mac the files are clones, which take no space.
"""
import ctypes, hashlib, json, shutil, sys, zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from client_files import Plan, blocks

LIST = "not-on-phone.txt"
sha = lambda data: hashlib.sha256(data).hexdigest()


def copy(source, target):
    target.parent.mkdir(parents=True, exist_ok=True)
    clone = getattr(ctypes.CDLL(None), "clonefile", None) if sys.platform == "darwin" else None
    if not clone or clone(bytes(source.resolve()), bytes(target), 0):
        shutil.copyfile(source, target)
    target.chmod(0o644)


def main():
    game, work, out = map(Path, sys.argv[1:])
    plan, client = Plan(), game / "client"
    if out.exists():
        sys.exit(f"{out} is there already; remove it first")
    listed = json.loads((work / f"{plan.release}.json").read_text())["files"]
    server = {file["path"]: file["sha256"] for file in listed if file["path"].startswith(("content/", "terrain/"))}

    for path in plan.sizes:
        copy(client / path, out / "client" / path)

    def right(chunk):
        """Put back a chunk that is not as the phone gets it, and name its files."""
        key, packed, parts = chunk
        wrong = []
        for part in parts:
            path, to, _, length, want = part
            with open(out / "client" / path, "rb") as file:
                file.seek(to)
                if sha(file.read(length)) != want:
                    wrong.append(part)
        if wrong:
            body = (work / key).read_bytes()
            body = zlib.decompress(body) if packed else body
        for path, to, start, length, want in wrong:
            assert sha(body[start:start + length]) == want
            with open(out / "client" / path, "r+b") as file:
                file.seek(to)
                file.write(body[start:start + length])
        return [part[0] for part in wrong]

    with ThreadPoolExecutor(4) as pool:
        changed = {path for paths in pool.map(right, plan.chunks) for path in paths}
    for path, size in plan.sizes.items():
        with open(out / "client" / path, "r+b") as file:
            file.truncate(size)

    # The packs' holes, and the names of what was in them.
    names = plan.packed(out / "client")
    lost = {name for name, here in names.items() if not here}
    for path in (path for path in plan.sizes if path.endswith(".pack")):
        found = [file for _, _, files in blocks(out / "client" / path) for file in files]
        with open(out / "client" / path, "r+b") as pack:
            at = 0
            for start, end in plan.spans[path] + [[plan.sizes[path]] * 2]:
                pack.seek(at)
                pack.write(bytes(start - at))
                at = end
            for name, _, _, where in found:
                if name in lost:
                    pack.seek(where)
                    pack.write(b"?")

    missing, other = [], []
    for path, want in server.items():
        source = game / "server" / path
        if not source.is_file():
            missing.append(path)
        else:
            copy(source, out / "server" / path)
            if sha(source.read_bytes()) != want:
                other.append(path)
    here = {path.lower() for path in plan.sizes}
    loose = [path.relative_to(client).as_posix() for path in client.rglob("*") if path.is_file()]
    lost |= {path for path in loose if path.lower() not in here}
    (out / "client" / LIST).write_text("".join(f"{name}\n" for name in sorted(lost)))

    print(f"{out}: {len(plan.sizes)} client files, {len(server)} of the server; {len(lost)} names are not on the phone")
    print("put back as the phone gets them:", ", ".join(sorted(changed)) or "nothing")
    for what, paths in (("the game folder does not have", missing), (f"not as in {plan.release}", other)):
        for path in paths:
            print(f"server: {what}: {path}")


main()
