"""Paint Sanctuary in high detail: python3 packs/tools/plus_town.py [--only NAME ...] [--out DIR]

Needs numpy, scipy and Pillow 12. Writes packs/plus-town-sanctuary/client/*.dds: the ground 2048
pixels wide, all else two to four times the size of the game's own. The plain drawing comes from
plus_looks.py; here it gets its small detail. Where a leaf or a board sits in a picture of an object
is a fact about the game's shape; all paint is ours.
"""

import argparse
import logging
import zlib
from collections.abc import Callable
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
import plus_looks as plain
from detail import crisp, repaint, save_dds
from paint import (
    Array,
    Canvas,
    Cells,
    Rng,
    clouds,
    curve,
    leaf_outline,
    mix,
    noise,
    ramp,
    relief,
    rgb,
    smooth,
    spread,
    steps,
)

log = logging.getLogger(__name__)
ROOT = Path(__file__).resolve().parent.parent / "plus-town-sanctuary"
LOOK = plain.Look("painted")
Painted = tuple[Array, Array]
colours = plain.colours

PETAL = colours("#8c2c74 #c04494 #e472b0 #fcb4d4")
BELL = colours("#4a2c8c #7048bc #9c74dc #d0b4f8")
LILY = colours("#d0683c #f09454 #fcc07c #fff0c8")
GOLD = colours("#b8741c #e4a42c #fcd45c #fff4b0")
STEM = colours("#24582c #3c8038 #68a844 #a4d468")
FERN = colours("#144838 #1f6c48 #3c9854 #84c868")
CLAY = colours("#7c3420 #a84c2c #d07440 #f0a468")


# Ground, 2048 pixels


def specks(out: Array, rng: Rng, count: int, size: float, light: Array, dark: Array) -> Array:  # fmt: skip
    """Tiny pits, each with a lit lower edge."""
    h, w = out.shape[:2]
    c = Canvas(h, w, ss=2)
    for _ in range(count):
        x, y = rng.random(2) * (w, h)
        r, turn = size * rng.uniform(0.5, 1.5), rng.uniform(0, 3)
        c.dot(x + r * 0.35, y + r * 0.4, r, light, 0.35, 0.7, turn)
        c.dot(x, y, r, dark, 0.40, 0.7, turn)
    return c.over(out)


def cracks(out: Array, rng: Rng, count: int, long: float, dark: Array) -> Array:
    """Thin branching lines."""
    h, w = out.shape[:2]
    c = Canvas(h, w, ss=2)
    for _ in range(count):
        at, angle = rng.random(2) * (w, h), rng.uniform(0, 6.28)
        for k in range(rng.integers(2, 5)):
            step = long * rng.uniform(0.25, 0.6)
            line = curve(at, angle, step, rng.normal(0, 0.5), 6)
            thick = np.linspace(3.4 - 0.6 * k, 2.6 - 0.7 * k, 6).clip(0.7)
            c.stroke(line + 1.6, thick, dark * 0.5 + 0.5, 0.25)
            c.stroke(line, thick, dark, 0.65)
            if rng.random() < 0.5:
                side = curve(line[3], angle + rng.choice([-0.9, 0.9]), step * 0.5, 0.3, 5)  # fmt: skip
                c.stroke(side, np.linspace(1.8, 0.6, 5), dark, 0.55)
            at, angle = line[-1], angle + rng.normal(0, 0.7)
    return c.over(out)


def tuft(c: Canvas, rng: Rng, x: float, y: float, size: float, tones: list[Array]) -> None:  # fmt: skip
    for k in range(rng.integers(5, 9)):
        lean = (k - 3) * 0.24 + rng.normal(0, 0.12)
        blade = curve((x + (k - 3) * size * 0.07, y), -1.57 + lean, size * rng.uniform(0.6, 1.1), lean * 0.7, 8)  # fmt: skip
        tone = np.clip(rng.normal(0.6, 0.18), 0.1, 1)
        c.stroke(blade, np.linspace(size * 0.13, size * 0.02, 8), ramp(np.array(tone), tones))  # fmt: skip


def meadow(rng: Rng, dark: bool = False) -> Painted:
    n = 2048
    tones = LOOK["grass_dark" if dark else "grass"]
    out, _ = plain.grass(LOOK, rng, n, dark)
    c = Canvas(n, n, ss=2)
    for _ in range(3600):
        x, y = rng.random(2) * n
        tuft(c, rng, x, y, rng.uniform(16, 34), tones)
    # Clover in small families, and here and there a daisy no bigger than a thumb.
    for _ in range(46 if dark else 34):
        at = rng.random(2) * n
        for _ in range(rng.integers(5, 12)):
            x, y = at + rng.normal(0, 26, 2)
            r, turn = rng.uniform(4.5, 7), rng.uniform(0, 2)
            tone = np.array(rng.uniform(0.45, 0.85))
            for k in range(3):
                a = turn + k * 2.094
                px, py = x + np.cos(a) * r, y + np.sin(a) * r
                c.dot(px, py, r * 0.86, ramp(tone, tones))
                c.dot(px, py, r * 0.42, ramp(tone + 0.2, tones))
    for _ in range(26 if dark else 70):
        x, y = rng.random(2) * n
        r = rng.uniform(4, 6.5)
        for k in range(9):
            a = k * 0.698
            c.dot(x + np.cos(a) * r * 1.2, y + np.sin(a) * r * 1.2, r * 0.55, rgb("#f4f0dc"))  # fmt: skip
        c.dot(x, y, r * 0.7, rgb("#e8b830"))
    out = c.over(out, 0.35, 3)
    return repaint(out, rng, 1.0, 0.7), 0.03 + 0.12 * smooth(0.55, 0.9, out.mean(-1))


