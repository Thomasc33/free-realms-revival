"""Paint the loading pictures: python3 packs/tools/plus_postcards.py [--only NAME ...] [--out DIR]

Needs numpy, scipy and Pillow. The game stretches each square picture over its window, so the scenes
are painted 16 by 10 and squeezed. Its own mascot, name and loading bar sit at the lower right: that
corner stays calm. No words in the pictures, so that they suit every language.
"""

import argparse
import logging
import zlib
from collections.abc import Callable
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
from detail import save_dds
from paint import Canvas, clouds, curve, mix, noise, ramp, rgb, smooth, steps
from PIL import Image
from plus_outfits import (
    BRASS,
    INK,
    LEATHER,
    NIGHT,
    PLUM,
    RED,
    SKY,
    Pen,
    cloud,
    daisy,
    duck,
    jar_icon,
    label,
    light_icon,
    moon,
    sock,
    star,
    tones,
)

log = logging.getLogger(__name__)
Rng = np.random.Generator
Picture = np.ndarray
ROOT = Path(__file__).resolve().parent.parent / "plus-ui-postcards"
W, H = 1600, 1000


class Scene:
    """A picture built from back to front."""

    def __init__(self, name: str, sky: str) -> None:
        self.rng = np.random.default_rng(zlib.crc32(name.encode()))
        down = np.linspace(0, 1, H)[:, None] * np.ones((1, W))
        wisps = clouds(self.rng, H, W, 90, 3, (0.35, 1.6)) - 0.5
        self.picture = ramp(steps(down + 0.16 * wisps, 14, 0.5), tones(sky))
        self.canvas = Canvas(H, W, (False, False), 2)

    def flush(self, shadow: float = 0.25) -> None:
        self.picture = self.canvas.over(self.picture, shadow, 7)
        self.canvas = Canvas(H, W, (False, False), 2)

    def pen(self, x: float, y: float, size: float, turn: float = 0.0) -> Pen:
        return Pen(self.canvas, x, y, size, turn)

    def glow(self, x: float, y: float, r: float, colour: str, much: float) -> None:
        self.flush()
        yy, xx = np.mgrid[0:H, 0:W]
        far = np.hypot(xx - x, yy - y) / r
        light = much * np.exp(-(far**2) * 2.2)
        self.picture = 1 - (1 - self.picture) * (1 - light[..., None] * rgb(colour))

    def hill(self, y: float, wave: float, colours: str, blades: int = 0) -> Picture:
        """A rolling hill down to the lower edge; returns its line."""
        self.flush()
        x = np.arange(W)
        phase = self.rng.uniform(0, 6, 3)
        line = y + wave * (
            np.sin(x / W * 5.1 + phase[0])
            + 0.45 * np.sin(x / W * 11 + phase[1])
            + 0.2 * np.sin(x / W * 23 + phase[2])
        )
        yy = np.arange(H)[:, None]
        inside = smooth(-1.2, 1.2, yy - line[None, :])
        depth = np.clip((yy - line[None, :]) / 420, 0, 1)
        dabs = clouds(self.rng, H, W, 26, 3, (0.5, 1.6)) - 0.5
        body = ramp(steps(0.78 - 0.62 * depth + 0.4 * dabs, 8, 0.4), tones(colours))
        body = mix(body, tones(colours)[3], smooth(16, 2, yy - line[None, :]) * 0.7)
        self.picture = mix(self.picture, body, inside)
        tone = tones(colours)
        for _ in range(blades):
            bx = self.rng.uniform(0, W)
            by = self.rng.uniform(line[int(bx)], H)
            size = 14 + 34 * (by - line[int(bx)]) / 400
            blade = curve((bx, by), self.rng.normal(-1.57, 0.25), size, self.rng.normal(0, 0.6))  # fmt: skip
            self.canvas.stroke(blade, np.linspace(5, 1, 8), tone[self.rng.integers(1, 4)])  # fmt: skip
        return line

    def tree(self, x: float, y: float, size: float, leaves: str, bark: str) -> None:
        """A round tree on a bent trunk."""
        trunk = curve((x, y), -1.62, size * 0.75, 0.25, 12)
        t, b = tones(leaves), tones(bark)
        self.canvas.stroke(trunk, np.linspace(size * 0.2, size * 0.09, 12), b[0])
        self.canvas.stroke(trunk - (size * 0.015, 0), np.linspace(size * 0.12, size * 0.05, 12), b[2])  # fmt: skip
        top = trunk[-1]
        for k in range(46):
            a, r = self.rng.uniform(0, 6.28), size * 0.42 * self.rng.random() ** 0.5
            up = (1 - np.sin(a) * r / size) * 0.5 + k / 90
            at = top + (np.cos(a) * r * 1.15, np.sin(a) * r * 0.8 - size * 0.12)
            self.canvas.dot(*at, size * self.rng.uniform(0.09, 0.15), ramp(np.array(up - 0.15), t))  # fmt: skip

    def mushroom_house(self, x: float, y: float, size: float, roof: str) -> None:
        t, wall = tones(roof), tones("#8a7048 #c4a468 #ecd49c #fcf0cc")
        pen = self.pen(x, y, size)
        body = [(-0.26, 0), (-0.21, -0.4), (0.21, -0.4), (0.26, 0)]
        pen.area(np.array(body) * (1.1, 1.0) + (0, 0.015), INK)
        pen.area(body, wall[2])
        pen.area([(0.05, -0.4), (0.21, -0.4), (0.26, 0), (0.09, 0)], wall[1])
        a = np.linspace(np.pi, 0, 26)
        for grow, colour in ((1.06, INK), (1.0, t[1]), (0.9, t[2])):
            cap = np.stack([np.cos(a) * 0.46 * grow, -0.36 - np.sin(a) ** 0.8 * 0.42 * grow], 1)  # fmt: skip
            pen.area(np.concatenate([cap, [(0.3, -0.3), (-0.3, -0.3)]]), colour)
        for dx, dy, r in ((-0.2, -0.52, 0.06), (0.06, -0.66, 0.07), (0.24, -0.48, 0.05), (-0.02, -0.45, 0.04)):  # fmt: skip
            pen.dot(dx, dy, r, rgb("#fcf4dc"), 0.8)
        pen.area([(-0.07, 0), (-0.07, -0.18), (0, -0.23), (0.07, -0.18), (0.07, 0)], INK)  # fmt: skip
        pen.area([(-0.05, 0), (-0.05, -0.17), (0, -0.21), (0.05, -0.17), (0.05, 0)], tones(LEATHER)[2])  # fmt: skip
        for dx in (-0.145, 0.145):
            pen.dot(dx, -0.24, 0.05, INK)
            pen.dot(dx, -0.24, 0.036, rgb("#ffe08a"))

    def done(self) -> Picture:
        self.flush()
        yy, xx = np.mgrid[-1 : 1 : H * 1j, -1 : 1 : W * 1j]
        edge = 1 - 0.3 * smooth(0.75, 1.5, np.hypot(xx, yy))
        whole = np.clip(self.picture * edge[..., None], 0, 1)
        small = Image.fromarray((whole * 255).astype("uint8")).resize((1024, 1024), Image.LANCZOS)  # fmt: skip
        out = np.asarray(small) / 255
        return np.dstack([out, np.ones(out.shape[:2])])


