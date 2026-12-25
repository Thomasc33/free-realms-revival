# /// script
# requires-python = ">=3.10"
# dependencies = ["cryptography==51.0.1"]
# ///
"""Make, sign and publish a Free Realms Revival release. Runs only on the maintainer's PC.

  manifest  write launcher-manifest.json and server-manifest.json for already built programs
  sign      write a raw 64-byte Ed25519 signature beside each file
  publish   check a draft release that the workflow built, sign it, upload, and with --yes publish it

The launcher refuses anything these signatures do not cover (launcher/src/release.rs). See
packaging/README.md for the steps, docs/Distribution.md for the contract.
"""
import argparse
import hashlib
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import zipfile
import zlib
from pathlib import Path

import home_paths
import packs
from release_files import REQUIRED

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey

ROOT = Path(__file__).resolve().parent.parent
REPO = "Thomasc33/free-realms-revival"
WORKFLOW = f"{REPO}/.github/workflows/release.yml"
UPSTREAM_REPO = "FadedSociety/free-realms-expanded"
# Upstream's release key, as published in its launcher's source.
UPSTREAM_KEY = "998a7468c421bdad44991972d3a01a906100e1aa863bb908bf448a13facb37cd"
PUBLIC_KEY = ROOT / "launcher" / "release-key.pub"

LAUNCHER = "osfr-launcher.exe"
PROGRAMS = ("osfr-gateway.exe", "osfr-login.exe", "osfr-account.exe")
ZIP_PROGRAMS = ("freerealms-server.exe", *PROGRAMS)
SERVER_ZIP = "free-realms-server-windows-x86_64.zip"
LICENSES = "THIRD-PARTY-LICENSES.txt"
RUNTIME_SOURCE = "AppImage-runtime-source.tar.gz"
# The same server for other computers: {zip: ending of its program names}. The native
# launchers get their programs too (NATIVE_SERVERS), as files of their own.
OTHER_SERVER_ZIPS = {"free-realms-server-windows-arm64.zip": ".exe", "free-realms-server-macos-universal.zip": ""}
OTHER_KINDS = {"free-realms-server-windows-arm64.zip": {"windows-arm64"},
               "free-realms-server-macos-universal.zip": {"macos-arm64", "macos-x64"}}
MAC_GUIDE = "READ-ME-FIRST.txt"
# The native launcher and server of the other kinds of computer. Each kind has signed manifests of its own,
# `launcher-manifest-KIND.json` and `server-manifest-KIND.json`, with "platform": KIND inside
# (launcher/src/release.rs, `manifest_name`). The Mac app and the Linux packages hold the same launchers.
NATIVE_LAUNCHERS = {
    "windows-arm64": "osfr-launcher-windows-arm64.exe",
    "macos-arm64": "osfr-launcher-macos-arm64", "macos-x64": "osfr-launcher-macos-x64",
    "linux-x64": "osfr-launcher-linux-x64", "linux-arm64": "osfr-launcher-linux-arm64",
}
NATIVE_SERVERS = {
    "windows-arm64": "free-realms-server-windows-arm64.zip",
    "macos-arm64": "free-realms-server-macos-universal.zip", "macos-x64": "free-realms-server-macos-universal.zip",
    "linux-x64": "free-realms-server-linux-x86_64.tar.gz", "linux-arm64": "free-realms-server-linux-aarch64.tar.gz",
}
# What --allow-missing may leave out, by name and not all of them: installers, but no launcher, no server, no licences and no source that a licence asks for.
PACKAGES = tuple(name for name in REQUIRED if name not in (
    LAUNCHER, LICENSES, RUNTIME_SOURCE, *PROGRAMS, SERVER_ZIP, *NATIVE_LAUNCHERS.values(), *NATIVE_SERVERS.values()))
