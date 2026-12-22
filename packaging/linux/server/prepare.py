#!/usr/bin/env python3
"""Fetch the world content for the Free Realms Revival server on Linux. Standard library plus openssl.

    python3 prepare.py /var/lib/free-realms-server

Downloads the content of the release this archive belongs to (about 650 MB), and accepts a file
only if the release key signed its SHA-256. Touches nothing but content/ and terrain/ in that
folder. Run it again after unpacking a newer release; then only what changed is downloaded.
`freerealms-server setup` does the rest.
"""

import argparse
import base64
import concurrent.futures
import hashlib
import json
import os
import re
import subprocess
import tempfile
import urllib.request
from pathlib import Path, PurePosixPath

HERE = Path(__file__).resolve().parent
OUR_REPOSITORY = "Thomasc33/free-realms-revival"
UPSTREAM = "FadedSociety/free-realms-expanded"
FOLDERS = ("content", "terrain")


def fetch(repository: str, tag: str, asset: str, limit: int) -> bytes:
    if not re.fullmatch(r"[A-Za-z0-9._-]{1,100}", asset) or not re.fullmatch(r"[A-Za-z0-9._-]{1,64}", tag):
        raise SystemExit(f"Unsafe name in the release: {asset!r} {tag!r}")
    address = f"https://github.com/{repository}/releases/download/{tag}/{asset}"
    with urllib.request.urlopen(address, timeout=60) as answer:
        data = answer.read(limit + 1)
    if len(data) > limit:
        raise SystemExit(f"{asset} is larger than expected.")
    return data


def verify(manifest: bytes, signature: bytes, key_hex: str) -> None:
    """Ed25519 through the openssl program; this Python prefix turns the raw key into a PEM file."""
    der = bytes.fromhex("302a300506032b6570032100") + bytes.fromhex(key_hex)
    pem = f"-----BEGIN PUBLIC KEY-----\n{base64.b64encode(der).decode()}\n-----END PUBLIC KEY-----\n"
    with tempfile.TemporaryDirectory() as name:
        folder = Path(name)
        (folder / "key.pem").write_text(pem)
        (folder / "manifest").write_bytes(manifest)
        (folder / "signature").write_bytes(signature)
        done = subprocess.run(
            ["openssl", "pkeyutl", "-verify", "-pubin", "-inkey", "key.pem", "-rawin", "-in", "manifest", "-sigfile", "signature"],
            cwd=folder,
            capture_output=True,
        )
    if done.returncode != 0:
        raise SystemExit("The server manifest is not signed by the release key. Nothing was installed.")


def write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_name(path.name + ".part")
    part.unlink(missing_ok=True)
    with os.fdopen(os.open(part, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644), "wb") as file:
        file.write(data)
    part.replace(path)


def install_content(data: Path, repository: str, tag: str, key_hex: str) -> None:
    raw = fetch(repository, tag, "server-manifest.json", 8 << 20)
    verify(raw, fetch(repository, tag, "server-manifest.json.sig", 64), key_hex)
    manifest = json.loads(raw)
    if manifest.get("tag") != tag:
        raise SystemExit("The server manifest is for a different release.")
    wanted = {}
    for entry in manifest["files"]:
        path = PurePosixPath(entry["path"])
        if path.parts[0] in FOLDERS:
            if path.is_absolute() or ".." in path.parts or "\\" in entry["path"]:
                raise SystemExit(f"Unsafe path in the manifest: {path}")
            wanted[data / path] = entry

    def install(item) -> None:
        path, entry = item
        if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == entry["sha256"].lower():
            return
        source = (UPSTREAM, entry["upstream"]) if entry.get("upstream") else (repository, tag)
        body = fetch(*source, entry["asset"], entry["size"])
        if len(body) != entry["size"] or hashlib.sha256(body).hexdigest() != entry["sha256"].lower():
            raise SystemExit(f"{entry['path']} is not the file the release key signed.")
        write(path, body)
        print(entry["path"], flush=True)

    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        list(pool.map(install, sorted(wanted.items())))
    for folder in FOLDERS:
        for path in (data / folder).rglob("*"):
            if path.is_file() and path not in wanted:
                path.unlink()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("data", type=Path)
    parser.add_argument("--repository", default=OUR_REPOSITORY, help=argparse.SUPPRESS)
    parser.add_argument("--tag", default="v" + (HERE / "VERSION").read_text().strip(), help=argparse.SUPPRESS)
    parser.add_argument("--key", default=(HERE / "release-key.pub").read_text().strip(), help=argparse.SUPPRESS)
    options = parser.parse_args()
    data = options.data.resolve()
    data.mkdir(parents=True, exist_ok=True)

    install_content(data, options.repository, options.tag, options.key)
    print("The world content is ready. Next: freerealms-server setup (see README.md)")


if __name__ == "__main__":
    main()
