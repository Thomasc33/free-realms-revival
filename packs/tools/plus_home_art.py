"""The drawings of the home pack: pictures, rugs, panels and the parts of the Welcome Clock.

Everything is drawn here from shapes and numbers; nothing is read from the game. `plus_home.py` cuts
them into textures, models and small pictures.
"""

import math
from collections.abc import Callable
from functools import partial

import numpy as np
from paint import Array, noise
from PIL import Image, ImageColor, ImageDraw, ImageFilter

Point = tuple[float, float]
FINE = 3  # shapes are drawn this many times too big, so that edges are clean


class Sheet:
    """A picture to draw on, measured in its own units."""

    def __init__(self, w: int, h: int, ground: str | None = None) -> None:
        self.w, self.h = w, h
        self.image = Image.new("RGBA", (w * FINE, h * FINE), ground or (0, 0, 0, 0))

    def _on(self, draw: Callable[[ImageDraw.ImageDraw], None], alpha: float, soft: float) -> None:
        layer = Image.new("RGBA", self.image.size, (0, 0, 0, 0))
        draw(ImageDraw.Draw(layer))
        if soft:
            a = np.asarray(layer, float)
            strength = np.asarray(layer.getchannel("A").filter(ImageFilter.GaussianBlur(soft * FINE)), float)
            colour = a[a[..., 3] > 0][0, :3]
            layer = Image.fromarray(np.dstack([np.broadcast_to(colour, a.shape[:2] + (3,)), strength]).astype("uint8"), "RGBA")
        if alpha < 1:
            layer.putalpha(layer.getchannel("A").point(lambda v: int(v * alpha)))
        self.image.alpha_composite(layer)

    def shape(self, points: list[Point], colour: str, alpha: float = 1, soft: float = 0) -> None:
        flat = [(x * FINE, y * FINE) for x, y in points]
        self._on(lambda d: d.polygon(flat, colour), alpha, soft)

    def oval(self, x: float, y: float, rx: float, ry: float | None = None, colour: str = "#000",
             turn: float = 0, alpha: float = 1, soft: float = 0) -> None:
        self.shape(ellipse(x, y, rx, rx if ry is None else ry, turn), colour, alpha, soft)

    def box(self, x: float, y: float, w: float, h: float, colour: str, r: float = 0, alpha: float = 1, soft: float = 0) -> None:
        self.shape(rounded(x, y, w, h, r), colour, alpha, soft)

    def line(self, points: list[Point], width: float, colour: str, alpha: float = 1) -> None:
        flat, half = [(x * FINE, y * FINE) for x, y in points], width * FINE / 2

        def draw(d: ImageDraw.ImageDraw) -> None:
            d.line(flat, colour, max(1, round(half * 2)), "curve")
            for x, y in (flat[0], flat[-1]):
                d.ellipse((x - half, y - half, x + half, y + half), colour)

        self._on(draw, alpha, 0)

    def blend(self, top: str, bottom: str) -> None:
        """Fill everything from one colour above to another below."""
        t = np.linspace(0, 1, self.image.height)[:, None]
        a, b = (np.array(ImageColor.getrgb(c), float) for c in (top, bottom))
        rows = np.broadcast_to((a * (1 - t) + b * t)[:, None], (self.image.height, self.image.width, 3))
        self.image = Image.fromarray(rows.astype("uint8")).convert("RGBA")

    def done(self, grain: float = 0.05, seed: int = 1, wrap: bool = False) -> Image.Image:
        """At its real size, with a little of the paper and the brush showing through."""
        small = np.asarray(self.image.resize((self.w, self.h), Image.Resampling.LANCZOS), float) / 255
        rng = np.random.default_rng(seed)
        cloud = noise(rng, self.h, self.w, 60) - 0.5
        brush = noise(rng, self.h, self.w, 5, (1, 5)) - 0.5
        light = 1 + grain * (1.6 * cloud + 1.2 * brush + 0.5 * rng.normal(0, 0.35, (self.h, self.w)))
        colour = np.clip(small[..., :3] * light[..., None], 0, 1)
        return Image.fromarray((np.dstack([colour, small[..., 3]]) * 255 + 0.5).astype("uint8"), "RGBA")


def ellipse(x: float, y: float, rx: float, ry: float, turn: float = 0, start: float = 0, end: float = 2 * math.pi, count: int = 72) -> list[Point]:
    c, s, out = math.cos(turn), math.sin(turn), []
    whole = abs(end - start) >= 2 * math.pi - 1e-6
    for i in range(count):
        t = start + (end - start) * i / (count if whole else count - 1)
        a, b = rx * math.cos(t), ry * math.sin(t)
        out.append((x + a * c - b * s, y + a * s + b * c))
    return out