LAUNCHER_MANIFEST, SERVER_MANIFEST, SUMS = "launcher-manifest.json", "server-manifest.json", "SHA256SUMS.txt"
# Repository folders and files that a server release carries, and where they sit in it.
SERVER_FILES = {
    "prototype/osfr-tools/data/content/": "content/",
    "prototype/osfr-tools/data/release/": "content/",
    "prototype/osfr-tools/admin-web/": "bin/admin-web/",
    "LICENSE": "LICENSE", "LICENSE-Apache-2.0.txt": "LICENSE-Apache-2.0.txt", "NOTICE": "NOTICE",
    "packaging/licenses/THIRD-PARTY-LICENSES-server.txt": LICENSES,
}
# The same for the Linux archives, which packaging/linux/build-server.sh packs: these, VERSION, and the programs in bin/.
LINUX_FILES = {
    "packaging/linux/server/": "", "packaging/cloud/install.sh": "install.sh", "launcher/release-key.pub": "release-key.pub",
    "LICENSE": "LICENSE", "LICENSE-Apache-2.0.txt": "LICENSE-Apache-2.0.txt", "NOTICE": "NOTICE",
    "packaging/licenses/THIRD-PARTY-LICENSES-server.txt": LICENSES,
}
NOT_SHIPPED = ("prototype/osfr-tools/admin-web/test/",)
TAG = re.compile(r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)")


class Refused(Exception):
    """Something is wrong with the release; the message says what to do."""


def run(*command, binary=False, stdin=None):
    """Run a program and return its output. Tests replace this."""
    try:
        done = subprocess.run(command, cwd=ROOT, capture_output=True, input=stdin)
    except FileNotFoundError:
        raise Refused(f"{command[0]} is not installed or not on PATH.") from None
    if done.returncode:
        raise Refused(f"{' '.join(command[:4])} ... failed:\n{done.stderr.decode(errors='replace').strip()}")
    return done.stdout if binary else done.stdout.decode().strip()


def version(tag):
    match = TAG.fullmatch(tag)
    if not match:
        raise Refused(f"{tag!r} is not a release tag of the form v1.2.3.")
    return tuple(map(int, match.groups()))


def sha256(data):
    return hashlib.sha256(data).hexdigest()


# --- keys ---------------------------------------------------------------------------------------

def read_hex32(path, what):
    try:
        key = bytes.fromhex(Path(path).read_text("ascii").strip())
    except FileNotFoundError:
        raise Refused(f"No {what} at {path}.") from None
    except ValueError:  # do not echo the content: it may be the private key
        raise Refused(f"The {what} at {path} is not hexadecimal.") from None
    if len(key) != 32:
        raise Refused(f"The {what} at {path} must be 64 hex digits.")
    return key


def default_key():
    base = os.environ.get("APPDATA")
    return Path(base, "FreeRealmsRevival", "release-signing-key.hex") if base else None


def load_key(path):
    if path is None:
        raise Refused("Name the signing key file with --key.")
    key = Ed25519PrivateKey.from_private_bytes(read_hex32(path, "signing key"))
    if key.public_key().public_bytes_raw() != read_hex32(PUBLIC_KEY, "public key"):
        raise Refused(f"This signing key does not belong to {PUBLIC_KEY}. Launchers would refuse its signatures.")
    return key


def sign_file(key, path):
    path = Path(path)
    data = path.read_bytes()
    signature = key.sign(data)
    key.public_key().verify(signature, data)
    out = path.with_name(path.name + ".sig")
    out.write_bytes(signature)
    return out


# --- manifests ----------------------------------------------------------------------------------

def upstream_manifest(tag, folder=None):
    """Upstream's server manifest for `tag`, only if upstream's key signed it."""
    version(tag)
    with tempfile.TemporaryDirectory() as temp:
        if folder is None:
            folder = temp
            run("gh", "release", "download", tag, "-R", UPSTREAM_REPO, "-D", folder,
                "-p", SERVER_MANIFEST, "-p", SERVER_MANIFEST + ".sig")
        try:
            raw = Path(folder, SERVER_MANIFEST).read_bytes()
            signature = Path(folder, SERVER_MANIFEST + ".sig").read_bytes()
        except FileNotFoundError as error:
            raise Refused(f"Upstream's {tag} has no {Path(error.filename).name}.") from None
    try:
        Ed25519PublicKey.from_public_bytes(bytes.fromhex(UPSTREAM_KEY)).verify(signature, raw)
    except InvalidSignature:
        raise Refused(f"Upstream's {tag} manifest is not signed by upstream's key. Do not use it.") from None
    manifest = json.loads(raw)
    if manifest.get("version") != 1 or manifest.get("tag") != tag:
        raise Refused(f"Upstream's manifest is not a version 1 manifest for {tag}.")
    for entry in manifest["files"]:
        if set(entry) != {"path", "size", "sha256", "asset"}:
            raise Refused(f"Upstream's manifest has an entry this tool does not know: {entry}")
    return manifest


