#!/usr/bin/env python3
"""Draw the iPhone app's icon, all of it computed here: a leaf in the morning light over hills with a tower.

    python3 make_icon.py [contact-sheet.png]

Writes the three pictures of `AppIcon` and the leaf of the launch screen into `Assets.xcassets`. Needs numpy and Pillow.
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

SIZE, OVER = 1024, 2
N = SIZE * OVER
CATALOGUE = Path(__file__).parent.parent / "FreeRealms/Assets.xcassets"
Y, X = (np.mgrid[0:N, 0:N].astype(np.float32) + 0.5) / N


def smooth(low, high, value):
    t = np.clip((value - low) / (high - low), 0, 1)
    return t * t * (3 - 2 * t)


def colour(text):
    return np.array([int(text[i : i + 2], 16) for i in (0, 2, 4)], np.float32) / 255


def ramp(at, stops):
    places = [place for place, _ in stops]
    return np.stack([np.interp(at, places, [colour(c)[n] for _, c in stops]) for n in range(3)], -1).astype(np.float32)


def over(below, above, alpha):
    return below + (above - below) * alpha[..., None]


def blurred(mask, radius):
    picture = Image.fromarray((np.clip(mask, 0, 1) * 255).astype(np.uint8))
    return np.asarray(picture.filter(ImageFilter.GaussianBlur(radius * N)), np.float32) / 255


SUN = (0.70, 0.60)


def hills(level, *waves):
    line = level + sum(size * np.sin(X * speed + phase) for size, speed, phase in waves)
    return smooth(-0.0007, 0.0007, Y - line), line


def drawn(shapes):
    """What `shapes` draws in white, at the finished picture's coordinates from 0 to 1."""
    picture = Image.new("L", (N, N))
    shapes(ImageDraw.Draw(picture), lambda *points: [(x * N, y * N) for x, y in points])
    return np.asarray(picture, np.float32) / 255


def tower(draw, at):
    x, foot = 0.885, 0.80
    draw.polygon(at((x - 0.028, foot), (x - 0.021, 0.485), (x + 0.021, 0.485), (x + 0.028, foot)), 255)
    draw.polygon(at((x - 0.036, 0.492), (x, 0.375), (x + 0.036, 0.492)), 255)
    draw.polygon(at((x + 0.026, foot), (x + 0.028, 0.575), (x + 0.060, 0.575), (x + 0.064, foot)), 255)
    draw.polygon(at((x + 0.020, 0.580), (x + 0.044, 0.500), (x + 0.068, 0.580)), 255)
    draw.line(at((x, 0.38), (x, 0.335)), 255, int(0.005 * N))
    draw.polygon(at((x, 0.335), (x - 0.036, 0.347), (x, 0.361)), 255)


def windows(draw, at):
    for x, y in ((0.885, 0.535), (0.885, 0.605), (0.929, 0.622)):
        draw.rounded_rectangle(at((x - 0.006, y - 0.013), (x + 0.006, y + 0.013)), 0.006 * N, 255)


def pines(places):
    def shapes(draw, at):
        for x, foot, tall in places:
            for part in range(3):
                top, wide = foot - tall * (1 - part * 0.24), tall * (0.15 + part * 0.075)
                draw.polygon(at((x, top), (x - wide, top + tall * 0.44), (x + wide, top + tall * 0.44)), 255)
            draw.rectangle(at((x - tall * 0.035, foot - tall * 0.1), (x + tall * 0.035, foot + 0.03)), 255)

    return shapes


def world(dark):
    if dark:
        sky = [(0, "071526"), (0.35, "0d2b40"), (0.62, "1c5560"), (0.75, "3d7f78"), (1, "3d7f78")]
        glow, far, middle, near = "8fd6b0", "1a4a55", "103642", "081f2b"
    else:
        sky = [(0, "1a6f9c"), (0.28, "41a7bf"), (0.50, "a4dcc4"), (0.64, "fdeeb0"), (0.8, "ffd98a"), (1, "ffd98a")]
        glow, far, middle, near = "fff6cf", "6bb8a8", "2f8a7c", "125a5c"
    picture = ramp(Y, sky)
    away = np.hypot(X - SUN[0], Y - SUN[1])
    turn = np.arctan2(Y - SUN[1], X - SUN[0])
    rays = (0.5 + 0.5 * np.sin(turn * 18 + 0.6)) ** 2 * smooth(0.95, 0.1, away) * smooth(0.02, 0.2, away)
    picture = over(picture, colour(glow), (0.20 if dark else 0.30) * rays)
    picture = over(picture, colour(glow), np.exp(-((away / 0.20) ** 2)) * (0.45 if dark else 0.95))

    mask, _ = hills(0.665, (0.030, 7.0, 0.3), (0.011, 17.0, 1.0))
    picture = over(picture, colour(far), mask * (0.9 if dark else 0.85))
    building = drawn(tower)
    picture = over(picture, colour(middle) * (1.0 if dark else 0.92), building)
    picture = over(picture, colour("ffd87a"), drawn(windows))
    mask, line = hills(0.745, (0.032, 5.2, 2.6), (0.008, 15.0, 0.0))
    trees = pines([(0.05, 0.755, 0.12), (0.115, 0.765, 0.16), (0.185, 0.77, 0.11), (0.79, 0.775, 0.10), (0.985, 0.775, 0.10)])
    mask = np.maximum(mask, drawn(trees))
    lit = colour(middle) * (1 + 0.55 * (np.exp(-np.maximum(Y - line, 0) / 0.035) * (Y > line - 0.002))[..., None])
    picture = over(picture, lit, mask)
    mask, line = hills(0.865, (0.036, 4.4, 0.4), (0.006, 21.0, 0.0))
    lit = colour(near) * (1 + 0.75 * np.exp(-np.maximum(Y - line, 0) / 0.030)[..., None])
    return over(picture, lit, mask)


