"""The shapes of the home pack, built from numbers: frames, rugs, panels and the Welcome Clock.

A model is a list of triangles with places on one texture. `gltf` writes it for `tools/fr-models`,
which makes the client's files; `render` draws it for the small pictures and for a look without the game.
Pictures, rugs and panels lie on their backs, as the game's own do: the client turns the back of a
piece to the wall or floor it is put on. Metres, Y up; the clock and its parts look along +Z.
"""

import base64
import json
import math
from collections.abc import Iterable

import numpy as np
from paint import Array
from PIL import Image
from plus_home_art import OUTLINES, Point, inwards

ART, STRIP = 448 / 512, 480 / 512  # a picture's texture: the drawing above, the wood of its frame below
CELLS = 4  # the clock's texture is a board of 4 by 4 squares
BOARD = [*OUTLINES, "dial", "wood", "shingles", "front"]


class Model:
    def __init__(self) -> None:
        self.at: list[tuple[float, ...]] = []  # position, normal, texture place
        self.see_through = False

    def face(self, corners: list[tuple[float, ...]], places: list[Point]) -> None:
        """A flat shape with its corners in the order of a clock turned back, seen from outside."""
        p = np.asarray(corners, float)
        out = np.cross(p[1] - p[0], p[2] - p[0])
        out /= max(np.linalg.norm(out), 1e-9)
        for a, b, c in ((0, i, i + 1) for i in range(1, len(p) - 1)):
            self.at += [(*p[k], *out, *places[k]) for k in (a, b, c)]

    def moved(self, x: float = 0, y: float = 0, z: float = 0, turn: float = 0, size: float = 1) -> "Model":
        """A copy, turned about the axis it looks along, scaled and moved."""
        c, s, new = math.cos(turn), math.sin(turn), Model()
        new.at = [((a * c - b * s) * size + x, (a * s + b * c) * size + y, d * size + z, n * c - m * s, n * s + m * c, o, u, v)
                  for a, b, d, n, m, o, u, v in self.at]
        return new

    def add(self, other: "Model") -> None:
        self.at += other.at