GRASS = "#1c5a34 #2f8238 #58ac40 #a4d858"
FAR = "#3c7c8c #549aa0 #7cbcb0 #b4e0c8"
SNOWY = "#7c9cc8 #a8c4e0 #d4e4f2 #ffffff"
AUTUMN = "#a84018 #d8701c #f4a834 #fce07c"
LEAVES = "#1c5c38 #32883c #68b444 #bce464"
BARK = "#3c2418 #643c24 #94603a #c48c58"
ROOFS = (
    RED,
    "#5c2c74 #84449c #b068c4 #dca4e4",
    "#8a4c10 #c07418 #eca434 #fcd878",
    SKY,
)


def meadow_at_sunset() -> Picture:
    """Kept simple: the movie lets coins, animals and heroes pop up all over this one."""
    s = Scene("sunset", "#2c2c74 #6c3c8c #d4607c #f8a45c #fce094")
    s.glow(1060, 560, 420, "#fcd070", 0.7)
    s.pen(1060, 560, 1).dot(0, 0, 92, rgb("#fff2b8"))
    s.hill(600, 34, "#54386c #744c84 #a0689c #dc98ac")
    s.hill(690, 36, "#1c4c4c #2c6c54 #4c9058 #a0c068", 120)
    s.hill(830, 26, GRASS, 420)
    s.tree(60, 930, 420, LEAVES, BARK)
    for x, y in ((330, 905), (480, 940), (760, 900), (250, 960), (910, 950)):
        daisy(s.pen(x, y, 44))
    for x, y in ((600, 210), (660, 180), (730, 225)):
        s.pen(x, y, 40).line([(-0.5, -0.2), (0, 0.1), (0.5, -0.2)], 0.1, INK)
    return s.done()