def soil(rng: Rng) -> Painted:
    n = 2048
    tones = LOOK["dirt"]
    out, shine = plain.dirt(LOOK, rng, n)
    grit = noise(rng, n, n, 2.2)
    out = out * (1 + 0.16 * (grit - 0.5))[..., None]
    out = cracks(out, rng, 60, 190, tones[0] * 0.55)
    c = Canvas(n, n, ss=2)
    for _ in range(2600):
        x, y = rng.random(2) * n
        r, turn = rng.uniform(2, 7), rng.uniform(0, 3)
        base = mix(ramp(np.array(rng.uniform(0.4, 0.95)), tones), rgb("#a49c8c"), rng.uniform(0, 0.6))  # fmt: skip
        c.dot(x, y, r, base * 0.66, 1, 0.75, turn)
        c.dot(x - r * 0.15, y - r * 0.2, r * 0.76, base, 1, 0.75, turn)
        c.dot(x - r * 0.3, y - r * 0.35, r * 0.3, base * 0.6 + 0.4, 1, 0.75, turn)
    for _ in range(90):
        x, y = rng.random(2) * n
        twig = curve((x, y), rng.uniform(0, 6.28), rng.uniform(26, 70), rng.normal(0, 0.5))  # fmt: skip
        c.stroke(twig, np.linspace(5, 2, 8), LOOK["bark"][0])
        c.stroke(twig - (0.6, 1.0), np.linspace(2.2, 0.8, 8), LOOK["bark"][3])
    for _ in range(50):
        x, y = rng.random(2) * n
        outline, mid = leaf_outline((x, y), rng.uniform(0, 6.28), rng.uniform(22, 40), 14, 0.4)  # fmt: skip
        tone = LOOK["flower"][rng.integers(1, 3)] * 0.8
        c.shape(outline, tone)
        c.stroke(mid, np.linspace(2, 0.8, 12), tone * 0.6)
    out = c.over(out, 0.5, 4)
    return repaint(out, rng, 1.0), shine