def rounded(x: float, y: float, w: float, h: float, r: float = 0) -> list[Point]:
    if r <= 0:
        return [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
    r, out = min(r, w / 2, h / 2), []
    for cx, cy, a in ((x + w - r, y + r, -90), (x + w - r, y + h - r, 0), (x + r, y + h - r, 90), (x + r, y + r, 180)):
        out += ellipse(cx, cy, r, r, 0, math.radians(a), math.radians(a + 90), 9)
    return out


def smooth(points: list[Point], closed: bool = False, steps: int = 10) -> list[Point]:
    """A soft line through the points."""
    n, out = len(points), []
    for i in range(n if closed else n - 1):
        p = [points[(i + k) % n] if closed else points[min(max(i + k, 0), n - 1)] for k in (-1, 0, 1, 2)]
        for j in range(steps):
            t = j / steps
            w = (-t + 2 * t**2 - t**3, 2 - 5 * t**2 + 3 * t**3, t + 4 * t**2 - 3 * t**3, t**3 - t**2)
            out.append(tuple(sum(w[k] * p[k][axis] for k in range(4)) / 2 for axis in (0, 1)))
    return out if closed else [*out, points[-1]]


def star(x: float, y: float, r: float, inner: float = 0.45, count: int = 5, turn: float = 0) -> list[Point]:
    return [(x + math.sin(turn + math.pi * i / count) * (r if i % 2 == 0 else r * inner),
             y - math.cos(turn + math.pi * i / count) * (r if i % 2 == 0 else r * inner)) for i in range(count * 2)]


def heart(x: float, y: float, r: float) -> list[Point]:
    return [(x + r * math.sin(t) ** 3, y - r * (13 * math.cos(t) - 5 * math.cos(2 * t) - 2 * math.cos(3 * t) - math.cos(4 * t)) / 16)
            for t in np.linspace(0, 2 * math.pi, 48, endpoint=False)]


def hill(s: Sheet, heights: list[float], colour: str) -> None:
    step = s.w / (len(heights) - 1)
    s.shape([*smooth([(i * step, y) for i, y in enumerate(heights)]), (s.w, s.h), (0, s.h)], colour)


def tree(s: Sheet, x: float, y: float, r: float, dark: str, light: str) -> None:
    s.shape([(x - r * 0.12, y), (x - r * 0.07, y - r * 1.2), (x + r * 0.07, y - r * 1.2), (x + r * 0.12, y)], "#6d4a35")
    for dx, dy, k in ((-0.42, -1.25, 0.62), (0.42, -1.2, 0.6), (0, -1.75, 0.75)):
        s.oval(x + dx * r, y + dy * r, k * r, k * r * 0.92, dark)
    for dx, dy, k in ((-0.5, -1.4, 0.36), (0.3, -1.38, 0.36), (-0.12, -1.95, 0.46)):
        s.oval(x + dx * r, y + dy * r, k * r, k * r * 0.85, light)


def window(s: Sheet, x: float, y: float, w: float, h: float, glass: str = "#ffe08a") -> None:
    s.box(x - 5, y - 5, w + 10, h + 10, "#fff3dc", 6)
    s.box(x, y, w, h, glass, 3)
    s.line([(x + w / 2, y), (x + w / 2, y + h)], 4, "#fff3dc")
    s.line([(x, y + h / 2), (x + w, y + h / 2)], 4, "#fff3dc")


# Pictures for the wall: wide ones 800 by 580, tall ones 580 by 800.


def treehouse() -> Sheet:
    s = Sheet(800, 580)
    s.blend("#f7b98d", "#fde8bd")
    s.oval(180, 190, 150, colour="#fff2c4", alpha=0.45, soft=16)
    s.oval(180, 190, 78, colour="#fff6d6")
    for x, y, k in ((520, 90, 1), (60, 70, 0.7), (690, 170, 0.8)):
        for dx, r in ((-48, 22), (-12, 34), (30, 27), (58, 16)):
            s.oval(x + dx * k, y, r * k * 1.3, r * k * 0.62, "#fff7ea", alpha=0.9)
    hill(s, [330, 290, 350, 300, 330, 280, 320], "#c9a7a0")
    hill(s, [390, 360, 330, 380, 390, 350, 370], "#9fae86")
    for x, y, r in ((70, 385, 34), (120, 392, 26), (705, 380, 36), (760, 392, 30)):
        tree(s, x, y, r, "#6f8f63", "#8aa973")
    hill(s, [470, 440, 455, 430, 450, 465, 440], "#6f9a5c")
    s.shape([*smooth([(372, 560), (392, 430), (372, 300), (400, 180)]), *smooth([(480, 170), (478, 300), (500, 430), (540, 560)])], "#7a5038")
    s.shape([*smooth([(440, 560), (455, 430), (446, 300), (452, 180)]), *smooth([(480, 170), (478, 300), (500, 430), (540, 560)])], "#633d2b")
    s.line(smooth([(390, 330), (320, 300), (270, 306)]), 20, "#7a5038")
    s.line(smooth([(480, 270), (560, 250), (620, 262)]), 20, "#6b4531")
    for x, y, r in ((300, 130, 100), (420, 80, 112), (550, 120, 106), (240, 190, 66), (630, 180, 70)):
        s.oval(x, y, r, r * 0.82, "#4f7d4b")
    for x, y, r in ((280, 105, 66), (400, 55, 78), (540, 92, 70), (225, 172, 42), (620, 158, 44)):
        s.oval(x, y, r, r * 0.72, "#6fa35c")
    for x, y, r in ((262, 88, 28), (385, 34, 34), (522, 72, 30)):
        s.oval(x, y, r, r * 0.62, "#93bf6c")
    for x, y, w, h, wall, roof in ((205, 216, 120, 92, "#f3d6a2", "#c4553f"), (545, 168, 132, 96, "#f6e3c0", "#3f7f8c"), (398, 268, 92, 86, "#eec48f", "#8b5a9c")):
        s.box(x - 14, y + h - 4, w + 28, 13, "#5a3a2a", 4)
        s.box(x, y, w, h, wall, 4)
        s.shape([(x - 18, y + 8), (x + w / 2, y - 54), (x + w + 18, y + 8)], roof)
        s.shape([(x + w / 2, y - 54), (x + w + 18, y + 8), (x + w / 2 + 10, y + 8)], "#000000", 0.13)
        window(s, x + 16, y + 26, 30, 32)
        s.box(x + w - 42, y + 32, 27, h - 34, "#7a4a35", 12)
        s.oval(x + w - 21, y + 66, 3, colour="#ffe08a")
    for i in range(8):
        s.line([(232, 324 + i * 24), (268, 324 + i * 24)], 5, "#a9784f")
    for x in (232, 268):
        s.line([(x, 312), (x, 505)], 5, "#8c5f3f")
    s.line(smooth([(325, 250), (365, 292), (400, 290)]), 4, "#5a3a2a")
    s.line(smooth([(490, 290), (520, 270), (548, 230)]), 4, "#5a3a2a")
    for x, y in ((350, 279), (376, 291), (512, 274), (532, 253)):
        s.oval(x, y + 9, 6, 8, "#ffd35c")
    hill(s, [540, 528, 535, 520, 540, 526, 535], "#4c7a48")
    rng = np.random.default_rng(3)
    for _ in range(42):
        x, y = rng.uniform(0, 800), rng.uniform(538, 575)
        s.oval(x, y, 4, colour=["#fff3dc", "#f59aa5", "#ffd35c"][int(rng.integers(3))])
    return s


def supper() -> Sheet:
    s = Sheet(800, 580, "#e7a76a")
    for x in range(0, 800, 80):
        s.box(x, 0, 40, 420, "#e09a5b")
    s.box(255, 40, 290, 230, "#fff3dc", 10)
    s.box(272, 57, 256, 196, "#8fd0d6")
    s.oval(455, 105, 26, colour="#fff6c9")
    s.shape([*smooth([(272, 190), (330, 178), (400, 194), (470, 180), (528, 192)]), (528, 253), (272, 253)], "#3e97a8")
    s.shape([(350, 187), (412, 187), (398, 206), (362, 206)], "#c4553f")
    s.shape([(380, 184), (380, 138), (410, 180)], "#fffaf0")
    s.line([(400, 57), (400, 253)], 8, "#fff3dc")
    for a, b in (((235, 28), (300, 260)), ((565, 28), (500, 260))):
        side = 1 if a[0] < 400 else -1
        s.shape(smooth([a, (a[0] + side * 75, 30), (a[0] + side * 48, 140), b, (a[0], 262)], True), "#b2413c")
    s.line([(215, 30), (585, 30)], 9, "#7a4a35")
    # The guest.
    s.shape([(500, 330), (640, 250), (612, 340), (640, 430)], "#4d86b8")
    s.shape(smooth([(275, 325), (330, 225), (440, 205), (540, 280), (560, 345), (520, 430), (400, 460), (300, 420)], True), "#6fa8d6")
    s.shape(smooth([(290, 350), (350, 300), (450, 330), (500, 420), (400, 458), (308, 420)], True), "#d7ecf2")
    s.shape(smooth([(400, 208), (440, 150), (500, 190), (505, 250)]), "#4d86b8")
    for x, y in ((450, 270), (490, 295), (455, 315), (505, 335), (480, 365), (520, 375)):
        s.line(ellipse(x, y, 15, 15, 0, -1.2, 1.2, 12), 4, "#4d86b8")
    s.oval(352, 285, 32, colour="#ffffff")
    s.oval(344, 290, 16, colour="#22313f")
    s.oval(338, 283, 5, colour="#ffffff")
    s.line(ellipse(306, 345, 32, 24, 0, 0.3, 1.9, 12), 7, "#2f5f8c")
    s.oval(372, 338, 16, 10, "#f59aa5", alpha=0.8)
    s.shape([(330, 398), (430, 405), (400, 470), (345, 470)], "#fffaf0")
    s.shape(smooth([(352, 392), (330, 380), (326, 402), (352, 404)], True), "#f3e3c8")
    # The table.
    s.box(0, 440, 800, 140, "#fffaf0")
    for x in range(0, 800, 50):
        for y in range(3):
            if (x // 50 + y) % 2 == 0:
                s.box(x, 440 + y * 47, 50, 47, "#d9614f", alpha=0.92)
    s.box(0, 436, 800, 9, "#b2413c")
    s.oval(362, 512, 92, 20, "#000000", alpha=0.13)
    s.shape([*ellipse(362, 462, 84, 14, 0, math.pi, 2 * math.pi, 20), *ellipse(362, 462, 84, 48, 0, 0, math.pi, 20)], "#3f7f8c")
    s.oval(362, 462, 84, 15, "#5ba2ae")
    s.oval(362, 463, 70, 10, "#f2b45c")
    for x in (325, 355, 390):
        s.oval(x, 461, 9, 4, "#6f9a5c")
    for x in (340, 372, 400):
        s.line(smooth([(x, 440), (x - 9, 418), (x + 8, 398), (x - 4, 374)]), 6, "#ffffff", 0.55)
    s.oval(560, 480, 34, 11, "#d9a23f")
    for y in (474, 464, 454):
        s.oval(560, y, 34, 11, "#f0c56a")
    s.oval(560, 448, 14, 5, "#fff3c0")
    s.box(655, 400, 58, 88, "#8b5a9c", 12)
    for x, y, c in ((668, 368, "#ffd35c"), (700, 360, "#f59aa5"), (684, 340, "#fffaf0")):
        s.line([(684, 405), (x, y)], 4, "#4c7a48")
        for k in range(5):
            s.oval(x + 11 * math.cos(k * 1.257), y + 11 * math.sin(k * 1.257), 8, colour=c)
        s.oval(x, y, 6, colour="#c4553f")
    s.line([(200, 470), (212, 512)], 7, "#c9ccd1")
    s.oval(198, 460, 12, 18, "#c9ccd1", turn=-0.25)
    return s


def lighthouse() -> Sheet:
    s = Sheet(800, 580)
    s.blend("#1e2a5a", "#5a6aa8")
    rng = np.random.default_rng(8)
    for _ in range(70):
        s.oval(rng.uniform(0, 800), rng.uniform(0, 300), rng.uniform(1.5, 3.4), colour="#fff6d6", alpha=0.85)
    for x, y in ((120, 80), (690, 60), (330, 60)):
        s.shape(star(x, y, 14, 0.4), "#fff0b0")
    s.shape([(540, 160), (0, 40), (0, 250)], "#ffeeb0", 0.32, 6)
    s.shape([(540, 160), (800, 120), (800, 230)], "#ffeeb0", 0.32, 6)
    s.oval(215, 125, 52, colour="#fff3cf")
    s.oval(236, 112, 46, colour="#33407a")
    s.shape([*smooth([(410, 470), (450, 380), (520, 352), (610, 356), (690, 400), (740, 470)]), (740, 500), (410, 500)], "#2c4650")
    s.shape([*smooth([(440, 420), (520, 354), (610, 358), (680, 398)]), (600, 385), (510, 392)], "#4b7a62")
    s.shape([(508, 372), (520, 188), (560, 188), (574, 372)], "#f7efe2")
    for a, b in ((215, 250), (290, 326)):
        k = lambda y: 6.5 * (372 - y) / 92  # noqa: E731
        s.shape([(508 + k(a), a), (574 - k(a), a), (574 - k(b), b), (508 + k(b), b)], "#c9493d")
    s.shape([(544, 188), (560, 188), (574, 372), (548, 372)], "#1e2a5a", 0.2)
    s.box(505, 180, 70, 11, "#2b3558", 3)
    s.box(520, 140, 40, 42, "#ffe99a", 3)
    s.oval(540, 160, 34, colour="#fff6c9", alpha=0.6, soft=9)
    s.shape(smooth([(508, 142), (540, 108), (572, 142)]), "#c9493d")
    s.oval(540, 112, 5, colour="#f7efe2")
    s.box(532, 336, 21, 36, "#5a3a2a", 10)
    s.box(533, 262, 14, 18, "#ffe08a", 6)
    s.box(600, 330, 74, 44, "#e9d3b0")
    s.shape([(592, 334), (637, 300), (684, 334)], "#7a4a5e")
    window(s, 624, 342, 22, 20)
    for y, c in ((425, "#33508c"), (455, "#2b457d"), (490, "#243a6c"), (530, "#1c2f5b")):
        points = [(x, y + 9 * math.sin(x / 38 + y)) for x in range(0, 801, 10)]
        s.shape([*points, (800, 580), (0, 580)], c)
        for x in range(int(y) % 70, 800, 130):
            s.line(smooth([(x, y + 17), (x + 22, y + 12), (x + 44, y + 17)]), 3, "#8ea6d8", 0.6)
    for y in range(440, 570, 16):
        s.line([(540 - 26 + (y % 5) * 6, y), (540 + 22 - (y % 7) * 4, y)], 5, "#ffe99a", 0.55)
    s.shape(smooth([(180, 470), (212, 512), (300, 512), (338, 466), (260, 480)], True), "#c9493d")
    s.line([(190, 484), (326, 484)], 6, "#f7efe2")
    s.line([(258, 478), (258, 366)], 6, "#e9d3b0")
    s.shape(smooth([(264, 372), (322, 430), (264, 462)]), "#fff3dc")
    s.shape([(252, 384), (252, 462), (206, 458)], "#f2b45c")
    s.shape([(258, 366), (290, 356), (258, 350)], "#c9493d")
    s.oval(212, 460, 8, colour="#ffe99a")
    return s


def hen() -> Sheet:
    s = Sheet(580, 800, "#2f4f47")
    s.oval(290, 380, 260, 350, "#4b7566", soft=40)
    s.oval(290, 330, 170, 220, "#7ba089", alpha=0.6, soft=46)
    s.shape(smooth([(90, 800), (105, 620), (190, 505), (390, 505), (478, 620), (492, 800)]), "#8c4a2f")
    s.shape(smooth([(125, 800), (145, 650), (210, 560), (290, 545), (300, 800)]), "#a85c38")
    for row in range(4):
        for i in range(8):
            x, y = 128 + i * 48 + (row % 2) * 22, 620 + row * 50
            s.line(ellipse(x, y, 22, 18, 0, 0.2, 2.9, 12), 6, "#6f3824", 0.7)
    s.shape(smooth([(205, 540), (212, 380), (232, 270), (290, 222), (350, 262), (372, 380), (384, 540)]), "#c97b46")
    s.shape(smooth([(225, 520), (232, 380), (250, 285), (292, 245), (300, 400), (296, 530)]), "#e09a5b")
    for k in range(17):  # a lace collar
        t = math.pi * (0.02 + k / 16 * 0.96)
        s.oval(294 + 128 * math.cos(t), 520 + 60 * math.sin(t), 27, 25, "#d9d2c0")
        s.oval(294 + 126 * math.cos(t), 515 + 58 * math.sin(t), 24, 22, "#fffaf0")
    s.oval(294, 510, 112, 44, "#efe6d3")
    s.oval(294, 498, 92, 30, "#c97b46")
    for x, y, r in ((248, 212, 25), (284, 184, 32), (324, 200, 28)):
        s.oval(x, y, r, r * 1.25, "#c9352f")
    s.oval(278, 172, 11, 17, "#e8685c")
    s.shape(smooth([(212, 330), (160, 352), (215, 372)]), "#f2b544")
    s.line([(172, 352), (215, 352)], 4, "#b9772a")
    s.oval(228, 398, 16, 28, "#c9352f")
    for x in (262, 330):
        s.oval(x, 318, 25, colour="#fffaf0")
        s.oval(x - 5, 320, 13, colour="#23201d")
        s.oval(x - 9, 314, 4.5, colour="#ffffff")
        s.line(ellipse(x, 316, 28, 28, 0, 3.7, 5.6, 12), 6, "#7a3f25")
    s.shape(heart(292, 570, 24), "#d9a23f")
    s.oval(286, 562, 6, 5, "#fff3c0")
    s.line(smooth([(203, 548), (240, 566), (270, 562)]), 5, "#d9a23f")
    s.line(smooth([(314, 562), (350, 566), (386, 546)]), 5, "#d9a23f")
    return s


def teacup() -> Sheet:
    s = Sheet(580, 800)
    s.blend("#2b2a5e", "#7a5a94")
    rng = np.random.default_rng(5)
    for _ in range(60):
        s.oval(rng.uniform(0, 580), rng.uniform(0, 520), rng.uniform(1.5, 3.2), colour="#fff0c9", alpha=0.8)
    s.box(0, 640, 580, 160, "#4a3560")
    s.box(0, 632, 580, 12, "#6b4c82")
    s.oval(290, 690, 220, 38, "#2b2a5e", alpha=0.5)
    s.oval(290, 672, 200, 36, "#e8e2f0")
    s.oval(290, 666, 176, 27, "#c9bfdc")
    s.line(ellipse(435, 520, 62, 58, 0, -1.7, 1.9, 24), 27, "#f7f2ff")
    s.line(ellipse(435, 520, 62, 58, 0, -1.7, 1.9, 24), 12, "#d8cdea")
    s.oval(292, 400, 178, colour="#ffe9a0", alpha=0.35, soft=30)
    s.oval(292, 392, 128, colour="#ffe9a8")
    s.oval(270, 372, 108, colour="#fff5cf")
    for x, y, r in ((350, 330, 16), (372, 392, 22), (325, 300, 9)):
        s.oval(x, y, r, colour="#f0d182")
    s.line(ellipse(250, 385, 17, 12, 0, 0.2, 2.9, 12), 6, "#a37840")
    s.line(ellipse(330, 385, 17, 12, 0, 0.2, 2.9, 12), 6, "#a37840")
    for x in (228, 352):
        s.oval(x, 412, 17, 10, "#f5a78f", alpha=0.7)
    s.line(ellipse(290, 406, 18, 13, 0, 0.3, 2.8, 12), 6, "#a37840")
    s.shape([*ellipse(290, 456, 172, 34, 0, 0, math.pi, 30), *smooth([(118, 456), (142, 580), (215, 655), (365, 655), (438, 580), (462, 456)])], "#f7f2ff")
    s.shape(smooth([(400, 480), (462, 456), (438, 580), (365, 655), (330, 655), (395, 575)], True), "#d8cdea")
    s.line(ellipse(290, 456, 172, 34, 0, 0, math.pi, 30), 9, "#b79ad6")
    for x, y, r in ((200, 545, 20), (290, 570, 25), (380, 540, 18)):
        s.shape(star(x, y, r, 0.45), "#7a5a94")
    for x, y in ((245, 520), (338, 515), (245, 610), (340, 615)):
        s.oval(x, y, 6, colour="#e9a7b8")
    for x, turn in ((205, 0), (392, 2)):
        s.line(smooth([(x, 250), (x - 22, 200), (x + 20, 150), (x - 10, 96)]), 11, "#ffffff", 0.3)
        s.shape(star(x - 14, 70, 22, 0.45, turn=turn), "#ffe9a8")
    s.box(118, 705, 70, 34, "#fffaf0", 7)
    s.box(196, 715, 40, 26, "#fffaf0", 7)
    return s


def balloon() -> Sheet:
    s = Sheet(580, 800)
    s.blend("#7cc4dc", "#fdf0cf")
    for x, y, k in ((110, 130, 1), (480, 250, 1.2), (90, 430, 0.9), (470, 70, 0.7)):
        for dx, r in ((-46, 20), (-12, 32), (28, 26), (55, 15)):
            s.oval(x + dx * k, y, r * k * 1.3, r * k * 0.65, "#ffffff", alpha=0.9)
    hill(s, [600, 560, 590, 555, 580], "#a7c98c")
    fields = ["#e8c65c", "#8fb868", "#d98a4e", "#6f9a5c", "#f0dc8c", "#b7cf7a"]
    for r in range(4):
        for c in range(-2, 6):
            y0, y1, k0, k1 = 620 + r * 46, 620 + (r + 1) * 46, 1 + r * 0.28, 1 + (r + 1) * 0.28
            s.shape([(290 + (c - 2) * 110 * k0, y0), (290 + (c - 1) * 110 * k0, y0), (290 + (c - 1) * 110 * k1, y1 + 1), (290 + (c - 2) * 110 * k1, y1 + 1)], fields[(c * 2 + r * 3) % 6])
    for x, y, r in ((70, 640, 22), (500, 648, 24), (540, 700, 32), (40, 730, 34)):
        tree(s, x, y, r, "#4c7a48", "#6fa35c")
    s.box(395, 634, 42, 26, "#fff3dc")
    s.shape([(388, 636), (416, 612), (445, 636)], "#c4553f")
    s.shape(smooth([(250, 800), (300, 740), (270, 690), (330, 640), (344, 640), (300, 690), (340, 740), (310, 800)], True), "#fff3dc", 0.8)
    top = [*ellipse(290, 250, 172, 178, 0, math.pi, 2 * math.pi, 40), *smooth([(462, 250), (430, 360), (330, 462), (250, 462), (150, 360), (118, 250)])]
    s.shape(top, "#d9483f")
    for w, c in ((118, "#f7e8c9"), (62, "#d9483f"), (18, "#f2b544")):
        s.shape([*ellipse(290, 250, w, 177, 0, math.pi, 2 * math.pi, 30), *smooth([(290 + w, 250), (290 + w * 0.82, 360), (290 + w * 0.26, 462), (290 - w * 0.26, 462), (290 - w * 0.82, 360), (290 - w, 250)])], c)
    s.shape([*ellipse(290, 250, 172, 178, 0, -1.2, 0, 20), *smooth([(462, 250), (430, 360), (330, 462), (310, 462), (390, 340), (410, 230)])], "#7a1f2b", 0.2)
    for i in range(8):
        s.shape([(152 + i * 35, 330), (152 + i * 35 + 35, 330), (152 + i * 35 + 17, 362)], "#f2b544")
    s.line([(150, 330), (432, 330)], 7, "#f2b544")
    for x in (254, 326):
        s.line([(x, 460), (x + (8 if x < 290 else -8), 520)], 4, "#6b4531")
    s.box(258, 516, 64, 48, "#a9784f", 8)
    for y in (528, 540, 552):
        s.line([(261, y), (319, y)], 3, "#7a5038")
    s.box(253, 511, 74, 11, "#7a5038", 5)
    s.oval(280, 499, 13, colour="#f3d6a2")
    s.shape(ellipse(280, 495, 14, 13, 0, math.pi, 2 * math.pi, 12), "#3f7f8c")
    s.oval(306, 501, 10, colour="#c97b46")
    s.shape([(297, 495), (300, 481), (306, 492)], "#c97b46")
    s.shape([(306, 492), (313, 481), (316, 496)], "#c97b46")
    s.line([(288, 503), (298, 483)], 5, "#f3d6a2")
    return s


def open_door() -> Sheet:
    s = Sheet(580, 800, "#314a63")
    for y in range(0, 660, 44):
        for x in range(-40, 580, 88):
            s.box(x + (y // 44 % 2) * 44, y, 84, 40, "#3a5672", 3)
    s.box(0, 650, 580, 150, "#5d6b57")
    s.oval(300, 470, 260, 300, "#ffd98a", alpha=0.4, soft=45)
    s.box(148, 118, 292, 548, "#e9d3b0", 12)
    s.shape([(166, 666), (166, 270), *ellipse(294, 270, 128, 130, 0, math.pi, 2 * math.pi, 30), (422, 666)], "#ffdf94")
    s.shape([(190, 666), (190, 520), (398, 520), (398, 666)], "#e6a95c")
    s.box(205, 330, 72, 86, "#c98a4a", 4)
    s.box(212, 337, 58, 72, "#8fd0d6")
    s.oval(241, 372, 17, 21, "#fff3dc")
    s.box(208, 480, 104, 12, "#8c5f3f", 4)
    for x in (216, 300):
        s.line([(x, 490), (x, 560)], 7, "#8c5f3f")
    s.box(238, 452, 34, 28, "#c4553f", 6)
    s.line(ellipse(277, 466, 8, 8, 0, -1.6, 1.6, 9), 5, "#c4553f")
    for x in (246, 262):
        s.line(smooth([(x, 446), (x - 6, 432), (x + 6, 418)]), 4, "#ffffff", 0.7)
    # The door itself, swung outwards.
    s.shape([(422, 666), (422, 250), *smooth([(422, 250), (450, 196), (500, 186), (530, 226)]), (530, 740)], "#b2413c")
    s.shape([(422, 666), (422, 250), (434, 232), (434, 680)], "#7f2b2b")
    s.shape([(450, 420), (510, 418), (510, 272), *smooth([(510, 272), (482, 236), (450, 276)])], "#8f3230")
    s.shape([(450, 470), (510, 474), (510, 686), (450, 660)], "#8f3230")
    s.shape(heart(480, 335, 22), "#ffd98a")
    s.oval(446, 456, 9, colour="#f2c14e")
    s.shape([(166, 666), (422, 666), (500, 800), (80, 800)], "#ffe7ad", 0.75)
    s.shape([(180, 690), (408, 690), (438, 768), (150, 768)], "#8b5a9c")
    s.shape([(196, 699), (394, 699), (416, 758), (172, 758)], "#a677b8")
    s.shape(heart(294, 731, 22), "#ffd98a")
    for x, c in ((52, "#f2b544"), (88, "#e39a2e"), (470, "#3f7f8c"), (502, "#34707d")):
        s.box(x, 664, 28, 60, c, 8)
        s.box(x - 14, 704, 42, 22, c, 10)
        s.box(x, 664, 28, 10, "#fff3dc", 4)
    s.box(66, 560, 74, 78, "#c97b46", 6)
    s.box(60, 552, 86, 16, "#a85c38", 5)
    for x, y, r in ((70, 520, 28), (104, 496, 34), (136, 524, 26)):
        s.oval(x, y, r, colour="#4c7a48")
        for k in range(3):
            s.oval(x + 13 * math.cos(k * 2.1 + r), y + 13 * math.sin(k * 2.1 + r), 7, colour="#f59aa5")
    s.line([(294, 70), (294, 108)], 6, "#22313f")
    s.shape([(270, 108), (318, 108), (326, 150), (262, 150)], "#22313f")
    s.box(272, 114, 44, 32, "#fff0b0", 4)
    s.oval(294, 130, 60, colour="#fff0b0", alpha=0.4, soft=14)
    return s


# Rugs. The long one is 900 by 600 and keeps the outer 30 at its short ends for the fringe.


def fringe(s: Sheet, colours: tuple[str, str]) -> None:
    for y in range(8, s.h - 12, 17):
        for x in (0, s.w - 34):
            s.box(x, y, 34, 11, colours[(y // 17) % 2], 5)


def house_rug() -> Sheet:
    s = Sheet(900, 600)
    fringe(s, ("#f6e3c0", "#e9cf9f"))
    s.box(28, 0, 844, 600, "#a8383a")
    s.box(52, 24, 796, 552, "#f6e3c0")
    s.box(66, 38, 768, 524, "#2f6f7a")
    for i in range(23):
        for y in (58, 542):
            s.shape(star(88 + i * 33, y, 11, 0.42, 4), "#f2b544")
    for i in range(14):
        for x in (86, 814):
            s.shape(star(x, 92 + i * 32, 11, 0.42, 4), "#f2b544")
    s.box(110, 82, 680, 436, "#f2b544")
    s.box(120, 92, 660, 416, "#a8383a")
    s.box(140, 112, 620, 376, "#f6e3c0")
    s.shape([(276, 262), (450, 132), (624, 262)], "#a8383a")
    s.shape([(312, 262), (450, 160), (588, 262)], "#c9583f")
    s.box(312, 262, 276, 188, "#e8a94e")
    s.box(530, 150, 34, 70, "#a8383a")
    s.shape([(405, 450), (405, 350), *ellipse(450, 350, 45, 45, 0, math.pi, 2 * math.pi, 20), (495, 450)], "#2f6f7a")
    s.shape(heart(450, 384, 22), "#f6e3c0")
    for x in (334, 518):
        s.box(x, 312, 48, 52, "#f6e3c0", 4)
        s.box(x + 5, 317, 38, 42, "#2f6f7a")
        s.line([(x + 24, 316), (x + 24, 360)], 5, "#f6e3c0")
    for side in (-1, 1):
        x = 450 + side * 226
        s.line([(x, 450), (x, 300)], 11, "#2f6f7a")
        for k in range(4):
            for t in (-1, 1):
                s.oval(x + t * 25, 320 + k * 34, 25, 12, "#5a9a72", turn=-t * 0.6)
        s.oval(x, 270, 30, colour="#c9583f")
        s.oval(x, 270, 13, colour="#f2b544")
    s.line([(150, 454), (750, 454)], 9, "#2f6f7a")
    return s


def patch_rug() -> Sheet:
    s = Sheet(900, 600)
    fringe(s, ("#8b5a9c", "#f2b544"))
    s.box(28, 0, 844, 600, "#5b3f73")
    grounds = ["#e8685c", "#f2b544", "#5ba2ae", "#8fb868", "#f59aa5", "#a677b8", "#f6e3c0"]
    marks = ["#fff3dc", "#c4553f", "#fff3dc", "#4c7a48", "#a8383a", "#ffd98a", "#3f7f8c"]
    size = 134
    for r in range(4):
        for c in range(6):
            n, x, y = (c * 3 + r * 5) % 7, 48 + c * size, 32 + r * size
            s.box(x, y, size - 4, size - 4, grounds[n], 6)
            kind, m, cx, cy = (c + r * 2) % 6, marks[n], x + 65, y + 65
            if kind == 0:
                for k in range(3):
                    s.line(ellipse(cx, cy, 18 + k * 16, 18 + k * 16), 7, m)
            elif kind == 1:
                s.shape(heart(cx, cy, 38), m)
            elif kind == 2:
                for i in range(3):
                    for j in range(3):
                        s.oval(x + 28 + i * 37, y + 28 + j * 37, 10, colour=m)
            elif kind == 3:
                s.shape(star(cx, cy, 46, 0.48), m)
            elif kind == 4:
                for k in range(4):
                    s.box(x + 10 + k * 30, y + 6, 14, size - 16, m)
            else:
                for k in range(6):
                    s.oval(cx + 25 * math.cos(k * 1.047), cy + 25 * math.sin(k * 1.047), 17, colour=m)
                s.oval(cx, cy, 14, colour=grounds[(n + 1) % 7])
            for t in range(0, size - 14, 14):
                for a, b in (((x + 6 + t, y + 5), (x + 13 + t, y + 5)), ((x + 5, y + 6 + t), (x + 5, y + 13 + t))):
                    s.line([a, b], 2.6, "#fffaf0", 0.85)
    return s


def pond_rug() -> Sheet:
    s = Sheet(600, 600)
    for r, c in ((300, "#2f5f5a"), (284, "#8fc08a"), (266, "#2f5f5a"), (258, "#3f97a5"), (205, "#52aab5"), (130, "#6fbdc2")):
        s.oval(300, 300, r, colour=c)
    for k in range(44):
        s.oval(300 + 275 * math.cos(k / 44 * 2 * math.pi), 300 + 275 * math.sin(k / 44 * 2 * math.pi), 5, colour="#f6e3c0")
    for x, y, r in ((185, 200, 60), (420, 230, 70), (250, 420, 66), (400, 420, 40), (300, 130, 34)):
        a = (x * 7 + y) % 6.28
        s.shape([(x, y), *ellipse(x, y, r, r, 0, a + 0.35, a + 5.95, 40)], "#4f8f55")
        s.shape([(x, y), *ellipse(x, y, r * 0.82, r * 0.82, 0, a + 0.45, a + 5.85, 40)], "#6bae62")
        for k in range(6):
            t = a + 0.9 + k * 0.85
            s.line([(x, y), (x + r * 0.62 * math.cos(t), y + r * 0.62 * math.sin(t))], 3, "#4f8f55")
    for x, y, r in ((420, 225, 34), (180, 196, 26)):
        for k in range(8):
            t = k * math.pi / 4
            s.oval(x + r * 0.7 * math.cos(t), y + r * 0.7 * math.sin(t), r * 0.62, r * 0.27, "#f7a9b8" if k % 2 else "#fbd0d6", turn=t)
        s.oval(x, y, r * 0.35, colour="#f2b544")
    for x, y, t, c in ((330, 320, 0.6, "#ee7b45"), (160, 330, -1.0, "#fff3dc"), (330, 495, 2.7, "#ee7b45")):
        def at(u: float, v: float, x: float = x, y: float = y, t: float = t) -> Point:
            return (x + u * math.cos(t) - v * math.sin(t), y + u * math.sin(t) + v * math.cos(t))
        s.shape([at(-26, 0), at(-58, -20), at(-48, 0), at(-58, 20)], c)
        s.oval(x, y, 38, 17, c, turn=t)
        s.oval(*at(8, -6), 11, 6, "#fff3dc" if c != "#fff3dc" else "#ee7b45", turn=t)
        for v in (-7, 7):
            s.oval(*at(27, v), 3.4, colour="#22313f")
    # The frog who owns it.
    s.oval(252, 424, 30, 26, "#a5cf5a")
    for x in (236, 268):
        s.oval(x, 402, 11, colour="#a5cf5a")
        s.oval(x, 400, 6.5, colour="#fffaf0")
        s.oval(x, 401, 3.6, colour="#22313f")
    s.line(ellipse(252, 420, 15, 9, 0, 0.3, 2.84, 10), 3.4, "#3d6b34")
    return s


def sunflower_rug() -> Sheet:
    s = Sheet(600, 600)
    s.oval(300, 300, 300, colour="#6b3f2a")
    s.oval(300, 300, 286, colour="#f6e3c0")
    s.oval(300, 300, 270, colour="#3f7f8c")
    for ring, count, length, colour, shift in ((190, 22, 78, "#d98a2e", 0.0), (176, 22, 74, "#f2b544", 0.5), (150, 18, 62, "#ffd35c", 0.2)):
        for k in range(count):
            t = (k + shift) / count * 2 * math.pi
            s.oval(300 + ring * math.cos(t), 300 + ring * math.sin(t), length, 26, colour, turn=t)
    s.oval(300, 300, 128, colour="#6b3f2a")
    s.oval(300, 300, 116, colour="#8c5636")
    for k in range(1, 170):
        r, t = 8.6 * math.sqrt(k), k * 2.39996
        s.oval(300 + r * math.cos(t), 300 + r * math.sin(t), 4.4, colour="#4d2b1c" if k % 2 else "#c98a4a")
    s.oval(390, 206, 24, 18, "#f2b544", turn=-0.6)
    for u in (-7, 5):
        s.line([(390 + u - 6, 206 - 14), (390 + u + 6, 206 + 14)], 6, "#3b2a20")
    for t in (-2.2, -1.0):
        s.oval(388 + 20 * math.cos(t), 200 + 20 * math.sin(t), 15, 9, "#ffffff", turn=t, alpha=0.8)
    return s


# Panels, 512 by 512, that meet their own edges on every side.


def everywhere(draw: Callable[[float, float], None], x: float, y: float, reach: float) -> None:
    """Draw again beyond the edges that a shape crosses."""
    for dx in (-512, 0, 512):
        for dy in (-512, 0, 512):
            if -reach < x + dx < 512 + reach and -reach < y + dy < 512 + reach:
                draw(x + dx, y + dy)


def boats() -> Sheet:
    s = Sheet(512, 512, "#dcebe6")
    for row in range(8):
        points = [(x, 40 + row * 64 + 7 * math.sin((x / 512 * 8 + row) * 2 * math.pi)) for x in range(-8, 521, 8)]
        s.line(points, 4, "#a9cfcb")

    def boat(c: str, d: str, x: float, y: float) -> None:
        s.shape([(x - 46, y), (x + 46, y), (x + 28, y + 26), (x - 28, y + 26)], c)
        s.shape([(x - 46, y), (x, y), (x - 6, y + 26), (x - 28, y + 26)], d)
        s.shape([(x - 26, y - 1), (x, y - 44), (x + 26, y - 1)], c)
        s.shape([(x - 26, y - 1), (x, y - 44), (x, y - 1)], d)

    inks = [("#e8685c", "#c9493d"), ("#f2b544", "#d9962b"), ("#3f7f8c", "#2f6673"), ("#fffaf0", "#e6dcc8")]
    for r in range(4):
        for c in range(3):
            everywhere(partial(boat, *inks[(c + r * 3) % 4]), c * 512 / 3 + (r % 2) * 85 + 60, r * 128 + 72, 60)
    return s


def lemons() -> Sheet:
    s = Sheet(512, 512, "#2f5f5a")

    def leaf(x: float, y: float, t: float, k: float) -> None:
        s.oval(x, y, 38 * k, 15 * k, "#5a9a62", turn=t)
        s.line([(x - 30 * k * math.cos(t), y - 30 * k * math.sin(t)), (x + 30 * k * math.cos(t), y + 30 * k * math.sin(t))], 2.6, "#8fc08a")

    def sprig(x: float, y: float) -> None:
        s.line(smooth([(x - 70, y + 50), (x, y + 6), (x + 62, y - 46)]), 6, "#8c6a3f")
        for u, v, t, k in ((-62, 18, 0.3, 1), (-24, 52, 1.1, 0.9), (26, -48, -1.3, 0.95), (66, -14, 0.3, 1), (8, -14, -0.4, 0.8)):
            leaf(x + u, y + v, t, k)
        for u, v, t in ((-34, 0, 0.7), (40, 26, 0.5)):
            s.oval(x + u, y + v, 33, 24, "#e0a82a", turn=t)
            s.oval(x + u - 3, y + v - 3, 29, 20, "#ffd84f", turn=t)
            s.oval(x + u + 33 * math.cos(t), y + v + 33 * math.sin(t), 6, colour="#e0a82a")
            s.oval(x + u - 10, y + v - 10, 8, 4, "#fff3b0", turn=t)
        for k in range(5):
            s.oval(x - 2 + 9 * math.cos(k * 1.257), y - 58 + 9 * math.sin(k * 1.257), 7.5, colour="#fffaf0")
        s.oval(x - 2, y - 58, 5, colour="#f2b544")

    for x, y in ((128, 110), (384, 110), (0, 366), (256, 366)):
        everywhere(sprig, x, y, 130)
    return s


def stars() -> Sheet:
    s = Sheet(512, 512, "#33396b")
    rng = np.random.default_rng(12)
    for _ in range(80):
        everywhere(lambda x, y: s.oval(x, y, 2.4, colour="#c7c4e8", alpha=0.7), rng.uniform(0, 512), rng.uniform(0, 512), 4)

    def moon(x: float, y: float) -> None:
        s.oval(x, y, 44, colour="#ffe9a8")
        s.oval(x + 19, y - 8, 38, colour="#33396b")
        s.line(ellipse(x - 26, y + 3, 7, 5, 0, 0.2, 2.9, 8), 3.4, "#a37840")

    def sleeper(x: float, y: float) -> None:
        s.shape(smooth(star(x, y, 40, 0.6), True, 5), "#f7c65c")
        for u in (-11, 11):
            s.line(ellipse(x + u, y, 6, 4, 0, 0.2, 2.9, 8), 3.2, "#8c5636")
        s.line(ellipse(x, y + 11, 5, 4, 0, 0.3, 2.8, 8), 3, "#8c5636")
        s.shape(smooth([(x - 23, y - 22), (x - 4, y - 50), (x + 34, y - 44), (x + 20, y - 20)]), "#e8685c")
        s.line([(x - 23, y - 21), (x + 20, y - 19)], 8, "#fffaf0")
        s.oval(x + 36, y - 43, 7, colour="#fffaf0")

    def cloud(x: float, y: float) -> None:
        for u, r in ((-34, 17), (-8, 26), (22, 21), (42, 12)):
            s.oval(x + u, y, r * 1.2, r * 0.8, "#8f95c9")

    for x, y in ((110, 100), (366, 356)):
        everywhere(moon, x, y, 60)
    for x, y in ((366, 110), (110, 366)):
        everywhere(sleeper, x, y, 70)
    for x, y in ((238, 228), (494, 484), (494, 236), (238, 492)):
        everywhere(cloud, x, y, 70)
    return s


def planks() -> Sheet:
    s = Sheet(512, 512, "#8c5a2f")
    rng = np.random.default_rng(4)
    tones = ["#dba05a", "#d2934d", "#e2ab68", "#c98a47"]
    for r in range(8):
        cut = [90, 300, 200, 420, 30, 350, 150, 470][r]
        for start, length in ((cut, 256), (cut + 256, 256)):
            tone = tones[int(rng.integers(4))]
            for dx in (-512, 0):
                x = start + dx
                s.box(x + 2, r * 64 + 2, length - 4, 60, tone, 4)
                for _ in range(1):
                    s.line([(x + 6, r * 64 + 5), (x + length - 6, r * 64 + 5)], 3, "#f3cb8e", 0.6)
                for k in range(3):
                    y = r * 64 + 17 + k * 15
                    s.line(smooth([(x + 14, y), (x + 80, y + (5 if k % 2 else -4)), (x + 170, y + 3), (x + length - 14, y - 2)]), 2.4, "#b0743a", 0.65)
                for u in (12, length - 12):
                    s.oval(x + u, r * 64 + 32, 3.4, colour="#7a4a28")
    return s


def checks() -> Sheet:
    s = Sheet(512, 512, "#fbf5e4")
    for r in range(4):
        for c in range(4):
            x, y = c * 128, r * 128
            if (r + c) % 2 == 0:
                s.box(x, y, 128, 128, "#8fd0b8")
                s.box(x + 9, y + 9, 110, 110, "#9edbc5", 5)
            else:
                s.box(x + 9, y + 9, 110, 110, "#fffdf5", 5)
    for r in range(4):
        for c in range(4):
            everywhere(lambda x, y: s.shape([(x, y - 19), (x + 19, y), (x, y + 19), (x - 19, y)], "#e8685c"), c * 128, r * 128, 30)
    return s


def flower_tiles() -> Sheet:
    s = Sheet(512, 512, "#e9eef2")
    for r in range(2):
        for c in range(2):
            x, y = c * 256 + 128, r * 256 + 128
            s.box(x - 124, y - 124, 248, 248, "#fbfaf4", 6)
            for k in range(8):
                t = k * math.pi / 4
                s.oval(x + 50 * math.cos(t), y + 50 * math.sin(t), 40, 15, "#3f6fae" if k % 2 else "#6f9fd2", turn=t)
            s.oval(x, y, 20, colour="#f2b544")
            for sx in (-1, 1):
                for sy in (-1, 1):
                    ax, ay = x + sx * 124, y + sy * 124
                    a = math.atan2(-sy, -sx)
                    s.shape([(ax, ay), *ellipse(ax, ay, 62, 62, 0, a - math.pi / 4, a + math.pi / 4, 16)], "#3f6fae")
                    s.shape([(ax, ay), *ellipse(ax, ay, 42, 42, 0, a - math.pi / 4, a + math.pi / 4, 16)], "#fbfaf4")
                    s.shape([(ax, ay), *ellipse(ax, ay, 25, 25, 0, a - math.pi / 4, a + math.pi / 4, 16)], "#e8685c")
    return s


# The parts of the Welcome Clock. Each has an outline, measured from 0 to 256 across its own square.


def hand_outline(big: bool) -> list[Point]:
    """A pointing hand on a stick: also a real clock hand."""
    k = 0 if big else 34
    return [*rounded(112, 118 - k * 0.2, 32, 122 - k, 14)[9:27], (112, 128), *smooth([(96, 118), (84, 92), (92, 74), (110, 76), (112, 20 + k), (128, 10 + k), (144, 20 + k), (146, 74), (166, 82), (166, 108), (150, 126)])]


def key_outline() -> list[Point]:
    return [*ellipse(128, 70, 58, 58, 0, 1.95, 1.95 + 5.5, 40), (142, 128), (142, 176), (182, 176), (182, 196), (162, 196), (162, 206), (182, 206), (182, 228), (142, 228), (142, 242), (114, 242), (114, 128)]


def bird_outline() -> list[Point]:
    return smooth([(30, 96), (62, 84), (74, 50), (110, 34), (146, 50), (156, 92), (196, 104), (240, 88), (232, 128), (198, 168), (164, 208), (152, 236), (112, 236), (104, 208), (66, 176), (58, 122)], True, 6)


def pendulum_outline() -> list[Point]:
    return [*ellipse(128, 184, 58, 58, 0, -1.33, -1.33 + 5.8, 44), (114, 20), (128, 10), (142, 20)]


def bell_outline() -> list[Point]:
    return smooth([(128, 14), (150, 34), (146, 50), (186, 84), (196, 150), (222, 190), (218, 206), (154, 208), (146, 236), (110, 236), (102, 208), (38, 206), (34, 190), (60, 150), (70, 84), (110, 50), (106, 34)], True, 5)


def door_outline() -> list[Point]:
    return [(58, 240), (58, 104), *ellipse(128, 104, 70, 88, 0, math.pi, 2 * math.pi, 28), (198, 104), (198, 240)]


OUTLINES: dict[str, list[Point]] = {
    "big_hand": hand_outline(True),
    "little_hand": hand_outline(False),
    "twelve": rounded(22, 38, 212, 180, 40),
    "pendulum": pendulum_outline(),
    "key": key_outline(),
    "cuckoo": bird_outline(),
    "chime": bell_outline(),
    "little_door": door_outline(),
}


def inwards(points: list[Point], by: float) -> list[Point]:
    """The outline a little smaller. Good enough for a rim."""
    p = np.asarray(points, float)
    along = np.roll(p, -1, 0) - np.roll(p, 1, 0)
    along /= np.maximum(np.linalg.norm(along, axis=1, keepdims=True), 1e-6)
    turn = np.sign(np.sum(p[:, 0] * np.roll(p[:, 1], -1) - np.roll(p[:, 0], -1) * p[:, 1]))
    side = np.stack([-along[:, 1], along[:, 0]], 1) * turn
    return [tuple(q) for q in p + side * by]


def part(name: str) -> Sheet:
    s = Sheet(256, 256)
    outline = OUTLINES[name]
    body, rim = {
        "big_hand": ("#f2b544", "#a86a1e"), "little_hand": ("#ffd35c", "#b9772a"), "twelve": ("#c9493d", "#7f2b2b"),
        "pendulum": ("#f2c14e", "#a86a1e"), "key": ("#d9a23f", "#8c5a1e"), "cuckoo": ("#5ba2c8", "#2f5f86"),
        "chime": ("#ffd35c", "#b0741f"), "little_door": ("#4f9a7a", "#2c5f4a"),
    }[name]
    # A wider skirt of the rim colour, so that the sides never catch an empty pixel.
    s.shape(inwards(outline, -7), rim)
    s.shape(outline, rim)
    s.shape(inwards(outline, 7), body)
    if name in ("big_hand", "little_hand"):
        k = 0 if name == "big_hand" else 34
        s.line([(121, 30 + k), (119, 88)], 6, "#fff0b0", 0.8)
        for y in (88, 100, 112):
            s.line([(148, y), (160, y)], 4, rim)
        s.line(smooth([(100, 84), (112, 92), (112, 112)]), 4, rim)
        s.box(106, 128 - k * 0.2, 44, 17, "#c9493d", 7)
        s.oval(128, 222 - k * 1.1, 6, colour=rim)
    elif name == "twelve":
        s.line([(64, 92), (88, 74), (88, 184)], 21, "#fff3dc")
        s.line(smooth([(124, 98), (142, 76), (176, 74), (190, 98), (176, 126), (124, 182)]), 21, "#fff3dc")
        s.line([(124, 182), (196, 182)], 21, "#fff3dc")
        for x, y in ((42, 58), (214, 58), (42, 198), (214, 198)):
            s.oval(x, y, 6, colour="#f2b544")
    elif name == "pendulum":
        s.oval(128, 184, 40, colour="#fff0b0")
        s.oval(134, 190, 36, colour="#f2c14e")
        for x in (112, 144):
            s.oval(x, 178, 5, colour="#7a4a1e")
        s.line(ellipse(128, 188, 16, 13, 0, 0.3, 2.84, 12), 5, "#7a4a1e")
        s.line([(124, 26), (124, 122)], 4, "#fff0b0", 0.9)
    elif name == "key":
        s.oval(128, 70, 27, colour=rim)
        s.shape(heart(128, 72, 19), "#c9493d")
        s.line(ellipse(128, 70, 44, 44, 0, 3.4, 4.9, 14), 6, "#fff0b0", 0.9)
        s.line([(122, 136), (122, 230)], 5, "#fff0b0", 0.9)
    elif name == "cuckoo":
        s.shape(smooth([(74, 128), (108, 110), (140, 140), (150, 200), (112, 214), (76, 176)], True), "#f6e3c0")
        s.shape([(33, 96), (64, 84), (66, 106)], "#f2b544")
        s.oval(100, 78, 14, colour="#fffaf0")
        s.oval(97, 79, 7.5, colour="#22313f")
        s.oval(94, 76, 2.5, colour="#ffffff")
        s.shape(smooth([(136, 116), (186, 118), (222, 104), (190, 154), (150, 166)], True), "#3f7fa8")
        for a, b in (((156, 132), (196, 124)), ((156, 148), (184, 144))):
            s.line([a, b], 5, "#8fc4de")
        s.oval(116, 100, 9, 6, "#f59aa5", alpha=0.85)
    elif name == "chime":
        s.line(smooth([(92, 80), (80, 120), (78, 162)]), 9, "#fff3c0")
        s.line(smooth([(56, 176), (128, 188), (200, 176)]), 9, "#c9493d")
        s.oval(128, 222, 11, colour="#7a4a1e")
        for x in (112, 146):
            s.oval(x, 118, 6, colour="#7a4a1e")
        s.line(ellipse(129, 130, 15, 11, 0, 0.3, 2.84, 12), 5, "#7a4a1e")
    elif name == "little_door":
        for x in (92, 128, 164):
            s.line([(x, 34 if x == 128 else 54), (x, 232)], 4, "#3b7a60")
        s.box(74, 128, 40, 10, "#2c5f4a", 4)
        s.box(74, 206, 40, 10, "#2c5f4a", 4)
        s.shape(heart(128, 88, 23), "#ffe08a")
        s.oval(176, 164, 8, colour="#f2b544")
    return s


def dial() -> Sheet:
    s = Sheet(256, 256, "#7a4a35")
    s.oval(128, 128, 126, colour="#a86a1e")
    s.oval(128, 128, 116, colour="#fff6e0")
    s.line(ellipse(128, 128, 72, 72), 2.5, "#d9b98a")
    for k in range(1, 12):
        t = k * math.pi / 6
        x, y = 128 + 94 * math.sin(t), 128 - 94 * math.cos(t)
        if k % 3:
            s.oval(x, y, 7, colour="#3f7f8c")
        else:
            s.shape(heart(x, y, 13), "#c9493d")
    for x in (100, 156):
        s.oval(x, 150, 8, colour="#4a3328")
        s.oval(x - 2, 147, 2.6, colour="#ffffff")
    s.line(ellipse(128, 158, 24, 19, 0, 0.3, 2.84, 14), 5, "#4a3328")
    for x in (84, 172):
        s.oval(x, 168, 11, 7, "#f5a78f", alpha=0.8)
    return s


def wood() -> Sheet:
    s = Sheet(256, 256, "#9a5f3c")
    for x in range(0, 256, 64):
        s.box(x + 2, 0, 60, 256, "#a86a45" if x % 128 else "#a0643f")
        for k in range(3):
            s.line([(x + 14 + k * 16, 0), (x + 17 + k * 16, 128), (x + 13 + k * 16, 256)], 2.4, "#80492c", 0.7)
    return s


def shingles() -> Sheet:
    s = Sheet(256, 256, "#8f3230")
    for r in range(9, -1, -1):
        for c in range(-1, 9):
            x = c * 32 + (r % 2) * 16
            s.shape([(x, r * 28 - 12), (x + 32, r * 28 - 12), *ellipse(x + 16, r * 28 + 8, 16, 18, 0, 0, math.pi, 12)], ["#c9493d", "#bb4038", "#d4584a"][(r * 2 + c) % 3])
            s.line(ellipse(x + 16, r * 28 + 8, 15, 17, 0, 0.1, 3.04, 12), 2.4, "#7f2b2b")
    return s


def front() -> Sheet:
    """The box under the dial: painted flowers around the window that the pendulum swings in."""
    s = Sheet(256, 256, "#e9cf9f")
    s.box(0, 0, 256, 256, "#7a4a35")
    s.box(12, 12, 232, 232, "#f3dfb6", 10)
    s.shape([(72, 220), (72, 96), *ellipse(128, 96, 56, 56, 0, math.pi, 2 * math.pi, 24), (184, 96), (184, 220)], "#7a4a35")
    s.shape([(82, 211), (82, 96), *ellipse(128, 96, 46, 46, 0, math.pi, 2 * math.pi, 24), (174, 96), (174, 211)], "#3b2a3f")
    for side in (-1, 1):
        x = 128 + side * 86
        s.line(smooth([(x, 226), (x + side * 7, 160), (x - side * 5, 96), (x, 52)]), 5, "#4f8f55")
        for k in range(4):
            s.oval(x + (9 if k % 2 else -9), 200 - k * 38, 11, 6, "#6bae62", turn=0.6 if k % 2 else -0.6)
        for y, c in ((48, "#e8685c"), (122, "#f2b544"), (190, "#6f9fd2")):
            for k in range(5):
                s.oval(x + 9 * math.cos(k * 1.257), y + 9 * math.sin(k * 1.257), 7.4, colour=c)
            s.oval(x, y, 5, colour="#fffaf0")
    return s
