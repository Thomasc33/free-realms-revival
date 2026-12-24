"""Paint the look packs: python3 packs/tools/plus_looks.py [painted|winter|candy ...] [--only NAME ...]

Needs numpy, scipy and Pillow. Writes plus-looks-<look>/client/*.dds. The same numbers always
give the same pictures. The game's names, sizes and which part of a picture sits where are facts
about the models; every shape and colour here is ours.
"""

import argparse
import logging
import zlib
from collections.abc import Callable
from concurrent.futures import ProcessPoolExecutor
from itertools import pairwise
from pathlib import Path

import numpy as np
from detail import save_dds
from paint import (
    Canvas,
    Cells,
    clouds,
    curve,
    leaf_outline,
    mix,
    noise,
    ramp,
    ranks,
    relief,
    rgb,
    smooth,
    spread,
    steps,
    under_the_sun,
)
from scipy.ndimage import gaussian_filter, label

log = logging.getLogger(__name__)
Rng = np.random.Generator
Picture = np.ndarray
ROOT = Path(__file__).resolve().parent.parent


def colours(text: str) -> list[np.ndarray]:
    return [rgb(code) for code in text.split()]


LOOKS = {
    "painted": {
        "grass": "#1d5a26 #2f7a2a #4a9a30 #74b83c",
        "grass_dark": "#12402a #1c5a30 #2c7436 #4a9040",
        "dirt": "#54402c #6a5036 #7e6246 #967a5a",
        "stone": "#2c5468 #3c7088 #5490a2 #82b4ba",
        "cobble": "#35566a #44697a #587c84 #5c6084 #6f8078",
        "joint": "#3a4038",
        "bark": "#3c2416 #5e3a22 #84553a #ac7a50",
        "leaf": "#174a22 #2b6e2a #4c942e #86bc3e",
        "giant_leaf": "#1a4a1c #35741f #629a26 #b2b838",
        "flower": "#f4e8c0 #f0a03c #e8604c #b088e0",
        "roof": "#6a2418 #94381f #b8562c #dc8644",
        "wood": "#4e2a18 #74422a #985e3a #bc8456",
        "wall": "#8a6026 #a87a34 #c89c4c #e0bc6c",
        "wall2": "#1f4c66 #2c6680 #42829a #68a4b2",
        "wall3": "#a07c34 #bc9844 #d4b45c #e8d084",
    },
    "winter": {
        "grass": "#5c82b8 #8fafd6 #c0d4ea #eef4fa",
        "grass_dark": "#4a6c9c #7292c0 #9cb8da #cadaec",
        "dirt": "#6a6470 #8b8896 #aeb2c4 #d0d8e4",
        "stone": "#304a68 #446484 #6586a4 #9ab4c8",
        "cobble": "#4a6484 #5c7a98 #7690aa #6a7098 #8ca2b4",
        "joint": "#b4c8e0",
        "bark": "#33241f #54392f #785848 #a08474",
        "leaf": "#2a5560 #4c7c84 #8cb0bc #dce8f0",
        "giant_leaf": "#34606a #5c8a90 #9cbcc4 #e2ecf2",
        "flower": "#dce8f4 #a4d0ec #d04848 #e8f0f8",
        "roof": "#5c2028 #802c30 #a4443c #c86c54",
        "wood": "#46291f #684032 #8a5c48 #ae8468",
        "wall": "#7c5830 #9a7240 #b89256 #d2b278",
        "wall2": "#20466a #2e6086 #4680a2 #72a4bc",
        "wall3": "#94763c #b0904e #c8ac68 #dcc890",
    },
    "candy": {
        "grass": "#b04a80 #cc6698 #e088b0 #f0b0c8",
        "grass_dark": "#6a3a90 #8652aa #a474c2 #c49cd8",
        "dirt": "#3e2014 #58301c #744428 #946040",
        "stone": "#2c8078 #48a294 #74c0ae #aedcc8",
        "cobble": "#c05a62 #d08a3c #c8b04a #58a07c #7a70b8",
        "joint": "#e8d8c8",
        "bark": "#5a2a1a #8a4a28 #b87840 #e0b070",
        "leaf": "#a83c74 #cc5c92 #e68ab2 #f8c0d4",
        "giant_leaf": "#3c8a90 #5cb0ac #90d0c4 #cceadc",
        "flower": "#f8f0e0 #f4c040 #54b8d0 #e85a7a",
        "roof": "#a02c48 #c44460 #e07084 #f4a8ac",
        "wood": "#6c3818 #96562a #bc7c42 #dca468",
        "wall": "#a8743a #c4925a #dcb07c #eccca0",
        "wall2": "#3a8a96 #58a8b0 #84c4c6 #b4dcd8",
        "wall3": "#c0808c #d49ca4 #e4b8ba #f2d4d0",
    },
}


class Look:
    def __init__(self, name: str) -> None:
        self.name = name
        self.snow = name == "winter"
        self.candy = name == "candy"
        self.table = {role: colours(text) for role, text in LOOKS[name].items()}

    def __getitem__(self, role: str) -> list[np.ndarray]:
        return self.table[role]


SNOW = colours("#6488bc #98b6da #c8daec #f4f8fc")
# Sanctuary's sun is about twice as bright as the picture: white in a picture burns out, and the
# town's own ground is about 0.35 bright. Light colours are pulled down this strongly.
SUN = {"painted": 0.05, "winter": 0.0, "candy": 0.12}


def snowed(below: Picture, amount: Picture, rng: Rng) -> Picture:
    """Snow where `amount` is over a half, with a blue lower edge and its own soft shading."""
    h, w = amount.shape
    soft = noise(rng, h, w, 9)
    white = ramp(0.45 + 0.5 * soft + 0.25 * relief(amount, 14), SNOW)
    rim = smooth(0.40, 0.5, amount) * (1 - smooth(0.5, 0.62, amount))
    out = mix(below, below * 0.72, smooth(0.36, 0.5, amount))
    out = mix(out, white, smooth(0.48, 0.52, amount))
    return mix(out, SNOW[0], rim * smooth(0.48, 0.52, amount) * 0.7)


# Ground


def drifts(rng: Rng, n: int, size: float) -> Picture:
    """How much snow lies where, about 0 to 1. Small and even: a big patch shows as rows on wide ground."""
    small = clouds(rng, n, n, size, 3)
    even = small - gaussian_filter(small, size * 1.6, mode="wrap")
    return ranks(even)


