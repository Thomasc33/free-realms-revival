"""Refuse built programs that hold a path in somebody's home folder.

    python packaging/home_paths.py PROGRAM ...

A compiler writes the paths of the source files into a program, and with them the name of the account
that built it. The release builds shorten those paths with --remap-path-prefix; this finds the rest.
"""
import re
import sys
from pathlib import Path

# Rowan is the example player of the launcher's own text about reports. The second is where the llvm-mingw project builds its
# own libraries on GitHub: the finished libraries hold it, and it says nothing about us.
HOME = re.compile(rb"(?:/Users/|/home/|[A-Za-z]:[\\/]+Users[\\/]+)(?!Rowan\\|runner/work/llvm-mingw/)[A-Za-z0-9._~-][^\0\n\"'<>|]{0,80}")


def found(data):
    """The home paths in a program's bytes, each once."""
    return sorted({match.group().decode(errors="replace") for match in HOME.finditer(data)})


if __name__ == "__main__":
    bad = {name: paths for name in sys.argv[1:] if (paths := found(Path(name).read_bytes()))}
    for name, paths in bad.items():
        print(f"{name} holds {len(paths)} home paths, such as {paths[0]!r}", file=sys.stderr)
    if bad or len(sys.argv) < 2:
        raise SystemExit("Refused: build with --remap-path-prefix, see packaging/README.md." if bad else __doc__)
