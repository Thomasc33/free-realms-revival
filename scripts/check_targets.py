#!/usr/bin/env python3
"""Does every program of the release compile for every system it is built for? Run it before every candidate.

    rustup toolchain install 1.99.0 --profile minimal     once; the script names targets that are missing
    python3 scripts/check_targets.py                      everything, tests included
    python3 scripts/check_targets.py --system windows --program launcher

One computer is enough, whatever it runs: `cargo check` needs no other linker, C compiler or system library.
The native parts of `ring` and `libudev-sys` are skipped for that reason, so this finds code that does not
compile, not a program that does not link or run. A warning that only some systems give counts as a fault: a
function nobody uses on one system is often one that is missing on another. Standard library only.
"""

import argparse
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUST = "1.99.0"  # the one the workflows pin
SYSTEMS = {
    "x86_64-pc-windows-gnullvm": "Windows x86_64, released",
    "aarch64-pc-windows-gnullvm": "Windows ARM, released",
    "x86_64-pc-windows-gnu": "Windows x86_64, tests in Wine",
    "x86_64-pc-windows-msvc": "Windows x86_64, tests",
    "aarch64-pc-windows-msvc": "Windows ARM, tests",
    "x86_64-unknown-linux-gnu": "Linux x86_64",
    "aarch64-unknown-linux-gnu": "Linux aarch64",
    "x86_64-apple-darwin": "Mac, Intel",
    "aarch64-apple-darwin": "Mac, Apple silicon",
}
PROGRAMS = ("launcher", "prototype/osfr-tools", "savesync", "playcount", "tools/fr-models")
NATIVE = ("ring", "libudev-sys")
TRIPLE = re.compile(r"\b(?:x86_64|aarch64|i686)-(?:pc-windows|unknown-linux|apple)-\w+\b")


def native_links(program):
    """The `links` names of the crates whose native part is skipped."""
    lock = (ROOT / program / "Cargo.lock").read_text(encoding="utf-8")
    for name, version in re.findall(r'name = "([^"]+)"\nversion = "([^"]+)"', lock):
        if name in NATIVE:
            yield f"ring_core_{version.replace('.', '_')}_" if name == "ring" else "libudev"


def check(program, target, runner):
    """What the compiler says about one program on one system: (errors, warnings), each a set of texts."""
    # As released: some code exists only without debug assertions, and the daily tests cover the other half.
    command = [*runner, "cargo", f"+{RUST}", "check", "--release", "--locked", "--all-targets",
               "--message-format=json", "--target", target, "--manifest-path", str(ROOT / program / "Cargo.toml")]
    for links in native_links(program):
        command += ["--config", f"target.{target}.{links}.rustc-link-search=[]"]
    done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8")
    found = {"error": set(), "warning": set()}
    for line in done.stdout.splitlines():
        message = json.loads(line).get("message") if line.startswith("{") else None
        # The closing "N warnings emitted" has no place in the code. Apple calls all of OpenGL deprecated.
        if (isinstance(message, dict) and message["level"] in found and message["spans"]
                and (message["code"] or {}).get("code") != "deprecated"):
            found[message["level"]].add(message["rendered"])
    if done.returncode and not found["error"]:
        found["error"].add(done.stderr[-3000:])
    return found["error"], found["warning"]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--system", default="", help="only targets with this in their name")
    parser.add_argument("--program", choices=PROGRAMS, action="append", help="only this one (may be repeated)")
    parser.add_argument("--runner", default="", help="a command to put before every cargo call")
    args = parser.parse_args()

    named = {t for f in (ROOT / ".github/workflows").glob("*.yml") for t in TRIPLE.findall(f.read_text(encoding="utf-8"))}
    if unknown := named - set(SYSTEMS):
        sys.exit(f"a workflow builds for {', '.join(sorted(unknown))}: add it to SYSTEMS in this script")
    targets = [t for t in SYSTEMS if args.system in t]
    if not targets:
        sys.exit(f"no system has {args.system!r} in its name")
    listed = subprocess.run(["rustup", "target", "list", "--installed", "--toolchain", RUST], capture_output=True, text=True)
    if missing := [t for t in targets if t not in listed.stdout.split()]:
        sys.exit(f"first: rustup target add --toolchain {RUST} {' '.join(missing)}\n{listed.stderr}")

    bad = 0
    for program in args.program or PROGRAMS:
        warnings = {}
        for target in targets:
            errors, warnings[target] = check(program, target, shlex.split(args.runner))
            bad += bool(errors)
            result = f"{len(errors)} errors" if errors else "compiles"
            print(f"{program:22}{SYSTEMS[target]:32}{result}", flush=True)
            for text in errors:
                print(text, file=sys.stderr, flush=True)
        everywhere = set.intersection(*warnings.values())
        for text in sorted(set.union(*warnings.values()) - everywhere):
            bad += 1
            print(f"{program}: only on {', '.join(SYSTEMS[t] for t in targets if text in warnings[t])}\n{text}")
        if everywhere:
            print(f"{program}: {len(everywhere)} warnings are the same on all of these")
    # The code that goes into the player's 32-bit FreeRealms.exe. It includes no header, so any clang can read it.
    if clang := shutil.which(os.environ.get("CLANG", "clang")):
        source = ROOT / "tools/client-fixes/interface_scale.c"
        fine = subprocess.run([clang, "--target=i686-w64-mingw32", "-fsyntax-only", "-ffreestanding", "-Wall", "-Werror", str(source)]).returncode == 0
        bad += not fine
        print(f"{'tools/client-fixes':22}{'the game program, 32-bit':32}{'compiles' if fine else 'errors'}")
    else:
        print("tools/client-fixes: not checked, there is no clang here")
    sys.exit(f"{bad} faults" if bad else 0)


if __name__ == "__main__":
    main()