def grass(look: Look, rng: Rng, n: int, dark: bool = False) -> tuple[Picture, Picture]:
    tones = look["grass_dark" if dark else "grass"]
    patch = clouds(rng, n, n, n / 9)
    if look.snow:
        drift = clouds(rng, n, n, n / 8, 3, (0.7, 1.3))
        light = relief(drift, 16)
        out = ramp(steps(0.52 + 0.34 * light + 0.2 * (patch - 0.5), 6, 0.45), tones)
        c = Canvas(n, n)
        for _ in range(int(n * 0.09)):
            x, y = rng.random(2) * n
            for _ in range(rng.integers(3, 6)):
                blade = curve(
                    (x, y),
                    rng.normal(-1.57, 0.5),
                    n * rng.uniform(0.012, 0.03),
                    rng.normal(0, 0.7),
                )
                shade = colours("#5c7c74 #86a08c #a8b89c")[rng.integers(3)]
                c.stroke(blade, np.linspace(n / 280, n / 900, 8), shade)
        out = c.over(out, 0.25, 2)
        spark = Canvas(n, n)
        for _ in range(int(n * 0.35)):
            spark.dot(
                *(rng.random(2) * n), n * rng.uniform(0.0008, 0.0022), (0.97, 0.99, 1)
            )
        s = spark.done()
        return mix(out, s[..., :3], s[..., 3]), 0.06 + 0.5 * s[..., 3]
    if look.candy:
        swirl = clouds(rng, n, n, n / 7)
        bands = 0.5 + 0.5 * np.sin(swirl * 2 * np.pi * 5)
        out = ramp(
            steps(
                0.35 + 0.3 * bands + 0.3 * relief(bands, 3) + 0.15 * (patch - 0.5),
                6,
                0.45,
            ),
            tones,
        )
        c = Canvas(n, n)
        for _ in range(int(n * 0.55)):
            x, y = rng.random(2) * n
            a, long = rng.uniform(0, np.pi), n * rng.uniform(0.008, 0.013)
            d = np.array([np.cos(a), np.sin(a)]) * long
            tone = (look["flower"] + look["cobble"])[rng.integers(9)]
            c.stroke([(x, y), (x + d[0], y + d[1])], [n / 190] * 2, tone * 0.92)
            c.stroke(
                [(x, y - n / 900), (x + d[0] * 0.8, y + d[1] * 0.8 - n / 900)],
                [n / 700] * 2,
                tone * 0.4 + 0.6,
            )
        return c.over(out, 0.35, 2), 0.10 + 0.25 * smooth(0.6, 1, bands)
    out = ramp(0.12 + 0.36 * steps(patch, 5), tones)
    # Tufts from dark to light, so that light blades lie on top.
    count = int(n * (1.5 if dark else 1.9))
    c = Canvas(n, n)
    for i in range(count):
        x, y = rng.random(2) * n
        depth = i / count
        tone = depth * 0.62 + 0.22 * patch[int(y), int(x)] + rng.normal(0, 0.04)
        lean = rng.normal(0, 0.25)
        for k in range(rng.integers(4, 7)):
            angle = -np.pi / 2 + lean + (k - 2) * 0.27 + rng.normal(0, 0.08)
            long = n * rng.uniform(0.018, 0.034)
            blade = curve(
                (x + (k - 2) * n * 0.0022, y),
                angle,
                long,
                rng.normal(0, 0.45) + (k - 2) * 0.12,
            )
            colour = ramp(np.array(tone + 0.08 * (k % 2)), tones)
            c.stroke(blade, np.linspace(n / 210, n / 1100, 8), colour)
    out = c.over(out, 0.3, 3)
    c = Canvas(n, n)
    for _ in range(int(n * (0.012 if dark else 0.026))):
        x, y = rng.random(2) * n
        tone, r = look["flower"][rng.integers(4)], n * rng.uniform(0.0045, 0.0065)
        for k in range(5):
            a = k * 2 * np.pi / 5 + x
            c.dot(x + np.cos(a) * r, y + np.sin(a) * r, r * 0.62, tone * 0.85)
        c.dot(x, y, r * 0.5, rgb("#e8b830"))
    out = c.over(out, 0.4, 2)
    return out, 0.03 + 0.12 * smooth(0.55, 0.9, out.mean(-1))


def dirt(look: Look, rng: Rng, n: int) -> tuple[Picture, Picture]:
    tones = look["dirt"]
    broad = clouds(rng, n, n, n / 7)
    clods = Cells(rng, n, n, 420, 1, 1.25, n / 26, n / 40)
    dome = smooth(0, n / 60, clods.edge)
    light = -(clods.dx + clods.dy) / (n / 18)
    tone = (
        0.30
        + 0.13 * dome
        + 0.09 * light * dome
        + 0.30 * (broad - 0.5)
        + clods.each(rng, -0.05, 0.05)
    )
    out = ramp(steps(tone, 7, 0.4), tones)
    c = Canvas(n, n)
    for _ in range(int(n * 0.10)):
        x, y = rng.random(2) * n
        r, turn = n * rng.uniform(0.004, 0.012), rng.uniform(0, 3)
        base = ramp(
            np.array(rng.uniform(0.45, 0.8)),
            tones if not look.candy else look["cobble"],
        )
        if not look.candy:
            base = mix(base, rgb("#9c9484"), 0.45)
        c.dot(x, y, r, base * 0.72, 1, 0.75, turn)
        c.dot(x - r * 0.12, y - r * 0.14, r * 0.8, base, 1, 0.72, turn)
        c.dot(
            x - r * 0.3,
            y - r * 0.3,
            r * 0.34,
            base * 0.6 + 0.4 * tones[3],
            1,
            0.7,
            turn,
        )
    out = c.over(out, 0.45, 3)
    if look.snow:
        out = snowed(out, 0.42 + 0.55 * (drifts(rng, n, n / 26) - 0.5), rng)
    return out, 0.03 + 0.08 * dome


