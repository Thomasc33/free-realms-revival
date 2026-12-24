"""Fine detail for the big pictures: more pixels, crisp edges, and small brush marks that follow
the drawing. Reads only pictures that our own programs painted. Also writes compressed .dds files.
"""

import struct
from io import BytesIO
from pathlib import Path

import numpy as np
from paint import Array, Rng
from PIL import Image, ImageDraw
from scipy.ndimage import gaussian_filter, maximum_filter, minimum_filter


def _enlarge(plane: Array, k: int) -> Array:
    pad = 8
    around = np.pad(plane, pad, mode="wrap").astype("float32")
    size = (around.shape[1] * k, around.shape[0] * k)
    big = np.asarray(Image.fromarray(around).resize(size, Image.BICUBIC), float)
    return big[pad * k : -pad * k, pad * k : -pad * k]


def crisp(picture: Array, k: int) -> Array:
    """`k` times as many pixels, with edges as sharp as if drawn at that size."""
    planes = []
    for i in range(picture.shape[2]):
        a = _enlarge(picture[..., i], k) if k > 1 else picture[..., i]
        soft = gaussian_filter(a, 0.8 * k, mode="wrap")
        low = minimum_filter(a, 2 * k + 1, mode="wrap")
        high = maximum_filter(a, 2 * k + 1, mode="wrap")
        planes.append(np.clip(a + 2.2 * (a - soft), low, high))
    return np.clip(np.stack(planes, -1), 0, 1)


def _dabs(size: tuple[int, int], points: Array, colours: Array, alpha: float) -> Array:
    """Many small brush marks at once; `points` is marks x corners x 2."""
    h, w = size
    image = Image.new("RGBA", (w * 2, h * 2))
    draw = ImageDraw.Draw(image)
    ink = np.column_stack(
        [np.clip(colours, 0, 1) * 255, np.full(len(colours), alpha * 255)]
    ).astype(int)
    low, high = points.min(1), points.max(1)
    for i in (-1, 0, 1):
        for j in (-1, 0, 1):
            move = np.array([i * w, j * h])
            seen = ((high + move > 0) & (low + move < (w, h))).all(1)
            shapes = (
                ((points[seen] + move) * 2).reshape(-1, 2 * points.shape[1]).tolist()
            )
            for shape, colour in zip(shapes, ink[seen].tolist(), strict=True):
                draw.polygon(shape, tuple(colour))
    out = np.asarray(image, "float32") / 255
    out[..., :3] *= out[..., 3:]
    return out.reshape(h, 2, w, 2, 4).mean((1, 3))


def repaint(picture: Array, rng: Rng, size: float = 1.0, amount: float = 1.0) -> Array:
    """Cover a picture with short brush marks along its own lines, big ones first."""
    h, w = picture.shape[:2]
    out = picture[..., :3].copy()
    light = gaussian_filter(out.mean(-1), 2.0 * size, mode="wrap")
    gy = np.roll(light, -1, 0) - np.roll(light, 1, 0)
    gx = np.roll(light, -1, 1) - np.roll(light, 1, 1)
    xx, yy, xy = (
        gaussian_filter(a, 5 * size, mode="wrap") for a in (gx * gx, gy * gy, gx * gy)
    )
    along = 0.5 * np.arctan2(2 * xy, xx - yy) + np.pi / 2
    form = np.array([(-1, 0), (-0.45, 1), (0.35, 0.85), (1, 0), (0.35, -0.85), (-0.45, -1)])  # fmt: skip
    for long, wide, differ, alpha, cover in (
        (26, 6.0, 0.028, 0.45, 0.45),
        (14, 2.8, 0.034, 0.45, 0.40),
        (9, 1.5, 0.040, 0.45, 0.22),
    ):
        long, wide = long * size, wide * size
        count = int(h * w * cover / (long * wide))
        at = rng.random((count, 2)) * (w, h)
        col, row = at.astype(int).T
        turn = along[row, col] + rng.normal(0, 0.16, count)
        way = np.stack([np.cos(turn), np.sin(turn)], 1)
        colour = picture[row, col, :3]
        # A mark does not cross the edge of what it is painted on.
        jump = np.zeros(count)
        for end in (-0.5, 0.5):
            x, y = (at + way * long * end).astype(int).T
            jump = np.maximum(jump, np.abs(picture[y % h, x % w, :3] - colour).max(-1))
        keep = jump < 0.10
        side = np.stack([-way[:, 1], way[:, 0]], 1)
        reach = long / 2 * rng.uniform(0.6, 1.2, count)
        thick = wide / 2 * rng.uniform(0.6, 1.2, count)
        marks = (
            at[:, None]
            + way[:, None] * (form[None, :, :1] * reach[:, None, None])
            + side[:, None] * (form[None, :, 1:] * thick[:, None, None])
        )
        shade = 1 + rng.normal(0, differ * amount, count) / np.maximum(colour.mean(-1), 0.15)  # fmt: skip
        layer = _dabs((h, w), marks[keep], (colour * shade[:, None])[keep], alpha)
        out = out * (1 - layer[..., 3:]) + layer[..., :3]
    return out


def _smaller(level: Array, cut_out: float | None) -> Array:
    """Half the size. See-through pictures keep the same share of solid pixels, so that leaves
    far away do not melt."""
    h, w = level.shape[:2]
    a = level[: h // 2 * 2 or 1, : w // 2 * 2 or 1]
    if h > 1:
        a = (a[0::2] + a[1::2]) / 2
    if w > 1:
        a = (a[:, 0::2] + a[:, 1::2]) / 2
    if cut_out is not None and min(a.shape[:2]) >= 4:
        at = np.quantile(a[..., 3], 1 - cut_out)
        if 0.05 < at < 0.95:
            a = a.copy()
            a[..., 3] = np.clip(a[..., 3] * 0.5 / at, 0, 1)
    return a


def save_dds(path: Path, picture: Array, see_through: bool = False) -> int:
    """DXT5 with all smaller copies, or DXT1 when the last channel is all solid."""
    level = np.clip(picture, 0, 1).astype("float32")
    kind = "DXT1" if level[..., 3].min() > 0.999 else "DXT5"
    cut = float((level[..., 3] > 0.5).mean()) if see_through else None
    h, w = level.shape[:2]
    body, count = b"", 0
    while True:
        store = BytesIO()
        Image.fromarray((level * 255 + 0.5).astype("uint8"), "RGBA").save(store, "DDS", pixel_format=kind)  # fmt: skip
        body += store.getvalue()[128:]
        count += 1
        if max(level.shape[:2]) == 1:
            break
        level = _smaller(level, cut)
    block = 8 if kind == "DXT1" else 16
    head = struct.pack("<7I44x", 124, 0xA1007, h, w, max(1, w // 4) * max(1, h // 4) * block, 0, count)  # fmt: skip
    head += struct.pack("<2I4s5I", 32, 4, kind.encode(), 0, 0, 0, 0, 0)
    head += struct.pack("<5I", 0x401008, 0, 0, 0, 0)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"DDS " + head + body)
    return len(body) + 128