def snow_day() -> Picture:
    s = Scene("snow", "#4c84c0 #78acd8 #a8d0ec #dceef8")
    s.hill(520, 60, "#7ca4cc #98bce0 #bcd8ee #e4f2fc")
    s.hill(660, 40, SNOWY)
    for x, y, size, roof in ((330, 720, 250, 0), (1000, 700, 210, 1)):
        s.mushroom_house(x, y, size, ROOFS[roof])
        for dx, r in ((-0.2, 0.1), (0, 0.13), (0.2, 0.1)):
            s.pen(x, y, size).dot(dx, -0.72 + abs(dx) * 0.7, r, rgb("#fdfeff"), 0.55)
    s.hill(800, 24, SNOWY)
    for x, y, size in ((90, 880, 330), (1230, 800, 200)):
        s.tree(x, y, size, "#5c94a4 #94bcc8 #d0e4ec #ffffff", BARK)
    pen = s.pen(690, 760, 300)
    for y, r in ((0.22, 0.32), (-0.18, 0.23), (-0.5, 0.17)):
        pen.dot(0, y, r + 0.02, tones(NIGHT)[2])
        pen.dot(0, y, r, rgb("#c4d8ec"))
        pen.dot(-0.03, y - 0.03, r * 0.86, rgb("#fafdff"))
    for x in (-0.06, 0.06):
        pen.dot(x, -0.54, 0.022, INK)
    pen.area([(0, -0.5), (0.24, -0.45), (0, -0.44)], rgb("#f0861e"))
    pen.line(curve((-0.09, -0.41), 0.6, 0.2, -1.2), 0.02, INK)
    for y in (-0.24, -0.12):
        pen.dot(0, y, 0.024, INK)
    pen.line([(-0.19, -0.35), (0, -0.31), (0.19, -0.35)], 0.09, rgb("#c83434"))
    pen.line([(0.1, -0.32), (0.16, -0.08)], 0.08, rgb("#c83434"))
    for way in (-1, 1):
        arm = curve((way * 0.2, -0.2), -0.5 if way > 0 else np.pi + 0.5, 0.34, 0)
        pen.line(arm, np.linspace(0.035, 0.018, 8), tones(BARK)[1])
    pen.area([(-0.16, -0.62), (0.16, -0.62), (0.13, -0.9), (-0.13, -0.9)], tones(PLUM)[1])  # fmt: skip
    pen.line([(-0.25, -0.62), (0.25, -0.62)], 0.05, tones(PLUM)[0])
    duck(s.pen(420, 900, 130))
    for _ in range(260):
        s.canvas.dot(*(s.rng.random(2) * (W, H)), s.rng.uniform(2, 7), rgb("#ffffff"), 0.85)  # fmt: skip
    return s.done()