# The leaf. `along` runs from its foot (0) to its tip (1), `across` to its sides in the same measure.
FOOT, TIP = np.array([0.235, 0.775]), np.array([0.845, 0.115])
LONG = float(np.hypot(*(TIP - FOOT)))
AXIS = (TIP - FOOT) / LONG
ALONG = ((X - FOOT[0]) * AXIS[0] + (Y - FOOT[1]) * AXIS[1]) / LONG
ACROSS = ((X - FOOT[0]) * AXIS[1] - (Y - FOOT[1]) * AXIS[0]) / LONG  # above the rib is negative
ACROSS = ACROSS + 0.20 * ALONG * (1 - ALONG)  # the rib is a bow


def leaf():
    t = np.clip(ALONG, 0, 1)
    wide = 0.345 * np.sin(np.pi * t**0.80) ** 0.85 * (1 - 0.18 * t) * (1 - t**9) ** 0.5 + 1e-4
    side = np.minimum(np.abs(ACROSS) / wide, 1.02)
    edge = (wide - np.abs(ACROSS)) * LONG
    mask = smooth(-0.0009, 0.0009, edge) * (ALONG > 0) * (ALONG < 1)

    # Four veins on each side, bent towards the tip, and the leaf swells between them.
    course = (t - 0.34 * np.abs(ACROSS) / 0.30 - 0.05 * side**2 - 0.055) / 0.172
    from_vein = np.abs(course - np.round(course)) * 0.172 * LONG * 0.80
    has_vein = (np.round(course) >= 0) * (np.round(course) <= 3)
    vein = has_vein * smooth(0.0125, 0.0035, from_vein + 0.007 * side) * smooth(0.96, 0.80, side)
    rib_wide = 0.020 * (1 - 0.72 * t)
    rib = smooth(rib_wide + 0.004, rib_wide - 0.004, np.abs(ACROSS) * LONG) * mask
    swell = np.clip(from_vein / 0.055, 0, 1) ** 0.7

    height = 0.115 * np.sqrt(np.clip(1 - (side * 0.97) ** 2, 0, 1)) + 0.020 * swell * (1 - np.minimum(side, 1) ** 3)
    height = height - 0.050 * np.exp(-((np.abs(ACROSS) / 0.045) ** 2)) + 0.010 * rib
    height = blurred_height(height)
    down, right = np.gradient(height, 1 / N)
    normal = np.stack([-right, -down, np.full_like(height, 1.15)], -1)
    normal /= np.linalg.norm(normal, axis=-1, keepdims=True)
    return mask, side, vein * mask, rib, normal


def blurred_height(height):
    low, high = height.min(), height.max()
    scaled = Image.fromarray((height - low) / (high - low))
    kernel = np.exp(-0.5 * (np.arange(-15, 16) / 6.0) ** 2)
    kernel /= kernel.sum()
    a = np.asarray(scaled, np.float32)
    for axis in (0, 1):
        a = sum(w * np.roll(a, n - 15, axis) for n, w in enumerate(kernel))
    return a * (high - low) + low


def stem():
    """A bow from the leaf's foot down to the left, thicker at its end."""
    a, b, c = FOOT + AXIS * 0.055, np.array([0.185, 0.835]), np.array([0.135, 0.915])
    near = np.full((N, N), 9, np.float32)
    lit = np.zeros((N, N), np.float32)
    for t in np.linspace(0, 1, 160):
        p = (1 - t) ** 2 * a + 2 * t * (1 - t) * b + t * t * c
        radius = 0.0125 + 0.0115 * t
        gap = np.hypot(X - p[0], Y - p[1]) / radius
        closer = gap < near
        lit = np.where(closer, ((X - p[0]) * -0.55 + (Y - p[1]) * -0.83) / radius, lit)
        near = np.minimum(near, gap)
    return smooth(1.04, 0.96, near), lit