def cobbles(
    look: Look, rng: Rng, n: int, count: int, shade: float = 1.0
) -> tuple[Picture, Picture]:
    c = Cells(rng, n, n, count, 4, 1.12, n / 40, n / 24)
    size = n / np.sqrt(count)
    dome = smooth(size * 0.03, size * 0.3, c.edge)
    body = smooth(size * 0.018, size * 0.06, c.edge)
    light = -(c.dx * 0.8 + c.dy) / size
    grain = clouds(rng, n, n, n / 30, 3, (0.7, 1.4))
    tone = np.array(look["cobble"])[rng.integers(0, 5, count)][c.id]
    level = (
        0.50
        + 0.26 * dome
        + 0.42 * light
        + 0.22 * (grain - 0.5)
        + c.each(rng, -0.10, 0.10)
    )
    level = steps(level, 6, 0.38)[..., None]
    stone = np.where(
        level < 0.5,
        tone * (0.55 + 0.9 * level),
        mix(tone, tone * 0.6 + 0.34, (level - 0.5) * 1.1),
    )
    if look.candy:
        spot = clouds(rng, n, n, n / 60)
        stone = mix(stone, stone * 0.6 + 0.4, smooth(0.72, 0.76, spot) * 0.8)
    joint = look["joint"][0] * (0.8 + 0.4 * grain[..., None])
    if not look.snow and not look.candy:
        joint = mix(
            joint, rgb("#4a7a2c"), smooth(0.62, 0.7, clouds(rng, n, n, n / 10)) * 0.9
        )
    out = mix(joint, stone * shade, body)
    if look.snow:
        out = snowed(out, 0.66 * clouds(rng, n, n, n / 11) + 0.30 * (1 - dome), rng)
    return out, 0.04 + 0.22 * dome * smooth(0.5, 0.9, level[..., 0])


def rock(look: Look, rng: Rng, n: int) -> tuple[Picture, Picture]:
    """Big flat chips laid over each other, as if cut with a wide brush."""
    big = Cells(rng, n, n, 15, 2, 0.75, n / 9, n / 9)
    small = Cells(rng, n, n, 90, 1, 0.65, n / 16, n / 20)
    broad = clouds(rng, n, n, n / 5)
    face = big.each(rng, -0.13, 0.13) - (big.dx * 0.5 + big.dy) / n * 0.75
    chip = small.each(rng, -0.075, 0.075) - (small.dx * 0.4 + small.dy) / n * 0.7
    tone = 0.44 + face + chip + 0.24 * (broad - 0.5)
    broken = smooth(0.50, 0.62, clouds(rng, n, n, n / 8))
    crack = (1 - smooth(n * 0.001, n * 0.007, big.edge)) * broken
    # A short piece of a crack would show as the same dark mark all over a cliff.
    piece, _ = label(crack > 0.2)
    crack = crack * (np.bincount(piece.ravel())[piece] > n * n / 200)
    lip = smooth(n * 0.008, n * 0.012, big.edge) * (
        1 - smooth(n * 0.012, n * 0.028, big.edge)
    )
    lit = lip * (big.dx + big.dy < 0) * broken
    out = ramp(steps(tone + 0.17 * lit, 7, 0.4), look["stone"])
    out = mix(out, look["stone"][0] * 0.62, crack * 0.85)
    if look.snow:
        out = snowed(
            out,
            0.42 + 0.55 * (drifts(rng, n, n / 22) - 0.5),
            rng,
        )
    elif look.candy:
        c = Canvas(n, n)
        for _ in range(int(n * 0.12)):
            c.dot(
                *(rng.random(2) * n),
                n * rng.uniform(0.002, 0.005),
                rgb("#f4fbf4"),
                0.85,
            )
        out = c.over(out)
    else:
        moss = 0.75 * clouds(rng, n, n, n / 10) + 0.25 * noise(rng, n, n, n / 70)
        green = ramp(0.35 + 0.5 * noise(rng, n, n, n / 90), look["grass_dark"])
        out = mix(out, green, smooth(0.70, 0.84, moss) * 0.6)
    return out, 0.05 + 0.16 * smooth(0.45, 0.8, tone)


# Wood and walls


def grain_wood(
    tones: list[np.ndarray],
    rng: Rng,
    h: int,
    w: int,
    across: bool = True,
    lines: float = 9,
) -> Picture:
    """Long flowing grain. `across`: it runs left to right."""
    a, b = (h, w) if across else (w, h)
    bend = noise(rng, a, b, a / 7 if a > 40 else 8, (1, 4)) - 0.5
    y = np.linspace(0, 1, a, endpoint=False)[:, None] * np.ones((1, b))
    wave = 0.5 + 0.5 * np.sin(2 * np.pi * (y * lines + bend * 2.6))
    fine = noise(rng, a, b, 1.6, (1, 14))
    out = ramp(
        steps(0.28 + 0.36 * wave + 0.28 * (fine - 0.5) + 0.12 * bend, 6, 0.4), tones
    )
    out = mix(out, tones[0] * 0.8, smooth(0.93, 1.0, 1 - wave) * 0.55)
    return out if across else out.transpose(1, 0, 2)


def planks(tones: list[np.ndarray], rng: Rng, h: int, w: int, count: int) -> Picture:
    """Upright boards side by side; left fits right."""
    cut = np.round(
        np.linspace(0, w, count + 1)
        + np.r_[0, rng.uniform(-0.18, 0.18, count - 1) * w / count, 0]
    ).astype(int)
    out = np.zeros((h, w, 3))
    for left, right in pairwise(cut):
        wide = right - left
        board = grain_wood(
            tones, rng, h, wide, False, rng.uniform(1.6, 2.8)
        ) * rng.uniform(0.86, 1.12)
        x = np.arange(wide)
        lit = smooth(5, 1.5, x) if wide > 12 else 0 * x
        dark = smooth(wide - 6, wide - 1.5, x) + smooth(1.5, 0, x)
        board = mix(board, tones[3], np.broadcast_to(lit * 0.45, (h, wide)))
        out[:, left:right] = mix(
            board,
            tones[0] * 0.5,
            np.broadcast_to(np.clip(dark, 0, 1) * 0.85, (h, wide)),
        )
    return out


def edges(
    band: Picture, top: float = 0.45, bottom: float = 0.35, reach: int = 26
) -> Picture:
    """Shade under the roof line and at the foot of a band."""
    y = np.arange(band.shape[0])[:, None]
    d = top * np.exp(-y / reach) + bottom * np.exp(-(band.shape[0] - 1 - y) / reach)
    return band * (1 - d[..., None])


def plaster(tones: list[np.ndarray], rng: Rng, h: int, w: int) -> Picture:
    """Wide dabs of a brush on a wall."""
    c = Canvas(h, w, (False, True), 2)
    for _ in range(int(h * w / 420)):
        x, y = rng.random() * w, rng.random() * h
        line = curve(
            (x, y), rng.normal(-1.5, 0.35), rng.uniform(26, 60), rng.normal(0, 0.4), 6
        )
        c.stroke(
            line,
            np.array([4, 9, 11, 11, 9, 4]) * rng.uniform(0.7, 1.3),
            ramp(np.array(rng.normal(0.55, 0.14)), tones),
            0.85,
        )
    return c.over(np.ones((h, w, 3)) * tones[1])