def cell(name: str, u: float, v: float) -> Point:
    """A place in one square of the clock's board, a little inside its edge."""
    n = BOARD.index(name)
    return ((n % CELLS + 0.01 + 0.98 * u) / CELLS, (n // CELLS + 0.01 + 0.98 * v) / CELLS)


def box(m: Model, x0: float, x1: float, y0: float, y1: float, z0: float, z1: float, sides: str = "wood", front: str | None = None) -> None:
    def put(corners: list[tuple[float, float, float]], w: float, h: float, name: str) -> None:
        u, v = (1, 1) if name == front else (min(1, w), min(1, h))
        m.face(corners, [cell(name, *q) for q in ((0, v), (u, v), (u, 0), (0, 0))])

    w, h, d = x1 - x0, y1 - y0, z1 - z0
    put([(x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)], w, h, front or sides)
    put([(x1, y0, z0), (x0, y0, z0), (x0, y1, z0), (x1, y1, z0)], w, h, sides)
    put([(x1, y0, z1), (x1, y0, z0), (x1, y1, z0), (x1, y1, z1)], d, h, sides)
    put([(x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0)], d, h, sides)
    put([(x0, y1, z1), (x1, y1, z1), (x1, y1, z0), (x0, y1, z0)], w, d, sides)
    put([(x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1)], w, d, sides)


def picture(w: float, h: float) -> Model:
    """A frame with the drawing set back in it. Its top is towards -Z and its hook at the middle."""
    m, f, deep, inside = Model(), 0.085, 0.075, 0.03
    x, top, low = w / 2, -0.12, h - 0.12
    outer = [(-x, low), (x, low), (x, top), (-x, top)]
    inner = [(-x + f, low - f), (x - f, low - f), (x - f, top + f), (-x + f, top + f)]
    m.face([(a, inside, b) for a, b in inner], [(0, ART - 0.004), (1, ART - 0.004), (1, 0), (0, 0)])
    for i in range(4):
        j = (i + 1) % 4
        long = math.dist(outer[i], outer[j]) / 1.7
        a, b, c, d = outer[i], outer[j], inner[j], inner[i]
        m.face([(a[0], deep, a[1]), (b[0], deep, b[1]), (c[0], deep, c[1]), (d[0], deep, d[1])],
               [(0, 0.985), (long, 0.985), (long - 0.05, STRIP - 0.045), (0.05, STRIP - 0.045)])
        m.face([(a[0], 0, a[1]), (b[0], 0, b[1]), (b[0], deep, b[1]), (a[0], deep, a[1])], [(0, 0.99), (long, 0.99), (long, 0.97), (0, 0.97)])
        m.face([(d[0], deep, d[1]), (c[0], deep, c[1]), (c[0], inside, c[1]), (d[0], inside, d[1])], [(0, 0.90), (long, 0.90), (long, 0.89), (0, 0.89)])
    return m


def sheet(w: float, h: float, high: float) -> Model:
    """A rug or a panel."""
    m, x, z = Model(), w / 2, h / 2
    rim = [(-x, z), (x, z), (x, -z), (-x, -z)]
    places = [(0, 1), (1, 1), (1, 0), (0, 0)]
    m.face([(a, high, b) for a, b in rim], places)
    for i in range(4):
        a, b, p, q = rim[i], rim[(i + 1) % 4], places[i], places[(i + 1) % 4]
        m.face([(a[0], 0, a[1]), (b[0], 0, b[1]), (b[0], high, b[1]), (a[0], high, a[1])], [p, q, q, p])
    return m


def disc(r: float, high: float, count: int = 48) -> Model:
    m = Model()
    rim = [(math.cos(-t), math.sin(-t)) for t in np.linspace(0, 2 * math.pi, count, endpoint=False)]
    places = [(0.5 + a * 0.498, 0.5 + b * 0.498) for a, b in rim]
    # Triangles to the middle keep the light even.
    for i in range(count):
        j = (i + 1) % count
        a, b = rim[i], rim[j]
        m.face([(0, high, 0), (a[0] * r, high, a[1] * r), (b[0] * r, high, b[1] * r)], [(0.5, 0.5), places[i], places[j]])
        m.face([(a[0] * r, 0, a[1] * r), (b[0] * r, 0, b[1] * r), (b[0] * r, high, b[1] * r), (a[0] * r, high, a[1] * r)], [places[i], places[j], places[j], places[i]])
    return m


def ears(points: list[Point]) -> Iterable[tuple[int, int, int]]:
    """Cut an outline without holes into triangles."""
    p = np.asarray(points, float)
    left = list(range(len(p)))

    def turn(a: int, b: int, c: int) -> float:
        return float((p[b][0] - p[a][0]) * (p[c][1] - p[a][1]) - (p[b][1] - p[a][1]) * (p[c][0] - p[a][0]))

    while len(left) > 3:
        best = None
        for i in range(len(left)):
            a, b, c = left[i - 1], left[i], left[(i + 1) % len(left)]
            area = turn(a, b, c)
            if area <= 1e-9:
                if abs(area) <= 1e-9:
                    best = (i, None)
                    break
                continue
            if not any(turn(a, b, k) >= 0 and turn(b, c, k) >= 0 and turn(c, a, k) >= 0 for k in left if k not in (a, b, c)):
                best = (i, (a, b, c))
                break
        if best is None:
            raise ValueError("this outline crosses itself")
        if best[1]:
            yield best[1]
        left.pop(best[0])
    yield tuple(left)


def cut_out(name: str, high: float, deep: float) -> Model:
    """One part of the clock, cut from thick wood. It stands on the ground, or hangs by its middle."""
    m = Model()
    points = [(x / 256, y / 256) for x, y in OUTLINES[name]]
    if sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(points, points[1:] + points[:1], strict=True)) > 0:
        points = points[::-1]  # so that it turns the right way once Y points up
    low, tall = max(y for _, y in points), max(y for _, y in points) - min(y for _, y in points)
    size = high / tall
    flat = [((x - 0.5) * size, (low - y) * size) for x, y in points]
    places = [cell(name, x, y) for x, y in points]
    rim = [cell(name, x / 256, y / 256) for x, y in inwards([(x * 256, y * 256) for x, y in points], 3)]
    for a, b, c in ears(flat):
        m.face([(*flat[k], deep / 2) for k in (a, b, c)], [places[k] for k in (a, b, c)])
        m.face([(*flat[k], -deep / 2) for k in (c, b, a)], [places[k] for k in (c, b, a)])
    for i in range(len(flat)):
        j = (i + 1) % len(flat)
        a, b = flat[i], flat[j]
        m.face([(*a, -deep / 2), (*b, -deep / 2), (*b, deep / 2), (*a, deep / 2)], [rim[i], rim[j], rim[j], rim[i]])
    return m


def clock() -> Model:
    """All eight parts, back where they belong."""
    m = Model()
    box(m, -0.56, 0.56, 0, 0.14, -0.3, 0.3)
    box(m, -0.44, 0.44, 0.14, 1.28, -0.22, 0.2, front="front")
    box(m, -0.53, 0.53, 1.28, 1.36, -0.28, 0.28)
    box(m, -0.48, 0.48, 1.36, 2.3, -0.24, 0.22)
    z = 0.235
    ring = [(0.44 * math.cos(t), 1.83 + 0.44 * math.sin(t), z) for t in np.linspace(0, 2 * math.pi, 40, endpoint=False)]
    m.face(ring, [cell("dial", 0.5 + (x / 0.44) * 0.49, 0.5 - ((y - 1.83) / 0.44) * 0.49) for x, y, _ in ring])
    peak, eave, low, back, face = 2.86, 0.64, 2.2, -0.32, 0.36
    for s in (-1, 1):
        # Each half of the roof is a thick board: above, below and its two ends.
        a, b = (0, peak), (s * eave, low)
        under = [(0, peak - 0.1), (s * (eave - 0.04), low - 0.06)]
        top = [(a[0], a[1], face), (b[0], b[1], face), (b[0], b[1], back), (a[0], a[1], back)]
        places = [cell("shingles", *q) for q in ((0, 0), (0, 1), (0.9, 1), (0.9, 0))]
        m.face(top if s > 0 else top[::-1], places if s > 0 else places[::-1])
        lower = [(*under[0], back), (*under[1], back), (*under[1], face), (*under[0], face)]
        m.face(lower if s > 0 else lower[::-1], [cell("wood", *q) for q in ((0, 0), (0, 0.8), (0.7, 0.8), (0.7, 0))])
        for z0, ahead in ((face, 1), (back, -1)):
            end = [(*a, z0), (*under[0], z0), (*under[1], z0), (*b, z0)]
            m.face(end if s * ahead > 0 else end[::-1], [cell("wood", *q) for q in ((0, 0), (0.12, 0), (0.12, 0.9), (0, 0.9))])
        edge = [(*b, face), (*under[1], face), (*under[1], back), (*b, back)]
        m.face(edge if s > 0 else edge[::-1], [cell("wood", *q) for q in ((0, 0), (0.1, 0), (0.1, 0.7), (0, 0.7))])
    for z0, ahead in ((0.22, 1), (-0.24, -1)):
        gable = [(-0.5, 2.28, z0), (0.5, 2.28, z0), (0, 2.8, z0)]
        m.face(gable if ahead > 0 else gable[::-1], [cell("wood", *q) for q in ((0, 0.55), (1, 0.55), (0.5, 0))])
    m.add(cut_out("little_door", 0.31, 0.05).moved(-0.14, 2.3, 0.25))
    m.add(cut_out("cuckoo", 0.25, 0.05).moved(0.13, 2.33, 0.33))
    m.add(cut_out("chime", 0.24, 0.09).moved(0, 2.83, 0.05))
    m.add(cut_out("twelve", 0.105, 0.03).moved(0, 2.135, z + 0.02))
    m.add(cut_out("little_hand", 0.26, 0.02).moved(0, 1.83, z + 0.02, 0.95))
    m.add(cut_out("big_hand", 0.38, 0.02).moved(0, 1.83, z + 0.045, -0.85))
    m.add(cut_out("pendulum", 0.62, 0.05).moved(0.015, 0.4, 0.23, 0.02))
    m.add(cut_out("key", 0.34, 0.05).moved(0.365, 0.15, 0.33, 0.1))
    return m


PART_HIGH = {"big_hand": 1.0, "little_hand": 0.8, "twelve": 0.65, "pendulum": 1.0, "key": 0.95, "cuckoo": 0.75, "chime": 0.85, "little_door": 0.95}


def gltf(m: Model, material: str) -> str:
    """The model as one glTF text file, with points that are the same said once."""
    said: dict[tuple[float, ...], int] = {}
    order = [said.setdefault(tuple(round(c, 5) + 0.0 for c in p), len(said)) for p in m.at]
    points = np.array(list(said), "<f4")
    parts = [points[:, :3], points[:, 3:6], points[:, 6:8], np.array(order, "<u2")]
    if len(points) > 65535:
        raise ValueError("too many points for one model")
    data, views = b"", []
    for p in parts:
        raw = p.tobytes()
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(raw)})
        data += raw + bytes(-len(raw) % 4)
    low, high = points[:, :3].min(0).tolist(), points[:, :3].max(0).tolist()
    kinds = [("VEC3", 5126), ("VEC3", 5126), ("VEC2", 5126), ("SCALAR", 5123)]
    accessors = [{"bufferView": i, "componentType": c, "count": len(parts[i]), "type": t} for i, (t, c) in enumerate(kinds)]
    accessors[0] |= {"min": low, "max": high}
    return json.dumps({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "indices": 3, "material": 0}]}],
        "materials": [{"name": material}], "accessors": accessors, "bufferViews": views,
        "buffers": [{"byteLength": len(data), "uri": "data:application/octet-stream;base64," + base64.b64encode(data).decode()}],
    })  # fmt: skip