def puddle_sea() -> Picture:
    s = Scene("sea", "#2c78bc #58a8dc #98d4ec #e4f6e4")
    for x, y, size in ((250, 190, 330), (820, 130, 240), (1330, 240, 300)):
        cloud(s.pen(x, y, size))
    s.hill(520, 14, "#2c6c9c #3c88b4 #60acc8 #a4dce0")
    pen = s.pen(560, 560, 470)
    hull = [(-0.62, 0.02), (0.62, 0.02), (0.46, 0.3), (-0.46, 0.3)]
    pen.area(np.array(hull) * 1.05 + (0, -0.005), INK)
    pen.area(hull, tones(RED)[2])
    pen.line([(-0.6, 0.06), (0.6, 0.06)], 0.05, rgb("#fcf0cc"))
    pen.line([(0.05, 0.02), (0.05, -0.92)], 0.04, tones(BARK)[1])
    pen.area([(0.09, -0.88), (0.52, -0.2), (0.09, -0.12)], INK)
    pen.area([(0.105, -0.84), (0.49, -0.21), (0.105, -0.14)], rgb("#fcf4dc"))
    star(s.pen(560 + 0.22 * 470, 560 - 0.36 * 470, 90), "#5c9cc8")
    duck(s.pen(420, 500, 230), "#fcd22e")
    hat = s.pen(420 + 0.18 * 230, 500 - 0.42 * 230, 150)
    hat.area([(-0.4, 0.05), (0.4, 0.05), (0.26, -0.3), (-0.3, -0.34)], tones(NIGHT)[2])
    hat.line([(-0.46, 0.06), (0.5, 0.06)], 0.1, tones(NIGHT)[0])
    hat.dot(0, -0.13, 0.09, tones(BRASS)[2])
    s.flush()
    for y, colours in ((690, "#24648c #3480a8 #58a8c4 #b8e8e4"), (800, "#1c547c #2c7098 #4c98b8 #a4dcdc"), (900, "#14446c #246088 #4088a8 #90ccd4")):  # fmt: skip
        s.hill(y, 12, colours)
        for _ in range(26):
            x = s.rng.uniform(0, W)
            swell = curve((x, y + s.rng.uniform(20, 80)), -0.35, s.rng.uniform(50, 110), 0.7)  # fmt: skip
            s.canvas.stroke(swell, [1, 4, 6, 7, 7, 6, 4, 1], rgb("#d4f2ee"), 0.6)
    for x, y, size in ((1010, 640, 80), (1130, 600, 60), (905, 610, 50)):
        duck(s.pen(x, y, size))
    return s.done()


def cloud_garden() -> Picture:
    s = Scene("clouds", "#3c7cc4 #68a8e0 #a0d0f0 #dcf0f8")
    s.glow(240, 150, 380, "#fcf0a0", 0.8)
    s.pen(240, 150, 1).dot(0, 0, 80, rgb("#fff6c0"))
    for x, y, size in ((560, 200, 260), (1390, 190, 320)):
        cloud(s.pen(x, y, size))
    s.hill(620, 30, FAR)
    s.hill(720, 26, GRASS, 260)
    # Rows of clouds that grow on stalks.
    for y, size, count in ((760, 130, 7), (890, 190, 5)):
        for k in range(count):
            x = 90 + k * (1040 / (count - 1)) + s.rng.normal(0, 14)
            top = y - size * 1.15
            s.canvas.stroke([(x, y), (x + 8, y - size * 0.5), (x, top)], [12, 9, 8], tones(LEAVES)[1])  # fmt: skip
            for way in (-1, 1):
                leaf = curve((x, y - size * 0.3), -0.6 if way > 0 else np.pi + 0.6, size * 0.4, way * 0.5)  # fmt: skip
                s.canvas.stroke(leaf, [4, 14, 20, 22, 19, 13, 7, 1], tones(LEAVES)[2])
            cloud(s.pen(x, top, size), "#f4f8ff")
            for dx in (-0.1, 0.1):
                s.pen(x, top, size).dot(dx, 0.0, 0.03, INK)
            s.pen(x, top, size).line(curve((-0.06, 0.07), 0.6, 0.14, -1.2), 0.022, INK)
    can = s.pen(1010, 360, 250, 0.35)
    red = tones(RED)
    can.line(curve((0.24, -0.22), -0.9, 0.75, 3.4, 20), 0.07, INK)
    can.line([(-0.28, 0.12), (-0.72, -0.24)], 0.16, INK)
    can.line([(-0.28, 0.12), (-0.7, -0.22)], 0.1, red[2])
    can.area([(-0.33, -0.27), (0.33, -0.27), (0.37, 0.35), (-0.37, 0.35)], INK)
    can.area([(-0.29, -0.23), (0.29, -0.23), (0.33, 0.31), (-0.33, 0.31)], red[2])
    can.area([(0.08, -0.23), (0.29, -0.23), (0.33, 0.31), (0.11, 0.31)], red[1])
    daisy(s.pen(1010, 370, 90))
    for k in range(26):
        x, y = s.rng.uniform(715, 855), s.rng.uniform(260, 560)
        s.canvas.stroke([(x, y), (x - 7, y + 24)], [2, 7], rgb("#5cb4e4"))
    return s.done()