def painted_leaf(dark):
    """The colour, and how much of it covers what is behind."""
    mask, side, vein, rib, normal = leaf()
    light = np.array([-0.46, -0.62, 0.64])
    light = light / np.linalg.norm(light)
    shine = np.clip((normal * light).sum(-1), 0, 1)
    colours = ramp(np.clip(shine * 1.04 - 0.02, 0, 1), [(0, "0c5a33"), (0.35, "2a8f35"), (0.62, "6cc132"), (0.84, "b6e23c"), (1, "e4f77a")])
    # The sun behind shines through the lower half and along its edge.
    through = np.exp(-((np.hypot(X - 0.72, Y - 0.50) / 0.30) ** 2)) * (ACROSS > 0)
    colours = over(colours, colour("d9ee4a"), 0.38 * through)
    colours = over(colours, colour("fdffd0"), 0.75 * smooth(0.90, 0.995, side) * (0.35 + 0.65 * through + 0.4 * (ACROSS < 0)).clip(0, 1))
    half = np.array([-0.30, -0.46, 0.83])
    gloss = np.clip((normal * (half / np.linalg.norm(half))).sum(-1), 0, 1) ** 46
    colours = over(colours, colour("ffffff"), 0.50 * gloss)
    veins = np.clip(vein + rib, 0, 1)
    colours = over(colours, ramp(shine, [(0, "8fce4a"), (0.5, "d2f07a"), (1, "fbffd2")]), 0.88 * veins)
    stalk, lit = stem()
    bark = ramp(np.clip(0.5 + 0.5 * lit, 0, 1), [(0, "2f7d2c"), (0.5, "8ccb35"), (1, "e6f98c")])
    # The rib comes out of the stalk.
    picture = over(colours, bark, stalk * np.maximum(1 - mask, smooth(0.085, 0.030, ALONG)))
    if dark:
        picture = picture * 0.94
    return picture, np.maximum(mask, stalk)


def whole(dark):
    behind = world(dark)
    paint, cover = painted_leaf(dark)
    shade = np.roll(blurred(cover, 0.020), (int(0.026 * N), int(0.014 * N)), (0, 1))
    behind = behind * (1 - 0.50 * shade[..., None])
    halo = blurred(cover, 0.035)
    behind = over(behind, colour("eaffc0" if not dark else "9fe07a"), 0.20 * halo * (1 - shade))
    return over(behind, paint, cover)


def saved(array, path, mode="RGB"):
    picture = Image.fromarray((np.clip(array, 0, 1) * 255 + 0.5).astype(np.uint8), mode).resize((SIZE, SIZE), Image.LANCZOS)
    path.parent.mkdir(parents=True, exist_ok=True)
    picture.save(path, optimize=True)
    return picture


def main():
    icon = CATALOGUE / "AppIcon.appiconset"
    light = saved(whole(False), icon / "icon.png")
    dark = saved(whole(True), icon / "icon-dark.png")
    # The system colours this one: only light and dark count.
    paint, cover = painted_leaf(False)
    grey = np.clip((paint @ np.array([0.30, 0.59, 0.11], np.float32)) * 1.08, 0, 1)
    back = 0.05 + 0.10 * Y + 0.16 * np.exp(-((np.hypot(X - SUN[0], Y - SUN[1]) / 0.35) ** 2))
    grey = back * (1 - 0.5 * blurred(cover, 0.02)) * (1 - cover) + grey * cover
    tinted = saved(grey, icon / "icon-tinted.png", "L")
    leaf_only = saved(np.dstack([paint, cover]), CATALOGUE / "LaunchLeaf.imageset/leaf.png", "RGBA")
    leaf_only.resize((480, 480), Image.LANCZOS).save(CATALOGUE / "LaunchLeaf.imageset/leaf.png", optimize=True)
    if len(sys.argv) > 1:
        sheet(sys.argv[1], [light, dark, tinted.convert("RGB")])


def sheet(path, icons):
    sizes = [1024, 180, 120, 60]
    out = Image.new("RGB", (40 + sum(size + 40 for size in sizes), 40 + 1064 * len(icons)), "#d8dde2")
    for row, icon in enumerate(icons):
        x = 40
        for size in sizes:
            corner = Image.new("L", (size * 4, size * 4))
            ImageDraw.Draw(corner).rounded_rectangle((0, 0, size * 4 - 1, size * 4 - 1), size * 4 * 0.225, 255)
            out.paste(icon.resize((size, size), Image.LANCZOS), (x, 40 + row * 1064), corner.resize((size, size), Image.LANCZOS))
            x += size + 40
    out.save(path)


if __name__ == "__main__":
    main()
