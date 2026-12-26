# /// script
# requires-python = ">=3.10"
# dependencies = ["pillow>=12"]
# ///
"""Draw the Free Realms Revival icon: one leaf on a night-blue tile, in the launcher's woodland colours.

Original artwork drawn from the numbers below; no game art is read. Writes icon.svg, icon.ico,
icon-256.png and icon-512.png here, the installer pictures in ../windows/art, and the phone apps' icons.
Run: uv run packaging/icon/make_icon.py
"""
from math import hypot
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
ART = HERE.parent / "windows" / "art"
MOBILE = HERE.parent.parent / "mobile"
SIZE = 512
TILE = ["#376471", "#214557", "#102a3d"]
RIM = "#f8ba48"
LIGHT = ["#eaff56", "#bbdc27", "#5fa91e"]
SHADE = ["#bbdc27", "#5fa91e", "#308038"]
VEIN = "#1d5a25"
# The leaf grows from the stem (bottom left) to the tip (top right). Cubic curves, 512 units wide.
STEM, BASE, TIP = (92, 432), (150, 362), (412, 92)
LEFT = (BASE, (70, 230), (200, 92), TIP)
RIGHT = (BASE, (290, 440), (430, 300), TIP)
MIDRIB = (STEM, (150, 350), (270, 250), (366, 140))
VEINS = [((186, 322), (178, 228)), ((246, 262), (244, 162)), ((186, 322), (286, 326)), ((246, 262), (352, 254))]


def rgb(value):
    return tuple(int(value[i : i + 2], 16) for i in (1, 3, 5))


def curve(points, steps=80):
    a, b, c, d = points
    return [
        tuple((1 - t) ** 3 * a[i] + 3 * (1 - t) ** 2 * t * b[i] + 3 * (1 - t) * t * t * c[i] + t**3 * d[i] for i in (0, 1))
        for t in (n / steps for n in range(steps + 1))
    ]


def gradient(size, colours):
    """A vertical gradient with evenly spaced stops."""
    strip = Image.new("RGB", (1, size[1]))
    stops = [rgb(c) for c in colours]
    for y in range(size[1]):
        at = y / max(1, size[1] - 1) * (len(stops) - 1)
        i = min(int(at), len(stops) - 2)
        strip.putpixel((0, y), tuple(round(p + (q - p) * (at - i)) for p, q in zip(stops[i], stops[i + 1])))
    return strip.resize(size)


def draw(size, tile=True):
    """The icon at `size` pixels, drawn eight times larger (at least 2048) and scaled down."""
    big = max(size * 4, 2048)
    k = big / SIZE
    out = Image.new("RGBA", (big, big))

    def fill(colours, shape):
        mask = Image.new("L", (big, big))
        shape(ImageDraw.Draw(mask))
        out.paste(gradient((big, big), colours), (0, 0), mask)

    def line(points, width, colour):
        # Round joints: a disc at every point of the path.
        def shape(pen):
            dense = []
            for (x0, y0), (x1, y1) in zip(points, points[1:]):
                n = max(1, int(hypot(x1 - x0, y1 - y0)))
                dense += [(x0 + (x1 - x0) * i / n, y0 + (y1 - y0) * i / n) for i in range(n + 1)]
            for x, y in dense:
                pen.ellipse([(x - width / 2) * k, (y - width / 2) * k, (x + width / 2) * k, (y + width / 2) * k], fill=255)
        fill([colour, colour], shape)

    scaled = lambda points: [(x * k, y * k) for x, y in points]
    small = size <= 32  # drop the side veins and thicken the rest, or they turn to mush
    if tile:
        fill([RIM, RIM], lambda pen: pen.rounded_rectangle([12 * k, 12 * k, 500 * k, 500 * k], 104 * k, fill=255))
        inset = 34 if small else 28
        fill(TILE, lambda pen: pen.rounded_rectangle([inset * k, inset * k, (SIZE - inset) * k, (SIZE - inset) * k], 90 * k, fill=255))
    rib = curve(MIDRIB)
    fill(LIGHT, lambda pen: pen.polygon(scaled(curve(LEFT) + curve(RIGHT)[::-1]), fill=255))
    # The lower half, in shade: between the midrib line and the right edge.
    fill(SHADE, lambda pen: pen.polygon(scaled(curve((BASE, (190, 318), (330, 180), TIP)) + curve(RIGHT)[::-1]), fill=255))
    line(rib[:25], 30 if small else 22, LIGHT[1])
    line(rib[24:], 22 if small else 11, VEIN)
    if not small:
        for start, end in VEINS:
            line([start, end], 8, VEIN)
    return out.resize((size, size), Image.Resampling.LANCZOS)


