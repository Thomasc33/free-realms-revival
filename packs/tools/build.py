"""Paint every pack whose pictures are not in Git, and zip it for a release: python3 packs/tools/build.py [--out DIR] [--accept]

Writes packs/build/<pack>/ and packs/build/<pack>-<version>.zip, then compares every file with
packs/SHA256SUMS. About two minutes, up to 7 GB of memory. `--accept` writes a new list instead, for
after a change to a drawing.
"""

import argparse
import hashlib
import json
import logging
import platform
import re
import shutil
import subprocess
import sys
import zipfile
from importlib.metadata import version
from pathlib import Path

log = logging.getLogger("build")
TOOLS = Path(__file__).resolve().parent
PACKS = TOOLS.parent
SUMS = PACKS / "SHA256SUMS"
PYTHON = "3.14.2"
WORDS = {".json", ".md", ".txt"}
# Programs that may run side by side, and where each one writes. The town needs the most time.
JOBS = [
    [("plus_town.py", "plus-town-sanctuary")],
    [("../plus-area-bare-hill/source/make.py", "plus-area-bare-hill/client/scene")],
    [
        ("plus_looks.py", ""),
        ("plus_postcards.py", "plus-ui-postcards"),
        ("plus_outfits.py", "plus-outfits-oddjobs"),
    ],
]
# The other packs are in Git with all they have (packaging/packs.py zips them from there).
PAINTED = tuple(folder.split("/")[0] or "plus-looks-" for line in JOBS for _, folder in line)


def holds_sources(out: Path) -> bool:
    """Is this packs/ itself, or a place inside a source pack? The build empties `plus-*` there first."""
    sources = [p.parent for p in PACKS.glob("plus-*/mod.json")]
    above = [p for p in (out, *out.parents) if p.exists()]
    return (out.exists() and out.samefile(PACKS)) or any(
        p.samefile(source) for p in above for source in sources
    )


def copy_words(out: Path) -> list[str]:
    """What Git has of them: mod.json, tables, texts and server files, with the same line ends on every system, and the
    other files as they are."""
    packs = sorted(p.parent.name for p in PACKS.glob("plus-*/mod.json") if p.parent.name.startswith(PAINTED))
    for pack in packs:
        for path in (PACKS / pack).rglob("*"):
            if path.is_file() and path.relative_to(PACKS / pack).parts[0] not in ("source", "README.md"):
                to = out / path.relative_to(PACKS)
                to.parent.mkdir(parents=True, exist_ok=True)
                data = path.read_bytes()
                to.write_bytes(data.replace(b"\r\n", b"\n") if path.suffix in WORDS else data)
    return packs


def run(program: str, *more: object) -> subprocess.Popen[str]:
    words = [sys.executable, str(TOOLS / program), *map(str, more)]
    return subprocess.Popen(words, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)  # fmt: skip


def paint(out: Path) -> bool:
    """Run all the painting programs; says which one failed."""
    left = [list(line) for line in JOBS]
    busy: dict[int, tuple[str, subprocess.Popen[str]]] = {}
    fine = True
    while busy or any(left):
        for i, line in enumerate(left):
            if i not in busy and line:
                program, folder = line.pop(0)
                log.info("painting: %s", program)
                busy[i] = program, run(program, "--out", out / folder)
        for i, (program, job) in list(busy.items()):
            try:
                said, _ = job.communicate(timeout=0.5)
            except subprocess.TimeoutExpired:
                continue
            del busy[i]
            if job.returncode:
                log.error("%s failed:\n%s", program, said)
                fine = False
    return fine


def rows_differ(out: Path) -> list[str]:
    """The tables in the repository must be what plus_outfits_rows.py writes."""
    pack = out / "plus-outfits-oddjobs"
    before = {p: p.read_bytes() for p in pack.rglob("*.json")}
    job = run("plus_outfits_rows.py", "--out", pack, "--painted", pack / "client")
    said, _ = job.communicate()
    if job.returncode:
        return [said.strip()]
    return [
        f"{p.relative_to(out)} is older than plus_outfits_rows.py: run that program"
        for p in pack.rglob("*.json")
        if before.get(p) != p.read_bytes().replace(b"\r\n", b"\n")
    ]


def sums(out: Path, packs: list[str]) -> dict[str, str]:
    files = [p for pack in packs for p in (out / pack).rglob("*") if p.is_file()]
    names = {p.relative_to(out).as_posix(): p for p in files}
    return {n: hashlib.sha256(names[n].read_bytes()).hexdigest() for n in sorted(names)}


def differences(now: dict[str, str]) -> list[str]:
    listed = dict(line.split("  ", 1)[::-1] for line in SUMS.read_text("utf-8").splitlines())  # fmt: skip
    wrong = [f"missing: {n}" for n in listed.keys() - now.keys()]
    wrong += [f"not in the list: {n}" for n in now.keys() - listed.keys()]
    wrong += [f"differs: {n}" for n in now if n in listed and now[n] != listed[n]]
    return sorted(wrong)


def other_versions() -> list[str]:
    pins = re.findall(
        r"^(\w+)==(\S+)", (TOOLS / "requirements.txt").read_text(), re.MULTILINE
    )
    have = [(n, want, version(n)) for n, want in pins]
    have.append(("Python", PYTHON, platform.python_version()))
    return [
        f"{n} is {is_}, painted with {want}" for n, want, is_ in have if is_ != want
    ]


def pack_up(out: Path, pack: str) -> Path:
    """One zip with the pack's folder inside. The same files always give the same order and dates."""
    number = json.loads((out / pack / "mod.json").read_text("utf-8"))["version"]
    path = out / f"{pack}-{number}.zip"
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as box:
        for file in sorted((out / pack).rglob("*")):
            if file.is_file():
                entry = zipfile.ZipInfo(file.relative_to(out).as_posix())
                entry.compress_type = zipfile.ZIP_DEFLATED
                entry.external_attr = 0o644 << 16
                box.writestr(entry, file.read_bytes())
    return path


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ask.add_argument("--out", type=Path, default=PACKS / "build")
    ask.add_argument("--accept", action="store_true", help="write a new SHA256SUMS")
    args = ask.parse_args()
    out = args.out.resolve()
    if holds_sources(out):
        log.error("%s holds the packs' sources: choose another folder, nothing was changed", out)  # fmt: skip
        return 2
    for old in [*out.glob("plus-*")]:  # only what this program made before
        shutil.rmtree(old) if old.is_dir() else old.unlink()
    for line in other_versions():
        log.warning("%s: colours may differ. See packs/tools/requirements.txt", line)
    packs = copy_words(out)
    if not paint(out):
        return 1
    wrong = rows_differ(out)
    now = sums(out, packs)
    if args.accept and wrong:
        log.error("the list stays as it was")
    elif args.accept:
        SUMS.write_text("".join(f"{h}  {n}\n" for n, h in now.items()), "utf-8", newline="\n")  # fmt: skip
        log.info("%s: %d files", SUMS.name, len(now))
    else:
        wrong += differences(now)
    if wrong:
        log.error("%d faults, nothing zipped:\n%s", len(wrong), "\n".join(wrong))
        return 1
    for pack in packs:
        path = pack_up(out, pack)
        size = sum(p.stat().st_size for p in (out / pack).rglob("*") if p.is_file())
        log.info("%s: %.1f MB, unpacked %.1f MB", path.name, path.stat().st_size / 1e6, size / 1e6)  # fmt: skip
    log.info("all %d files are as listed", len(now))
    return 0


if __name__ == "__main__":
    sys.exit(main())