def files_at(commit, places):
    """{path in the package: bytes} of the files that `places` names, as in SERVER_FILES, in the repository at `commit`.
    Git's own bytes, so a CR LF or edited working copy cannot leak in."""
    found = {}
    for line in run("git", "ls-tree", "-r", "-z", "--full-tree", commit, "--",
                    *(name.rstrip("/") for name in places)).split("\0"):
        if not line:
            continue
        info, path = line.split("\t", 1)
        if path.startswith(NOT_SHIPPED):
            continue
        for source, target in places.items():
            if path == source or (source.endswith("/") and path.startswith(source)):
                found[target + path[len(source):]] = info.split()[2]
    if LICENSES not in found:
        raise Refused(f"Commit {commit} lacks the licences of the server's libraries. Run packaging/licenses.py and commit.")
    # One git process for all of them: `<id> blob <size>`, a line end, the bytes, a line end.
    data = run("git", "cat-file", "--batch", binary=True, stdin="".join(f"{b}\n" for b in found.values()).encode())
    at = 0
    for path in found:
        end = data.index(b"\n", at)
        size = int(data[at:end].split()[2])
        found[path] = data[end + 1:end + 1 + size]
        at = end + size + 2
    return found


def repository_files(commit):
    """{server path: bytes} of every server file kept in the repository at `commit`."""
    found = files_at(commit, SERVER_FILES)
    if not any(path.startswith("content/") for path in found):
        raise Refused(f"Commit {commit} has no server content.")
    return found


def entry_for(path, data, asset):
    return {"path": path, "size": len(data), "sha256": sha256(data), "asset": asset}


def program(path):
    try:
        data = Path(path).read_bytes()
    except FileNotFoundError:
        raise Refused(f"No built program at {path}.") from None
    if not data.startswith(b"MZ"):
        raise Refused(f"{path} is not a Windows program.")
    return no_home_path(data, Path(path).name)


def no_home_path(data, name):
    """The program's bytes, if they do not name the home folder of whoever built it."""
    if paths := home_paths.found(data):
        raise Refused(f"{name} holds a path of the computer it was built on, {paths[0]!r}.")
    return data


def kinds(data):
    """The kinds of computer that a built program starts on, by its own headers."""
    def number(at, size=4, order="little"):
        return int.from_bytes(data[at:at + size], order)
    mac = {0x01000007: "macos-x64", 0x0100000C: "macos-arm64"}
    if data.startswith(b"MZ"):
        at = number(60)
        found = {0x8664: "windows-x64", 0xAA64: "windows-arm64"}.get(number(at + 4, 2))
        return {found} if found and data[at:at + 4] == b"PE\0\0" else set()
    if data.startswith(b"\x7fELF\x02\x01"):
        return {62: {"linux-x64"}, 183: {"linux-arm64"}}.get(number(18, 2), set())
    if data.startswith(bytes.fromhex("cffaedfe")):
        return {mac[number(4)]} if number(4) in mac else set()
    if not data.startswith(bytes.fromhex("cafebabe")):
        return set()
    found = set()
    for at in range(8, 8 + 20 * min(number(4, order="big"), 8), 20):
        kind, start = number(at, order="big"), number(at + 8, order="big")
        if data[start:start + 8] != bytes.fromhex("cffaedfe") + kind.to_bytes(4, "little") or kind not in mac:
            return set()  # a table that names a program which is not there
        found.add(mac[kind])
    return found


