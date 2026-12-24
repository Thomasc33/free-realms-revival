"""Paint the outfit pack: python3 packs/tools/plus_outfits.py [--only NAME ...] [--out DIR]

Needs numpy, scipy and Pillow. Draws the cloth pictures and the small item pictures. Where a sleeve
or a pocket sits in a cloth picture is a fact about the game's clothing shape; all paint is ours.
Places are fractions of the picture: x to the right, y down.
"""

import argparse
import logging
import zlib
from collections.abc import Callable
from concurrent.futures import ProcessPoolExecutor
from functools import partial
from pathlib import Path

import numpy as np
from paint import (
    Canvas,
    clouds,
    curve,
    mix,
    noise,
    ramp,
    relief,
    rgb,
    save,
    smooth,
    spread,
    steps,
    under_the_sun,
)
from PIL import Image

log = logging.getLogger(__name__)
Rng = np.random.Generator
Picture = np.ndarray
Box = tuple[float, float, float, float]
Points = list[tuple[float, float]]
# A new file is named after its pack, so that two packs never collide.
PREFIX = "plus_outfits_oddjobs_"
ROOT = Path(__file__).resolve().parent.parent / "plus-outfits-oddjobs"

CREAM = "#8f7f62 #c4b48e #e4d8b4 #f6eed6"
TEAL = "#0f3c46 #1c5c66 #2f7f86 #5cabaa"
MUSTARD = "#6e4410 #a36c1a #cf9630 #ecc25e"
LEATHER = "#3e2012 #6a3a1e #94582e #c08650"
NIGHT = "#10142e #1c2450 #2c3a74 #4c60a4"
PLUM = "#2e1236 #4c2058 #6e347c #9a5ca6"
BRASS = "#6a4612 #a87820 #dcb044 #fbe694"
LILAC = "#5c4a86 #8672b4 #ac9cd2 #d2c8ec"
WHITE = "#8c98a8 #bcc6d0 #e0e6ea #fafcfc"
ORANGE = "#8a3208 #c8560e #f0861e #fcb850"
YELLOW = "#94620a #d29a10 #f4c828 #fde678"
RED = "#5c1018 #941c24 #c83434 #ea6c5c"
SKY = "#2c6496 #4a8ec0 #78b6de #b2dcf2"
LEAF = "#28461c #42682a #648e3c #94b85c"
STRAW = "#7c5c22 #ac8636 #d6b258 #f2dc92"
TWEED = "#3c3024 #5c4a36 #7c684c #a08c6a"
INK = rgb("#2a2030")


def tones(text: str) -> list[np.ndarray]:
    return [rgb(code) for code in text.split()]