def paving(rng: Rng, n: int, count: int) -> Painted:
    """Street stones with worn edges, pits, cracks and small weeds between them."""
    c = Cells(rng, n, n, count, 4, 1.12, n / 40, n / 24)
    size = n / np.sqrt(count)
    dome = smooth(size * 0.03, size * 0.3, c.edge)
    body = smooth(size * 0.022, size * 0.05, c.edge)
    light = -(c.dx * 0.8 + c.dy) / size
    broad = clouds(rng, n, n, size / 3, 4, (0.7, 1.4))
    fine = noise(rng, n, n, size / 90)
    tone = np.array(LOOK["cobble"])[rng.integers(0, 5, count)][c.id]
    level = 0.50 + 0.22 * dome + 0.34 * light + 0.34 * (broad - 0.5) + c.each(rng, -0.11, 0.11)  # fmt: skip
    level = steps(level, 9, 0.42) + 0.07 * (fine - 0.5)
    # The worn rim: bright where it faces the light, dark on the other side.
    rim = smooth(size * 0.03, size * 0.055, c.edge) * smooth(size * 0.13, size * 0.07, c.edge)  # fmt: skip
    level = level + rim * np.tanh(light * 9) * 0.17
    level = np.clip(level, 0, 1)[..., None]
    stone = np.where(level < 0.5, tone * (0.5 + level), mix(tone, tone * 0.6 + 0.36, (level - 0.5) * 1.2))  # fmt: skip
    # Dust and lichen stay in patches.
    lichen = smooth(0.70, 0.78, clouds(rng, n, n, size / 7, 3))
    stone = mix(stone, stone * 0.6 + rgb("#b0b48c") * 0.36, lichen * 0.55)
    dot = size / 170
    stone = specks(stone, rng, count * 16, dot * 1.7, np.ones(3) * 0.8, np.ones(3) * 0.12)  # fmt: skip
    stone = cracks(stone, rng, count // 2, size * 0.7, rgb("#1c2830"))
    joint = LOOK["joint"][0] * (0.7 + 0.5 * fine[..., None])
    green = clouds(rng, n, n, n / 10)
    joint = mix(joint, rgb("#4a7a2c") * (0.7 + 0.6 * fine[..., None]), smooth(0.55, 0.66, green) * 0.9)  # fmt: skip
    out = mix(joint, stone, body)
    top = Canvas(n, n, ss=2)
    rows, cols = np.nonzero((c.edge < size * 0.02) & (green > 0.6))
    for k in rng.integers(0, max(len(rows), 1), count * 5 if len(rows) else 0):
        tuft(top, rng, cols[k], rows[k] + size * 0.03, size * rng.uniform(0.07, 0.15), LOOK["grass"])  # fmt: skip
    out = top.over(out, 0.4, max(2, int(size / 60)))
    return repaint(out, rng, n / 2048), 0.04 + 0.22 * dome * smooth(0.5, 0.9, level[..., 0])  # fmt: skip


def cliff(rng: Rng, n: int) -> Painted:
    out, shine = plain.rock(LOOK, rng, n)
    small = Cells(rng, n, n, 700, 1, 0.6, n / 30, n / 40)
    chip = small.each(rng, -1, 1) * 0.05 - (small.dx * 0.4 + small.dy) / n * 1.5
    out = out * (1 + chip)[..., None]
    grain = relief(clouds(rng, n, n, n / 90, 3, (0.7, 1.5)), 5)
    out = out * (1 + 0.07 * grain)[..., None]
    out = cracks(out, rng, 46, n * 0.12, LOOK["stone"][0] * 0.45)
    out = specks(out, rng, 1700, n / 900, np.ones(3) * 0.85, np.ones(3) * 0.1)
    return repaint(out, rng, n / 2048 + 0.25), shine


# Objects. Places are fractions of the picture: x to the right, y down.


class Board:
    """A picture that holds the parts of one object."""

    def __init__(self, h: int, w: int, back: Array) -> None:
        self.h, self.w = h, w
        self.back = np.ones((h, w, 3)) * back
        self.solid = np.zeros((h, w))
        self.canvas = Canvas(h, w, (False, False), 2)

    def cut(self, box: tuple[float, float, float, float]) -> tuple[slice, slice, int, int]:  # fmt: skip
        x0, y0, x1, y1 = box
        rows = slice(int(y0 * self.h), int(np.ceil(y1 * self.h)))
        cols = slice(int(x0 * self.w), int(np.ceil(x1 * self.w)))
        return rows, cols, rows.stop - rows.start, cols.stop - cols.start

    def fill(self, box: tuple[float, float, float, float], paint: Array) -> None:
        rows, cols, h, w = self.cut(box)
        self.back[rows, cols] = paint[:h, :w] if paint.ndim == 3 else paint
        self.solid[rows, cols] = 1

    def grid(self, box: tuple[float, float, float, float]) -> tuple[Array, Array]:
        """x and y from 0 to 1 inside a box."""
        _, _, h, w = self.cut(box)
        return np.meshgrid(np.linspace(0, 1, w), np.linspace(0, 1, h))

    def done(self, rng: Rng, amount: float = 0.8) -> Array:
        top = self.canvas.done()
        alpha = np.maximum(top[..., 3], self.solid)
        out = mix(self.back, top[..., :3], top[..., 3])
        out = spread(out, alpha, 30)[..., :3]
        return np.dstack([repaint(out, rng, 0.7, amount), alpha])


def big_leaf(
    c: Canvas,
    rng: Rng,
    start: tuple[float, float],
    angle: float,
    long: float,
    wide: float,
    tones: list[Array],
    ribs: int = 11,
) -> None:
    """A broad leaf with ribs, light between them and a wavy edge."""
    n = 40
    t = np.linspace(0, 1, n)
    mid = curve(start, angle, long, 0.0, n)
    way = np.array([np.cos(angle), np.sin(angle)])
    side = np.array([-way[1], way[0]])
    half = np.sin(np.pi * np.clip(t, 0, 1) ** 0.72) ** 0.8 * wide / 2
    wave = 1 + 0.035 * np.sin(t * ribs * 2 * np.pi)
    for grow, tone in ((1.0, 0.12), (0.95, 0.42), (0.80, 0.52)):
        up = mid + side * (half * wave * grow)[:, None]
        down = mid - side * (half * wave * grow)[:, None]
        c.shape(np.concatenate([up, down[::-1]]), ramp(np.array(tone), tones))
    for s in (1, -1):
        for k in range(ribs):
            at = 0.05 + 0.86 * k / ribs
            i = int(at * n)
            reach = half[min(i + 4, n - 1)] * 0.92
            root = mid[i]
            lit = curve(root + way * long * 0.030, angle + s * 1.0, reach * 0.98, -s * 0.35, 8)  # fmt: skip
            c.stroke(lit, np.array([1, 5, 8, 9, 8, 6, 3, 1]) * long / 330, ramp(np.array(0.63 + rng.normal(0, 0.04)), tones), 1.0)  # fmt: skip
            rib = curve(root, angle + s * 1.0, reach, -s * 0.35, 8)
            c.stroke(rib, np.linspace(long / 110, long / 420, 8), ramp(np.array(0.14), tones))  # fmt: skip
    c.stroke(mid, np.linspace(long / 38, long / 160, n), ramp(np.array(0.1), tones))
    c.stroke(mid - side * long / 260, np.linspace(long / 90, long / 400, n), tones[3])


def petal(x: Array, y: Array, rng: Rng, tones: list[Array], veins: int = 9) -> Array:
    """Colour of a petal: `y` runs from its tip (0) to its heart (1)."""
    h, w = x.shape
    soft = noise(rng, h, w, max(6, w / 14), (2.5, 0.7))
    vein = np.abs(np.sin((x - 0.5) * (0.6 + 0.4 * y) * veins * np.pi))
    tone = 0.80 - 0.62 * y**1.3 + 0.20 * (soft - 0.5) - 0.12 * smooth(0.22, 0.0, vein)
    out = ramp(steps(tone, 9, 0.45), tones)
    freckle = noise(rng, h, w, max(2.5, w / 60)) * smooth(0.35, 0.8, y)
    return mix(out, tones[0] * 0.8, smooth(0.80, 0.86, freckle) * 0.8)


def stem(x: Array, rng: Rng, tones: list[Array], lines: float = 5) -> Array:
    h, w = x.shape
    round_ = np.sin(np.pi * np.clip(x, 0, 1))
    grain = 0.5 + 0.5 * np.sin(x * lines * 6.28 + 2.5 * noise(rng, h, w, 20, (5, 0.6)))
    return ramp(steps(0.12 + 0.55 * round_ + 0.22 * grain, 8, 0.45), tones)


def glow_of(picture: Array, where: Array, size: tuple[int, int]) -> Array:
    """The grey picture that tells the client how strongly each place shines."""
    k = picture.shape[0] // size[0]
    light = np.clip(where * (0.25 + 0.85 * picture[..., :3].max(-1)), 0, 1)
    small = light.reshape(size[0], k, size[1], k).mean((1, 3))
    return np.dstack([small] * 4)


def trumpet_flower(rng: Rng) -> Painted:
    """sg_fairy_flora_01: pink petals, yellow cup, broad leaves."""
    n = 1024
    b = Board(n, n, FERN[1])
    for box in ((0.42, 0, 0.655, 0.40), (0.59, 0, 0.82, 0.385), (0.775, 0, 1, 0.41)):
        x, y = b.grid(box)
        b.fill(box, petal(x, y, rng, PETAL))
    box = (0.59, 0.385, 1, 0.525)
    x, y = b.grid(box)
    b.fill(box, petal(y, x, rng, PETAL))
    box = (0.415, 0.35, 0.59, 0.50)
    x, y = b.grid(box)
    far = np.hypot(x - 0.5, y - 0.5) * 2
    b.fill(box, ramp(steps(0.95 - 0.6 * far + 0.1 * np.sin(np.arctan2(y - 0.5, x - 0.5) * 12), 7), GOLD))  # fmt: skip
    for box in ((0.41, 0.54, 0.49, 1), (0.49, 0.51, 0.60, 1)):
        b.fill(box, stem(b.grid(box)[0], rng, STEM))
    box = (0.60, 0.525, 1, 1)
    x, y = b.grid(box)
    fold = 0.5 + 0.5 * np.cos(x * 6 * 2 * np.pi)
    b.fill(box, ramp(steps(0.92 - 0.55 * y + 0.22 * (fold - 0.5) + 0.10 * noise(rng, *x.shape, 14, (3, 1)), 9, 0.45), GOLD))  # fmt: skip
    big_leaf(b.canvas, rng, (0.2 * n, 0.70 * n), -np.pi / 2, 0.695 * n, 0.39 * n, FERN)
    for y in (0.777, 0.923):
        big_leaf(b.canvas, rng, (0.005 * n, y * n), 0.0, 0.39 * n, 0.135 * n, FERN, 9)
    out = b.done(rng)
    yy, xx = np.mgrid[0:n, 0:n] / n
    shine = np.where((xx > 0.6) & (yy > 0.525), 0.85, np.where((xx > 0.415) & (yy < 0.525), 0.42, 0.0))  # fmt: skip
    shine = shine + 0.10 * (xx < 0.41) * out[..., 3]
    return out, glow_of(out, shine, (512, 512))


def bell_flower(rng: Rng) -> Painted:
    """sg_fairy_flora_02: violet bells on a bent stem over long leaves."""
    n = 1024
    b = Board(n, n, FERN[1])
    for box, way in (((0.455, 0, 0.78, 0.515), 1), ((0.455, 0.525, 0.61, 0.815), -1)):
        x, y = b.grid(box)
        x = x if way > 0 else 1 - x
        fold = 0.5 + 0.5 * np.cos(y * 6 * 2 * np.pi)
        tone = 0.22 + 0.62 * x + 0.20 * (fold - 0.5) + 0.12 * (noise(rng, *x.shape, 12, (0.8, 3)) - 0.5)  # fmt: skip
        b.fill(box, ramp(steps(tone, 9, 0.45), BELL))
    for box, tones in (((0.62, 0.53, 0.775, 0.645), GOLD), ((0.67, 0, 0.785, 0.33), BELL)):  # fmt: skip
        x, y = b.grid(box)
        b.fill(box, petal(x, 1 - y, rng, tones, 5))
    box = (0.785, 0, 1, 1)
    x, y = b.grid(box)
    b.fill(box, mix(stem(x, rng, STEM, 6), stem(x, rng, BELL, 6), smooth(0.55, 0.05, y)[..., None]))  # fmt: skip
    big_leaf(b.canvas, rng, (0.228 * n, 0.995 * n), -np.pi / 2, 0.985 * n, 0.45 * n, FERN, 15)  # fmt: skip
    for x, y0, y1, wide in ((0.535, 0.985, 0.82, 0.145), (0.69, 0.985, 0.775, 0.16), (0.69, 0.765, 0.65, 0.15)):  # fmt: skip
        big_leaf(b.canvas, rng, (x * n, y0 * n), -np.pi / 2, (y0 - y1) * n, wide * n, STEM, 6)  # fmt: skip
    out = b.done(rng)
    yy, xx = np.mgrid[0:n, 0:n] / n
    bells = ((xx > 0.455) & (xx < 0.785) & (yy < 0.65)) * 0.6
    return out, glow_of(out, bells + 0.08 * (xx < 0.455) * out[..., 3], (512, 512))


def water_lily(rng: Rng) -> Painted:
    """sg_fairy_flora_03: a wide bowl of petals, leaves below, golden threads."""
    n = 1024
    b = Board(n, n, FERN[1])
    c = b.canvas
    big_leaf(c, rng, (0.715 * n, 0.22 * n), np.pi, 0.705 * n, 0.43 * n, FERN, 12)
    # The petal: a pointed oval from the left edge to its heart at the right.
    t = np.linspace(0, 1, 40)
    half = np.sin(np.pi * t**0.62) ** 0.7 * 0.268 * n
    xs, ym = (0.755 - 0.75 * t) * n, 0.72 * n
    for k in range(26):
        grow = 1 - k / 27
        tone = 0.86 - 0.60 * (k / 26) ** 0.8
        hx = 0.755 * n - (0.755 * n - xs) * (0.25 + 0.75 * grow)
        hy = half * grow
        c.shape(np.concatenate([np.stack([hx, ym + hy], 1), np.stack([hx, ym - hy], 1)[::-1]]), ramp(np.array(tone), LILY))  # fmt: skip
    for k in range(-7, 8):
        line = np.stack([xs[2:-3], ym + half[2:-3] * k / 8], 1)
        c.stroke(
            line,
            np.linspace(7, 1.5, len(line)),
            mix(LILY[2], LILY[1 if k % 2 else 3], 0.5),
        )
    box = (0.765, 0, 1, 1)
    x, y = b.grid(box)
    threads = stem((x * 4) % 1, rng, GOLD, 3)
    b.fill(box, mix(threads, stem(x, rng, STEM, 6), smooth(0.30, 0.75, y)[..., None]))
    out = b.done(rng)
    yy, xx = np.mgrid[0:n, 0:n] / n
    shine = np.where(xx > 0.765, 0.9 * smooth(0.6, 0.1, yy), np.where((yy > 0.45), 0.35, 0.0))  # fmt: skip
    return out, glow_of(out, shine * out[..., 3], (512, 512))


def below_the_tip(x: Array, y: Array) -> Array:
    """1 for the lamp, 0 for the pointed end of the arrow board, which share a corner of the picture."""
    return smooth(0.0, 0.004, y - 0.500 - (x - 0.757) * 1.258)


def lamp(rng: Rng) -> Painted:
    """sg_signpost_01: a twisted post, a leaf cap, a glowing fruit and a wooden arrow."""
    n = 1024
    k = np.random.default_rng(rng.integers(1 << 30))
    b = Board(n, n, LOOK["bark"][1])
    wood = LOOK["wood"]
    b.fill((0, 0, 0.275, 1), crisp(plain.bark(LOOK, k, 512, 0.45, 5)[0], 2)[:, :282])
    box = (0.275, 0, 0.72, 0.43)
    x, y = b.grid(box)
    dx, dy = (x - 0.44) * 0.445, (y - 0.515) * 0.43
    far, turn = np.hypot(dx, dy) / 0.21, np.arctan2(dy, dx)
    leafy = np.abs((turn / (2 * np.pi) * 7) % 1 - 0.5) * 2
    rays = np.abs(((turn * 7 / 6.283) % 1) - 0.5)
    vein = smooth(0.05, 0.015, rays)
    tone = 0.24 + 0.42 * far - 0.38 * leafy**4 + 0.14 * (noise(rng, *x.shape, 14) - 0.5)
    b.fill(box, mix(ramp(steps(tone, 9, 0.45), FERN), FERN[3], (vein * 0.35 * smooth(0.15, 0.4, far))[..., None]))  # fmt: skip
    box = (0.275, 0.43, 0.73, 0.525)
    b.fill(box, ramp(steps(0.2 + 0.6 * np.sin(np.pi * ((b.grid(box)[1] * 4) % 1)) + 0.2 * noise(rng, *b.grid(box)[0].shape, 5, (1, 5)), 7), GOLD))  # fmt: skip
    b.fill((0.275, 0.385, 0.355, 1), stem(b.grid((0.275, 0.385, 0.355, 1))[0], rng, LOOK["bark"], 3))  # fmt: skip
    # The arrow, its edge, and a small brass hook.
    b.fill((0.735, 0, 0.945, 0.64), crisp(plain.grain_wood(LOOK["wall"], k, 328, 108, False, 4), 2)[:, :216])  # fmt: skip
    b.fill((0.945, 0, 1, 1), crisp(plain.grain_wood(wood, k, 512, 29, False, 2), 2))
    b.fill((0.845, 0.64, 0.945, 1), stem(b.grid((0.845, 0.64, 0.945, 1))[0], rng, wood, 3))  # fmt: skip
    # The glowing fruit goes under the point of the arrow board, along the board's slanted edge.
    box = (0.355, 0.525, 0.853, 1)
    x, y = b.grid(box)
    far = np.hypot((x - 0.512) * 0.498, (y - 0.505) * 0.475) / 0.235
    turn = np.arctan2(y - 0.505, x - 0.512)
    rib = 0.5 + 0.5 * np.cos(turn * 9)
    swirl = noise(rng, *x.shape, 26)
    gold = ramp(
        steps(
            1.0 - 0.50 * far**1.4 + 0.14 * (rib - 0.5) * far + 0.18 * (swirl - 0.5),
            10,
            0.45,
        ),
        GOLD,
    )
    b.fill(box, mix(b.back[b.cut(box)[:2]], gold, below_the_tip(0.355 + x * 0.498, 0.525 + y * 0.475)))  # fmt: skip
    c = b.canvas
    # A painted arrow along the board: no words, so it suits every language.
    for w, colour in ((22, wood[0]), (13, rgb("#fdf0cc"))):
        c.stroke(np.array([(0.842, 0.10), (0.842, 0.47)]) * n, [w, w], colour)
        c.stroke(np.array([(0.806, 0.42), (0.842, 0.50), (0.878, 0.42)]) * n, [w, w, w], colour)  # fmt: skip
    for x, y in ((0.79, 0.045), (0.90, 0.045), (0.785, 0.30), (0.905, 0.30)):
        c.dot(x * n, y * n, 9, wood[0])
        c.dot(x * n - 2, y * n - 2, 6, GOLD[2])
    out = b.done(rng)
    yy, xx = np.mgrid[0:n, 0:n] / n
    fruit = smooth(0.30, 0.26, np.hypot(xx - 0.61, yy - 0.765)) * 0.9
    fruit = fruit * (xx > 0.355) * (xx < 0.853) * (yy > 0.525) * below_the_tip(xx, yy)
    return out, glow_of(out, fruit, (512, 512))


def tree_doors(rng: Rng) -> Painted:
    """sg_ayani_04: the doors and lit windows in the great trees."""
    n = 1024
    b = Board(n, n, LOOK["wood"][1])
    wood, wall = LOOK["wood"], LOOK["wall"]
    b.fill((0, 0, 0.41, 1), crisp(plain.planks(wood, rng, 512, 210, 3), 2))
    b.fill((0.41, 0, 0.62, 0.70), crisp(plain.grain_wood(wall, rng, 360, 108, False, 4), 2)[:717, :216])  # fmt: skip
    b.fill((0.62, 0, 1, 0.70), crisp(plain.bark(LOOK, rng, 512, 0.3, 6)[0], 2)[:717, :390])  # fmt: skip
    b.fill((0.41, 0.70, 1, 1), crisp(plain.grain_wood(wood, rng, 154, 304, True, 5), 2)[:308, :605])  # fmt: skip
    c = b.canvas
    glass = np.zeros((n, n))
    yy, xx = np.mgrid[0:n, 0:n] / n
    for x0, y0, x1, y1 in ((0.128, 0.405, 0.32, 0.70), (0.12, 0.745, 0.32, 0.945)):
        p = np.array([(x0, y0), (x1, y0), (x1, y1), (x0, y1)]) * n
        c.shape((p - p.mean(0)) * 1.10 + p.mean(0), wood[0])
        c.shape((p - p.mean(0)) * 1.05 + p.mean(0), wood[3])
        c.shape(p, GOLD[1])
        c.shape((p - p.mean(0)) * 0.86 + p.mean(0), GOLD[2])
        # A leaf sprig carved out of the shutter: a stem and pairs of leaves.
        cx, cy = p.mean(0)
        half = (y1 - y0) * n / 2
        c.stroke(np.array([(cx, cy + half), (cx + 5, cy), (cx, cy - half * 0.55)]), [15, 11, 6], wood[0])  # fmt: skip
        for k in range(4):
            at = (cx, cy + half * (0.72 - 0.38 * k))
            for way in (1, -1):
                leaf, _ = leaf_outline(at, -np.pi / 2 + way * 0.95, 74 - 9 * k, 34 - 3 * k, way * 0.35)  # fmt: skip
                c.shape(leaf, wood[0])
                c.shape((leaf - leaf.mean(0)) * 0.72 + leaf.mean(0), wood[2])
        leaf, _ = leaf_outline((cx, cy - half * 0.5), -np.pi / 2, 58, 30)
        c.shape(leaf, wood[0])
        glass += (xx > x0) & (xx < x1) & (yy > y0) & (yy < y1)
    # The round window: panes like the pieces of an orange.
    cx, cy = 0.622 * n, 0.31 * n
    a = np.linspace(-np.pi / 2, np.pi / 2, 40)
    for r, colour in ((0.302, wood[0]), (0.29, wood[2]), (0.25, wood[0]), (0.24, GOLD[1])):  # fmt: skip
        c.shape(np.concatenate([np.stack([cx + np.cos(a) * r * n, cy + np.sin(a) * r * n], 1), [(cx, cy)]]), colour)  # fmt: skip
    for i in range(5):
        t = np.linspace(-np.pi / 2 + i * np.pi / 5 + 0.05, -np.pi / 2 + (i + 1) * np.pi / 5 - 0.05, 9)  # fmt: skip
        ring = [np.stack([cx + np.cos(q) * r * n, cy + np.sin(q) * r * n], 1) for q, r in ((t, 0.222), (t[::-1], 0.06))]  # fmt: skip
        c.shape(np.concatenate(ring), GOLD[2 + i % 2])
    glass += (np.hypot(xx - 0.622, yy - 0.31) < 0.24) & (xx > 0.622)
    out = b.done(rng)
    shine = np.clip(glass, 0, 1) * smooth(0.45, 0.65, out[..., 0]) * 0.8
    glow = glow_of(out, shine, (256, 256))
    glow[..., 3] = 1
    return np.dstack([out[..., :3], np.ones((n, n))]), glow


def lily_pads(rng: Rng) -> Painted:
    """sg_lilypad_bridge_01: three pads, a post, a bud and roots."""
    h, w = 1024, 512
    b = Board(h, w, FERN[1])
    for x0, y0, x1, y1, cx, cy, turn0 in (
        (0, 0, 0.83, 0.44, 0.36, 0.18, 0.4),
        (0, 0.435, 0.78, 0.865, 0.385, 0.635, 2.5),
        (0.59, 0.30, 1, 0.515, 0.80, 0.405, 4.0),
    ):
        box = (x0, y0, x1, y1)
        x, y = b.grid(box)
        dx, dy = x * (x1 - x0) + x0 - cx, y * (y1 - y0) + y0 - cy
        size = (0.44, 0.23) if x0 < 0.5 else (0.215, 0.108)
        far, turn = np.hypot(dx / size[0], dy / size[1]), np.arctan2(dy, dx) - turn0
        rays = 15 if x0 < 0.5 else 11
        vein = np.abs(((turn / 6.283 * rays) % 1) - 0.5) * 2
        tone = 0.62 - 0.22 * far + 0.16 * vein + 0.22 * (clouds(rng, *x.shape, 40) - 0.5)  # fmt: skip
        pad = ramp(steps(tone, 9, 0.45), FERN)
        pad = mix(pad, FERN[3], (smooth(0.93, 1.0, 1 - vein) * smooth(1.0, 0.1, far) * 0.6)[..., None])  # fmt: skip
        pad = mix(pad, rgb("#b8783c"), (smooth(0.88, 0.96, far + 0.03 * np.sin(turn * 17)) * 0.55)[..., None])  # fmt: skip
        rows, cols, _, _ = b.cut(box)
        seen = far < 1.15
        there = b.back[rows, cols]
        there[seen] = pad[: there.shape[0], : there.shape[1]][seen]
    b.solid[:890] = 1
    b.fill((0.76, 0.52, 1, 0.87), crisp(plain.bark(LOOK, rng, 256, 0.5, 4)[0], 2)[:359, :123])  # fmt: skip
    box = (0.84, 0.03, 1, 0.215)
    x, y = b.grid(box)
    b.fill(box, petal((x * 2) % 1, y, rng, PETAL, 5))
    c = b.canvas
    c.shape([(0, 0.87 * h), (w, 0.87 * h), (w, h), (0, h)], np.zeros(3), 0.0)
    for k in range(13):
        y = (0.880 + 0.111 * (k + 0.5) / 13) * h
        root = curve((-4, y), 0.0, w * rng.uniform(0.75, 1.02), 0.0, 30)
        root[:, 1] += np.sin(np.linspace(0, rng.uniform(6, 14), 30) + k) * 2.4
        tone = rng.uniform(0.25, 0.75)
        c.stroke(root, np.linspace(9, 2, 30), ramp(np.array(tone), STEM))
        c.stroke(root - (0, 1.4), np.linspace(3, 0.8, 30), ramp(np.array(tone + 0.25), STEM))  # fmt: skip
    b.solid[890:] = 0
    out = b.done(rng)
    yy, xx = np.mgrid[0:h, 0:w].astype(float)
    yy, xx = yy / h, xx / w
    glow = glow_of(out, ((xx > 0.84) & (yy > 0.03) & (yy < 0.215)) * 0.7, (512, 256))
    glow[..., 3] = 1
    return out, glow


def reeds_and_pot(rng: Rng) -> Painted:
    """ss_deco_gr_01: tall grass on the left, a clay pot that lies on its side on the right."""
    n = 1024
    b = Board(n, n, STEM[1])
    c = b.canvas
    for x0, x1, top in ((0.005, 0.30, 0.31), (0.31, 0.60, 0.37)):
        for k in range(64):
            x = rng.uniform(x0 + 0.03, x1 - 0.03) * n
            long = (0.99 - top) * n * rng.uniform(0.5, 1.0)
            lean = rng.normal(0, 0.05)
            blade = curve((x, n - 1), -np.pi / 2 + lean, long, lean * 2.5, 18)
            blade[:, 0] = np.clip(blade[:, 0], x0 * n + 7, x1 * n - 7)
            tone = 0.12 + 0.72 * k / 64 + rng.normal(0, 0.06)
            wide = np.sin(np.linspace(0.9, np.pi - 0.06, 18)) * n * 0.021
            c.stroke(blade, wide, ramp(np.array(tone), STEM))
            c.stroke(blade - (wide[:, None] * [0.2, 0]), wide * 0.3, ramp(np.array(tone + 0.25), STEM))  # fmt: skip
    # The pot: its foot is left, its rim right.
    box = (0.625, 0.18, 1, 1)
    x, y = b.grid(box)
    grit = clouds(rng, *x.shape, 30)
    tone = 0.36 + 0.26 * np.sin(np.pi * np.clip(x, 0, 1)) + 0.26 * (grit - 0.5) + 0.05 * np.sin(x * 90 + 3 * grit)  # fmt: skip
    clay = ramp(steps(tone, 9, 0.45), CLAY)
    zig = np.abs(((y * 14) % 1) - 0.5) * 2
    for at, wide, colour in ((0.62, 0.075, "#fbe6bc"), (0.40, 0.03, "#3c8ca0"), (0.27, 0.03, "#fbe6bc")):  # fmt: skip
        line = np.abs(x - at - (0.07 * (zig - 0.5) if at > 0.6 else 0))
        clay = mix(clay, rgb(colour) * (0.8 + 0.3 * grit[..., None]), smooth(wide / 2, wide / 2 - 0.012, line)[..., None])  # fmt: skip
    clay = mix(clay, CLAY[0] * 0.7, (smooth(0.80, 0.815, x) * smooth(0.835, 0.82, x))[..., None])  # fmt: skip
    b.fill(box, clay)
    earth = crisp(plain.dirt(LOOK, rng, 256)[0], 1)
    b.fill((0.62, 0, 0.80, 0.18), ramp(0.3 + 0.3 * b.grid((0.62, 0, 0.80, 0.18))[0], CLAY))  # fmt: skip
    b.fill((0.80, 0, 1, 0.18), earth[:185, :205])
    return b.done(rng), np.zeros((0, 0))


def pot(rng: Rng, n: int) -> Array:
    """Glazed clay that repeats to the sides."""
    y, x = np.mgrid[0:n, 0:n] / n
    grit = clouds(rng, n, n, n / 6)
    tone = 0.62 - 0.34 * y + 0.24 * (grit - 0.5)
    out = ramp(steps(tone, 9, 0.45), CLAY)
    wave = 0.52 + 0.05 * np.sin(x * 4 * 2 * np.pi)
    out = mix(out, rgb("#fbe6bc") * (0.8 + 0.3 * grit[..., None]), smooth(0.045, 0.030, np.abs(y - wave)))  # fmt: skip
    for at in (0.36, 0.70):
        out = mix(out, rgb("#3c8ca0") * (0.8 + 0.3 * grit[..., None]), smooth(0.022, 0.012, np.abs(y - at)))  # fmt: skip
    return out


def flower_pot(rng: Rng) -> Array:
    """gl_planter_flowers: the pot above, the trumpet flower of the meadows below."""
    n = 512
    flower = trumpet_flower(rng)[0].reshape(n, 2, n, 2, 4)
    weight = flower[..., 3:]
    small = (flower[..., :3] * weight).sum((1, 3)) / np.maximum(
        weight.sum((1, 3)), 0.01
    )
    lower = np.dstack([spread(small, weight.mean((1, 3))[..., 0], 20)[..., :3], weight.mean((1, 3))])  # fmt: skip
    top = pot(rng, n)
    rim = np.linspace(1.15, 0.85, 112)[:, None, None]
    top[:112] = ramp(np.full((112, n), 0.55), CLAY) * rim
    top[108:114] *= 0.55
    return np.concatenate([np.dstack([repaint(top, rng, 0.7), np.ones((n, n))]), lower])


def scaffold(rng: Rng) -> Painted:
    """sh_scaffolding: boards, poles, rope and cut ends."""
    out = np.zeros((512, 512, 3))
    wall, wood = LOOK["wall"], LOOK["wood"]
    out[:, :90] = plain.grain_wood(wood, rng, 512, 90, False, 3)
    out[:, 90:242] = plain.grain_wood(wall, rng, 512, 152, False, 4)
    out[:, 242:306] = plain.grain_wood(wood, rng, 512, 64, False, 2)
    pole = plain.bark(LOOK, rng, 512, 0.1, 5)[0]
    out[:, 306:450] = pole[:, :144]
    out[:, 450:] = plain.grain_wood(wood, rng, 512, 62, False, 2)
    for x in (2, 90, 242, 306, 448):
        out[:, x : x + 4] *= 0.55
    y, x = np.mgrid[180:360, 450:512].astype(float)
    far = np.hypot((x - 481) / 30, (y - 260) / 80)
    ring = 0.5 + 0.5 * np.sin(far * 30)
    out[180:360, 450:] = mix(out[180:360, 450:], ramp(steps(0.45 + 0.35 * ring, 5), wall), smooth(1.0, 0.94, far))  # fmt: skip
    y, x = np.mgrid[400:470, 450:512].astype(float)
    rope = 0.5 + 0.5 * np.sin((x + y) * 0.75)
    out[400:470, 450:] = ramp(steps(0.25 + 0.6 * rope, 6), LOOK["wall3"])
    big = repaint(crisp(out, 2), rng)
    return np.dstack([big, np.ones(big.shape[:2])]), np.zeros((0, 0))


def finer(name: str, k: int, size: float = 1.0, see_through: bool = False) -> Callable[[Rng], Array]:  # fmt: skip
    """A drawing of plus_looks.py with `k` times the pixels and small brush marks."""

    def job(rng: Rng) -> Array:
        made = plain.PICTURES[name](LOOK, rng)
        picture, shine = made if isinstance(made, tuple) else (made, None)
        if shine is None:
            shine = picture[..., 3] if picture.shape[2] == 4 else np.zeros(picture.shape[:2])  # fmt: skip
        a = crisp(np.dstack([picture[..., :3], shine]), k)
        alpha = a[..., 3] if see_through else np.clip(a[..., 3], 0, 0.9)
        return np.dstack([repaint(a[..., :3], rng, size), alpha])

    return job


def solid(paint: Array) -> Array:
    return np.dstack([paint, np.ones(paint.shape[:2])])


def flat(job: Callable[..., Painted], *more: object) -> Callable[[Rng], Array]:
    def one(rng: Rng) -> Array:
        picture, shine = job(rng, *more)
        return np.dstack([picture, np.clip(shine, 0, 0.9)])

    return one


CUT = True  # the picture has see-through parts
PICTURES: dict[str, tuple[Callable[[Rng], Array], bool]] = {
    "sg_grass": (flat(meadow), False),
    "sg_grass_dark": (flat(meadow, True), False),
    "sg_dirt": (flat(soil), False),
    "sg_cobblestone": (flat(paving, 2048, 150), False),
    "sg_stone": (flat(cliff, 2048), False),
    "sg_rock_01": (flat(cliff, 1024), False),
    "sg_waterfall_rocks01": (flat(cliff, 1024), False),
    "sg_sidewalk_01": (flat(paving, 1024, 48), False),
    "sg_shop_sidewalk_trim": (finer("sg_shop_sidewalk_trim", 2, 0.6), False),
    "sg_tree_medium_01": (finer("sg_tree_medium_01", 2), False),
    "sg_tree_medium_02": (finer("sg_tree_medium_02", 2, 0.8, CUT), CUT),
    "sg_ayani_01": (finer("sg_ayani_01", 2), False),
    "sg_ayani_02": (finer("sg_ayani_02", 2), False),
    "sg_ayani_leaves": (finer("sg_ayani_leaves", 2, 0.8, CUT), CUT),
    "sg_tree_stump_01": (finer("sg_tree_stump_01", 2), False),
    "sg_tree_palm_long_01": (finer("sg_tree_palm_long_01", 2, 0.8, CUT), CUT),
    "ss_tree_palm_01": (finer("ss_tree_palm_01", 2, 0.8, CUT), CUT),
    **{
        f"flora_sg_{kind}": (finer(f"flora_sg_{kind}", 2, 0.5, CUT), CUT)
        for kind in ("grass", "grass_dark", "orange", "purple", "purple_dark")
    },
    "sg_shop_facades_01": (finer("sg_shop_facades_01", 2), False),
    "sg_shop_facades_02": (finer("sg_shop_facades_02", 2, 1.0, CUT), CUT),
    "sg_job_center_01": (finer("sg_job_center_01", 2), False),
    "sh_corral_01": (finer("sh_corral_01", 2, 0.8), False),
    "sg_bixie_fence_01": (finer("sg_bixie_fence_01", 2, 0.8), False),
    "sh_crate_barrel_combo_01": (finer("sh_crate_barrel_combo_01", 2, 0.7), False),
    "sh_bench_02": (finer("sh_bench_02", 2, 0.8), False),
    "sh_scaffolding": (lambda rng: scaffold(rng)[0], False),
    "gl_planter_01": (lambda rng: solid(repaint(pot(rng, 512), rng, 0.7)), False),
    "gl_planter_flowers": (flower_pot, CUT),
    "ss_deco_gr_01": (lambda rng: reeds_and_pot(rng)[0], CUT),
}
# Objects that come with a second picture, which tells what shines at night.
PAIRS: dict[str, tuple[Callable[[Rng], Painted], str]] = {
    "sg_fairy_flora_01": (trumpet_flower, "sg_fairy_flora_01_glow"),
    "sg_fairy_flora_02": (bell_flower, "sg_fairy_flora_02_glow"),
    "sg_fairy_flora_03": (water_lily, "sg_fairy_flora_03_glow"),
    "sg_signpost_01": (lamp, "sg_signpost_01_glow"),
    "sg_ayani_04": (tree_doors, "sg_ayani_04_glow"),
    "sg_lilypad_bridge_01": (lily_pads, "sg_lilypad_bridge_glow_01"),
}
BIG = [name for name, (job, _) in PICTURES.items() if name in ("sg_grass", "sg_grass_dark", "sg_dirt", "sg_cobblestone", "sg_stone")]  # fmt: skip


def paint(name: str, out: Path) -> tuple[str, int]:
    rng = np.random.default_rng(zlib.crc32(f"town {name}".encode()))
    folder = out / "client"
    if name in PAIRS:
        job, glow = PAIRS[name]
        picture, shine = job(rng)
        size = save_dds(folder / f"{name}.dds", picture, True)
        return name, size + save_dds(folder / f"{glow}.dds", shine)
    job, see_through = PICTURES[name]
    return name, save_dds(folder / f"{name}.dds", job(rng), see_through)


def main() -> None:
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ask.add_argument("--only", nargs="*", default=[*PICTURES, *PAIRS])
    ask.add_argument("--out", type=Path, default=ROOT)
    ask.add_argument("--jobs", type=int, default=4)
    args = ask.parse_args()
    total = 0
    # The big ones need much memory: two at a time.
    for names, jobs in (
        ([n for n in args.only if n in BIG], 2),
        ([n for n in args.only if n not in BIG], args.jobs),
    ):
        with ProcessPoolExecutor(jobs) as pool:
            for job in [pool.submit(paint, n, args.out) for n in names]:
                name, size = job.result()
                total += size
                log.info("%s %d KB", name, size // 1024)
    log.info("%.1f MB, about as much memory while playing", total / 1e6)


if __name__ == "__main__":
    main()