def check_kind(data, zip_name, program_name):
    """A program in the zip for another computer must be one for that computer."""
    if kinds(data) != OTHER_KINDS[zip_name]:
        raise Refused(f"{program_name} is not a program for {' and '.join(sorted(OTHER_KINDS[zip_name]))}, "
                      f"which {zip_name} needs.")
    no_home_path(data, program_name)


def write_manifests(tag, upstream, commit, launcher, server, out):
    """Write both manifests and the changed files they name to `out`; return the names written."""
    version(tag)
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    written = {}

    def write(name, data):
        if written.setdefault(name, data) != data:
            raise Refused(f"Two different files would be uploaded as {name}.")
        (out / name).write_bytes(data)

    def dump(name, files):
        write(name, json.dumps({"version": 1, "tag": tag, "files": files}, indent=1).encode() + b"\n")

    dump(LAUNCHER_MANIFEST, [entry_for(LAUNCHER, program(launcher), LAUNCHER)])

    entries = {e["path"]: {**e, "upstream": upstream["tag"]} for e in upstream["files"]}
    for name in PROGRAMS:
        entries[f"bin/{name}"] = entry_for(f"bin/{name}", program(Path(server, name)), name)
    changed = []
    repository = repository_files(commit)
    for path, data in sorted(repository.items()):
        if path in entries and entries[path]["sha256"] == sha256(data):
            continue
        # GitHub rewrites other characters in asset names; launchers accept at most 100.
        asset = re.sub(r"[^A-Za-z0-9._-]", "_", f"{sha256(data)[:12]}_{path}")[:100]
        write(asset, data)
        entries[path] = entry_for(path, data, asset)
        changed.append(path)
    dump(SERVER_MANIFEST, [entries[path] for path in sorted(entries)])

    kept = sum("upstream" in e for e in entries.values())
    print(f"{SERVER_MANIFEST}: {len(PROGRAMS)} programs and {len(changed)} changed files of ours, "
          f"{kept} files from upstream {upstream['tag']}")
    for path in changed:
        print(f"  ours: {path}")
    unknown = [p for p in entries if p.startswith("content/") and p not in repository]
    print(f"  {len(unknown)} content files exist only in upstream's release: {', '.join(unknown[:5]) or 'none'}")
    return sorted(written)


def write_packs(commit, out):
    """Write the zips of our own packs to `out`, made again from `commit`; return their names. The launcher takes only
    the ones whose SHA-256 is in the list that was built into it from the same commit."""
    try:
        made = packs.make(commit, run)
    except packs.Wrong as error:
        raise Refused(str(error)) from None
    if json.loads(run("git", "show", f"{commit}:{packs.LIST}")) != [row for row, _ in made]:
        raise Refused(f"The launcher's list of packs is not of the packs in {commit}. Run packaging/packs.py and release again.")
    for row, data in made:
        (Path(out) / row["asset"]).write_bytes(data)
    return [row["asset"] for row, _ in made]


def check_server_zip(path, programs, entries, number):
    """The server zip holds only what this release signs: the very programs that launchers get, from
    one build, and the content of the manifest, all of version `number`. So no game file, key or stray file can be in it.
    In a zip for another computer the programs are its own; the rest must still be the manifest's."""
    name = Path(path).name
    top = "free-realms-server/"
    ours = {e["path"].removeprefix("bin/"): e["sha256"] for e in entries if not e["path"].startswith("terrain/")}
    free = {"Host-from-the-command-line.md", "VERSION"}
    if name in OTHER_SERVER_ZIPS:
        ours = {file: digest for file, digest in ours.items() if file not in PROGRAMS}
        free |= {program.removesuffix(".exe") + OTHER_SERVER_ZIPS[name] for program in ZIP_PROGRAMS}
        free |= {MAC_GUIDE} if "macos" in name else set()
    else:
        free |= {"freerealms-server.exe"}
        ours |= {program: sha256(Path(programs, program).read_bytes()) for program in PROGRAMS}
    with zipfile.ZipFile(path) as archive:
        found = {file.removeprefix(top): sha256(archive.read(file)) for file in archive.namelist() if file.startswith(top)}
        said = archive.read(top + "VERSION").decode(errors="replace").strip() if "VERSION" in found else number
        if name in OTHER_SERVER_ZIPS:
            for file in (program.removesuffix(".exe") + OTHER_SERVER_ZIPS[name] for program in ZIP_PROGRAMS):
                if file in found:
                    check_kind(archive.read(top + file), name, file)
        names = archive.namelist()
        odd = [file for file in names if not file.startswith(top) or names.count(file) > 1]
    odd += [file for file, digest in found.items() if file not in free and ours.get(file) != digest]
    if odd:
        raise Refused(f"{name} holds files that this release does not sign: {', '.join(sorted(odd)[:10])}")
    lacks = sorted(file for file in ours.keys() | free if file not in found)
    if lacks:
        raise Refused(f"{name} lacks {', '.join(lacks[:10])}")
    if said != number:
        raise Refused(f"{name} says it is version {said[:20]!r}, not {number}.")


