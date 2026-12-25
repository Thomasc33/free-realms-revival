"""Writes a scene of our own in the client's own file formats: ground, collision, ground pictures,
placed objects, sounds. Nothing is taken from the client's files; objects, sounds and detail
textures are named, and the player's client supplies them.

A scene NAME is
  NAME.gzne            the zone: its size and the ground textures (ecosystems)
  NAME_Z_X.gcnk        256 x 256 metres of ground: 16 tiles with objects, triangles and collision.
                       In this name and in the numbers of the tiles z comes first, then x
  NAME_Z_X.gck2        the same ground as one flat picture. Some clients draw this one, by their
                       graphics; without the file such a client never leaves the loading screen
  NAME_tileinfo.txt    which ground picture lies where
  NAME_tile_*.dds      the ground pictures for the small map, one for each 128 x 128 metres: z runs
                       to the right and x upwards, as in all pictures of the ground
  NAMEareas.xml        music and sounds by number

Layouts: prototype/osfr-tools/src/restoration/piece_098.rs (ground) and piece_080.rs (collision,
a serialised Bullet 2.74 btOptimizedBvh whose leaves are the triangle numbers of the tile).
Coordinates are metres; y is up. Heights must agree where chunks meet, so give one function.
"""
import struct
import zlib
from pathlib import Path

TILE, CHUNK = 64, 256
VERSION = 5
NO_WATER = -1000.0


def _text(value):
    return value.encode("ascii") + b"\0"


def _quantise(low, high, base, scale):
    floor = [max(0, int((v - b) * s)) & 0xFFFE for v, b, s in zip(low, base, scale)]
    ceil = [min(0xFFFF, int((v - b) * s) + 1 | 1) for v, b, s in zip(high, base, scale)]
    return struct.pack("<6H", *floor, *ceil)


def _bvh(triangles):
    """Nodes in depth-first order: (low, high, triangle number or -nodes in this branch)."""
    boxes = []
    for t in triangles:
        low, high = ([side(p[i] for p in t) for i in range(3)] for side in (min, max))
        for i in range(3):   # Bullet gives a flat triangle a little thickness
            if high[i] - low[i] < 0.002:
                low[i], high[i] = low[i] - 0.001, high[i] + 0.001
        boxes.append((low, high))

    def branch(items):
        low = [min(boxes[i][0][a] for i in items) for a in range(3)]
        high = [max(boxes[i][1][a] for i in items) for a in range(3)]
        if len(items) == 1:
            return [(low, high, items[0])]
        axis = 0 if high[0] - low[0] >= high[2] - low[2] else 2
        items = sorted(items, key=lambda i: boxes[i][0][axis] + boxes[i][1][axis])
        half = len(items) // 2
        below = branch(items[:half]) + branch(items[half:])
        return [(low, high, -(len(below) + 1))] + below

    return branch(list(range(len(triangles))))


def _subtrees(nodes, start=0):
    """Bullet walks a big tree in pieces of at most 2048 bytes (128 nodes)."""
    size = -nodes[start][2] if nodes[start][2] < 0 else 1
    if size <= 128:
        return [(start, size)]
    left = start + 1
    right = left + (-nodes[left][2] if nodes[left][2] < 0 else 1)
    return _subtrees(nodes, left) + _subtrees(nodes, right)


def _collision(triangles, x, z):
    ys = [p[1] for t in triangles for p in t]
    low, high = (x - 1.0, min(ys) - 1.0, z - 1.0), (x + 65.0, max(ys) + 1.0, z + 65.0)
    scale = [65533.0 / (h - l) for l, h in zip(low, high)]
    nodes = _bvh(triangles)
    parts = _subtrees(nodes)
    out = struct.pack("<16x3f4x3f4x3f4x", *low, *high, *scale)
    # Version, nodes in use, "is quantised", then the empty array headers Bullet fills in itself.
    flags = bytearray(128)
    struct.pack_into("<3I", flags, 0, 274, len(nodes), 1)
    for at in (28, 48, 68):
        struct.pack_into("<I", flags, at, 1)
    struct.pack_into("<I", flags, 116, len(parts))
    out += bytes(flags)
    for a, b, link in nodes:
        out += _quantise(a, b, low, scale) + struct.pack("<i", link)
    for start, size in parts:
        a, b, _ = nodes[start]
        out += _quantise(a, b, low, scale) + struct.pack("<2I12x", start, size)
    return struct.pack("<I12x", len(out)) + out


