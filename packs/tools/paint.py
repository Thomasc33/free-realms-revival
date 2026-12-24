"""Painting tools for the look packs: everything is drawn from numbers, nothing is read from the game.

Pictures are float arrays, height x width x 3 or 4, 0 to 1. Whatever is made with `wrap` fits to
itself at the edges, so it can be laid side by side.
"""

from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw
from scipy.ndimage import gaussian_filter
from scipy.spatial import cKDTree

Array = np.ndarray
Rng = np.random.Generator
Pair = tuple[float, float]


def rgb(code: str) -> Array:
    """'#7cb342' as three numbers."""
    return np.array([int(code[i : i + 2], 16) / 255 for i in (1, 3, 5)])


def mix(a: Array, b: Array | float, t: Array | float) -> Array:
    t = np.asarray(t, float)
    if t.ndim == 2:
        t = t[..., None]
    return np.asarray(a) * (1 - t) + np.asarray(b) * t


def smooth(low: float, high: float, x: Array) -> Array:
    t = np.clip((x - low) / (high - low), 0, 1)
    return t * t * (3 - 2 * t)


def ramp(x: Array, colours: list[Array]) -> Array:
    """Colours along 0 to 1."""
    x = np.clip(x, 0, 1) * (len(colours) - 1)
    at = np.minimum(x.astype(int), len(colours) - 2)
    table = np.array(colours)
    return mix(table[at], table[at + 1], x - at)


def steps(x: Array, count: int, soft: float = 0.35) -> Array:
    """Flat bands with a short blend between them: the look of a loaded brush."""
    x = np.clip(x, 0, 1) * count
    whole = np.floor(x)
    return np.clip((whole + smooth(0.5 - soft, 0.5 + soft, x - whole)) / count, 0, 1)


def ranks(a: Array) -> Array:
    """Each number's place in the order of size, from 0 to 1: every tone gets the same share."""
    place = np.empty(a.size)
    place[np.argsort(a, axis=None)] = np.arange(a.size)
    return place.reshape(a.shape) / (a.size - 1)


def noise(rng: Rng, h: int, w: int, size: float, stretch: Pair = (1, 1)) -> Array:
    """Soft cloudy noise from 0 to 1 that wraps; `size` is the size of a cloud in pixels."""
    n = gaussian_filter(
        rng.standard_normal((h, w)), (size * stretch[0], size * stretch[1]), mode="wrap"
    )
    return ranks(n)


def clouds(
    rng: Rng, h: int, w: int, size: float, layers: int = 3, stretch: Pair = (1, 1)
) -> Array:
    total = sum(noise(rng, h, w, size / 2**i, stretch) / 2**i for i in range(layers))
    return (total - total.min()) / (total.max() - total.min())


class Cells:
    """Stones, scales, facets: which cell each pixel is in, how far its edge is, and its middle."""

    def __init__(
        self,
        rng: Rng,
        h: int,
        w: int,
        count: int,
        relax: int = 3,
        squash: float = 1.0,
        wobble: float = 0.0,
        wobble_size: float = 20,
    ) -> None:
        self.h, self.w, self.count = h, w, count
        p = rng.random((count, 2)) * (h, w)
        y, x = np.mgrid[0:h, 0:w].astype(float)
        if wobble:
            dy, dx = (noise(rng, h, w, wobble_size) - 0.5 for _ in range(2))
            y, x = y + dy * wobble, x + dx * wobble
        self.scale = np.array([squash, 1.0])
        flat = np.stack([y.ravel(), x.ravel()], 1)
        for _ in range(relax):
            _, owner = self._near(p, flat[::17], 1)
            shift = (flat[::17] - p[owner] + (h / 2, w / 2)) % (h, w) - (h / 2, w / 2)
            n = np.maximum(np.bincount(owner, minlength=count), 1)
            p = (
                p
                + np.stack(
                    [np.bincount(owner, shift[:, i], count) / n for i in (0, 1)], 1
                )
            ) % (h, w)
        self.points = p
        far, owner = self._near(p, flat, 2)
        self.id = owner[:, 0].reshape(h, w)
        # From the pixel to the line between its two nearest middles.
        a, b = (self._shift(p[owner[:, i]], flat) for i in (0, 1))
        gap = np.linalg.norm(a - b, axis=1)
        self.edge = (
            (far[:, 1] ** 2 - far[:, 0] ** 2) / (2 * np.maximum(gap, 1e-6))
        ).reshape(h, w)
        self.dy, self.dx = (-a[:, i].reshape(h, w) for i in (0, 1))

    def _shift(self, points: Array, flat: Array) -> Array:
        size = np.array([self.h, self.w])
        return ((points - flat + size / 2) % size - size / 2) * self.scale

    def _near(self, points: Array, flat: Array, k: int) -> tuple[Array, Array]:
        size = np.array([self.h, self.w])
        around = np.concatenate(
            [
                (points + (i * self.h, j * self.w)) * self.scale
                for i in (-1, 0, 1)
                for j in (-1, 0, 1)
            ]
        )
        far, at = cKDTree(around).query((flat % size) * self.scale, k=k, workers=4)
        return far, at % len(points)

    def each(self, rng: Rng, low: float = 0.0, high: float = 1.0) -> Array:
        """One random number for each cell, over the picture."""
        return rng.uniform(low, high, self.count)[self.id]