def plain_tar(path):
    """The bytes of a .tar.gz that every program unpacks in the same way: exactly what comes out when the entries that Python
    sees are packed again as GNU tar does. In odd headers, or after the end, one could hide a second install.sh."""
    try:
        unpack = zlib.decompressobj(wbits=31)  # one gzip file; what follows it would make tar, and so install.sh, fail
        data = unpack.decompress(path.read_bytes())
        if not unpack.eof or unpack.unused_data:
            raise Refused(f"{path.name} is cut off, or has something after its gzip data.")
        again = b""
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
            for item in archive:
                content = archive.extractfile(item).read() if item.isreg() else b""
                if len(content) != item.size:
                    raise Refused(f"{path.name} has an odd entry, {item.name}.")
                again += item.tobuf(tarfile.GNU_FORMAT, "ascii", "strict") + content + bytes(-len(content) % 512)
    except (OSError, EOFError, ValueError, zlib.error, tarfile.TarError):
        raise Refused(f"{path.name} is not a whole, plain .tar.gz.") from None
    if not data.startswith(again) or any(data[len(again):]):
        raise Refused(f"{path.name} has an entry that some programs would unpack in another way.")
    return data


def check_linux_archive(path, platform, commit, number):
    """A Linux server archive holds the commit's own files, its version and programs for `platform`, and nothing else.
    Its install.sh becomes the updater that runs as root on rented servers."""
    name, top = path.name, "free-realms-server/"
    ours = {file: (0o644, data) for file, data in files_at(commit, LINUX_FILES).items()}
    ours["install.sh"] = 0o755, ours["install.sh"][1]
    programs = {"bin/" + program.removesuffix(".exe") for program in ZIP_PROGRAMS}
    found, odd, said = set(), [], None
    made = "", "", 0, 0, int(run("git", "show", "-s", "--format=%ct", commit))  # as build-server.sh packs it
    with tarfile.open(fileobj=io.BytesIO(plain_tar(path)), mode="r:") as archive:
        for item in archive:
            if (item.uname, item.gname, item.uid, item.gid, item.mtime) != made:
                raise Refused(f"{name}: {item.name} has another owner or time than build-server.sh gives it.")
            if item.isdir() and item.name in ("free-realms-server", top + "bin") and item.mode == 0o755:
                continue
            file = item.name.removeprefix(top)
            # An odd kind of entry, such as a link, a second one of the same name, or one outside the folder.
            if not item.isfile() or file in found or not item.name.startswith(top):
                odd.append(file)
                continue
            found.add(file)
            data = archive.extractfile(item).read()
            if file == "VERSION" and item.mode == 0o644:
                said = data.decode(errors="replace").strip()
            elif file in programs and item.mode == 0o755:
                if kinds(data) != {platform}:
                    raise Refused(f"{file} is not a program for {platform}, which {name} needs.")
                no_home_path(data, file)
            elif ours.get(file) != (item.mode, data):
                odd.append(file)
    if odd:
        raise Refused(f"{name} holds files that this release does not sign: {', '.join(sorted(odd)[:10])}")
    lacks = sorted((ours.keys() | programs | {"VERSION"}) - found)
    if lacks:
        raise Refused(f"{name} lacks {', '.join(lacks[:10])}")
    if said != number:
        raise Refused(f"{name} says it is version {said[:20]!r}, not {number}.")


