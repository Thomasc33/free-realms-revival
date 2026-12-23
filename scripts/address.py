"""Change the project's web address in one go. The current one is in address.json.

  python scripts/address.py                                  show it
  python scripts/address.py --website https://example.com    a new website
  python scripts/address.py --repository Owner/name          a new GitHub repository
  python scripts/address.py --reports https://example.com    where the launcher sends problem reports (relay/)
  python scripts/address.py --reports ""                     no such address: players use GitHub's own form
  python scripts/address.py ... --dry-run                    only list the files that would change

A new website or repository rewrites every text file (under 1 MB) that names the old address: the launcher, the website, the
packages and the guides. docs/Distribution.md has the steps around it.
"""

import argparse
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FILE = ROOT / "address.json"
SHAPES = {
    "website": re.compile(r"https://([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,24}(/[A-Za-z0-9._~-]+)*"),
    "repository": re.compile(r"[A-Za-z0-9](-?[A-Za-z0-9])*/[A-Za-z0-9._-]+"),
}
# The report address may be empty, so it is written to its own two places instead of searched for.
REPORTS = {
    "address.json": re.compile(rb'("reports": ")[^"]*(")'),
    "launcher/src/reports.rs": re.compile(rb'(pub const REPORTS_URL: &str = ")[^"]*(";)'),
}


def files() -> list[Path]:
    listed = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=ROOT, check=True, capture_output=True,
    ).stdout
    paths = (ROOT / name for name in listed.decode().split("\0") if name)
    return [
        path
        for path in paths
        if path.relative_to(ROOT).parts[0] != ".claude" and path.is_file() and not path.is_symlink()
        and path.stat().st_size < 1 << 20
    ]


def change(data: bytes, old: dict, new: dict) -> bytes:
    """Whole addresses only: a longer name that starts the same way is another project."""
    for key in SHAPES:
        found = rb"(?<![A-Za-z0-9._-])" + re.escape(old[key].encode()) + rb"(?![A-Za-z0-9_-]|\.[A-Za-z0-9])"
        data = re.sub(found, lambda _: new[key].encode(), data)
    return data


def change_reports(name: str, data: bytes, value: str) -> bytes:
    if name not in REPORTS:
        return data
    data, count = REPORTS[name].subn(lambda m: m[1] + value.encode() + m[2], data)
    if count != 1:
        raise SystemExit(f"{name} has no single place for the report address")
    return data


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--website")
    parser.add_argument("--repository")
    parser.add_argument("--reports")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    old = json.loads(FILE.read_text(encoding="utf-8"))
    new = dict(old)
    for key, shape in SHAPES.items():
        value = getattr(args, key)
        if value is None:
            continue
        value = value.rstrip("/")
        if not shape.fullmatch(value):
            parser.error(f"{value!r} is not a usable {key}")
        new[key] = value
    if args.reports is not None:
        new["reports"] = args.reports.rstrip("/")
        if new["reports"] and not SHAPES["website"].fullmatch(new["reports"]):
            parser.error(f"{args.reports!r} is not a usable report address")
    if new == old:
        print(f"Website:    {old['website']}\nRepository: {old['repository']}\nReports:    {old['reports'] or 'none'}")
        return
    for path in files():
        data = path.read_bytes()
        if b"\0" in data[:8192]:
            continue
        changed = change_reports(path.relative_to(ROOT).as_posix(), change(data, old, new), new["reports"])
        if changed != data:
            print(path.relative_to(ROOT).as_posix())
            if not args.dry_run:
                path.write_bytes(changed)


if __name__ == "__main__":
    main()
