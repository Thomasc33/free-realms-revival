"""Pack the server for a computer without the launcher.

    python packaging/server_zip.py --version 0.4.0 --programs FOLDER --out free-realms-server-windows-x86_64.zip

The name of the zip says for which computer: -windows-x86_64, -windows-arm64 or -macos-universal.
FOLDER holds the four programs of one build: an older gateway cannot be stopped by freerealms-server.
The world content is this repository's own, the same bytes the signed server manifest lists. No game
files, no keys and no terrain (570 MB, and the server runs without it).
"""
import argparse
import time
import zipfile
from pathlib import Path

import sign_release as release

TOP = "free-realms-server/"
GUIDE = "docs/Host-from-the-command-line.md"
MAC_GUIDE = "packaging/macos/server/" + release.MAC_GUIDE


def mac_program(path):
    try:
        data = Path(path).read_bytes()
    except FileNotFoundError:
        raise release.Refused(f"No built program at {path}.") from None
    if not data.startswith(bytes.fromhex("cafebabe00000002")):
        raise release.Refused(f"{path} is not a Mac program for both Intel and Apple Silicon.")
    return data


def pack(version, programs, out, commit="HEAD"):
    release.version("v" + version)
    if Path(out).name not in (release.SERVER_ZIP, *release.OTHER_SERVER_ZIPS):
        raise release.Refused(f"{Path(out).name} is not the name of a server download.")
    mac = "macos" in Path(out).name
    names = [name.removesuffix(".exe") if mac else name for name in release.ZIP_PROGRAMS]
    files = {name: (mac_program if mac else release.program)(Path(programs, name)) for name in names}
    # The programs look for admin-web/ and content/ beside themselves.
    files |= {path.removeprefix("bin/"): data for path, data in release.repository_files(commit).items()}
    files[Path(GUIDE).name] = release.run("git", "show", f"{commit}:{GUIDE}", binary=True)
    if mac:
        files[release.MAC_GUIDE] = release.run("git", "show", f"{commit}:{MAC_GUIDE}", binary=True)
    files["VERSION"] = f"{version}\n".encode()
    # The commit's own time, so that packing the same build again gives the same file.
    stamp = time.gmtime(int(release.run("git", "show", "-s", "--format=%ct", commit)))[:6]
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name in sorted(files):
            entry = zipfile.ZipInfo(TOP + name, stamp)
            if mac:  # a zip says which files are programs only in Unix form
                entry.create_system = 3
                entry.external_attr = (0o100755 if name in names else 0o100644) << 16
            archive.writestr(entry, files[name], zipfile.ZIP_DEFLATED)
    print(f"{out}: {len(files)} files, {Path(out).stat().st_size:,} bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--version", required=True)
    parser.add_argument("--programs", required=True)
    parser.add_argument("--out", required=True)
    options = parser.parse_args()
    try:
        pack(options.version, options.programs, options.out)
    except release.Refused as error:
        raise SystemExit(f"Refused: {error}")