def render(m: Model, texture: Image.Image, size: int, yaw: float = 0.45, pitch: float = 0.25, lying: bool = False) -> Image.Image:
    """The model as somebody in front of it sees it. A lying one is stood up first."""
    p = np.array(m.at)
    at, out, uv = p[:, :3].copy(), p[:, 3:6].copy(), p[:, 6:8]
    if lying:
        at, out = (np.stack([a[:, 0], -a[:, 2], a[:, 1]], 1) for a in (at, out))
    cy, sy, cx, sx = math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch)
    turn = np.array([[1, 0, 0], [0, cx, -sx], [0, sx, cx]]) @ np.array([[cy, 0, sy], [0, 1, 0], [-sy, 0, cy]])
    at, out = at @ turn.T, out @ turn.T
    big, tex = size * 3, np.asarray(texture.convert("RGBA"), float) / 255
    low, high = at.min(0), at.max(0)
    k = big * 0.94 / max(high[0] - low[0], high[1] - low[1])
    x = big / 2 + (at[:, 0] - (low[0] + high[0]) / 2) * k
    y = big / 2 - (at[:, 1] - (low[1] + high[1]) / 2) * k
    depth, seen = np.full((big, big), -1e9), np.zeros((big, big, 4))
    for i in range(0, len(at), 3):
        a, b, c = i, i + 1, i + 2
        area = (x[b] - x[a]) * (y[c] - y[a]) - (y[b] - y[a]) * (x[c] - x[a])
        if area >= -1e-9:  # looks away
            continue
        x0, x1 = max(0, int(min(x[a], x[b], x[c]))), min(big, int(max(x[a], x[b], x[c])) + 2)
        y0, y1 = max(0, int(min(y[a], y[b], y[c]))), min(big, int(max(y[a], y[b], y[c])) + 2)
        gx, gy = np.meshgrid(np.arange(x0, x1) + 0.5, np.arange(y0, y1) + 0.5)
        wb = ((gx - x[a]) * (y[c] - y[a]) - (gy - y[a]) * (x[c] - x[a])) / area
        wc = ((x[b] - x[a]) * (gy - y[a]) - (y[b] - y[a]) * (gx - x[a])) / area
        wa = 1 - wb - wc
        z = wa * at[a, 2] + wb * at[b, 2] + wc * at[c, 2]
        u, v = (wa * uv[a, n] + wb * uv[b, n] + wc * uv[c, n] for n in (0, 1))
        inside = (wa >= -1e-6) & (wb >= -1e-6) & (wc >= -1e-6) & (z > depth[y0:y1, x0:x1])
        colour = tex[(np.mod(v, 1) * tex.shape[0]).astype(int) % tex.shape[0], (np.mod(np.where(u == 1, 0.9999, u), 1) * tex.shape[1]).astype(int) % tex.shape[1]]
        inside &= (colour[..., 3] > 0.5) | (not m.see_through)
        light = 0.72 + 0.3 * max(0.0, float(out[a] @ np.array([-0.35, 0.55, 0.76])))
        depth[y0:y1, x0:x1][inside] = z[inside]
        seen[y0:y1, x0:x1][inside] = np.dstack([np.clip(colour[..., :3] * light, 0, 1), np.ones(gx.shape)])[inside]
    seen[..., :3] *= seen[..., 3:]
    small: Array = seen.reshape(size, 3, size, 3, 4).mean((1, 3))
    small[..., :3] /= np.maximum(small[..., 3:], 1e-6)
    return Image.fromarray((small * 255 + 0.5).astype("uint8"), "RGBA")