def native_program(name, data, platform):
    if platform not in kinds(data):
        raise Refused(f"{name} is not a program for {platform}.")
    return no_home_path(data, name)


def packed_programs(path):
    """{plain name: bytes} of the launcher's three server programs in a server archive."""
    wanted = {name.removesuffix(".exe") for name in PROGRAMS}
    found = {}
    if path.name.endswith(".zip"):
        with zipfile.ZipFile(path) as archive:
            for item in archive.infolist():
                name = item.filename.rsplit("/", 1)[-1].removesuffix(".exe")
                if name in wanted:
                    found[name] = archive.read(item)
    else:
        with tarfile.open(path) as archive:
            for item in archive:
                name = item.name.rsplit("/", 1)[-1]
                if name in wanted and item.isfile():
                    found[name] = archive.extractfile(item).read()
    return found


def write_native_manifests(tag, out, entries):
    """The manifests for the other kinds of computer, from the attested files in `out`. A server is the
    content of the Windows one (`entries`) with that kind's own programs. Return the names written."""
    written = set()

    def dump(kind, platform, files):
        name = f"{kind}-manifest-{platform}.json"
        text = json.dumps({"version": 1, "tag": tag, "platform": platform, "files": files}, indent=1)
        (out / name).write_bytes(text.encode() + b"\n")
        written.add(name)

    content = [entry for entry in entries if entry["path"].removeprefix("bin/") not in PROGRAMS]
    for platform, asset in NATIVE_LAUNCHERS.items():
        ending = ".exe" if platform.startswith("windows") else ""
        data = native_program(asset, (out / asset).read_bytes(), platform)
        dump("launcher", platform, [entry_for("osfr-launcher" + ending, data, asset)])
        archive = NATIVE_SERVERS[platform]
        programs = packed_programs(out / archive)
        lacks = [name for name in PROGRAMS if name.removesuffix(".exe") not in programs]
        if lacks:
            raise Refused(f"{archive} lacks {', '.join(lacks)}, which launchers on {platform} need.")
        files = list(content)
        # One Mac program is for both processors, so both manifests name the same upload.
        label = "macos-universal" if platform.startswith("macos") else platform
        for name, data in programs.items():
            asset = f"{name}-{label}{ending}"
            (out / asset).write_bytes(native_program(f"{name} in {archive}", data, platform))
            written.add(asset)
            files.append(entry_for(f"bin/{name}{ending}", data, asset))
        dump("server", platform, sorted(files, key=lambda entry: entry["path"]))
    return sorted(written)


# --- publish ------------------------------------------------------------------------------------

def is_private():
    return json.loads(run("gh", "repo", "view", REPO, "--json", "isPrivate"))["isPrivate"]


def release_info(tag):
    fields = "tagName,isDraft,targetCommitish,assets,body"
    return json.loads(run("gh", "release", "view", tag, "-R", REPO, "--json", fields))


def github_refs(*names):
    """{name: commit} on GitHub. git also lists refs that only end in such a name, for example refs/heads/a/refs/heads/main."""
    lines = run("git", "ls-remote", f"https://github.com/{REPO}.git", *names).splitlines()
    return {name: commit for commit, name in (line.split("\t", 1) for line in lines) if name in names}


def release_commit(tag, info):
    """The commit the draft was built from, which must be on main and in this clone."""
    name = f"refs/tags/{tag}"
    tags = github_refs(name, name + "^{}")
    commit = tags.get(name + "^{}") or tags.get(name) or info["targetCommitish"]
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise Refused(f"The draft names {commit!r}, not a commit. Make the draft with the release workflow.")
    try:
        run("git", "cat-file", "-e", commit + "^{commit}")
    except Refused:
        raise Refused(f"This clone has no commit {commit}. Run `git fetch origin` first.") from None
    main = github_refs("refs/heads/main").get("refs/heads/main")
    if not main:
        raise Refused(f"GitHub names no main branch of {REPO}.")
    try:
        run("git", "merge-base", "--is-ancestor", commit, main)
    except Refused:
        raise Refused(f"Commit {commit[:12]} is not on GitHub's main, or this clone is older than that. Run `git fetch origin` "
                      "and try again. A release is only made from main.") from None
    return commit