class Sheet:
    """One cloth picture: cloth is laid in boxes, then drawn on."""

    def __init__(self, name: str, n: int) -> None:
        self.n = n
        self.rng = np.random.default_rng(zlib.crc32(name.encode()))
        self.picture = np.ones((n, n, 3)) * 0.5
        self.alpha = np.ones((n, n))
        self.canvas = Canvas(n, n, (False, False), 3)

    def _cut(self, box: Box) -> tuple[slice, slice]:
        x0, y0, x1, y1 = (round(v * self.n) for v in box)
        return slice(y0, y1), slice(x0, x1)

    def cloth(self, box: Box, colours: str, folds: float = 1.0) -> None:
        """Cloth with soft, brushed folds that hang down and sideways."""
        cut = self._cut(box)
        h, w = (s.stop - s.start for s in cut)
        n = self.n
        fold = clouds(self.rng, h + 64, w + 64, n / 11, 2, (0.75, 1.5))
        light = relief(fold, n / 26)[32:-32, 32:-32]
        weave = noise(self.rng, h, w, 1.1) - 0.5
        tone = 0.56 + folds * 0.24 * light + 0.05 * weave
        down = np.linspace(0.05, -0.07, h)[:, None]
        self.picture[cut] = ramp(steps(tone + down, 9, 0.45), tones(colours))

    def stripes(
        self, box: Box, colours: str, count: float, share: float, upright: bool
    ) -> None:
        """Woven bands that take the light of the cloth below."""
        cut = self._cut(box)
        h, w = (s.stop - s.start for s in cut)
        along = np.linspace(0, count, w if upright else h, endpoint=False) % 1
        band = smooth(0.0, 0.04, along) * (1 - smooth(share, share + 0.04, along))
        band = np.broadcast_to(band if upright else band[:, None], (h, w))
        below = self.picture[cut]
        level = below.mean(-1, keepdims=True) / max(below.mean(), 1e-6)
        colour = np.clip(tones(colours)[2] * level, 0, 1)
        self.picture[cut] = mix(below, colour, band)

    def shade(self, box: Box, amount: float, side: str) -> None:
        """Darker towards one side: under a collar, along a hem."""
        cut = self._cut(box)
        h, w = (s.stop - s.start for s in cut)
        if side in "td":
            t = np.linspace(1, 0, h)[:, None]
        else:
            t = np.linspace(1, 0, w)[None, :]
        t = t if side in "tl" else 1 - t
        fade = amount * np.broadcast_to(t**1.5, (h, w))
        self.picture[cut] = self.picture[cut] * (1 - fade[..., None])

    def hide(self, box: Box) -> None:
        self.alpha[self._cut(box)] = 0

    # Drawing, in fractions of the picture

    def line(
        self, points: Points, wide: float, colour: np.ndarray, dash: float = 0
    ) -> None:
        p = np.array(points, float) * self.n
        if not dash:
            self.canvas.stroke(p, np.full(len(p), wide * self.n), colour)
            return
        far = np.concatenate(
            [[0], np.cumsum(np.linalg.norm(np.diff(p, axis=0), axis=1))]
        )
        for start in np.arange(0, far[-1], dash * self.n * 1.8):
            at = np.array([start, min(start + dash * self.n, far[-1])])
            piece = np.stack([np.interp(at, far, p[:, i]) for i in (0, 1)], 1)
            if at[1] > at[0]:
                self.canvas.stroke(piece, [wide * self.n] * 2, colour)

    def area(self, points: Points, colour: np.ndarray) -> None:
        self.canvas.shape(np.array(points) * self.n, colour)

    def button(self, x: float, y: float, r: float, colours: str = BRASS) -> None:
        t, n = tones(colours), self.n
        for grow, colour, up in ((1.25, INK, 0), (1, t[1], 0), (0.78, t[2], 0.12)):
            self.canvas.dot(x * n, (y - up * r) * n, r * grow * n, colour)
        self.canvas.dot((x - r * 0.28) * n, (y - r * 0.38) * n, r * 0.24 * n, t[3])

    def pocket(self, box: Box, colours: str, flap: float = 0.3) -> None:
        x0, y0, x1, y1 = box
        t, mid = tones(colours), (x0 + x1) / 2
        low = y0 + (y1 - y0) * flap
        self.area([(x0, y0), (x1, y0), (x1, y1), (x0, y1)], t[1])
        e = 0.008
        self.area(
            [(x0 + e, y0), (x1 - e, y0), (x1 - e, y1 - e), (x0 + e, y1 - e)], t[2]
        )
        self.area([(x0, y0), (x1, y0), (x1, low), (mid, low + 0.02), (x0, low)], t[0])
        self.area(
            [(x0, y0), (x1, y0), (x1, low - e), (mid, low + 0.012), (x0, low - e)], t[2]
        )

    def draw(
        self,
        motif: Callable[..., None],
        x: float,
        y: float,
        size: float,
        *more: object,
        turn: float = 0.0,
        mirror: bool = False,
    ) -> None:
        pen = Pen(self.canvas, x * self.n, y * self.n, size * self.n, turn)
        if mirror:  # for a part that the model shows as in a looking glass
            pen.matrix = np.diag([1, -1]) @ pen.matrix
        motif(pen, *more)

    def scatter(
        self,
        motif: Callable[..., None],
        box: Box,
        gap: float,
        size: float,
        *more: object,
    ) -> None:
        """A printed pattern: rows of the motif, every second row shifted."""
        x0, y0, x1, y1 = box
        for j, y in enumerate(np.arange(y0 + gap / 2, y1, gap * 0.86)):
            for x in np.arange(x0 + gap * (0.5 if j % 2 else 1.0) / 2, x1, gap):
                push = self.rng.normal(0, gap * 0.05, 2)
                self.draw(
                    motif,
                    x + push[0],
                    y + push[1],
                    size * self.rng.uniform(0.9, 1.1),
                    *more,
                    turn=self.rng.normal(0, 0.25),
                )

    def flush(self) -> None:
        self.picture = self.canvas.over(self.picture, 0.3, max(2, self.n // 170))
        self.canvas = Canvas(self.n, self.n, (False, False), 3)

    def done(self) -> Picture:
        self.flush()
        return under_the_sun(np.dstack([self.picture, self.alpha]), 0.05)


class Pen:
    """Draws a motif about a middle, in units of its own size."""

    def __init__(
        self, canvas: Canvas, x: float, y: float, size: float, turn: float = 0.0
    ) -> None:
        self.canvas, self.at, self.size = canvas, np.array([x, y]), size
        c, s = np.cos(turn), np.sin(turn)
        self.turn, self.matrix = turn, np.array([[c, s], [-s, c]])

    def _to(self, points: Points | Picture) -> Picture:
        return np.asarray(points, float) @ self.matrix * self.size + self.at

    def area(self, points: Points | Picture, colour: np.ndarray) -> None:
        self.canvas.shape(self._to(points), colour)

    def dot(
        self, x: float, y: float, r: float, colour: np.ndarray, squash: float = 1.0
    ) -> None:
        p = self._to([(x, y)])[0]
        self.canvas.dot(*p, r * self.size, colour, 1, squash, self.turn)

    def line(
        self, points: Points | Picture, wide: float | Picture, colour: np.ndarray
    ) -> None:
        p = self._to(points)
        self.canvas.stroke(p, np.ones(len(p)) * np.asarray(wide) * self.size, colour)


# Motifs


def star(pen: Pen, colour: str = "#fbe694") -> None:
    a = np.arange(10) * np.pi / 5 - np.pi / 2
    r = np.where(np.arange(10) % 2, 0.22, 0.5)
    pen.area(np.stack([np.cos(a) * r, np.sin(a) * r], 1), rgb(colour))


def moon(pen: Pen, colour: str = "#fbe694") -> None:
    a = np.linspace(0.9, 2 * np.pi - 0.9, 20)
    outer = np.stack([np.cos(a), np.sin(a)], 1) * 0.5
    b = np.linspace(2 * np.pi - 1.25, 1.25, 20)
    inner = np.stack([0.2 + np.cos(b) * 0.4, np.sin(b) * 0.4], 1)
    pen.area(np.concatenate([outer, inner]), rgb(colour))


def cloud(pen: Pen, colour: str = "#f6fafc") -> None:
    under = rgb(colour) * 0.84
    puffs = ((-0.3, 0.05, 0.2), (-0.05, -0.1, 0.27), (0.24, 0.02, 0.22))
    for down, tone in ((0.05, under), (0, rgb(colour))):
        for x, y, r in puffs:
            pen.dot(x, y + down, r, tone)
        pen.area([(-0.42, 0.05), (0.4, 0.05), (0.4, 0.2 + down), (-0.42, 0.2 + down)], tone)  # fmt: skip


def zzz(pen: Pen, colour: str = "#fff6d8") -> None:
    for x, y, s in ((-0.25, 0.2, 0.42), (0.2, -0.2, 0.3)):
        z = [(x - s / 2, y - s / 2), (x + s / 2, y - s / 2), (x - s / 2, y + s / 2), (x + s / 2, y + s / 2)]  # fmt: skip
        for a, b in ((0, 1), (1, 2), (2, 3)):
            pen.line([z[a], z[b]], 0.1, rgb(colour))


def orange(pen: Pen) -> None:
    pen.dot(0, 0, 0.5, rgb("#e06c10"))
    pen.dot(0, 0, 0.43, rgb("#fff0c8"))
    for k in range(8):
        a = k * np.pi / 4 + 0.2
        tip = np.array([np.cos(a), np.sin(a)])
        side = np.array([-tip[1], tip[0]])
        pen.area(
            [tip * 0.07, tip * 0.33 + side * 0.13, tip * 0.39, tip * 0.33 - side * 0.13],
            rgb("#f79a28"),
        )  # fmt: skip


def splodge(pen: Pen) -> None:
    for x, y, r in ((0, 0, 0.3), (0.26, 0.1, 0.17), (-0.24, 0.14, 0.15), (0.05, -0.27, 0.13), (0.44, -0.22, 0.07)):  # fmt: skip
        pen.dot(x, y, r, rgb("#e8780c"))
    pen.dot(-0.08, -0.1, 0.09, rgb("#fcc060"))


def duck(pen: Pen, body: str = "#fcd22e", line: bool = False) -> None:
    """A bath duck that looks to the right. With `line`: as a child would draw it."""
    colour, beak = rgb(body), rgb("#ee7420")
    t = np.linspace(0, np.pi, 14)
    hull = np.stack([-0.08 + np.cos(t) * 0.42, 0.08 + np.sin(t) * 0.33], 1)
    body_line = np.concatenate([hull, [(-0.56, -0.12), (-0.3, 0.02)]])
    if line:
        pen.area((body_line - (-0.05, 0.1)) * 1.12 + (-0.05, 0.1), INK)
        pen.dot(0.18, -0.2, 0.29, INK)
        pen.area([(0.36, -0.32), (0.68, -0.2), (0.38, -0.04)], INK)
    pen.area(body_line, colour)
    pen.dot(0.18, -0.2, 0.24, colour)
    pen.area([(0.38, -0.27), (0.6, -0.19), (0.4, -0.1)], beak)
    pen.dot(0.24, -0.25, 0.045, INK)
    wing = curve((-0.34, 0.08), 0.7, 0.42, -1.5, 10)
    pen.line(wing, 0.06, colour * 0.72 if not line else INK)


def sock(pen: Pen, colours: str = RED, trim: str = "#f6eed6") -> None:
    t = tones(colours)
    leg = [(-0.2, -0.5), (0.14, -0.5), (0.14, 0.08), (0.42, 0.24), (0.44, 0.42), (0.3, 0.5), (0.02, 0.48), (-0.2, 0.28)]  # fmt: skip
    pen.area(np.array(leg) * 1.12, INK)
    pen.area(leg, t[2])
    for y in (-0.22, -0.06):
        pen.area([(-0.2, y), (0.14, y), (0.14, y + 0.07), (-0.2, y + 0.07)], rgb(trim))
    pen.area([(-0.2, -0.5), (0.14, -0.5), (0.14, -0.36), (-0.2, -0.36)], rgb(trim))
    pen.area([(0.42, 0.24), (0.44, 0.42), (0.3, 0.5), (0.22, 0.3)], rgb(trim))


def drop(pen: Pen, colour: str = "#5cb4e4") -> None:
    t = np.linspace(-0.6, np.pi + 0.6, 16)
    pen.area(
        np.concatenate(
            [np.stack([np.cos(t) * 0.28, 0.14 + np.sin(t) * 0.28], 1), [(0, -0.5)]]
        ),
        rgb(colour),
    )
    pen.dot(-0.09, 0.14, 0.07, rgb("#eaf6fc"))


def daisy(pen: Pen) -> None:
    for k in range(8):
        a = k * np.pi / 4
        pen.dot(np.cos(a) * 0.3, np.sin(a) * 0.3, 0.17, rgb("#fcfcf4"))
    pen.dot(0, 0, 0.2, rgb("#f4bc24"))


def label(pen: Pen) -> None:
    """A luggage label with a question mark: nobody knows whose it is."""
    pen.area([(-0.5, 0), (-0.28, -0.32), (0.5, -0.32), (0.5, 0.32), (-0.28, 0.32)], INK)
    pen.area([(-0.44, 0), (-0.25, -0.26), (0.44, -0.26), (0.44, 0.26), (-0.25, 0.26)], rgb("#f6e6b8"))  # fmt: skip
    pen.dot(-0.28, 0, 0.06, INK)
    a = np.linspace(np.pi, 2.45 * np.pi, 12)
    hook = np.stack([0.1 + np.cos(a) * 0.09, -0.09 + np.sin(a) * 0.08], 1)
    pen.line(np.concatenate([hook, [(0.1, 0.07)]]), 0.065, rgb("#b03a2a"))
    pen.dot(0.1, 0.165, 0.045, rgb("#b03a2a"))


def patch(pen: Pen, colours: str) -> None:
    t = tones(colours)
    box = np.array([(-0.5, -0.46), (0.48, -0.5), (0.5, 0.47), (-0.47, 0.5)])
    pen.area(box, t[1])
    pen.area(box * 0.9, t[2])
    for a, b in zip(box, np.roll(box, -1, 0)):
        for s in (0.1, 0.3, 0.5, 0.7, 0.9):
            p = a + (b - a) * s
            pen.line([p * 0.8, p * 1.12], 0.05, rgb("#f6eed6"))


# The clothes. The boxes are the parts of each shape.


def clerk_shirt() -> Picture:
    s = Sheet("clerk shirt", 512)
    s.cloth((0, 0, 0.79, 0.6), CREAM)
    s.stripes((0, 0, 0.79, 0.6), TEAL, 22, 0.28, True)
    s.cloth((0.79, 0, 1, 0.47), CREAM)
    s.stripes((0.79, 0, 1, 0.47), TEAL, 13, 0.28, False)
    s.cloth((0.95, 0, 1, 0.47), TEAL)
    s.cloth((0.79, 0.47, 1, 0.8), TEAL, 0.4)
    s.shade((0, 0.5, 0.79, 0.59), 0.35, "d")
    # Shoulder patches sit in the arm hole.
    s.cloth((0.17, 0.1, 0.33, 0.26), TEAL, 0.3)
    s.draw(label, 0.25, 0.18, 0.12)
    # The bag: flap, front, side and strap.
    s.cloth((0, 0.6, 0.45, 0.9), LEATHER, 0.7)
    s.cloth((0.45, 0.6, 0.85, 0.9), LEATHER, 0.7)
    s.cloth((0, 0.9, 1, 1), LEATHER, 0.3)
    light = tones(LEATHER)[3]
    for y in (0.925, 0.975):
        s.line([(0, y), (1, y)], 0.005, light, 0.014)
    for x0, x1 in ((0.025, 0.415), (0.475, 0.7)):
        frame = [(x0, 0.63), (x1, 0.63), (x1, 0.87), (x0, 0.87), (x0, 0.63)]
        s.line(frame, 0.006, light, 0.014)
    s.draw(label, 0.2, 0.75, 0.2, turn=0.12 - np.pi / 2)
    s.draw(duck, 0.59, 0.745, 0.17)
    s.button(0.36, 0.75, 0.018)
    # Front: a button row, a tie the colour of old marmalade, a pocket with pencils.
    s.line([(0.52, 0.16), (0.52, 0.58)], 0.05, tones(CREAM)[3])
    tie = tones(MUSTARD)
    s.area([(0.497, 0.14), (0.543, 0.14), (0.535, 0.18), (0.505, 0.18)], tie[0])
    s.area([(0.505, 0.18), (0.535, 0.18), (0.555, 0.44), (0.52, 0.485), (0.485, 0.44)], tie[1])  # fmt: skip
    s.area([(0.51, 0.18), (0.53, 0.18), (0.546, 0.435), (0.52, 0.47), (0.494, 0.435)], tie[2])  # fmt: skip
    for y in (0.23, 0.3, 0.37):
        s.line([(0.505, y + 0.025), (0.538, y)], 0.011, tie[0])
    for x, colour in ((0.615, "#c83434"), (0.635, "#2f7f86"), (0.655, "#ecc25e")):
        s.line([(x, 0.27), (x, 0.33)], 0.011, rgb(colour))
    s.pocket((0.59, 0.31, 0.69, 0.42), CREAM)
    s.draw(label, 0.435, 0.33, 0.085)
    return s.done()


def trousers(name: str, colours: str, belt: str) -> Sheet:
    """Front middle at the right, back middle at the left, the side seam between."""
    s = Sheet(name, 512)
    s.cloth((0, 0, 1, 1), colours, 1.1)
    s.shade((0, 0.72, 1, 1), 0.3, "d")
    s.cloth((0, 0, 1, 0.07), belt, 0.3)
    dark = tones(colours)[0]
    for x in (0.5,):
        s.line([(x, 0.08), (x, 1)], 0.006, dark)
        s.line([(x + 0.014, 0.08), (x + 0.014, 1)], 0.004, tones(colours)[3], 0.012)
    s.line([(0, 0.95), (1, 0.95)], 0.004, tones(colours)[3], 0.012)
    s.line([(0.66, 0.08), (0.6, 0.2)], 0.007, dark)
    s.line([(0.24, 0.15), (0.38, 0.15)], 0.008, dark)
    s.button(0.31, 0.17, 0.011, belt)
    return s


def clerk_trousers() -> Picture:
    s = trousers("clerk trousers", TEAL, LEATHER)
    s.button(0.885, 0.035, 0.026)
    s.draw(patch, 0.74, 0.55, 0.15, MUSTARD, turn=0.15)
    s.draw(label, 0.38, 0.23, 0.12, turn=1.3)
    return s.done()


def cap(name: str, crown: str, band: str, visor: str) -> Sheet:
    """The round cap with a short visor: its crown runs from the left (top) to the right (rim)."""
    s = Sheet(name, 256)
    s.cloth((0, 0, 1, 1), crown, 0.6)
    s.cloth((0, 0.1, 0.41, 0.6), visor, 0.3)
    s.cloth((0, 0, 0.58, 0.145), visor, 0.3)
    s.shade((0.06, 0, 0.58, 0.145), 0.4, "t")
    s.cloth((0.86, 0, 1, 1), band, 0.3)
    s.line([(0.86, 0), (0.86, 1)], 0.012, tones(band)[3])
    s.line([(0.56, 0), (0.56, 1)], 0.012, tones(band)[2])
    return s


def clerk_cap() -> Picture:
    s = cap("clerk cap", TEAL, MUSTARD, LEATHER)
    s.draw(label, 0.71, 0.86, 0.26, turn=np.pi / 2, mirror=True)
    return s.done()


def porter_jacket() -> Picture:
    s = Sheet("porter jacket", 512)
    s.cloth((0, 0, 1, 1), NIGHT)
    s.cloth((0, 0, 0.225, 0.55), PLUM, 1.2)
    s.scatter(star, (0.03, 0.04, 0.2, 0.52), 0.062, 0.034)
    s.draw(star, 0.216, 0.17, 0.13)
    s.line([(0.03, 0.518), (0.215, 0.518)], 0.02, tones(BRASS)[2])
    s.cloth((0, 0.56, 0.15, 1), PLUM, 0.5)
    # Sleeves run from the shoulder on the left to the cuff on the right.
    s.shade((0.25, 0, 0.98, 0.06), 0.4, "t")
    s.cloth((0.86, 0, 1, 0.36), PLUM, 0.4)
    s.line([(0.86, 0.01), (0.86, 0.355)], 0.012, tones(BRASS)[2])
    for y in (0.13, 0.19, 0.25):
        s.button(0.9, y, 0.013)
    # The front opens in the middle; the shirt shows at the neck.
    s.cloth((0.6, 0.37, 0.71, 0.6), CREAM, 0.2)
    mid = 0.655
    for way in (-1, 1):
        s.area([(mid, 0.72), (mid + way * 0.05, 0.4), (mid + way * 0.12, 0.42), (mid + way * 0.11, 0.56)], tones(PLUM)[2])  # fmt: skip
        s.line([(mid + way * 0.11, 0.56), (mid, 0.72)], 0.007, tones(BRASS)[2])
        for y in (0.76, 0.83, 0.9):
            s.button(mid + way * 0.055, y, 0.016)
    s.line([(mid, 0.72), (mid, 0.98)], 0.006, tones(NIGHT)[0])
    s.line([(0.17, 0.965), (0.98, 0.965)], 0.014, tones(BRASS)[2])
    s.draw(moon, 0.8, 0.72, 0.07)
    return s.done()


def porter_trousers() -> Picture:
    s = trousers("porter trousers", NIGHT, PLUM)
    s.line([(0.5, 0.07), (0.5, 1)], 0.034, tones(BRASS)[1])
    s.line([(0.5, 0.07), (0.5, 1)], 0.02, tones(BRASS)[2])
    s.button(0.885, 0.035, 0.026)
    return s.done()


def porter_hat() -> Picture:
    """The peaked hat: crown above, band in the middle, peak at the lower right."""
    s = Sheet("porter hat", 256)
    s.cloth((0, 0, 1, 1), NIGHT, 0.6)
    s.cloth((0, 0.45, 1, 0.66), PLUM, 0.3)
    s.line([(0, 0.62), (1, 0.56)], 0.018, tones(BRASS)[2])
    s.cloth((0.55, 0.66, 1, 1), PLUM, 0.2)
    s.draw(star, 0.02, 0.25, 0.3)
    s.scatter(star, (0.24, 0.05, 0.72, 0.42), 0.17, 0.07)
    s.scatter(star, (0.1, 0.72, 0.5, 0.95), 0.17, 0.07)
    return s.done()


def pyjama_top() -> Picture:
    s = Sheet("pyjama top", 512)
    s.cloth((0, 0, 1, 1), LILAC)
    s.scatter(moon, (0.01, 0.02, 0.99, 0.66), 0.13, 0.055)
    s.scatter(moon, (0.04, 0.72, 0.68, 0.98), 0.13, 0.055)
    s.flush()
    s.cloth((0.76, 0.7, 1, 1), NIGHT, 0.4)
    mid = 0.645
    s.line([(mid, 0.05), (mid, 0.69)], 0.052, tones(LILAC)[3])
    s.line([(mid + 0.027, 0.05), (mid + 0.027, 0.69)], 0.006, tones(LILAC)[0])
    for y in (0.14, 0.27, 0.4, 0.53):
        s.button(mid, y, 0.016, NIGHT)
    s.pocket((0.74, 0.24, 0.87, 0.38), NIGHT, 0.2)
    s.draw(zzz, 0.805, 0.32, 0.08)
    s.draw(cloud, 0.03, 0.3, 0.3)
    s.line([(0, 0.665), (1, 0.665)], 0.012, tones(NIGHT)[2])
    return s.done()


def pyjama_bottoms() -> Picture:
    s = trousers("pyjama bottoms", LILAC, NIGHT)
    s.scatter(moon, (0.01, 0.1, 0.99, 0.93), 0.13, 0.055)
    s.draw(patch, 0.72, 0.58, 0.14, NIGHT, turn=-0.1)
    s.draw(zzz, 0.72, 0.58, 0.09)
    for way in (-1, 1):
        s.line(curve_points(0.86, 0.06, way), 0.012, tones(CREAM)[3])
    return s.done()


def curve_points(x: float, y: float, way: int) -> Points:
    """One end of a drawstring."""
    return [tuple(p) for p in curve((x, y), np.pi / 2 - way * 0.35, 0.12, way * 0.5, 8)]


def nightcap() -> Picture:
    s = Sheet("nightcap", 256)
    s.cloth((0, 0, 1, 1), LILAC, 0.5)
    s.stripes((0.34, 0, 1, 1), NIGHT, 5, 0.42, True)
    s.cloth((0.34, 0, 0.45, 1), CREAM, 0.6)
    s.cloth((0, 0.67, 0.2, 1), CREAM, 0.5)
    s.cloth((0, 0, 0.34, 0.67), CREAM, 0.7)
    return s.done()


def inspector_coat() -> Picture:
    s = Sheet("inspector coat", 512)
    s.cloth((0, 0, 1, 1), WHITE)
    mid = 0.655
    s.line([(mid, 0.12), (mid, 0.69)], 0.007, tones(WHITE)[0])
    for way in (-1, 1):
        s.area([(mid, 0.3), (mid + way * 0.045, 0.05), (mid + way * 0.12, 0.06), (mid + way * 0.1, 0.17)], tones(ORANGE)[2])  # fmt: skip
        s.line([(mid + way * 0.1, 0.17), (mid, 0.3)], 0.006, tones(ORANGE)[0])
    s.area([(mid - 0.045, 0.05), (mid + 0.045, 0.05), (mid, 0.29)], rgb("#f4e2a0"))
    for y in (0.36, 0.46, 0.56):
        s.button(mid + 0.018, y, 0.014, ORANGE)
    s.pocket((0.74, 0.44, 0.88, 0.58), WHITE, 0.25)
    s.pocket((0.43, 0.44, 0.57, 0.58), WHITE, 0.25)
    s.draw(orange, 0.79, 0.26, 0.1)
    s.draw(orange, 0.018, 0.27, 0.24)
    for x, y, size in ((0.5, 0.33, 0.07), (0.86, 0.63, 0.06), (0.33, 0.5, 0.08), (0.45, 0.88, 0.07), (0.3, 0.8, 0.05), (0.08, 0.55, 0.06)):  # fmt: skip
        s.draw(splodge, x, y, size, turn=x * 9)
    s.cloth((0.55, 0.7, 0.62, 1), ORANGE, 0.4)
    # The doctor's listening tube of this shape has no use in a marmalade kitchen.
    for box in ((0.24, 0, 0.4, 0.215), (0.625, 0.7, 1, 1)):
        s.hide(box)
    return s.done()


def inspector_trousers() -> Picture:
    s = trousers("inspector trousers", ORANGE, LEATHER)
    s.stripes((0, 0.075, 1, 1), CREAM, 11, 0.14, True)
    s.stripes((0, 0.075, 1, 1), RED, 11, 0.14, False)
    s.button(0.885, 0.035, 0.026)
    return s.done()


def inspector_glasses() -> Picture:
    s = Sheet("inspector glasses", 256)
    s.cloth((0, 0, 1, 1), ORANGE, 0.4)
    s.scatter(star, (0, 0, 1, 1), 0.2, 0.07, "#fff0c8")
    return s.done()


def captain_coat() -> Picture:
    s = Sheet("captain coat", 512)
    s.cloth((0, 0, 1, 1), YELLOW, 1.2)
    mid, dark, blue = 0.553, tones(YELLOW)[0], tones(SKY)
    s.line([(mid, 0.04), (mid, 0.82)], 0.06, tones(YELLOW)[3])
    s.line([(mid + 0.03, 0.04), (mid + 0.03, 0.82)], 0.006, dark)
    for y in (0.14, 0.27, 0.4, 0.53):
        s.line([(mid - 0.045, y), (mid + 0.045, y)], 0.012, tones(CREAM)[2])
        s.line([(mid - 0.025, y), (mid + 0.025, y)], 0.026, tones(LEATHER)[1])
        s.line([(mid - 0.022, y - 0.003), (mid + 0.022, y - 0.003)], 0.012, tones(LEATHER)[3])  # fmt: skip
    for x in (0.4, 0.64):
        s.pocket((x, 0.44, x + 0.085, 0.57), YELLOW, 0.35)
    s.draw(duck, 0.185, 0.3, 0.19, "#fdf6e0")
    for x in (0.12, 0.185, 0.25):
        s.line(curve_wave(x, 0.41), 0.01, blue[1])
    s.scatter(drop, (0.02, 0.6, 0.72, 0.78), 0.075, 0.032)
    s.line([(0, 0.8), (0.73, 0.8)], 0.02, blue[2])
    s.cloth((0.73, 0.9, 1, 1), SKY, 0.4)
    s.cloth((0.75, 0, 0.83, 0.33), SKY, 0.4)
    s.cloth((0.83, 0.36, 1, 0.54), SKY, 0.4)
    return s.done()


def curve_wave(x: float, y: float) -> Points:
    t = np.linspace(-1, 1, 12)
    return [(x + a * 0.034, y + np.sin(a * np.pi) * 0.01) for a in t]


def captain_hat() -> Picture:
    s = Sheet("captain hat", 256)
    s.cloth((0, 0, 1, 1), YELLOW, 0.7)
    s.line([(0, 0.2), (1, 0.2)], 0.02, tones(SKY)[1])
    # The fold along the upper edge is the middle of the hat: it gets a duck's face.
    s.area([(0.0, 0.27), (0.13, 0.27), (0.1, 0.37), (0.03, 0.42)], tones(ORANGE)[2])
    for grow, colour in ((0.085, INK), (0.075, rgb("#fdfdf8")), (0.036, INK)):
        s.canvas.dot(0.16 * s.n, 0.5 * s.n, grow * s.n, colour)
    s.canvas.dot(0.148 * s.n, 0.48 * s.n, 0.013 * s.n, rgb("#fdfdf8"))
    for x in (0.4, 0.7):
        s.draw(drop, x, 0.55, 0.12)
    return s.done()


def boots(name: str, colours: str, trim: str) -> Sheet:
    s = Sheet(name, 256)
    s.cloth((0, 0, 1, 1), colours, 0.6)
    s.cloth((0, 0, 1, 0.09), trim, 0.3)
    s.cloth((0, 0.505, 0.79, 0.54), trim, 0.2)
    s.cloth((0.82, 0.51, 1, 0.9), TWEED, 0.2)
    s.shade((0, 0.36, 1, 0.5), 0.3, "d")
    return s


def captain_boots() -> Picture:
    s = boots("captain boots", RED, YELLOW)
    s.scatter(drop, (0, 0.12, 1, 0.42), 0.17, 0.085, "#fdf6e0")
    s.scatter(drop, (0.02, 0.6, 0.5, 0.96), 0.17, 0.085, "#fdf6e0")
    return s.done()


def gardener_shirt() -> Picture:
    """Front at the right with its middle at the left edge, back at the left."""
    s = Sheet("gardener shirt", 512)
    s.cloth((0, 0, 1, 1), SKY)
    s.scatter(cloud, (0.02, 0.04, 0.32, 0.62), 0.17, 0.11)
    s.scatter(cloud, (0.7, 0.1, 1.0, 0.62), 0.17, 0.11)
    s.scatter(cloud, (0.03, 0.72, 0.4, 0.97), 0.17, 0.09)
    s.flush()
    s.cloth((0.43, 0.68, 1, 1), CREAM)
    s.stripes((0.43, 0.68, 0.93, 1), LEAF, 9, 0.4, True)
    s.cloth((0.93, 0.68, 1, 1), LEAF, 0.4)
    for x0, x1 in ((0, 0.32), (0.65, 1)):
        s.line([(x0, 0.575), (x1, 0.575)], 0.022, tones(LEAF)[2])
        s.line([(x0, 0.575), (x1, 0.575)], 0.005, tones(CREAM)[3], 0.012)
    for y in (0.22, 0.33, 0.44):
        s.draw(daisy, 0.672, y, 0.045)
    s.cloth((0.25, 0, 0.4, 0.24), LEAF, 0.4)
    s.pocket((0.78, 0.38, 0.92, 0.52), LEAF, 0.2)
    s.draw(daisy, 0.82, 0.37, 0.065)
    s.draw(daisy, 0.88, 0.36, 0.055)
    return s.done()


def gardener_trousers() -> Picture:
    s = trousers("gardener trousers", LEAF, LEATHER)
    s.draw(patch, 0.73, 0.6, 0.17, SKY, turn=0.1)
    s.draw(cloud, 0.73, 0.6, 0.11)
    s.draw(patch, 0.25, 0.24, 0.12, YELLOW, turn=-0.15)
    s.draw(daisy, 0.58, 0.34, 0.07)
    s.button(0.885, 0.035, 0.026)
    return s.done()


def gardener_hat() -> Picture:
    s = Sheet("gardener hat", 512)
    s.cloth((0, 0, 1, 1), STRAW, 0.4)
    # Plaited straw.
    light, dark = tones(STRAW)[3], tones(STRAW)[0]
    for j, y in enumerate(np.arange(0, 1, 0.03)):
        for x in np.arange((j % 2) * 0.02, 1, 0.04):
            s.line([(x, y + 0.024), (x + 0.03, y + 0.004)], 0.012, light)
            s.line([(x + 0.004, y + 0.03), (x + 0.034, y + 0.01)], 0.003, dark)
    s.flush()
    s.cloth((0.28, 0.86, 1, 1), SKY, 0.4)
    s.scatter(cloud, (0.3, 0.885, 1, 1), 0.13, 0.08)
    s.cloth((0, 0, 1, 0.035), SKY, 0.2)
    s.draw(daisy, 0.45, 0.89, 0.11)
    s.draw(daisy, 0.85, 0.89, 0.11)
    return s.done()


def detective_coat() -> Picture:
    s = Sheet("detective coat", 512)
    s.cloth((0, 0, 1, 1), TWEED, 1.1)
    s.stripes((0, 0, 1, 1), MUSTARD, 13, 0.07, True)
    s.stripes((0, 0, 1, 1), TEAL, 13, 0.07, False)
    mid = 0.553
    s.line([(mid, 0.04), (mid, 0.82)], 0.007, tones(TWEED)[0])
    for y in (0.16, 0.27, 0.38):
        for way in (-1, 1):
            s.button(mid + way * 0.035, y, 0.014, LEATHER)
    s.line([(0, 0.455), (0.73, 0.455)], 0.045, tones(LEATHER)[1])
    s.line([(0, 0.455), (0.73, 0.455)], 0.034, tones(LEATHER)[2])
    s.button(mid, 0.455, 0.024)
    for x, y, colours, turn in (
        (0.42, 0.62, RED, 0.2),
        (0.66, 0.6, SKY, -0.2),
        (0.09, 0.62, YELLOW, 0.1),
        (0.27, 0.68, LILAC, -0.3),
        (0.86, 0.8, LEAF, 0.1),
    ):
        s.draw(sock, x, y, 0.12, colours, turn=turn)
    s.draw(sock, 0.18, 0.26, 0.2, ORANGE)
    s.cloth((0.75, 0, 0.83, 0.33), LEATHER, 0.4)
    s.cloth((0.73, 0.93, 1, 1), LEATHER, 0.4)
    s.cloth((0.83, 0.36, 1, 0.54), LEATHER, 0.4)
    return s.done()


def detective_hat() -> Picture:
    s = Sheet("detective hat", 256)
    s.cloth((0, 0, 1, 1), TWEED, 0.5)
    s.stripes((0, 0, 1, 0.42), MUSTARD, 8, 0.08, True)
    s.cloth((0, 0.4, 1, 0.52), RED, 0.3)
    s.draw(sock, 0.2, 0.42, 0.24, SKY)
    s.line([(0, 0.71), (1, 0.71)], 0.02, tones(LEATHER)[2])
    return s.done()


def detective_boots() -> Picture:
    s = boots("detective boots", LEATHER, SKY)
    # Both feet share one picture, so each foot wears two different socks, one above the other.
    cream = tones(CREAM)[3]
    s.cloth((0, 0, 1, 0.11), RED, 0.3)
    s.stripes((0, 0, 1, 0.11), CREAM, 13, 0.45, True)
    s.cloth((0, 0.11, 1, 0.23), SKY, 0.3)
    for k in range(24):
        s.button((k + 0.5) / 24, 0.145 + 0.05 * (k % 2), 0.012, YELLOW)
    s.line([(0, 0.11), (1, 0.11)], 0.012, tones(RED)[0])
    s.line([(0, 0.23), (1, 0.23)], 0.014, tones(LEATHER)[0])
    for y in (0.27, 0.32, 0.37, 0.42):
        s.line([(0.7, y), (0.8, y + 0.05)], 0.018, cream)
        s.line([(0.8, y), (0.7, y + 0.05)], 0.018, cream)
    for k in range(4):
        s.line([(0.24 + k * 0.06, 0.7), (0.27 + k * 0.06, 0.84)], 0.018, cream)
    return s.done()


def night_light() -> Picture:
    """A lantern: glass at the upper left, lid below it, foot at the bottom."""
    s = Sheet("night light", 256)
    s.cloth((0, 0, 1, 1), NIGHT, 0.6)
    n = s.n
    y, x = np.mgrid[0 : int(0.56 * n), 0 : int(0.53 * n)] / n
    far = np.hypot((x - 0.26) / 0.3, (y - 0.3) / 0.34)
    s.picture[: y.shape[0], : y.shape[1]] = ramp(1 - 0.75 * far, tones("#e07a1c #f8b43c #fde07c #fffbe0"))  # fmt: skip
    for at in (0.02, 0.265, 0.51):
        s.line([(at, 0), (at, 0.55)], 0.03, tones(NIGHT)[1])
        s.line([(at - 0.004, 0), (at - 0.004, 0.55)], 0.01, tones(NIGHT)[3])
    s.draw(moon, 0.145, 0.27, 0.15, "#c8641a")
    s.draw(star, 0.39, 0.22, 0.11, "#c8641a")
    s.draw(star, 0.37, 0.38, 0.07, "#c8641a")
    s.line([(0, 0.58), (1, 0.58)], 0.02, tones(BRASS)[2])
    s.line([(0, 0.79), (1, 0.79)], 0.02, tones(BRASS)[2])
    s.scatter(star, (0, 0.62, 1, 0.76), 0.14, 0.05)
    s.scatter(star, (0, 0.82, 1, 0.99), 0.14, 0.06)
    s.cloth((0.87, 0, 1, 0.56), BRASS, 0.3)
    return s.done()


CLOTHES: dict[str, Callable[[], Picture]] = {
    PREFIX + "clerk_cap": clerk_cap,
    PREFIX + "clerk_shirt": clerk_shirt,
    PREFIX + "clerk_trousers": clerk_trousers,
    PREFIX + "night_light": night_light,
    PREFIX + "porter_hat": porter_hat,
    PREFIX + "porter_jacket": porter_jacket,
    PREFIX + "porter_trousers": porter_trousers,
    PREFIX + "napper_cap": nightcap,
    PREFIX + "napper_top": pyjama_top,
    PREFIX + "napper_bottoms": pyjama_bottoms,
    PREFIX + "marmalade_glasses": inspector_glasses,
    PREFIX + "marmalade_coat": inspector_coat,
    PREFIX + "marmalade_trousers": inspector_trousers,
    PREFIX + "puddle_hat": captain_hat,
    PREFIX + "puddle_coat": captain_coat,
    PREFIX + "puddle_boots": captain_boots,
    PREFIX + "cloud_hat": gardener_hat,
    PREFIX + "cloud_shirt": gardener_shirt,
    PREFIX + "cloud_trousers": gardener_trousers,
    PREFIX + "sock_hat": detective_hat,
    PREFIX + "sock_coat": detective_coat,
    PREFIX + "sock_boots": detective_boots,
}


# The small pictures for the bag and the shop: shapes cut out of our own cloth.

N = 384
SHIRT = [(-0.25, -0.36), (-0.1, -0.43), (0.1, -0.43), (0.25, -0.36), (0.23, 0.4), (-0.23, 0.4)]  # fmt: skip
COAT = [(-0.2, -0.4), (-0.08, -0.46), (0.08, -0.46), (0.2, -0.4), (0.17, 0.0), (0.27, 0.46), (-0.27, 0.46), (-0.17, 0.0)]  # fmt: skip
SLEEVE = [(-0.24, -0.36), (-0.47, 0.12), (-0.34, 0.2), (-0.19, -0.1)]
SHORT = [(-0.24, -0.36), (-0.47, -0.08), (-0.34, 0.04), (-0.21, -0.12)]
LEGS = [(-0.21, -0.45), (0.21, -0.45), (0.3, 0.45), (0.05, 0.45), (0, -0.1), (-0.05, 0.45), (-0.3, 0.45)]  # fmt: skip
BOOT = [(-0.42, -0.4), (-0.16, -0.4), (-0.15, 0.1), (0.02, 0.22), (0.04, 0.38), (-0.42, 0.38)]  # fmt: skip


def dome(wide: float, top: float, low: float) -> Points:
    t = np.linspace(np.pi, 0, 24)
    return [(np.cos(a) * wide, low - np.sin(a) ** 0.7 * (low - top)) for a in t]


def brim(wide: float, y: float, thick: float) -> Points:
    t = np.linspace(0, 2 * np.pi, 32, endpoint=False)
    return [(np.cos(a) * wide, y + np.sin(a) * thick) for a in t]


def mirrored(points: Points) -> Points:
    return [(-x, y) for x, y in points]


# Picture name -> pieces from back to front: outline, cloth picture, the part of it that shows.
CUTS: dict[str, list[tuple[Points, str, Box]]] = {
    "clerk_cap": [(dome(0.36, -0.28, 0.12), "clerk_cap", (0.44, 0.3, 0.56, 0.62)), (brim(0.4, 0.17, 0.09), "clerk_cap", (0.02, 0.2, 0.3, 0.4))],
    "clerk_shirt": [(SHORT, "clerk_shirt", (0.8, 0.02, 0.98, 0.44)), (mirrored(SHORT), "clerk_shirt", (0.8, 0.02, 0.98, 0.44)), (SHIRT, "clerk_shirt", (0.34, 0.12, 0.7, 0.58))],
    "clerk_trousers": [(LEGS, "clerk_trousers", (0.54, 0.0, 0.99, 0.99))],
    "porter_hat": [(dome(0.42, -0.3, 0.08), "porter_hat", (0.02, 0.04, 0.72, 0.43)), (brim(0.34, 0.12, 0.09), "porter_hat", (0.1, 0.47, 0.9, 0.66)), (brim(0.3, 0.22, 0.08), "porter_hat", (0.6, 0.7, 0.95, 0.95))],
    "porter_jacket": [([(-0.2, -0.4), (0.2, -0.4), (0.4, 0.45), (-0.4, 0.45)], "porter_jacket", (0.03, 0.06, 0.2, 0.5)), (SLEEVE, "porter_jacket", (0.3, 0.03, 0.85, 0.33)), (mirrored(SLEEVE), "porter_jacket", (0.3, 0.03, 0.85, 0.33)), ([(x * 0.86, y) for x, y in SHIRT], "porter_jacket", (0.5, 0.4, 0.81, 0.98))],
    "porter_trousers": [(LEGS, "porter_trousers", (0.49, 0.0, 0.99, 0.99))],
    "napper_cap": [([(-0.36, 0.2), (-0.26, -0.2), (0.02, -0.42), (0.3, -0.3), (0.44, 0.1), (0.3, 0.02), (0.2, -0.08), (0.34, 0.2)], "napper_cap", (0.46, 0.02, 0.98, 0.98)), (brim(0.38, 0.24, 0.1), "napper_cap", (0.02, 0.05, 0.3, 0.6)), ([(x + 0.36, y) for x, y in brim(0.09, 0.14, 0.09)], "napper_cap", (0.02, 0.05, 0.3, 0.6))],
    "napper_top": [(SLEEVE, "napper_top", (0.05, 0.73, 0.6, 0.97)), (mirrored(SLEEVE), "napper_top", (0.05, 0.73, 0.6, 0.97)), (SHIRT, "napper_top", (0.43, 0.08, 0.86, 0.68))],
    "napper_bottoms": [(LEGS, "napper_bottoms", (0.54, 0.0, 0.99, 0.99))],
    "marmalade_coat": [(SLEEVE, "marmalade_coat", (0.05, 0.73, 0.55, 0.97)), (mirrored(SLEEVE), "marmalade_coat", (0.05, 0.73, 0.55, 0.97)), (COAT, "marmalade_coat", (0.42, 0.05, 0.89, 0.68))],
    "marmalade_trousers": [(LEGS, "marmalade_trousers", (0.54, 0.0, 0.99, 0.99))],
    "puddle_hat": [(dome(0.32, -0.32, 0.1), "puddle_hat", (0.3, 0.35, 0.98, 0.95)), (brim(0.45, 0.13, 0.12), "puddle_hat", (0.02, 0.02, 0.98, 0.19))],
    "puddle_coat": [(SLEEVE, "puddle_coat", (0.76, 0.6, 0.97, 0.9)), (mirrored(SLEEVE), "puddle_coat", (0.76, 0.6, 0.97, 0.9)), (COAT, "puddle_coat", (0.38, 0.05, 0.73, 0.82))],
    "puddle_boots": [(BOOT, "puddle_boots", (0.05, 0.0, 0.45, 0.46)), ([(x + 0.38, y + 0.05) for x, y in BOOT], "puddle_boots", (0.5, 0.0, 0.9, 0.46))],
    "cloud_hat": [(brim(0.47, 0.1, 0.17), "cloud_hat", (0.02, 0.04, 0.98, 0.52)), (dome(0.27, -0.24, 0.1), "cloud_hat", (0.33, 0.6, 0.98, 0.97))],
    "cloud_shirt": [(SLEEVE, "cloud_shirt", (0.45, 0.7, 0.98, 0.98)), (mirrored(SLEEVE), "cloud_shirt", (0.45, 0.7, 0.98, 0.98)), (SHIRT, "cloud_shirt", (0.66, 0.06, 0.99, 0.62))],
    "cloud_trousers": [(LEGS, "cloud_trousers", (0.54, 0.0, 0.99, 0.99))],
    "sock_hat": [(dome(0.3, -0.3, 0.1), "sock_hat", (0.02, 0.05, 0.6, 0.52)), (brim(0.43, 0.13, 0.1), "sock_hat", (0.02, 0.55, 0.98, 0.95))],
    "sock_coat": [(SLEEVE, "sock_coat", (0.76, 0.6, 0.97, 0.92)), (mirrored(SLEEVE), "sock_coat", (0.76, 0.6, 0.97, 0.92)), (COAT, "sock_coat", (0.38, 0.05, 0.73, 0.82))],
    "sock_boots": [(BOOT, "sock_boots", (0.55, 0.0, 0.95, 0.46)), ([(x + 0.38, y + 0.05) for x, y in BOOT], "sock_boots", (0.55, 0.0, 0.95, 0.46))],
}  # fmt: skip


def cut_out(name: str) -> Picture:
    out = np.zeros((N, N, 4))
    for outline, cloth, box in CUTS[name]:
        points = np.array(outline) * N * 0.98 + N / 2
        x0, y0 = np.maximum(np.floor(points.min(0)).astype(int), 0)
        x1, y1 = np.minimum(np.ceil(points.max(0)).astype(int), N)
        full = (CLOTHES[PREFIX + cloth]()[..., :3] * 255).astype("uint8")
        n = full.shape[0]
        piece = Image.fromarray(full).crop([int(v * n) for v in box])
        piece = np.asarray(piece.resize((x1 - x0, y1 - y0), Image.LANCZOS)) / 255
        cloth_here = np.zeros((N, N, 3))
        cloth_here[y0:y1, x0:x1] = np.clip(piece * 1.12, 0, 1)
        rim, inner = (Canvas(N, N, (False, False), 2) for _ in range(2))
        rim.stroke(
            np.concatenate([points, points[:2]]), np.full(len(points) + 2, 15), INK
        )
        rim.shape(points, INK)
        for p in points:
            rim.dot(*p, 7.5, INK)
        inner.shape(points, INK)
        under, over = rim.done()[..., 3], inner.done()[..., 3]
        light = np.linspace(1.12, 0.84, N)[None, :, None]
        out[..., :3] = mix(out[..., :3], INK, under)
        out[..., :3] = mix(out[..., :3], np.clip(cloth_here * light, 0, 1), over)
        out[..., 3] = np.maximum(out[..., 3], under)
    if name in ON_TOP:
        top = drawn(ON_TOP[name])
        out[..., :3] = mix(out[..., :3], top[..., :3], top[..., 3])
    return out


def cap_tag(pen: Pen) -> None:
    x, y = pen.at
    label(Pen(pen.canvas, x, y - 0.08 * pen.size, 0.34 * pen.size, -0.1))


def duck_face(pen: Pen) -> None:
    for way in (-1, 1):
        pen.dot(way * 0.12, -0.12, 0.085, INK)
        pen.dot(way * 0.12, -0.12, 0.072, rgb("#fdfdf8"))
        pen.dot(way * 0.1, -0.11, 0.035, INK)
    pen.area([(-0.1, -0.02), (0, -0.07), (0.1, -0.02), (0, 0.05)], INK)
    pen.area([(-0.075, -0.02), (0, -0.05), (0.075, -0.02), (0, 0.03)], rgb("#f0861e"))


ON_TOP = {"clerk_cap": cap_tag, "puddle_hat": duck_face}


def drawn(paint_it: Callable[[Pen], None], size: float = 0.86) -> Picture:
    canvas = Canvas(N, N, (False, False), 2)
    paint_it(Pen(canvas, N / 2, N / 2, N * size))
    return canvas.done()


def glasses_icon(pen: Pen) -> None:
    for grow, tone in ((0.05, INK), (0.0, tones(ORANGE)[2])):
        for x in (-0.25, 0.25):
            pen.dot(x, 0.02, 0.22 + grow, tone)
        pen.line([(-0.06, -0.04), (0.06, -0.04)], 0.07 + grow, tone)
        for way in (-1, 1):
            pen.line([(way * 0.44, -0.04), (way * 0.5, -0.2)], 0.06 + grow, tone)
    for x in (-0.25, 0.25):
        pen.dot(x, 0.02, 0.17, INK)
        pen.dot(x, 0.02, 0.145, rgb("#d6ecf4"))
        pen.line([(x - 0.07, 0.06), (x + 0.03, -0.07)], 0.035, rgb("#ffffff"))


def light_icon(pen: Pen) -> None:
    gold, night = tones(BRASS), tones(NIGHT)
    ring = [(np.cos(a) * 0.17, -0.3 + np.sin(a) * 0.17) for a in np.linspace(np.pi, 2 * np.pi, 16)]  # fmt: skip
    pen.line(ring, 0.09, INK)
    pen.line(ring, 0.045, gold[2])
    pen.dot(0, 0.06, 0.32, INK, 0.98)
    for r, tone in ((0.28, "#f0982c"), (0.23, "#fcc850"), (0.15, "#fff0b4")):
        pen.dot(0, 0.06, r, rgb(tone))
    for y, wide in ((-0.25, 0.2), (0.38, 0.26)):
        for grow, tone in ((0.035, INK), (0, night[2])):
            pen.area([(-wide - grow, y + 0.07 + grow), (-wide * 0.6 - grow, y - 0.07 - grow), (wide * 0.6 + grow, y - 0.07 - grow), (wide + grow, y + 0.07 + grow)], tone)  # fmt: skip
        pen.line([(-wide, y + 0.055), (wide, y + 0.055)], 0.03, gold[2])
    x, y = pen.at
    moon(Pen(pen.canvas, x, y + 0.06 * pen.size, 0.24 * pen.size), "#c8641a")


def jar_icon(pen: Pen) -> None:
    """A jam jar with a glow in it."""
    for r, tone in ((0.5, 0.10), (0.44, 0.16), (0.38, 0.25)):
        pen.canvas.dot(*(pen.at + (0, 0.05 * pen.size)), r * pen.size, rgb("#c8f07c"), tone)  # fmt: skip
    body = [(-0.2, -0.24), (0.2, -0.24), (0.29, -0.12), (0.29, 0.36), (0.22, 0.44), (-0.22, 0.44), (-0.29, 0.36), (-0.29, -0.12)]  # fmt: skip
    pen.area(np.array(body) * (1.13, 1.08) - (0, 0.005), INK)
    pen.area(body, rgb("#4c7c54"))
    for r, tone in ((0.25, "#86b850"), (0.19, "#c4e458"), (0.12, "#f4fcac")):
        pen.dot(0, 0.14, r, rgb(tone))
    for x, y in ((-0.17, -0.06), (0.18, 0.02), (0.13, 0.34), (-0.19, 0.3), (0.05, -0.12)):  # fmt: skip
        pen.dot(x, y, 0.024, rgb("#f8ffc8"))
    pen.line([(-0.22, -0.08), (-0.22, 0.28)], 0.04, rgb("#d8f0dc"))
    pen.area([(-0.27, -0.43), (0.27, -0.43), (0.27, -0.22), (-0.27, -0.22)], INK)
    pen.area([(-0.235, -0.395), (0.235, -0.395), (0.235, -0.255), (-0.235, -0.255)], rgb("#c83434"))  # fmt: skip
    for x in (-0.16, 0, 0.16):
        pen.line([(x, -0.395), (x, -0.255)], 0.05, rgb("#f6eed6"))


TEAR = [(0.04, -0.46), (-0.05, -0.32), (0.06, -0.18), (-0.06, -0.03), (0.05, 0.12), (-0.05, 0.27), (0.03, 0.44)]  # fmt: skip


def note_half(pen: Pen, way: int) -> None:
    edge = [(x + way * 0.02, y) for x, y in TEAR]
    side = way * 0.36
    paper = [*edge, (side, 0.42), (side, -0.44)]
    middle = np.mean(paper, 0)
    pen.area((np.array(paper) - middle) * 1.11 + middle, INK)
    pen.area(paper, rgb("#f2e2b4"))
    pen.line(edge, 0.025, rgb("#fffaea"))
    for k, y in enumerate((-0.3, -0.18, -0.06, 0.06, 0.18, 0.3)):
        far = side * (0.8 - 0.25 * (k == 5))
        wave = [(x, y + np.sin(x * 60) * 0.012) for x in np.linspace(way * 0.1, far, 12)]  # fmt: skip
        pen.line(wave, 0.026, rgb("#4a5a94"))


def note(way: int) -> Callable[[Pen], None]:
    def one(pen: Pen) -> None:
        shift = np.array([-way * 0.17 * pen.size, 0])
        note_half(Pen(pen.canvas, *(pen.at + shift), pen.size, way * 0.1), way)

    return one


def duck_icon(pen: Pen) -> None:
    """The duck somebody drew on the back of a form, in wax crayon."""
    paper = np.array([(-0.48, -0.42), (0.46, -0.46), (0.48, 0.42), (-0.45, 0.46)])
    pen.area(paper * 1.06, INK)
    pen.area(paper, rgb("#fbf6e4"))
    for y in (-0.28, -0.14, 0.0, 0.14, 0.28):
        pen.line([(-0.44, y), (0.44, y - 0.02)], 0.008, rgb("#b8d0e4"))
    x, y = pen.at
    duck(Pen(pen.canvas, x + 0.01 * pen.size, y - 0.02 * pen.size, pen.size * 0.7, -0.06), "#f8c81c", True)  # fmt: skip
    for k, shift in enumerate((0.0, 0.07)):
        wave = [(a, 0.31 + shift + np.sin(a * 22 + k * 2) * 0.022) for a in np.linspace(-0.38, 0.36, 30)]  # fmt: skip
        pen.line(wave, 0.024, rgb("#4a90cc"))


ICONS: dict[str, Callable[[], Picture]] = {
    **{name: partial(cut_out, name) for name in CUTS},
    "marmalade_glasses": partial(drawn, glasses_icon),
    "night_light": partial(drawn, light_icon),
    "glowing_jar": partial(drawn, jar_icon),
    "note_left": partial(drawn, note(-1)),
    "note_right": partial(drawn, note(1)),
    "drawn_duck": partial(drawn, duck_icon),
}


def paint(name: str, out: Path) -> str:
    """A cloth picture, or a small picture in the three sizes the client keeps."""
    if name in CLOTHES:
        save(out / "client" / f"{name}.png", CLOTHES[name]())
        return name
    icon = ICONS[name]()
    whole = Image.fromarray((spread(icon[..., :3], icon[..., 3]) * 255).astype("uint8"))
    for size in (128, 64, 32):
        small = np.asarray(whole.resize((size, size), Image.LANCZOS)) / 255
        save(out / "client" / f"{PREFIX}icon_{name}_{size}.png", small)
    return f"icon {name}"


def main() -> None:
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ask.add_argument("--only", nargs="*", default=[*CLOTHES, *ICONS])
    ask.add_argument("--out", type=Path, default=ROOT)
    ask.add_argument("--jobs", type=int, default=6)
    args = ask.parse_args()
    with ProcessPoolExecutor(args.jobs) as pool:
        for job in [pool.submit(paint, name, args.out) for name in args.only]:
            log.info(job.result())


if __name__ == "__main__":
    main()