def lost_property() -> Picture:
    """The shelves of the Lost Property Office."""
    s = Scene("shelf", "#4a2c1c #5c3820 #6c4428 #5c3820")
    grain = noise(s.rng, H, W, 6, (0.4, 16))
    s.picture = mix(s.picture, s.picture * 0.72, steps(grain, 5))
    for x in range(0, W, 200):
        s.canvas.stroke([(x, 0), (x, H)], [7, 7], rgb("#2c180e"))
    s.glow(420, 300, 620, "#e8a048", 0.45)
    wood = tones(LEATHER)
    for y in (330, 640, 950):
        s.canvas.shape([(0, y), (W, y), (W, y + 46), (0, y + 46)], wood[1])
        s.canvas.shape([(0, y), (W, y), (W, y + 14), (0, y + 14)], wood[3])
    s.flush(0.5)
    jar_icon(s.pen(215, 192, 330))
    light_icon(s.pen(1120, 196, 300))
    for k, colours in enumerate((RED, SKY, LEAVES, AUTUMN, PLUM)):
        sock(s.pen(430 + k * 118, 210, 190, s.rng.normal(0, 0.14)), colours)
    label(s.pen(1370, 250, 190, 0.15))
    duck(s.pen(230, 535, 280))
    # An umbrella that leans, a stack of forms, a suitcase, one lonely boot of a giant.
    umbrella = s.pen(560, 510, 300, 0.12)
    umbrella.line([(0, -0.35), (0, 0.36)], 0.035, INK)
    umbrella.line(curve((0, 0.34), 1.57, 0.22, 3.0, 12), 0.04, INK)
    a = np.linspace(np.pi, 0, 20)
    canopy = np.stack([np.cos(a) * 0.45, -0.12 - np.sin(a) * 0.36], 1)
    umbrella.area(canopy * 1.05, INK)
    umbrella.area(canopy, tones(SKY)[2])
    for x in (-0.22, 0.0):
        umbrella.area([(x, -0.12), (x + 0.22, -0.12), (0, -0.48)], tones(SKY)[1 if x else 3])  # fmt: skip
    case = s.pen(905, 540, 330)
    case.line(curve((-0.12, -0.24), -1.57, 0.4, 3.1, 14), 0.05, INK)
    case.area([(-0.5, -0.24), (0.5, -0.24), (0.5, 0.3), (-0.5, 0.3)], INK)
    case.area([(-0.47, -0.21), (0.47, -0.21), (0.47, 0.27), (-0.47, 0.27)], tones(PLUM)[2])  # fmt: skip
    for x in (-0.3, 0.3):
        case.line([(x, -0.21), (x, 0.27)], 0.07, wood[2])
    star(s.pen(905, 550, 90))
    moon(s.pen(1010, 595, 60))
    label(s.pen(805, 610, 100, -0.2))
    for k in range(9):
        y = 940 - k * 17
        x = 250 + s.rng.normal(0, 9)
        s.canvas.shape([(x - 150, y - 13), (x + 150, y - 13), (x + 156, y), (x - 156, y)], rgb("#f4e8c8") * (0.86 + 0.14 * (k % 2)))  # fmt: skip
    sock(s.pen(640, 830, 210, 0.1), "#5c2c74 #84449c #b068c4 #dca4e4")
    duck(s.pen(250, 745, 90))
    return s.done()


def night_walk() -> Picture:
    s = Scene("night", "#0c1030 #161e50 #26346c #44548c")
    for _ in range(150):
        x, y = s.rng.random(2) * (W, 560)
        s.canvas.dot(x, y, s.rng.uniform(1.2, 3.6), rgb("#fdf4cc"))
    s.glow(1180, 200, 330, "#fcf0b0", 0.6)
    moon(s.pen(1180, 200, 210, -0.5), "#fdf2b8")
    for x, y, size in ((330, 150, 30), (610, 240, 38), (820, 110, 26), (160, 300, 34)):
        star(s.pen(x, y, size))
    s.hill(600, 40, "#182850 #203664 #2c4878 #48689c")
    s.hill(720, 30, "#10283c #18404c #205854 #3c8468", 120)
    for x, y, size, roof in ((260, 790, 280, 1), (780, 760, 230, 3)):
        s.mushroom_house(x, y, size, ROOFS[roof])
        s.glow(x, y - size * 0.2, size * 0.8, "#f4a83c", 0.45)
    s.hill(860, 22, "#0c2430 #143a3c #1c5244 #3c8058", 300)
    s.tree(70, 960, 420, "#10303c #1c4c4c #286c58 #4c9868", BARK)
    for x, y, size in ((520, 800, 190), (1010, 840, 150)):
        light_icon(s.pen(x, y, size))
        s.glow(x, y, size * 1.6, "#f8b850", 0.55)
    for _ in range(40):
        x, y = s.rng.uniform(150, 1250), s.rng.uniform(560, 930)
        s.canvas.dot(x, y, 9, rgb("#c8f07c"), 0.25)
        s.canvas.dot(x, y, 3.6, rgb("#f4ffb8"))
    return s.done()


