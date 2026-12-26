"""What `client.plan` takes, and what is in the client's packs. Shared by the scripts here."""
import bisect, struct
from pathlib import Path

HERE = Path(__file__).resolve().parent


def blocks(pack):
    """(offset, length, files) of every directory block; a file is (name, offset, size, where its name is)."""
    with open(pack, "rb") as file:
        at = 0
        while True:
            file.seek(at)
            following, count = struct.unpack(">II", file.read(8))
            block, used, files = file.read(count * 272), 0, []
            for _ in range(count):
                length = struct.unpack_from(">I", block, used)[0]
                name = block[used + 4:used + 4 + length].decode("latin1").lower()
                offset, size, _crc = struct.unpack_from(">III", block, used + 4 + length)
                files.append((name, offset, size, at + 8 + used + 4))
                used += 16 + length
            yield at, 8 + used, files
            if not following:
                return
            at = following


class Plan:
    def __init__(self, path=HERE / "client.plan"):
        self.release, self.sizes, self.chunks = "", {}, []  # chunks: (key, zlib, [(path, to, from, length, sha)])
        files = []
        for line in path.read_text().splitlines():
            kind, rest = line.split(" ", 1)
            if kind == "release":
                self.release = rest.split(" ")[0]
            elif kind == "file":
                size, name = rest.split(" ", 1)
                files.append(name)
                self.sizes[name] = int(size)
            elif kind == "chunk":
                _wire, _size, how, key, _sha = rest.split(" ")
                self.chunks.append((key, how == "zlib", []))
            elif kind == "part":
                file, to, start, length, sha = rest.split(" ")
                self.chunks[-1][2].append((files[int(file)], int(to), int(start), int(length), sha))
        self.spans = {}
        for path, to, _, length, _ in sorted(part for chunk in self.chunks for part in chunk[2]):
            spans = self.spans.setdefault(path, [])
            if spans and to <= spans[-1][1]:
                spans[-1][1] = max(to + length, spans[-1][1])
            else:
                spans.append([to, to + length])

    def has(self, path, start, end):
        spans = self.spans.get(path, [])
        n = bisect.bisect_right(spans, [start, float("inf")]) - 1
        return start == end or n >= 0 and spans[n][0] <= start and end <= spans[n][1]

    def packed(self, client):
        """Name -> whether the phone gets it. The first pack with a name wins, as in `assets/src/pack.rs`."""
        names = {}
        for path in sorted(name for name in self.sizes if name.endswith(".pack")):
            for _, _, files in blocks(client / path):
                for name, offset, size, _ in files:
                    names.setdefault(name, self.has(path, offset, offset + size))
        return names