def shingles(
    look: Look, rng: Rng, h: int, w: int, rows: int, across: int, sideways: bool = False
) -> Picture:
    """Round-ended roof tiles, laid from the bottom row up."""
    if sideways:
        return shingles(look, rng, w, h, across, rows).transpose(1, 0, 2)
    tones = look["roof"]
    out = np.ones((h, w, 3)) * tones[0] * 0.5
    c = Canvas(h, w, (True, True), 3)
    high, wide = h / rows, w / across
    for r in range(rows, -1, -1):
        for k in range(across):
            x = (k + 0.5 * (r % 2)) * wide + wide / 2 + rng.normal(0, wide * 0.02)
            y = r * high
            t = np.linspace(0, np.pi, 14)
            tone = np.clip(rng.normal(0.55, 0.13), 0.2, 0.9)
            for grow, colour in (
                (1.0, tones[0] * 0.55),
                (0.9, ramp(np.array(tone), tones)),
                (0.62, ramp(np.array(tone + 0.16), tones)),
            ):
                end = y + high * (1.28 if grow == 1 else 1.18 if grow > 0.7 else 0.95)
                rx = wide * 0.5 * grow
                low = np.stack(
                    [x + np.cos(t) * rx, end - high * 0.45 + np.sin(t) * high * 0.45], 1
                )
                c.shape(
                    np.concatenate([[(x + rx, y - 2)], low, [(x - rx, y - 2)]]), colour
                )
            c.stroke(
                curve((x - wide * 0.22, y + high * 0.45), 1.45, high * 0.4, 0.2, 5),
                [1, 3, 3, 2, 0.5],
                tones[3],
                0.55,
            )
    out = c.over(out)
    if look.snow:
        out = snowed(out, 0.5 + 0.9 * (clouds(rng, h, w, w / 5) - 0.5), rng)
    return out


def bark(
    look: Look, rng: Rng, n: int, green: float = 0.0, ridges: int = 7
) -> tuple[Picture, Picture]:
    tones = look["bark"]
    drift = (noise(rng, n, n, n / 13, (1.6, 1)) - 0.5) * 1.5 + (
        noise(rng, n, n, n / 34, (2.2, 1)) - 0.5
    ) * 0.32
    x = np.linspace(0, 1, n, endpoint=False)[None, :] * np.ones((n, 1))
    phase = (x * ridges + drift) % 1
    if look.candy:
        # Two colours twisted round each other, as in a sugar stick.
        y = np.linspace(0, 1, n, endpoint=False)[:, None]
        phase = (x * 5 + y * 3 + drift * 0.25) % 1
        round_ = np.sin(np.pi * phase)
        out = np.where(
            (phase < 0.5)[..., None],
            ramp(0.25 + 0.6 * np.sin(2 * np.pi * phase) ** 1 * 0.9, tones),
            ramp(
                0.35 + 0.6 * np.abs(np.sin(2 * np.pi * phase)),
                colours("#c89890 #e0b8ac #f0d4c8 #fbeee4"),
            ),
        )
        out = mix(
            out,
            tones[0],
            smooth(0.06, 0.0, np.minimum(phase % 0.5, 0.5 - phase % 0.5)) * 0.6,
        )
        return out, 0.05 + 0.2 * smooth(0.8, 1, round_)
    # A ridge rises slowly, catches light at its left edge and falls into a dark groove.
    shape = smooth(0.0, 0.16, phase) * (1 - 0.55 * smooth(0.35, 1.0, phase))
    fine = noise(rng, n, n, n / 170, (9, 1))
    broad = clouds(rng, n, n, n / 6)
    tone = 0.08 + 0.66 * shape + 0.22 * (fine - 0.5) + 0.2 * (broad - 0.5)
    out = ramp(steps(tone, 6, 0.4), tones)
    out = mix(
        out, tones[0] * 0.55, smooth(0.05, 0.0, np.minimum(phase, 1 - phase)) * 0.8
    )
    c = Canvas(n, n)
    for _ in range(9):
        cx, cy, r = *(rng.random(2) * n), n * rng.uniform(0.012, 0.024)
        for grow, colour in (
            (1.5, tones[1]),
            (1.15, tones[2]),
            (0.8, tones[0]),
            (0.45, tones[0] * 0.5),
        ):
            c.dot(cx, cy, r * grow, colour, 1, 1.7, 0.1)
    out = c.over(out, 0.25, 2)
    if look.snow:
        edge = smooth(0.0, 0.3, phase) * (1 - smooth(0.3, 0.6, phase))
        out = snowed(
            out, 0.62 * clouds(rng, n, n, n / 14, 3, (1.6, 0.8)) + 0.13 * edge, rng
        )
    else:
        moss = 0.62 * drifts(rng, n, n / 18) + 0.38 * noise(rng, n, n, n / 80)
        line = 0.86 - green * 0.24
        tuft = ramp(0.25 + 0.6 * noise(rng, n, n, n / 100), look["grass_dark"])
        out = mix(out, tuft, smooth(line, line + 0.03, moss) * 0.85)
    return out, np.full((n, n), 0.02)


# Leaves


def paint_leaf(
    c: Canvas,
    look: Look,
    start: tuple,
    angle: float,
    long: float,
    wide: float,
    tone: float,
    bend: float,
    tones: list[np.ndarray],
    veins: bool = False,
) -> None:
    outline, mid = leaf_outline(start, angle, long, wide, bend)
    c.shape(outline, ramp(np.array(tone), tones))
    half = np.concatenate([outline[:12], mid[::-1]])
    c.shape(half, ramp(np.array(tone + 0.13), tones))
    c.stroke(
        mid,
        np.linspace(long * 0.05, long * 0.012, 12),
        ramp(np.array(tone - 0.2), tones),
    )
    if veins:
        for k in range(2, 10):
            for side in (1, -1):
                rib = curve(
                    mid[k],
                    angle + bend * k / 11 + side * 0.8,
                    wide * 0.42 * np.sin(np.pi * (k / 11) ** 0.75),
                    -side * 0.45,
                    6,
                )
                c.stroke(
                    rib,
                    np.linspace(long * 0.016, long * 0.003, 6),
                    ramp(np.array(tone - 0.14), tones),
                )
    if look.snow and not veins:
        cap = np.concatenate(
            [outline[3:10], mid[3:10][::-1] * 0.75 + outline[3:10][::-1] * 0.25]
        )
        c.shape(cap, SNOW[2 if tone < 0.5 else 3])