def check_source(tag, commit):
    cargo = run("git", "show", f"{commit}:launcher/Cargo.toml")
    found = re.search(r'^version = "([^"]+)"', cargo, re.M)
    if not found or "v" + found[1] != tag:
        raise Refused(f"launcher/Cargo.toml at {commit[:12]} is not version {tag[1:]}.")
    built_in = run("git", "show", f"{commit}:launcher/release-key.pub")
    if bytes.fromhex(built_in.strip()) != read_hex32(PUBLIC_KEY, "public key"):
        raise Refused("The release was built with another release-key.pub than the one in this folder.")


def check_newer(tag):
    """Launchers never go back, so neither may releases."""
    for release in json.loads(run("gh", "release", "list", "-R", REPO, "--exclude-drafts", "--limit", "100",
                                  "--json", "tagName")):
        if TAG.fullmatch(release["tagName"]) and version(release["tagName"]) >= version(tag):
            raise Refused(f"{release['tagName']} is already published; {tag} is not newer.")


def check_attestation(path, commit):
    run("gh", "attestation", "verify", str(path), "--repo", REPO, "--signer-workflow", WORKFLOW,
        "--source-digest", commit, "--deny-self-hosted-runners")


def publish(args):
    version(args.tag)
    info = release_info(args.tag)
    if not info["isDraft"]:
        raise Refused(f"{args.tag} is already published. A published release is never changed; make a new version.")
    open_places = [line for line in info["body"].splitlines() if "<<" in line or ">>" in line]
    if open_places:
        raise Refused("The notes still hold places to be filled in (<< or >>):\n" + "\n".join(open_places))
    commit = release_commit(args.tag, info)
    check_source(args.tag, commit)
    check_newer(args.tag)
    if args.allow_unattested and not is_private():
        raise Refused(f"{REPO} is public, so every built file must have its attestation: --allow-unattested is only for "
                      "rehearsing while it is private.")
    key = load_key(args.key)
    upstream = upstream_manifest(args.upstream_tag)
    names = {asset["name"] for asset in info["assets"]}
    missing = [name for name in REQUIRED if name not in names]
    if not set(missing) <= set(args.allow_missing) & set(PACKAGES):
        raise Refused("The draft lacks " + ", ".join(missing) + ". (--allow-missing FILE goes on without that installer.)")
    needless = [name for name in args.allow_missing if name not in missing]
    if needless:
        raise Refused("--allow-missing names what is not missing: " + ", ".join(needless))
    if set(PACKAGES) <= set(missing):
        raise Refused("The draft has no installer at all. A release needs at least one.")
    if missing:
        print("WARNING: this release goes out WITHOUT " + ", ".join(missing) + ". The notes should say so.")

    with tempfile.TemporaryDirectory(prefix="osfr-release-") as temp:
        out = Path(temp)
        present = [name for name in REQUIRED if name in names]
        print(f"Downloading {len(present)} built files of {args.tag} ({commit[:12]})...")
        run("gh", "release", "download", args.tag, "-R", REPO, "-D", temp, *(a for n in present for a in ("-p", n)))
        for name in present:
            if not (out / name).is_file():
                raise Refused(f"{name} did not download.")
            if args.allow_unattested:
                continue
            try:
                check_attestation(out / name, commit)
            except Refused as error:
                raise Refused(f"No proof that our workflow built {name} from {commit[:12]}. Do not publish it.\n"
                              "(A private repository has no attestations; only then, and only after comparing the "
                              f"hashes with the workflow log, use --allow-unattested.)\n{error}") from None
        print("WARNING: attestations were not checked." if args.allow_unattested
              else "Every built file is attested by our release workflow at this commit.")

        made = write_manifests(args.tag, upstream, commit, out / LAUNCHER, out, out)
        entries = json.loads((out / SERVER_MANIFEST).read_bytes())["files"]
        for name in present:
            if name == SERVER_ZIP or name in OTHER_SERVER_ZIPS:
                check_server_zip(out / name, out, entries, args.tag[1:])
        for platform, name in NATIVE_SERVERS.items():
            if platform.startswith("linux"):
                check_linux_archive(out / name, platform, commit, args.tag[1:])
        made += write_packs(commit, out)
        native = write_native_manifests(args.tag, out, entries)
        made += native
        made += [sign_file(key, out / name).name for name in (LAUNCHER_MANIFEST, SERVER_MANIFEST, *native)
                 if "-manifest" in name]
        listed = sorted(present + made)
        sums = "".join(f"{sha256((out / name).read_bytes())}  {name}\n" for name in listed)
        (out / SUMS).write_bytes(sums.encode())
        print(sums, end="")
        made += [SUMS, sign_file(key, out / SUMS).name]

        extra = names - set(present) - set(made)
        if extra:
            raise Refused("The draft holds files this release does not have: " + ", ".join(sorted(extra)) +
                          f"\nIf they are left over, remove each with: gh release delete-asset {args.tag} NAME -R {REPO}")
        print(f"Uploading {len(made)} signed files...")
        for at in range(0, len(made), 50):  # Windows limits the length of a command line
            run("gh", "release", "upload", args.tag, "-R", REPO, "--clobber",
                *(str(out / name) for name in made[at:at + 50]))

        # What GitHub now holds must be exactly what was checked and signed here.
        held = {a["name"]: a.get("digest") for a in release_info(args.tag)["assets"]}
        want = {name: "sha256:" + sha256((out / name).read_bytes()) for name in present + made}
        if held != want:
            wrong = sorted(n for n in held.keys() | want.keys() if held.get(n) != want.get(n))
            raise Refused("GitHub holds other bytes than were signed: " + ", ".join(wrong))

    if not args.yes:
        print(f"\n{args.tag} is signed and still a draft. Try it, then publish with the same command and --yes.")
        return
    if is_private():
        raise Refused(f"{REPO} is private, so no player could download this. Make it public first.")
    run("gh", "release", "edit", args.tag, "-R", REPO, "--draft=false", "--latest", "--target", commit)
    print(f"\nPublished https://github.com/{REPO}/releases/tag/{args.tag}")