def relief(height: Array, strength: float = 1.0) -> Array:
    """Light from the upper left on a height map that wraps: about -1 to 1."""
    gy = np.roll(height, -1, 0) - np.roll(height, 1, 0)
    gx = np.roll(height, -1, 1) - np.roll(height, 1, 1)
    return np.tanh((gy + gx) * strength * 0.5)


class Canvas:
    """Shapes drawn three times too big and then made smaller, so edges are clean."""

    def __init__(
        self, h: int, w: int, wrap: tuple[bool, bool] = (True, True), ss: int = 3
    ) -> None:
        self.h, self.w, self.ss, self.wrap = h, w, ss, wrap
        self.image = Image.new("RGBA", (w * ss, h * ss))
        self.draw = ImageDraw.Draw(self.image)

    def shape(self, points: Array, colour: Array, alpha: float = 1.0) -> None:
        """A filled outline of (x, y) points. What crosses an edge comes in at the other side."""
        p = np.asarray(points, float)
        fill = tuple(int(np.clip(c, 0, 1) * 255) for c in (*colour, alpha))
        low, high = p.min(0), p.max(0)
        xs = [
            i
            for i in (-1, 0, 1)
            if (i == 0 or self.wrap[1])
            and high[0] + i * self.w > 0
            and low[0] + i * self.w < self.w
        ]
        ys = [
            i
            for i in (-1, 0, 1)
            if (i == 0 or self.wrap[0])
            and high[1] + i * self.h > 0
            and low[1] + i * self.h < self.h
        ]
        for i in xs:
            for j in ys:
                self.draw.polygon(
                    [tuple(q) for q in (p + (i * self.w, j * self.h)) * self.ss], fill
                )

    def stroke(
        self, points: Array, widths: Array, colour: Array, alpha: float = 1.0
    ) -> None:
        """A line whose width changes along the way, as from a brush."""
        p = np.asarray(points, float)
        along = np.gradient(p, axis=0)
        along /= np.maximum(np.linalg.norm(along, axis=1, keepdims=True), 1e-6)
        side = (
            np.stack([-along[:, 1], along[:, 0]], 1)
            * (np.asarray(widths, float) / 2)[:, None]
        )
        self.shape(np.concatenate([p + side, (p - side)[::-1]]), colour, alpha)

    def dot(
        self,
        x: float,
        y: float,
        r: float,
        colour: Array,
        alpha: float = 1.0,
        squash: float = 1.0,
        turn: float = 0.0,
    ) -> None:
        t = np.linspace(0, 2 * np.pi, 20, endpoint=False)
        a, b = np.cos(t) * r, np.sin(t) * r * squash
        self.shape(
            np.stack(
                [
                    x + a * np.cos(turn) - b * np.sin(turn),
                    y + a * np.sin(turn) + b * np.cos(turn),
                ],
                1,
            ),
            colour,
            alpha,
        )

    def done(self) -> Array:
        # Strip by strip, because the big ground pictures would fill the memory.
        out = np.empty((self.h, self.w, 4))
        whole = np.asarray(self.image)
        for y in range(0, self.h, 256):
            a = whole[y * self.ss : (y + 256) * self.ss].astype(float) / 255
            a = np.dstack([a[..., :3] * a[..., 3:], a[..., 3]])
            out[y : y + 256] = a.reshape(-1, self.ss, self.w, self.ss, 4).mean((1, 3))
        out[..., :3] /= np.maximum(out[..., 3:], 1e-6)
        return out

    def over(self, below: Array, shadow: float = 0.0, reach: int = 3) -> Array:
        """The shapes on top of `below`, with a soft shadow to the lower right."""
        top = self.done()
        if shadow:
            cast = gaussian_filter(
                np.roll(top[..., 3], (reach, reach), (0, 1)), reach * 0.7, mode="wrap"
            )
            below = below * (1 - shadow * cast[..., None])
        return mix(below, top[..., :3], top[..., 3])