def foliage(
    look: Look, rng: Rng, h: int, w: int, role: str, count: int, from_left: bool
) -> Picture:
    """A card of leaves with see-through gaps."""
    tones = look[role]
    c = Canvas(h, w, (False, False), 3)
    if look.candy:
        for i in range(count // 5):
            x, y = w * rng.beta(1.6, 1.8), h * rng.beta(1.7, 1.7)
            r, tone = w * rng.uniform(0.04, 0.09), 0.12 + 0.62 * i / (
                count // 5
            ) + rng.normal(0, 0.05)
            if x < r or x > w - r or y < r or y > h - r:
                continue
            for k in range(9):
                a = k * 0.7
                c.dot(
                    x + np.cos(a) * r * 0.62,
                    y + np.sin(a) * r * 0.62,
                    r * 0.45,
                    ramp(np.array(tone), tones),
                )
            c.dot(x, y, r * 0.75, ramp(np.array(tone + 0.06), tones))
            c.dot(
                x - r * 0.25, y - r * 0.28, r * 0.42, ramp(np.array(tone + 0.2), tones)
            )
        a = c.done()
        return spread(a[..., :3], a[..., 3])
    twigs = 7 if from_left else 10
    for k in range(twigs):
        y = h * (0.12 + 0.76 * k / (twigs - 1))
        line = curve(
            (w * (0.0 if from_left else 0.12), h * 0.5 + (y - h * 0.5) * 0.75),
            (y / h - 0.5) * 0.7,
            w * 0.72,
            rng.normal(0, 0.3),
            9,
        )
        c.stroke(line, np.linspace(w * 0.016, w * 0.004, 9), look["bark"][1])
    for i in range(count):
        x = w * (rng.beta(1.5, 1.35) if from_left else rng.beta(1.5, 1.5)) * 0.9
        y = h * (0.06 + 0.88 * rng.beta(1.25, 1.25))
        angle = (
            (y / h - 0.5) * 1.6
            + rng.normal(0.12, 0.42)
            + (0 if from_left else rng.choice([0, np.pi]) * (x > w * 0.5))
        )
        long = w * rng.uniform(0.10, 0.165)
        tip = np.array([x + np.cos(angle) * long, y + np.sin(angle) * long])
        if not (2 < tip[0] < w - 2 and 2 < tip[1] < h - 2):
            continue
        tone = 0.10 + 0.56 * i / count + rng.normal(0, 0.05)
        paint_leaf(
            c,
            look,
            (x, y),
            angle,
            long,
            long * rng.uniform(0.42, 0.56),
            tone,
            rng.normal(0, 0.35),
            tones,
        )
    a = c.done()
    return spread(a[..., :3], a[..., 3])


def flora(look: Look, rng: Rng, n: int, kind: str, dark: bool = False) -> Picture:
    """A tuft standing on the ground: curls, seeds or flowers. The foot is at the bottom."""
    tones = look["grass_dark" if dark else "grass"]
    if look.snow:
        tones = colours("#3f6068 #64868c #9cb8c0 #e4eef4")
    c = Canvas(n, n, (False, False), 4)
    for i in range(15):
        x = n * (0.12 + 0.76 * (i + rng.uniform(0.2, 0.8)) / 15)
        long, lean = n * rng.uniform(0.22, 0.48), rng.normal(0, 0.16)
        line = curve(
            (x, n - 1),
            -np.pi / 2 + lean,
            long,
            rng.choice([-1, 1]) * rng.uniform(0.3, 1.1),
            12,
        )
        c.stroke(
            line,
            np.linspace(n * 0.026, n * 0.006, 12),
            ramp(np.array(rng.uniform(0.35, 0.95)), tones),
        )
    if kind != "grass":
        for i in range(6):
            x = n * (0.15 + 0.7 * (i + 0.5) / 6) + rng.normal(0, n * 0.02)
            line = curve(
                (x, n - 1),
                -np.pi / 2 + rng.normal(0, 0.1),
                n * rng.uniform(0.40, 0.66),
                rng.normal(0, 0.35),
                12,
            )
            c.stroke(line, np.linspace(n * 0.018, n * 0.012, 12), tones[1])
            hx, hy = line[-1]
            petal = look["flower"][
                {"orange": 1, "purple": 2, "purple_dark": 3}[kind] if i % 3 else 0
            ]
            r = n * rng.uniform(0.034, 0.048)
            for ring, size in ((1.0, 0.62), (0.55, 0.5)):
                for k in range(7):
                    a = k * 2 * np.pi / 7 + ring
                    c.dot(
                        hx + np.cos(a) * r * ring,
                        hy + np.sin(a) * r * ring * 0.8,
                        r * size,
                        petal * (0.78 if ring == 1 else 1.0),
                    )
            c.dot(hx, hy, r * 0.42, rgb("#f0c840"))
            if look.snow:
                c.dot(hx, hy - r * 0.6, r * 0.9, SNOW[3], 1, 0.5)
    a = c.done()
    return spread(a[..., :3], a[..., 3], 12)


# Pictures that hold several things: where each one sits is given by the models


def shop_walls(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    out = np.zeros((1024, 512, 3))
    out[:318, :288] = shingles(look, rng, 318, 288, 8, 9, True)
    out[:318, 288:] = np.asarray(cobbles(look, rng, 318, 42)[0])[:, :224]
    out[318:528] = edges(planks(look["wall"], rng, 210, 512, 9))
    out[528:748] = edges(planks(look["wall2"], rng, 220, 512, 8))
    out[748:934] = edges(plaster(look["wall3"], rng, 186, 512))
    out[934:] = edges(grain_wood(look["wood"], rng, 90, 512, True, 4), 0.3, 0.3, 9)
    if look.snow:
        for y0, y1 in ((318, 528), (528, 748), (748, 934)):
            y = np.linspace(1, 0, y1 - y0)[:, None]
            ragged = noise(rng, y1 - y0, 512, 16, (0.3, 1))
            out[y0:y1] = snowed(
                out[y0:y1], np.clip(0.95 - y * 4.2 + 0.4 * (ragged - 0.5), 0, 1), rng
            )
    return out, np.full((1024, 512), 0.0)


def garland(c: Canvas, look: Look, line: Picture, size: float, turn: float) -> None:
    """A vine with leaves on both sides and a daisy at every sixth step."""
    count = len(line)
    for wide, tone in ((0.30, 0), (0.16, 2)):
        c.stroke(line, np.full(count, wide * size), look["leaf"][tone] * 0.9)
    way = np.arctan2(*np.gradient(line, axis=0).T[::-1])
    for i in range(1, count, 1):
        side = 1 if i % 2 else -1
        angle = way[i] + side * (1.0 + 0.25 * np.sin(i * 2.1 + turn))
        out, mid = leaf_outline(
            tuple(line[i]), angle, size * 1.5, size * 0.8, 0.3 * side
        )
        c.shape(out, look["leaf"][0] * 0.7)
        c.shape((out - out.mean(0)) * 0.84 + out.mean(0), look["leaf"][1 + i % 3])
        c.stroke(mid[:9], np.linspace(0.12, 0.03, 9) * size, look["leaf"][0])
    for i in range(3, count - 1, 6):
        x, y = line[i]
        for k in range(8):
            a = k * np.pi / 4 + i
            c.dot(x + np.cos(a) * size * 0.55, y + np.sin(a) * size * 0.55, size * 0.30, rgb("#fbf4e2"))  # fmt: skip
        c.dot(x, y, size * 0.36, look["flower"][1])


def bunting(c: Canvas, look: Look, x0: float, x1: float, y: float, count: int) -> None:
    """A string of cloth flags: every flag with a round spot or a stripe."""
    t = np.linspace(0, 1, 30)

    def sag(u: Picture | float) -> Picture | float:
        return y + 34 * 4 * u * (1 - u)

    cloths = [look["roof"][2], look["flower"][1], look["wall"][3], look["leaf"][2]]
    wide = (x1 - x0) / count
    for i in range(count):
        a, b = ((i + 0.08) / count, (i + 0.92) / count)
        left, right = x0 + a * (x1 - x0), x0 + b * (x1 - x0)
        tip = ((left + right) / 2, sag((a + b) / 2) + wide * 1.35)
        flag = np.array([(left, sag(a)), (right, sag(b)), tip])
        colour = cloths[i % len(cloths)]
        c.shape((flag - flag.mean(0)) * 1.14 + flag.mean(0), look["wood"][0] * 0.8)
        c.shape(flag, colour)
        cream = rgb("#fbf0d4")
        if i % 2:
            c.dot(tip[0], sag((a + b) / 2) + wide * 0.45, wide * 0.17, cream)
        else:
            low = flag + (flag[2] - flag) * 0.38
            c.stroke(low[:2], [wide * 0.16] * 2, cream)
    string = np.stack([x0 + (x1 - x0) * t, sag(t)], 1)
    c.stroke(string, np.full(30, 9), look["wood"][0])
    c.stroke(string - (0, 1), np.full(30, 4), look["wall3"][3])


def bottle_glass(
    out: Picture,
    look: Look,
    rng: Rng,
    pane: list[tuple[int, int]],
    r: float,
    glow: np.ndarray,
) -> Picture:
    """A lit window made of the round bottoms of bottles, set in lead."""
    h, w = out.shape[:2]
    c, frame = Canvas(h, w, (False, False), 2), Canvas(h, w, (False, False), 2)
    lead = look["wood"][0] * 0.75
    frame.shape(pane, lead)
    x0, y0 = np.min(pane, 0)
    x1, y1 = np.max(pane, 0)
    c.shape([(x0, y0), (x1, y0), (x1, y1), (x0, y1)], glow * 0.80)
    for row, y in enumerate(np.arange(y0 + r * 0.7, y1 + r, r * 1.80)):
        for x in np.arange(x0 + (r if row % 2 else 0), x1 + r, r * 2.08):
            tone = glow * rng.uniform(0.92, 1.06)
            c.dot(x, y, r * 1.02, lead)
            c.dot(x, y, r * 0.88, tone)
            c.dot(x, y, r * 0.60, tone * 0.90)
            c.dot(x, y, r * 0.50, mix(tone, 1.0, 0.25))
            c.dot(x, y, r * 0.17, tone * 0.84)
            c.dot(
                x - r * 0.42, y - r * 0.42, r * 0.15, mix(tone, 1.0, 0.75), 1, 0.6, -0.8
            )
    return mix(out, c.done()[..., :3], frame.done()[..., 3])


def shop_parts(look: Look, rng: Rng) -> Picture:
    out = np.ones((1024, 512, 3)) * look["leaf"][0]
    alpha = np.ones((1024, 512))
    out[:74] = edges(grain_wood(look["wood"], rng, 74, 512, True, 4), 0.35, 0.35, 8)
    # Big leaves for the awnings.
    c = Canvas(1024, 512, (False, False), 2)
    c.shape([(0, 74), (440, 74), (440, 345), (0, 345)], look["leaf"][1])
    for y, tone in ((128, 0.42), (208, 0.50), (290, 0.44)):
        paint_leaf(c, look, (-30, y), 0.0, 470, 104, tone, 0.02, look["leaf"], True)
    c.shape([(290, 210), (512, 190), (512, 616), (290, 616)], look["leaf"][1])
    paint_leaf(c, look, (400, 415), -1.5, 225, 190, 0.5, 0.05, look["leaf"], True)
    for k in range(5):
        paint_leaf(
            c,
            look,
            (306 + k * 38, 408),
            1.45 - k * 0.13,
            200,
            86,
            0.36 + 0.07 * (k % 3),
            0.1,
            look["leaf"],
            True,
        )
    done = c.done()
    out = mix(out, done[..., :3], done[..., 3])
    # Lit windows. Where they sit is given by the model.
    glow = look["flower"][1] * 0.35 + rgb("#ffe27a") * 0.65
    for pane, r in (
        ([(424, 74), (512, 74), (512, 352), (412, 352), (404, 240)], 19),
        ([(0, 352), (262, 340), (300, 366), (296, 580), (240, 618), (0, 618)], 27),
    ):
        out = bottle_glass(out, look, rng, pane, r, glow)
    out[480:618, :64] = edges(planks(look["wood"], rng, 138, 64, 3), 0.3, 0.3, 6)
    if look.snow:
        drift = 0.46 + 0.8 * (clouds(rng, 1024, 512, 70) - 0.5)
        out[74:350, :400] = snowed(out[74:350, :400], drift[74:350, :400], rng)
        out[366:616, 304:] = snowed(out[366:616, 304:], drift[366:616, 304:], rng)
    out[618:668] = edges(grain_wood(look["wood"], rng, 50, 512, True, 3), 0.3, 0.4, 7)
    out[668:694] = cobbles(look, rng, 256, 90)[0][:26].repeat(2, 1)[:, :512]
    out[694:726] = grass(look, rng, 512)[0][:32]
    out[726:764] = look["leaf"][1]
    c = Canvas(1024, 512, (False, False), 2)
    for x in range(0, 288, 9):
        c.stroke([(x, 750), (x + 12, 738)], [6, 6], look["wall3"][(x // 9) % 2 + 1])
    for x, role in ((292, "wall2"), (362, "wall"), (432, "roof")):
        paint_leaf(c, look, (x + 76, 744), np.pi, 74, 30, 0.6, 0.0, look[role])
    done = c.done()
    out = mix(out, done[..., :3], done[..., 3])
    alpha[726:764] = np.maximum(done[726:764, :, 3], 0)
    out[764:910, :288] = edges(planks(look["wood"], rng, 146, 288, 9), 0.1, 0.35, 12)
    out[764:910, 288:] = edges(
        grain_wood([t * 0.75 for t in look["wood"]], rng, 146, 224, True, 6),
        0.2,
        0.3,
        12,
    )
    wall, _ = cobbles(look, rng, 512, 26)
    out[910:] = edges(wall[60:174], 0.15, 0.45, 14)
    return np.dstack([out, alpha])


def job_center(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    out = np.zeros((1024, 512, 3))
    out[:154] = edges(grain_wood(look["wood"], rng, 154, 512, True, 7), 0.3, 0.5, 14)
    out[154:356] = edges(
        planks([t * 0.7 for t in look["wood"]], rng, 202, 512, 11), 0.4, 0.4, 18
    )
    out[356:440] = edges(planks(look["wall"], rng, 84, 512, 7), 0.4, 0.2, 10)
    out[440:990] = edges(plaster(look["wall3"], rng, 550, 512), 0.2, 0.4, 60)
    out[990:] = grain_wood([t * 0.6 for t in look["wood"]], rng, 34, 512, True, 2)
    c = Canvas(1024, 512, (False, True), 2)
    for x in (0, 256):
        bunting(c, look, x, x + 256, 690, 5)
        c.dot(x, 690, 15, look["wood"][0])
        c.dot(x - 1, 688, 11, look["flower"][1])
    out = c.over(out, 0.35, 5)
    if look.snow:
        y = np.linspace(1, 0, 550)[:, None]
        out[440:990] = snowed(
            out[440:990],
            np.clip(
                0.9 - y * 9 + 0.5 * (noise(rng, 550, 512, 18, (0.4, 1)) - 0.5), 0, 1
            ),
            rng,
        )
    return out, np.zeros((1024, 512))


def sidewalk_trim(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    h, w = 128, 256
    out = edges(cobbles(look, rng, 256, 12)[0][64:192], 0.0, 0.3, 20)
    c = Canvas(h, w, (False, True), 3)
    tones = look["grass"]
    for i in range(210):
        x = rng.random() * w
        long = rng.uniform(16, 52)
        c.stroke(
            curve(
                (x, h + 2), -np.pi / 2 + rng.normal(0, 0.2), long, rng.normal(0, 0.6)
            ),
            np.linspace(6, 1, 8),
            ramp(np.array(0.15 + 0.75 * i / 210), tones),
        )
    return c.over(out, 0.4, 3), np.zeros((h, w))


def stump(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    """Left: the cut with its rings, over bark. Right: bark."""
    out = bark(look, rng, 512, 0.3, 6)[0]
    y, x = np.mgrid[0:512, 0:512].astype(float)
    wob = (noise(rng, 512, 512, 40) - 0.5) * 26
    far = np.hypot((x - 126) / 118, (y - 318) / 188) * 100 + wob * 0.5
    ring = 0.5 + 0.5 * np.sin(far * 0.62 + wob * 0.12)
    cut = ramp(steps(0.45 + 0.4 * ring - 0.12 * far / 100, 5), look["wall"])
    out = mix(out, look["bark"][0] * 0.7, smooth(107, 103, far))
    out = mix(out, cut, smooth(99, 96, far))
    if look.snow:
        out = snowed(out, np.where(far < 97, 0.7 * clouds(rng, 512, 512, 50), 0), rng)
    return out, np.zeros((512, 512))


def corral(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    """A post above, a rail along the bottom quarter."""
    out = np.zeros((512, 256, 3))
    out[:384] = grain_wood(look["wood"], rng, 384, 256, False, 5)
    out[384:] = edges(grain_wood(look["wood"], rng, 128, 256, True, 4), 0.35, 0.35, 12)
    if look.snow:
        out = snowed(out, 0.68 * clouds(rng, 512, 256, 34, 3, (1.4, 1)), rng)
    return out, np.zeros((512, 256))


def fence(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    """Two boards with a flower garland along them."""
    out = np.zeros((512, 512, 3))
    out[:, :290] = grain_wood(look["wood"], rng, 512, 290, False, 5)
    out[:, 290:] = grain_wood([t * 1.06 for t in look["wood"]], rng, 512, 222, False, 4)
    out = edges(out, 0.1, 0.55, 70)
    c = Canvas(512, 512, (False, False), 2)
    for x0, x1, y0 in ((-10, 292, 330), (300, 522, 215)):
        x = np.linspace(x0, x1, 14 if x0 < 0 else 11)
        wave = np.stack([x, y0 + np.sin((x - x0) / (x1 - x0) * 2 * np.pi) * 34], 1)
        garland(c, look, wave, 25, x0)
    out = c.over(out, 0.4, 5)
    if look.snow:
        out = snowed(out, 0.66 * clouds(rng, 512, 512, 60), rng)
    return out, np.zeros((512, 512))


def palm(look: Look, rng: Rng) -> Picture:
    """Left half: ringed trunk. Right half: a leaf, below it a stone rim and soil."""
    n = 512
    y = np.mgrid[0:n, 0:256][0].astype(float)
    wave = (noise(rng, n, 256, 40) - 0.5) * 0.9
    ring = (y / n * 20 + wave) % 1
    fine = noise(rng, n, 256, 2, (1, 7))
    tones = look["roof"] if look.candy else look["bark"]
    out = np.zeros((n, n, 3))
    out[:, :256] = ramp(
        steps(
            0.25 + 0.5 * smooth(0, 0.5, ring) * (1 - 0.6 * ring) + 0.25 * fine, 6, 0.4
        ),
        tones,
    )
    out[326:450, 256:] = edges(rock(look, rng, 256)[0][66:190], 0.2, 0.45, 12)
    out[450:, 256:] = dirt(look, rng, 256)[0][:62]
    c = Canvas(n, n, (False, False), 3)
    stem = np.stack([np.full(16, 384.0), np.linspace(320, 14, 16)], 1)
    for k in range(13):
        t = k / 12
        at = (384.0, 296 - 262 * t)
        long = 112 * np.sin(np.pi * (0.24 + 0.68 * t)) + 8
        for side in (0, 1):
            turn = -0.12 - 0.9 * t
            angle = turn if side else np.pi - turn
            paint_leaf(
                c, look, at, angle, long, 34 - 10 * t, 0.36 + 0.14 * (k % 2) + 0.12 * t,
                -0.25 if side else 0.25, look["leaf"],
            )  # fmt: skip
    c.stroke(stem, np.linspace(9, 3, 16), look["leaf"][3])
    done = c.done()
    alpha = np.ones((n, n))
    alpha[:326, 256:] = done[:326, 256:, 3]
    leaf = spread(done[..., :3], done[..., 3])[..., :3]
    out[:326, 256:] = leaf[:326, 256:]
    return np.dstack([out, alpha])


def crates(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    """Four crate sides above, barrel staves in the middle, barrel lids below."""
    h, w = 512, 256
    frame, board = look["wood"], look["wall"]
    out = grain_wood(frame, rng, h, w, True, 9)
    for x0, x1 in ((18, 114), (142, 238)):
        for y0, y1 in ((16, 114), (138, 238)):
            face = edges(planks(board, rng, y1 - y0, x1 - x0, 6), 0.55, 0.25, 9)
            out[y0:y1, x0:x1] = face
            for y in (y0 + 5, y1 - 5):
                for x in (x0 + 5, x1 - 5):
                    out[y - 2 : y + 3, x - 2 : x + 3] = board[0] * 0.6
    out[256:398] = edges(planks(board, rng, 142, w, 14), 0.4, 0.4, 14)
    for y in (274, 378):
        out[y - 7 : y + 7] = edges(grain_wood(frame, rng, 14, w, True, 1), 0.1, 0.5, 4)
    out[398:] = planks(board, rng, 114, w, 5)
    y, x = np.mgrid[398:h, 0:w].astype(float)
    for cx in (52, 142, 232):
        far = np.hypot(x - cx, y - 455)
        ring = 0.5 + 0.5 * np.sin(far * 0.55)
        lid = ramp(steps(0.4 + 0.35 * ring, 4), board)
        lid = mix(lid, frame[1], smooth(34, 36, far))
        out[398:] = mix(out[398:], lid, smooth(43, 41, far))
    if look.snow:
        out = snowed(out, 0.36 + 0.9 * (clouds(rng, h, w, 34) - 0.5), rng)
    return out, np.zeros((h, w))


def bench(look: Look, rng: Rng) -> tuple[Picture, Picture]:
    """Wood all over: two boards on the left, small parts on the right."""
    out = np.zeros((512, 512, 3))
    for x0, x1, k in ((0, 160, 1.0), (160, 360, 1.08), (360, 512, 0.92)):
        tones = [t * k for t in look["roof"]]
        out[:, x0:x1] = edges(
            grain_wood(tones, rng, 512, x1 - x0, False, 4), 0.3, 0.3, 14
        )
        out[:, x0 : x0 + 4] *= 0.55
    if look.snow:
        out = snowed(out, 0.42 + 0.9 * (clouds(rng, 512, 512, 60) - 0.5), rng)
    return out, np.zeros((512, 512))


Job = Callable[[Look, Rng], "Picture | tuple[Picture, Picture]"]
PICTURES: dict[str, Job] = {
    # Ground of Sanctuary and the country round it
    "sg_grass": lambda k, r: grass(k, r, 1024),
    "sg_grass_dark": lambda k, r: grass(k, r, 1024, True),
    "sg_dirt": lambda k, r: dirt(k, r, 1024),
    "sg_stone": lambda k, r: rock(k, r, 1024),
    "sg_cobblestone": lambda k, r: cobbles(k, r, 1024, 150),
    "sg_sidewalk_01": lambda k, r: cobbles(k, r, 512, 48),
    "sg_shop_sidewalk_trim": sidewalk_trim,
    "sg_rock_01": lambda k, r: rock(k, r, 512),
    "sg_waterfall_rocks01": lambda k, r: rock(k, r, 512),
    # What grows
    "sg_tree_medium_01": lambda k, r: bark(k, r, 512, 0.2),
    "sg_tree_medium_02": lambda k, r: foliage(k, r, 512, 256, "leaf", 420, True),
    "sg_ayani_01": lambda k, r: bark(k, r, 512, 0.6, 6),
    "sg_ayani_02": lambda k, r: bark(k, r, 512, 0.35, 8),
    "sg_ayani_leaves": lambda k, r: foliage(k, r, 512, 256, "giant_leaf", 620, False),
    "sg_tree_stump_01": stump,
    "flora_sg_grass": lambda k, r: flora(k, r, 256, "grass"),
    "flora_sg_grass_dark": lambda k, r: flora(k, r, 256, "grass", True),
    "flora_sg_orange": lambda k, r: flora(k, r, 256, "orange"),
    "flora_sg_purple": lambda k, r: flora(k, r, 256, "purple"),
    "flora_sg_purple_dark": lambda k, r: flora(k, r, 256, "purple_dark", True),
    "sg_tree_palm_long_01": palm,
    "ss_tree_palm_01": palm,
    # What was built
    "sg_shop_facades_01": shop_walls,
    "sg_shop_facades_02": shop_parts,
    "sg_job_center_01": job_center,
    "sh_corral_01": corral,
    "sg_bixie_fence_01": fence,
    "sh_crate_barrel_combo_01": crates,
    "sh_bench_02": bench,
}


def paint(look: str, name: str, out: Path) -> str:
    made = PICTURES[name](Look(look), np.random.default_rng(zlib.crc32(name.encode())))
    picture, shine = made if isinstance(made, tuple) else (made, None)
    picture = under_the_sun(picture, SUN[look])
    see_through = picture.shape[2] == 4
    if not see_through:
        picture = np.dstack([picture, np.clip(shine, 0, 0.9)])
    path = out / f"plus-looks-{look}" / "client" / f"{name}.dds"
    return f"{look}/{name} {save_dds(path, picture, see_through) // 1024} KB"


def main() -> None:
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ask.add_argument("looks", nargs="*", default=list(LOOKS))
    ask.add_argument("--only", nargs="*", default=list(PICTURES))
    ask.add_argument("--out", type=Path, default=ROOT)
    ask.add_argument("--jobs", type=int, default=5)
    args = ask.parse_args()
    with ProcessPoolExecutor(args.jobs) as pool:
        jobs = [
            pool.submit(paint, k, n, args.out) for k in args.looks for n in args.only
        ]
        for job in jobs:
            log.info(job.result())


if __name__ == "__main__":
    main()