def candy_hills() -> Picture:
    s = Scene("candy", "#5cb8d0 #94dcdc #f4d8e4 #fcf0e4")
    for x, y, size in ((300, 180, 320), (1010, 150, 260)):
        cloud(s.pen(x, y, size), "#fcd4e4")
    s.hill(560, 50, "#9c70bc #b890d0 #d4b4e4 #f0dcf4")
    s.hill(700, 40, "#c04c84 #dc70a0 #f09cc0 #fcd0e0")
    for x, y, size, colours in ((190, 800, 230, ("#e84c5c", "#fdf4ec")), (560, 760, 170, ("#48a8a0", "#fdf4ec")), (930, 790, 210, ("#8c5cc0", "#fce07c"))):  # fmt: skip
        s.canvas.stroke([(x, y + 40), (x, y - size)], [size * 0.09] * 2, rgb("#fdf6ec"))
        pen = s.pen(x, y - size, size)
        pen.dot(0, 0, 0.5, INK)
        for k in range(12):
            a = np.linspace(0, 1, 10)
            turn = k * np.pi / 6 + a * 2.0
            edge = np.stack([np.cos(turn) * a, np.sin(turn) * a], 1) * 0.47
            after = np.stack([np.cos(turn + np.pi / 6) * a, np.sin(turn + np.pi / 6) * a], 1) * 0.47  # fmt: skip
            pen.area(np.concatenate([edge, after[::-1]]), rgb(colours[k % 2]))
    s.hill(850, 24, "#5c2c1c #7c4028 #a05c38 #d8a070")
    for _ in range(150):
        x, y = s.rng.uniform(0, W), s.rng.uniform(880, H)
        d = s.rng.normal(0, 1, 2)
        d = d / np.linalg.norm(d) * 13
        tone = ("#f4c040", "#54b8d0", "#e85a7a", "#fdf4ec", "#7cc47c")[s.rng.integers(5)]  # fmt: skip
        s.canvas.stroke([(x, y), (x + d[0], y + d[1])], [9, 9], rgb(tone))
    duck(s.pen(720, 850, 150), "#fcb0cc")
    return s.done()


# The number is the name of the picture in the game's loading movie; the note says what it was.
CARDS: dict[str, Callable[[], Picture]] = {
    "img10888699995024875749": meadow_at_sunset,  # the plain loading picture
    "img8853831031689679153": lost_property,  # storage for sale
    "img15158921273509891947": puddle_sea,  # shop advert
    "img15583511633475322670": cloud_garden,  # job centre
    "img18113976467990877907": snow_day,  # card game advert
    "img10225421349316584582": candy_hills,  # party invitation
    "img13334309430798473610": night_walk,  # an old event
}


def solid(picture: Picture) -> Picture:
    return np.dstack([picture[..., :3], np.ones(picture.shape[:2])])


def paint(name: str, out: Path) -> str:
    save_dds(out / "client" / f"{name}.dds", solid(CARDS[name]()))
    return f"{name} {CARDS[name].__name__}"


def main() -> None:
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ask.add_argument("--only", nargs="*", default=list(CARDS))
    ask.add_argument("--out", type=Path, default=ROOT)
    ask.add_argument("--jobs", type=int, default=4)
    args = ask.parse_args()
    with ProcessPoolExecutor(args.jobs) as pool:
        for job in [pool.submit(paint, name, args.out) for name in args.only]:
            log.info(job.result())


if __name__ == "__main__":
    main()
