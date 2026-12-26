#!/usr/bin/env python3
"""Write `client.plan`, the list of client files a phone needs, from the launcher's pinned index.

    make_plan.py <installed client folder> <work folder> > client.plan

The index is the launcher's own (`launcher/src/patch/r2.rs`), checked against its pin. It names 8 MiB
chunks of all client files laid end to end. A chunk that holds only what the phone does not read
is left out, so a pack may get holes. Whatever is written to the phone is
listed with a SHA-256 made here from bytes that passed the index's own.

Chunks the installed client does not hold as shipped (the launcher changes a few files) are fetched
into the work folder.

What to take is in `groups.tsv`, one group in a line: `group, kind, what, why`. The kinds:

    file    loose files or packs of the client, as a pattern for the whole path
    not     numbers of chunks to leave out, where they hold only sounds
    entry   files in the packs, as a pattern for the whole name in lower case: taken all the same
    only    `pack pattern` of a pack that is taken for these of its files and no others

The line `program` is the one chunk with the login key that other people's servers ask for. The app fetches
it when the player first joins one, and keeps only the key.

What each group comes to is written to standard error. A chunk with files of two groups counts for the first.
"""
import base64, bisect, hashlib, json, re, sys, time, urllib.request, zlib
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from client_files import HERE, blocks

SOUND = (".mp3", ".ogg", ".wav")
# The server release this app's own server matches.
RELEASE = "v0.7.3"
RELEASES = "https://github.com/{}/releases/download/{}/server-manifest.json"
repository = HERE.parents[1]
sha = lambda data: hashlib.sha256(data).hexdigest()


def fetch(url, method="GET"):
    request = urllib.request.Request(url, method=method, headers={"User-Agent": "FreeRealmsRevival"})
    for wait in (2, 10, None):
        try:
            with urllib.request.urlopen(request, timeout=30) as reply:
                return reply.read() if method == "GET" else int(reply.headers["Content-Length"])
        except OSError:
            if wait is None:
                raise
            time.sleep(wait)


def read_groups():
    """[(name, pattern)] of files, {chunk: group that leaves it out}, [(name, pattern)] of entries,
    {pack: pattern of the only files taken from it}."""
    files, without, entries, only = [], {}, [], {}
    for line in (HERE / "groups.tsv").read_text().splitlines()[1:]:
        name, kind, what, _why = line.split("\t")
        if kind == "not":
            without.update((int(number), name) for number in what.split())
        elif kind == "only":
            pack, pattern = what.split(" ", 1)
            files.append((name, re.compile(re.escape(pack))))
            only[pack] = re.compile(pattern)
        else:
            {"file": files, "entry": entries}[kind].append((name, re.compile(what)))
    return files, without, entries, only


def which(groups, name):
    return next((group for group, pattern in groups if pattern.fullmatch(name)), None)