def curve(
    start: Pair, angle: float, length: float, bend: float, count: int = 8
) -> Array:
    """Points along a line that bends evenly; angle 0 points right, -90 degrees points up."""
    t = np.linspace(0, 1, count)
    turn = angle + bend * t
    step = length / (count - 1)
    x = start[0] + np.concatenate([[0], np.cumsum(np.cos(turn[:-1]) * step)])
    y = start[1] + np.concatenate([[0], np.cumsum(np.sin(turn[:-1]) * step)])
    return np.stack([x, y], 1)


def leaf_outline(
    start: Pair, angle: float, length: float, width: float, bend: float = 0.0
) -> tuple[Array, Array]:
    """A pointed leaf: its outline and its middle line."""
    mid = curve(start, angle, length, bend, 12)
    along = np.gradient(mid, axis=0)
    along /= np.maximum(np.linalg.norm(along, axis=1, keepdims=True), 1e-6)
    side = np.stack([-along[:, 1], along[:, 0]], 1)
    t = np.linspace(0, 1, 12)
    half = (np.sin(np.pi * t**0.75) * width / 2)[:, None]
    return np.concatenate([mid + side * half, (mid - side * half)[::-1]]), mid


def spread(colour: Array, alpha: Array, reach: float = 24) -> Array:
    """Carry the colour of the shapes into the see-through part, so far-away copies get no dark rim."""
    weight = alpha.copy()
    total = colour * alpha[..., None]
    out, seen = colour.copy(), alpha > 0.5
    for size in (1, 3, 8, reach):
        w = gaussian_filter(weight, size)
        c = (
            np.stack([gaussian_filter(total[..., i], size) for i in range(3)], -1)
            / np.maximum(w, 1e-5)[..., None]
        )
        new = (w > 0.02) & ~seen
        out[new], seen = c[new], seen | new
    mean = total.sum((0, 1)) / max(weight.sum(), 1e-6)
    out[~seen] = mean
    return np.dstack([out, alpha])


def under_the_sun(picture: Array, strength: float) -> Array:
    """Pull light colours down a little, so that sunlit places keep their drawing."""
    colour = picture[..., :3]
    light = colour.mean(-1, keepdims=True)
    lower = light / (1 + strength * light**1.2)
    out = np.clip(lower + (colour - light) * 0.95, 0, 1)
    return np.dstack([out, picture[..., 3:]])


def save(path: Path, picture: Array, alpha: Array | None = None) -> None:
    """A .png. Ground and walls carry their shine in the alpha channel, and always their own:
    the launcher would lend a picture without any the shine of the game's own."""
    a = np.clip(picture, 0, 1)
    if a.shape[2] == 3:
        shine = np.zeros(a.shape[:2]) if alpha is None else np.clip(alpha, 0, 0.9)
        a = np.dstack([a, np.broadcast_to(shine, a.shape[:2])])
    out = (a * 255 + 0.5).astype("uint8")
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(out, "RGBA").save(path, optimize=True)
