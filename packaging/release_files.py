"""Which files a release holds, and the step of the release workflow that puts them in the draft.

    python packaging/release_files.py ARTIFACTS ASSETS NOTES

Copies the files from the folder with the workflow's artifacts to ASSETS and writes the first notes.
A missing file stops the release: players on each kind of computer update from the same one. Standard library only.
"""
import hashlib
import shutil
import sys
from pathlib import Path

# {file: the artifact it comes from}
REQUIRED = {
    "osfr-launcher.exe": "launcher-windows",
    "osfr-launcher-windows-arm64.exe": "launcher-windows-arm64",
    "osfr-launcher-macos-arm64": "launcher-macos-arm64",
    "osfr-launcher-macos-x64": "launcher-macos-x64",
    "osfr-launcher-linux-x64": "launcher-linux-x64",
    "osfr-launcher-linux-arm64": "launcher-linux-arm64",
    "osfr-gateway.exe": "server-windows",
    "osfr-login.exe": "server-windows",
    "osfr-account.exe": "server-windows",
    "free-realms-server-windows-x86_64.zip": "server-windows",
    "FreeRealmsRevival-Setup-x64.exe": "package-windows",
    "FreeRealmsRevival-x64.msi": "package-windows",
    "FreeRealmsRevival-x86_64.AppImage": "package-linux",
    "FreeRealmsRevival-aarch64.AppImage": "package-linux",
    "AppImage-runtime-source.tar.gz": "package-linux",  # libfuse's licence asks for it beside the AppImages
    "free-realms-revival_amd64.deb": "package-linux",
    "free-realms-revival_arm64.deb": "package-linux",
    "free-realms-server-linux-x86_64.tar.gz": "package-linux",
    "FreeRealmsRevival.dmg": "package-macos",
    "free-realms-server-linux-aarch64.tar.gz": "package-server-linux-aarch64",
    "free-realms-server-windows-arm64.zip": "package-server-windows-arm64",
    "free-realms-server-macos-universal.zip": "package-server-macos",
    "THIRD-PARTY-LICENSES.txt": "licenses",  # for the programs that are downloaded without a package
}

NOTES = """Free Realms Revival is an unofficial fan project. It is not made or endorsed by Daybreak Game Company.

## New
- Write what changed here before publishing. The first line shows on the launcher's Play page.

## Licences
The project is under AGPL-3.0-or-later. `THIRD-PARTY-LICENSES.txt` below holds the licences of the libraries inside the programs.
Every package has its own copy; if you pass on a single program, such as an `osfr-launcher` file, pass this file on with it.
`AppImage-runtime-source.tar.gz` is the source of the small program in front of the two AppImages, with libfuse (LGPL-2.1). Players do not need it.
"""


def collect(artifacts, assets):
    """Copy the files to `assets`. Name every missing one before stopping."""
    found = {name: [path for path in Path(artifacts, artifact).rglob(name) if path.is_file()]
             for name, artifact in REQUIRED.items()}
    wrong = [f"::error::artifact {REQUIRED[name]} holds {len(paths)} files named {name}, not one"
             for name, paths in found.items() if len(paths) != 1]
    if wrong:
        raise SystemExit("\n".join(wrong))
    Path(assets).mkdir(parents=True, exist_ok=True)
    for name, paths in found.items():
        shutil.copyfile(paths[0], Path(assets, name))


def main(artifacts, assets, notes_file):
    collect(artifacts, assets)
    for path in sorted(Path(assets).iterdir()):
        print(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}")
    Path(notes_file).write_text(NOTES, encoding="utf-8")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    main(*sys.argv[1:])