def main():
    client, work = Path(sys.argv[1]), Path(sys.argv[2])
    source = (repository / "launcher/src/patch/r2.rs").read_text()
    base, pin = (re.search(rf'const {name}: &str = "([^"]+)"', source)[1] for name in ("BASE", "PIN"))
    repo = re.search(r'pub const REPO: &str = "([^"]+)"', (repository / "launcher/src/release.rs").read_text())[1]
    work.mkdir(parents=True, exist_ok=True)

    def kept(name, url):
        path = work / name
        if not path.exists():
            path.write_bytes(fetch(url))
            print("fetched", name, path.stat().st_size, file=sys.stderr)
        return path.read_bytes()

    index = kept(pin + ".json", f"{base}/{pin}.json")
    assert sha(index) == pin, "the index does not match the launcher's pin"
    index = json.loads(index)
    files, chunks = index["files"], index["chunks"]
    starts, ends = [0], [0]
    for file in files:
        starts.append(starts[-1] + file["size"])
    for chunk in chunks:
        ends.append(ends[-1] + chunk["size"])
    assert starts[-1] == ends[-1]

    def raw(number):
        """A chunk's bytes, which match the index."""
        want, at, data = chunks[number], ends[number], bytearray()
        n = bisect.bisect_right(starts, at) - 1
        while len(data) < want["size"] and n < len(files):
            path = client / files[n]["path"]
            if path.exists():
                with open(path, "rb") as file:
                    file.seek(at + len(data) - starts[n])
                    data += file.read(min(starts[n + 1] - at, want["size"]) - len(data))
            data += bytes(max(0, min(starts[n + 1] - at, want["size"]) - len(data)))
            n += 1
        if sha(data) != want["sha256"]:
            data = kept(want["key"], f"{base}/chunks/{want['key']}")
            assert sha(data) == want["key"], "the host sent another chunk"
            data = zlib.decompress(data) if want["zlib"] else data
            assert sha(data) == want["sha256"], "a chunk does not match the index"
        return bytes(data)

    groups, without, entries, only = read_groups()
    wanted = [n for n, file in enumerate(files) if which(groups, file["path"])]
    overlap = lambda a, b: range(bisect.bisect_right(ends, a) - 1, bisect.bisect_left(ends, b))
    needed, left, why = {}, {}, {}  # chunk -> files, group that leaves it out, group that takes it
    for n in wanted:
        path, start, size = files[n]["path"], starts[n], files[n]["size"]
        spans = [(0, size, "")] if size else []  # offset, length, name in a pack
        if path.endswith(".pack"):
            found = list(blocks(client / path))
            spans = [(at, length, "") for at, length, _ in found]
            spans += [(at, length, name) for _, _, names in found for name, at, length, _ in names if length]
        for offset, length, name in spans:
            assert offset + length <= size
            if name and path in only and not only[path].fullmatch(name):
                continue
            special = which(entries, name)
            for number in overlap(start + offset, start + offset + length):
                if name.endswith(SOUND) and number in without and not special:
                    left[number] = without[number]
                else:
                    needed.setdefault(number, set()).add(n)
                    why.setdefault(number, special or which(groups, path))
    order = sorted(needed)

    # A key is the hash of the body, so its size never changes. Asked once, then kept.
    known = work / "sizes.txt"
    sizes = dict(line.split() for line in known.read_text().splitlines()) if known.exists() else {}

    download, disk = Counter(), Counter()

    def line_of(number, kind="chunk"):
        chunk = chunks[number]
        if chunk["key"] not in sizes:
            sizes[chunk["key"]] = fetch(f"{base}/chunks/{chunk['key']}", "HEAD")
            with open(known, "a") as file:
                file.write(f"{chunk['key']} {sizes[chunk['key']]}\n")
        how = "zlib" if chunk["zlib"] else "raw"
        return f"{kind} {sizes[chunk['key']]} {chunk['size']} {how} {chunk['key']} {chunk['sha256']}"

    def describe(number):
        data, at = raw(number), ends[number]
        lines = [line_of(number)]
        download[why[number]] += int(sizes[chunks[number]["key"]])
        for n in sorted(needed[number]):
            start, end = max(at, starts[n]), min(at + len(data), starts[n + 1])
            piece = data[start - at:end - at]
            disk[why[number]] += len(piece)
            lines.append(f"part {wanted.index(n)} {start - starts[n]} {start - at} {len(piece)} {sha(piece)}")
        return lines

    login = (repository / "prototype/osfr-tools/src/login.rs").read_text()
    secret = re.search(r'const CLIENT_KEY_SHA256: &str = "([^"]+)"', login)[1]
    exe = next(n for n, file in enumerate(files) if file["path"] == "FreeRealms.exe")
    holds = lambda data: any(sha(base64.b64decode(text)) == secret
                             for text in re.findall(rb"\0([A-Za-z0-9+/]{22}==)(?=\0)", data))
    program = next(n for n in overlap(starts[exe], starts[exe + 1]) if holds(raw(n)))

    # Only for the size to show, and to see what a player's own copy lacks and whether it is of this release. For what
    # is fetched the app checks the list's signature itself.
    listed = json.loads(kept(f"{RELEASE}.json", RELEASES.format(repo, RELEASE)))["files"]
    listed = [file for file in listed if file["path"].startswith(("content/", "terrain/"))]
    server = sum(file["size"] for file in listed)
    print(f"index {pin}\nrelease {RELEASE} {server}\n{line_of(program, 'program')}")
    for file in listed:
        print("server", file["size"], file["sha256"], file["path"])
    for n in wanted:
        print("file", files[n]["size"], files[n]["path"])
    with ThreadPoolExecutor(3) as pool:
        for lines in pool.map(describe, order):
            print(*lines, sep="\n")

    # `left` only says where the rule struck: a chunk may be taken for something else in it.
    gone = Counter()
    for number, group in left.items():
        gone[group] += chunks[number]["size"] if number not in needed else 0
    for group, size in disk.items():
        print(f"{group}: {download[group]:,} to download, {size:,} on the phone", file=sys.stderr)
    print(f"server of {RELEASE}: {server:,} both", file=sys.stderr)
    print(f"all: {sum(download.values()) + server:,} to download, {sum(disk.values()) + server:,} on the phone",
          file=sys.stderr)
    for group, size in gone.items():
        print(f"left out, {group}: {size:,}", file=sys.stderr)


main()