class Scene:
    """`height(x, z)` gives the ground; `shade(x, z)` its light, 0 to 1 (default: from the slope).

    `step` metres lie between two ground points. `textures` are (name, dds file, repeats a tile);
    `texture(x, z)` picks one for each 64 m tile. `chunks` = how many 256 m squares in x and z.
    """

    def __init__(self, name, height, chunks=(1, 1), step=4, textures=(), texture=None):
        assert TILE % step == 0
        self.name, self.height, self.chunks, self.step = name, height, chunks, step
        self.textures = list(textures)
        self.texture = texture or (lambda x, z: 0)
        self.objects, self.areas = [], []

    def add(self, model, x, y, z, turn=0.0, scale=1.0, radius=0.0):
        """`model` is an .adr of the player's client; `turn` in radians. An object wider than its
        tile (water) needs a `radius`, so every tile it touches lists it."""
        self.objects.append((model, x, y, z, turn, scale, radius))

    def sound(self, area_id, x, y, z, radius, music=(), sounds=()):
        """Music and background sounds of the client, by SoundDefinitionId."""
        self.areas.append((area_id, x, y, z, radius, list(music), list(sounds)))

    def normal(self, x, z):
        d = 1.0
        nx = self.height(x - d, z) - self.height(x + d, z)
        nz = self.height(x, z - d) - self.height(x, z + d)
        length = (nx * nx + 4 * d * d + nz * nz) ** 0.5
        return nx / length, 2 * d / length, nz / length

    def _objects_in(self, x, z):
        for number, (model, ox, oy, oz, turn, scale, radius) in enumerate(self.objects):
            inside = x <= ox < x + TILE and z <= oz < z + TILE
            near = (max(x - ox, 0, ox - x - TILE), max(z - oz, 0, oz - z - TILE))
            if inside or radius and near[0] <= radius and near[1] <= radius:
                shared = 1_000_000 + number if radius else 0
                yield (struct.pack("<i", shared) + _text(model) + _text("")
                       + struct.pack("<4f4ff", ox, oy, oz, 1.0, turn, 0.0, 0.0, 0.0, scale)
                       + struct.pack("<4i", 255, 1_000_000 + number, 0, 0))

    def _chunk(self, cx, cz):
        points, side = [], TILE // self.step
        tiles, batches, index, vertices, solid = b"", b"", b"", b"", b""
        count = at = 0
        for tz in range(4):
            for tx in range(4):
                x0, z0 = cx * CHUNK + tx * TILE, cz * CHUNK + tz * TILE
                points = []
                for i in range(side + 1):
                    for k in range(side + 1):
                        x, z = x0 + i * self.step, z0 + k * self.step
                        y = self.height(x, z)
                        points.append((float(x), y, float(z)))
                        normal = bytes(int(127 + 127 * n) for n in self.normal(x, z)) + b"\0"
                        u, v = tz * 256 + 1 + 254 * k // side, tx * 256 + 1 + 254 * i // side
                        vertices += (struct.pack("<3f", x, y, z) + normal + bytes(4)
                                     + b"\x80\x80\x80\0" + struct.pack("<4H", u, v, 256 * k // side, 256 * i // side))
                corners = []
                for i in range(side):
                    for k in range(side):
                        a = i * (side + 1) + k
                        b, c, d = a + 1, a + side + 1, a + side + 2
                        corners += [(a, d, b), (c, d, a)]
                flat = [p for t in corners for p in t]
                index += struct.pack(f"<{len(flat)}H", *flat)
                batches += struct.pack("<4i", at, len(flat), count, len(points))
                at, count = at + len(flat), count + len(points)
                placed = list(self._objects_in(x0, z0))
                number = tz * 4 + tx
                tiles += struct.pack("<2i2ifii", cz * 4 + tz, cx * 4 + tx, number, 0, NO_WATER, 1, 0)
                tiles += struct.pack("<f2i", NO_WATER, 1, self.texture(x0 + 32, z0 + 32))
                tiles += struct.pack("<i", len(placed)) + b"".join(placed)
                tiles += struct.pack("<5i", 0, 0, 0, number, 0)
                solid += _collision([[points[p] for p in t] for t in corners], x0, z0)
        body = struct.pack("<i", 16) + tiles + struct.pack("<i", 16) + batches + struct.pack("<i", 0)
        body += struct.pack("<i", at) + index + struct.pack("<i", count) + vertices
        out = b"GCNK" + struct.pack("<I", VERSION)
        for part in (body, solid):
            packed = zlib.compress(part, 9)
            out += struct.pack("<2I", len(part), len(packed)) + packed
        return out

    def _flat(self, cx, cz, colour):
        """The ground of a chunk as one picture: z runs to the right and x upwards, each tile 256
        pixels wide with a rim of one, as the first texture place of the ground's points says."""
        def metres(at):
            return at // 256 * TILE + min(254, max(0, at % 256 - 1)) * TILE / 254

        packed = zlib.compress(_dds(
            lambda right, down: colour(cx * CHUNK + metres(1023 - down), cz * CHUNK + metres(right)), 1024), 9)
        return b"GCK2" + struct.pack("<4I", 1, 1024, 128 + 1024 * 512, len(packed)) + packed

    def _zone(self):
        nx, nz = self.chunks
        out = b"GZNE" + struct.pack("<3I2f6I", 2, 512, 128, 64.0, 64.0, 0, 0, nx * 4, nz * 4, 4492, len(self.textures))
        for number, (name, picture, repeat) in enumerate(self.textures):
            out += struct.pack("<I", number) + _text(name) + _text(picture) + struct.pack("<2I", repeat, 0)
        return out + bytes(8)

    def _areas(self):
        out = ""
        for area, x, y, z, radius, music, sounds in self.areas:
            out += f'<AreaDefinition name="{self.name}" id="{area}" shape="sphere" x1="{x}" y1="{y}" z1="{z}" radius="{radius}">\n'
            for number, (kind, track, sound) in enumerate(
                    [("Sound", 1, s) for s in sounds] + [("Music", 2, m) for m in music], 1):
                out += (f'    <Property type="{kind}(Background)" id="{number}" TrackId="{track}" SoundDefinitionId="{sound}"'
                        ' FinishPlaying="1" RetriggerDelay="0.000000" />\n')
            out += "</AreaDefinition>\n"
        return out

    def write(self, folder, picture):
        """`picture(x, z)` paints the ground: (r, g, b) from 0 to 255 for each half metre."""
        folder = Path(folder)
        folder.mkdir(parents=True, exist_ok=True)
        (folder / f"{self.name}.gzne").write_bytes(self._zone())
        known = {}

        def colour(x, z):
            half = int(x * 2), int(z * 2)
            if half not in known:
                known[half] = picture(half[0] / 2, half[1] / 2)
            return known[half]

        rows = ""
        for cx in range(self.chunks[0]):
            for cz in range(self.chunks[1]):
                chunk = folder / f"{self.name}_{cz * 4}_{cx * 4}"
                chunk.with_suffix(".gcnk").write_bytes(self._chunk(cx, cz))
                chunk.with_suffix(".gck2").write_bytes(self._flat(cx, cz, colour))
        for i in range(self.chunks[0] * 2):
            for k in range(self.chunks[1] * 2):
                file = f"{self.name}_tile_000_000_{k}_{i}.dds"
                rows += "\t".join([file] + [f"{v:.6f}" for v in (i * 128, 0, k * 128, 128, 128)]) + "\n"
                (folder / file).write_bytes(_dds(lambda right, down: colour(i * 128 + (255 - down) / 2, k * 128 + right / 2)))
        (folder / f"{self.name}_tileinfo.txt").write_text(rows, encoding="ascii", newline="\n")
        if self.areas:
            (folder / f"{self.name}areas.xml").write_text(self._areas(), encoding="ascii", newline="\n")


def _dds(pixel, size=256):
    """DXT1 without smaller copies, as the client's own ground pictures."""
    out = b"DDS " + struct.pack("<7I44x", 124, 0x81007, size, size, size * size // 2, 0, 0)
    out += struct.pack("<2I4s5I", 32, 4, b"DXT1", 0, 0, 0, 0, 0) + struct.pack("<5I", 0x1000, 0, 0, 0, 0)

    def pack565(c):
        return int(c[0]) >> 3 << 11 | int(c[1]) >> 2 << 5 | int(c[2]) >> 3

    blocks = []
    for bz in range(0, size, 4):
        for bx in range(0, size, 4):
            block = [[min(255, max(0, v)) for v in pixel(bx + i, bz + k)] for k in range(4) for i in range(4)]
            order = sorted(block, key=sum)
            dark, light = order[0], order[-1]
            a, b = pack565(light), pack565(dark)
            if a < b:
                a, b, light, dark = b, a, dark, light
            bits = 0
            if a != b:
                span = [p - q for p, q in zip(light, dark)]
                length = sum(s * s for s in span) or 1
                for number, c in enumerate(block):
                    t = sum((p - q) * s for p, q, s in zip(c, dark, span)) / length
                    bits |= (1, 3, 2, 0)[min(3, max(0, round(t * 3)))] << 2 * number
            blocks.append(struct.pack("<2HI", a, b, bits))
    return out + b"".join(blocks)