def phone(size, share):
    """The leaf alone, `share` of the picture high, in the middle; the phone cuts the tile's corners itself."""
    leaf = draw(size, tile=False)
    leaf = leaf.crop(leaf.getbbox())
    leaf = leaf.resize([round(side * size * share / leaf.height) for side in leaf.size], Image.Resampling.LANCZOS)
    out = Image.new("RGBA", (size, size))
    out.paste(leaf, ((size - leaf.width) // 2, (size - leaf.height) // 2))
    return out


def svg():
    def stops(name, colours):
        inner = "".join(f'<stop offset="{i / (len(colours) - 1):g}" stop-color="{c}"/>' for i, c in enumerate(colours))
        return f'<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="512">{inner}</linearGradient>'

    def path(points, move=True):
        a, *rest = points
        return (f"M{a[0]} {a[1]}" if move else "") + "C" + " ".join(f"{x} {y}" for x, y in rest)

    back = path(RIGHT[::-1], move=False)
    split = path((BASE, (190, 318), (330, 180), TIP))
    rib = curve(MIDRIB)
    poly = lambda pts: "M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in pts)
    veins = "".join(f"M{a[0]} {a[1]}L{b[0]} {b[1]}" for a, b in VEINS)
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
<title>Free Realms Revival</title>
<defs>{stops("tile", TILE)}{stops("light", LIGHT)}{stops("shade", SHADE)}</defs>
<rect x="12" y="12" width="488" height="488" rx="104" fill="{RIM}"/>
<rect x="28" y="28" width="456" height="456" rx="90" fill="url(#tile)"/>
<path d="{path(LEFT)}{back}Z" fill="url(#light)"/>
<path d="{split}{back}Z" fill="url(#shade)"/>
<g fill="none" stroke-linecap="round" stroke-linejoin="round">
<path d="{poly(rib[:25])}" stroke="{LIGHT[1]}" stroke-width="22"/>
<path d="{poly(rib[24:])}" stroke="{VEIN}" stroke-width="11"/>
<path d="{veins}" stroke="{VEIN}" stroke-width="8"/>
</g>
</svg>
"""


def main():
    ART.mkdir(parents=True, exist_ok=True)
    (HERE / "icon.svg").write_text(svg(), encoding="utf-8", newline="\n")
    draw(256).save(HERE / "icon-256.png", optimize=True)
    draw(512).save(HERE / "icon-512.png", optimize=True)
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [draw(s) for s in sizes]
    images[-1].save(HERE / "icon.ico", sizes=[(s, s) for s in sizes], append_images=images[:-1], bitmap_format="bmp")

    # iOS wants one picture without transparency; Android moves a leaf before a tile of its own (res/drawable).
    whole = gradient((1024, 1024), TILE)
    leaf = phone(1024, 0.68)
    whole.paste(leaf, (0, 0), leaf)
    whole.save(MOBILE / "ios/FreeRealms/Assets.xcassets/AppIcon.appiconset/icon.png", optimize=True)
    phone(432, 0.46).save(MOBILE / "android/res/drawable-xxxhdpi/icon_leaf.png", optimize=True)

    # MSI pictures (Windows Installer draws its text over the white parts).
    side = Image.new("RGB", (493 * 2, 312 * 2), "white")
    side.paste(gradient((164 * 2, 312 * 2), TILE), (0, 0))
    leaf = draw(280, tile=False)
    side.paste(leaf, (24, 160), leaf)
    side.save(ART / "msi-dialog.jpg", quality=92)
    banner = Image.new("RGB", (493 * 2, 58 * 2), "white")
    tile = draw(92)
    banner.paste(tile, (493 * 2 - 112, 12), tile)
    banner.save(ART / "msi-banner.jpg", quality=92)
    # Setup wizard pictures.
    tall = gradient((328, 628), TILE)
    tall.paste(leaf, (24, 160), leaf)
    tall.save(ART / "setup-side.png", optimize=True)
    draw(110).save(ART / "setup-corner.png", optimize=True)


main()