# --- command line -------------------------------------------------------------------------------

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("manifest", help="write both manifests for built programs")
    one.add_argument("--tag", required=True, help="this release, e.g. v0.4.0")
    one.add_argument("--upstream-tag", required=True, help="upstream server release to build on, e.g. v0.1.52")
    one.add_argument("--upstream-dir", help="folder already holding upstream's manifest and signature")
    one.add_argument("--launcher", required=True, help="the built osfr-launcher.exe")
    one.add_argument("--server", required=True, help="folder with the built osfr-gateway/login/account.exe")
    one.add_argument("--commit", default="HEAD", help="take changed server content from here (default HEAD)")
    one.add_argument("--out", required=True, help="folder for the manifests and changed files")
    two = commands.add_parser("sign", help="sign files with the release key")
    two.add_argument("files", nargs="+")
    three = commands.add_parser("publish", help="check, sign and publish the draft release")
    three.add_argument("--tag", required=True)
    three.add_argument("--upstream-tag", required=True)
    three.add_argument("--yes", action="store_true", help="publish; without it the release stays a draft")
    three.add_argument("--allow-missing", action="extend", nargs="+", default=[], metavar="FILE",
                       help="go on without this installer, by its full name")
    three.add_argument("--allow-unattested", action="store_true", help="only while the repository is private")
    for command in (two, three):
        command.add_argument("--key", default=default_key(), help="signing key file (default %(default)s)")
    args = parser.parse_args(argv)
    try:
        if args.command == "manifest":
            upstream = upstream_manifest(args.upstream_tag, args.upstream_dir)
            write_manifests(args.tag, upstream, args.commit, args.launcher, args.server, args.out)
        elif args.command == "sign":
            key = load_key(args.key)
            for name in args.files:
                print(sign_file(key, name))
        else:
            publish(args)
    except (Refused, OSError) as error:
        sys.exit(f"Refused: {error}")


if __name__ == "__main__":
    main()
