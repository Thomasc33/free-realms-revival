"""Which files a release holds, and the step of the release workflow that puts them in the draft.

    python packaging/release_files.py ARTIFACTS ASSETS NOTES

Copies the files from the folder with the workflow's artifacts to ASSETS and writes the first notes.
A missing required file stops the release. A missing optional one is named in the notes, in the log and
in the run's summary, and the draft is made without it. Standard library only.
"""
import hashlib
import os
import shutil
import sys
from pathlib import Path

# {file: the artifact it comes from}
REQUIRED = {
    "osfr-launcher.exe": "launcher-windows",
    "osfr-gateway.exe": "server-windows",
    "osfr-login.exe": "server-windows",
    "osfr-account.exe": "server-windows",
    "free-realms-server-windows-x86_64.zip": "server-windows",
    "FreeRealmsRevival-Setup-x64.exe": "package-windows",
    "FreeRealmsRevival-x64.msi": "package-windows",
    "FreeRealmsRevival-x86_64.AppImage": "package-linux",
    "free-realms-revival_amd64.deb": "package-linux",
    "free-realms-server-linux-x86_64.tar.gz": "package-linux",
    "FreeRealmsRevival.dmg": "package-macos",
}
# A release goes out without these when their job in package-server.yml failed.
OPTIONAL = {
    "free-realms-server-linux-aarch64.tar.gz": "package-server-linux-aarch64",
    "free-realms-server-windows-arm64.zip": "package-server-windows-arm64",
    "free-realms-server-macos-universal.zip": "package-server-macos",
}

NOTES = """Free Realms Revival is an unofficial fan project. It is not made or endorsed by Daybreak Game Company.

## New
- Write what changed here before publishing. The first line shows on the launcher's Play page.
"""


def collect(artifacts, assets):
    """Copy the files to `assets`; return the optional ones that are missing."""
    missing = []
    for name, artifact in (REQUIRED | OPTIONAL).items():
        found = [path for path in Path(artifacts, artifact).rglob(name) if path.is_file()]
        if not found and name in OPTIONAL:
            missing.append(name)
            continue
        if len(found) != 1:
            raise SystemExit(f"::error::artifact {artifact} holds {len(found)} files named {name}, not one")
        Path(assets).mkdir(parents=True, exist_ok=True)
        shutil.copyfile(found[0], Path(assets, name))
    return missing


def notes(missing):
    if not missing:
        return NOTES
    files = "\n".join(f"- `{name}`" for name in missing)
    return f"{NOTES}\n## Not in this release\nThese downloads could not be built this time:\n{files}\n"


def main(artifacts, assets, notes_file):
    missing = collect(artifacts, assets)
    for path in sorted(Path(assets).iterdir()):
        print(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}")
    for name in missing:
        print(f"::warning::{name} is MISSING from this release: its job failed.")
    if missing and os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
            summary.write("**Missing from this draft, because their jobs failed:** " + ", ".join(missing) + "\n\n")
    Path(notes_file).write_text(notes(missing), encoding="utf-8")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    main(*sys.argv[1:])
