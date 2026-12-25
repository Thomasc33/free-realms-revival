"""What the Night Porter wears: python porter.py OUT

A cap with a moon on a spring, so that the stairs can see who is coming, and a cape with the night
sewn inside. Both are made for each body from a few measures; nothing here is taken from the game."""
import math, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from shapes import *

PLUM, BRAID, NIGHT, MOON, BRASS, DARK, BADGE, FELT = range(8)
plum, gold = (.46, .16, .34), (.95, .74, .30)

# Metres at rest. head: middle, half widths of the cap's band, height. neck, shoulder and hips: heights and widths.
BODIES = {
    "human_m": dict(band=(1.872, -.006), wide=(.112, .142), high=.165, neck=(1.695, -.040, .098), hem=1.440, side=.355, front=.165, back=-.215, waist=1.168, spine=1.375, clavicle=(.049, 1.559), shoulder=(.214, 1.535), floor=.58),
    "human_f": dict(band=(1.920, -.004), wide=(.113, .140), high=.165, neck=(1.735, -.040, .092), hem=1.470, side=.290, front=.215, back=-.180, waist=1.279, spine=1.418, clavicle=(.058, 1.656), shoulder=(.143, 1.619), floor=.62),
    "fairy_m": dict(band=(2.140, -.035), wide=(.262, .288), high=.275, neck=(1.785, -.045, .098), hem=1.520, side=.375, front=.175, back=-.215, waist=1.228, spine=1.416, clavicle=(.086, 1.667), shoulder=(.240, 1.639), floor=.66),
    "fairy_f": dict(band=(2.085, -.022), wide=(.256, .275), high=.272, neck=(1.750, -.030, .080), hem=1.490, side=.285, front=.195, back=-.165, waist=1.271, spine=1.434, clavicle=(.059, 1.653), shoulder=(.138, 1.638), floor=.64),
}


def star(x, y, r, n=5):
    d = math.hypot(x, y) / r
    return d < .36 + .64 * max(0, math.cos(n * math.atan2(x, y))) ** 3


def night(u, v):
    c = mix((.10, .12, .30), (.24, .20, .46), v)
    c = mix(c, (.36, .30, .58), .6 * clamp((noise(u * 5, v * 5, 3) - .52) * 3))
    for k in range(26):
        x, y = (k * .377 + .11) % 1, (k * .619 + .07) % 1
        if star(u - x, v - y, .016 + .012 * (k % 3), 5): c = (1, .93, .66)
    if math.hypot(u - .30, v - .72) < .085 and math.hypot(u - .335, v - .745) > .075: c = (1, .95, .74)
    return c


def badge(u, v):
    """A moon with a keyhole: every door, at every hour."""
    x, y = (u - .5) * 2, (v - .5) * 2
    d = math.hypot(x, y)
    c = mul(plum, .8) if d < .90 else gold
    if d < .82: c = (.16, .16, .38)
    if d < .64 and math.hypot(x - .30, y - .12) > .46: c = mix(gold, (1, .96, .74), clamp(.5 + y))
    if math.hypot(x - .26, y - .20) < .15 or abs(x - .26) < .05 + .13 * clamp((.20 - y) / .5) and -.30 < y < .20: c = (1, .93, .66)
    return c


def moon(u, v):
    c = mix((1, .88, .52), (1, .97, .80), clamp(noise(u * 4, v * 4, 8) * 1.4 - .2))
    for x, y, r in ((.30, .62, .06), (.70, .44, .05), (.46, .30, .04)):
        if math.hypot(u - x, v - y) < r: c = (.95, .80, .46)
    return c


TILES = {
    PLUM: lambda u, v: mul(plum, .84 + .20 * v + .10 * noise(u * 60, v * 60, 4) + .10 * (noise(u * 5, v * 5, 6) - .5)),
    BRAID: lambda u, v: mul(gold, .70 + .36 * abs(math.sin((u * 12 + (v if v < .5 else 1 - v) * 1.4) * math.pi))), NIGHT: night, MOON: moon,
    BRASS: lambda u, v: mul((.96, .76, .34), .70 + .5 * v), DARK: lambda u, v: mix((.13, .10, .16), (.42, .38, .48), clamp(1 - abs(v - .62) * 7) * .7),
    BADGE: badge, FELT: lambda u, v: mul((.30, .12, .24), .85 + .25 * noise(u * 40, v * 40, 9)),
}


def cap(b):
    m = Model(4)
    m.joint("HEAD")
    (y, z), (w, d), h = b["band"], b["wide"], b["high"]
    # A pillbox: in units of its own band, then put on the head, a little back.
    on = lambda p: (p[0] * w, y + p[1] * h - .16 * h * p[2], z + p[2] * d + .05 * p[1] * d)
    def put_on(faces, tile, shade=1.0): m.add(bend(faces, on), "HEAD", tile, shade=shade)
    put_on(lathe([(1.0, 0), (1.03, .30), (1.07, .78), (1.05, .90), (.97, .955), (.50, .985), (0, 1.0)], 32, 4), PLUM, lambda p: .82 + .24 * clamp((p[1] - y) / h))
    put_on(lathe([(.90, .30), (.94, .02), (1.0, 0)], 32, 4), FELT, .6)
    for at, r, thick in ((.045, 1.015, .055), (.90, 1.045, .040)):
        put_on(put(bend(ring(r, thick, 32, 6, (8, 1)), lambda p: (p[0], p[1] * 1.3, p[2])), (0, at, 0)), BRAID)
    # Loops of cord between two buttons, and the badge.
    s = (w + d) / 2
    cord = [(math.sin(a) * 1.075, .46 - .20 * math.cos((a / 1.15) * math.pi / 2), math.cos(a) * 1.075) for a in (-1.15 + 2.3 * k / 8 for k in range(9))]
    m.add(pipe([on(p) for p in cord], .055 * s, 6, 2, 1), "HEAD", BRAID)
    for a in (-1.15, 1.15):
        m.add(ball(.10 * s, 10, 6), "HEAD", BRASS, on((math.sin(a) * 1.05, .46, math.cos(a) * 1.05)))
    face = on((0, .56, 1.075))
    m.add(put(disc(.30 * s, .035 * s, 24), q=turn((1, 0, 0), -7)), "HEAD", BADGE, face, shade=1.08)
    # A short black peak.
    def peak(u, v):
        a = (u - .5) * 2.1
        r = 1.0 + .50 * v * math.cos(a * 1.30) ** .8
        return (math.sin(a) * r, .02 - .20 * v * v + .10 * abs(a) * v, math.cos(a) * r)
    put_on(grid(peak, 18, 4), DARK)
    put_on(grid(lambda u, v: add(peak(u, v), (0, -.045, 0)), 18, 4, flip=True), FELT, .7)
    # The moon hangs from a spring, where it can see round corners.
    foot = on((0, 1.0, -.1))
    top = add(foot, (0, 1.05 * s, .10 * s))
    hook = add(foot, (.0, .86 * s, 1.02 * s))
    m.add(lathe([(.20 * s, 0), (.16 * s, .06 * s), (.06 * s, .11 * s), (.045 * s, .16 * s)], 14), "HEAD", BRASS, add(foot, (0, -.02 * s, 0)))
    coil = [add(foot, (.075 * s * math.sin(k * TAU / 8), (.12 + .36 * k / 32) * s, .075 * s * math.cos(k * TAU / 8))) for k in range(33)]
    m.add(pipe(coil, .020 * s, 5, 1), "HEAD", BRASS)
    m.add(pipe([add(foot, (0, .44 * s, .06 * s)), add(foot, (0, .76 * s, .02 * s)), top, add(foot, (0, 1.10 * s, .62 * s)), hook], .028 * s, 6, 4), "HEAD", BRASS)
    m.add(ball(.05 * s, 8, 6), "HEAD", BRASS, hook)
    # A fat crescent, both sides, with a nightcap of its own? No: one cap is enough.
    middle = add(hook, (0, -.40 * s, 0))
    def crescent(u, v):
        a = (.09 + .82 * u) * TAU + math.pi / 2
        t = v * TAU
        fat = .135 * s * max(0, math.sin(u * math.pi)) ** .7
        r = .255 * s + fat * math.cos(t)
        return (.62 * fat * math.sin(t), math.sin(a) * r, -math.cos(a) * r)
    m.add(put(grid(crescent, 24, 10, (1, 1), flip=True), q=turn((0, 1, 0), 90)), "HEAD", MOON, middle, shade=1.45)
    m.add(pipe([hook, add(hook, (0, -.12 * s, 0))], .014 * s, 5), "HEAD", BRASS)
    return m


def cape(b):
    m = Model(4)
    ny, nz, nr = b["neck"]
    (cx, cy), (sx, sy) = b["clavicle"], b["shoulder"]
    joints = {"PELVIS": (0, b["waist"], 0), "SPINELOWER": (0, b["waist"], 0), "SPINEUPPER": (0, b["spine"], 0), "NECK": (0, ny, nz)}
    for s, side in ((1, "L"), (-1, "R")):
        joints |= {f"{side}_CLAVICLE": (s * cx, cy, 0), f"{side}_SHOULDER": (s * sx, sy, 0), f"{side}_HIP": (s * .1, b["waist"] - .08, 0)}
    for name, at in joints.items():
        m.joint(name, None if name == "PELVIS" else "PELVIS", at)
    keep = lambda d: {k: v for k, v in d.items() if v > .001}
    soft = lambda x: (lambda t: t * t * (3 - 2 * t))(clamp(x))
    def shoulders(p):
        """The middle stays with the back; the sides go with the arms, but not all the way."""
        side = "L" if p[0] > 0 else "R"
        out, arm = soft((abs(p[0]) - cx * .6) / (sx - cx * .6)), .55 * soft((abs(p[0]) - sx * .75) / (b["side"] - sx * .75))
        return keep({"SPINEUPPER": 1 - out, f"{side}_CLAVICLE": out - out * arm, f"{side}_SHOULDER": out * arm})
    def hangs(p):
        y, low, up = p[1], b["waist"], b["spine"]
        if y > low:
            k = soft((y - low) / (up + .05 - low))
            return keep({"SPINEUPPER": k, "SPINELOWER": 1 - k})
        k = .62 * soft((low - y) / (low - b["floor"]))
        left = clamp(.5 + p[0] / .24)
        return keep({"SPINELOWER": 1 - k, "L_HIP": k * left, "R_HIP": k * (1 - left)})
    # The shoulder piece: from the neck, over the shoulders, down to the hem, all round.
    def round_(u, v, more=0.0):
        a = u * TAU + math.pi       # The seam is at the back, under the long part's top.
        k = max(0, math.sin(v * math.pi / 2)) ** .92
        s, c = math.sin(a), math.cos(a)
        x, zz = b["side"] + more, (b["front"] + more if c > 0 else -(b["back"] - more))
        wave = 1 + .035 * v * v * math.cos(a * 14)
        z0 = nz * (1 - k)
        return (s * (nr + (x - nr) * k * wave), ny - (ny - b["hem"]) * max(0, v) ** 1.75 - .02 * v * abs(s) + more * .5, z0 + c * (nr * 1.05 + (zz - nr * 1.05) * k * wave))
    m.add(grid(round_, 56, 9, (7, 1), flip=True), shoulders, PLUM, shade=lambda p: .80 + .26 * clamp((p[1] - b["hem"]) / .2))
    m.add(grid(lambda u, v: round_(u, .55 + .45 * v, -.012), 56, 4, (4, 1)), shoulders, NIGHT, shade=.7)
    edge = [round_(k / 56, 1.0) for k in range(57)]
    m.add(pipe(edge, .011, 6, 1, 1, ends=False), shoulders, BRAID)
    # Its collar stands, and shows the lining.
    def collar(u, v):
        a = .42 + u * (TAU - .84)
        r = nr * (1.0 + .42 * v)
        return (math.sin(a) * r, ny - .012 + (.030 + .052 * (1 - math.cos(a)) / 2) * v, nz + math.cos(a) * r * 1.06)
    m.add(grid(collar, 32, 3, (4, 1)), "SPINEUPPER", PLUM)
    m.add(grid(lambda u, v: (lambda p: (p[0] * .965, p[1], nz + (p[2] - nz) * .965))(collar(u, v)), 32, 3, (2, 1), flip=True), "SPINEUPPER", NIGHT)
    m.add(pipe([collar(k / 32, 1) for k in range(33)], .0065, 5, 1), "SPINEUPPER", BRAID)
    # Clasp: two buttons and a cord.
    front = round_(.5, .34)
    for s in (1, -1):
        m.add(ball((.019, .019, .012), 10, 6), "SPINEUPPER", BRASS, add(front, (s * .042, .004, .006)))
    m.add(pipe([add(front, (-.042, .004, .014)), add(front, (0, -.020, .016)), add(front, (.042, .004, .014))], .0055, 5, 5), "SPINEUPPER", BRAID)
    # The long part.
    top, w0, w1 = b["hem"] + .075, b["side"] * .74, b["side"] * 1.02
    def long(u, v, more=0.0):
        x = (u - .5) * 2
        w = w0 + (w1 - w0) * max(0, v) ** .8
        y = top + (b["floor"] - top) * v
        z = b["back"] + .012 - .115 * max(0, v) ** 1.3 + .10 * x * x * (1 - .35 * v)
        return (x * w, y + .030 * v * x * x, z + (.022 * v + .004) * math.cos(x * math.pi * 3.5) + more)
    m.add(grid(long, 24, 16, (3, 4)), hangs, PLUM, shade=lambda p: .78 + .24 * clamp((p[1] - b["floor"]) / .8))
    m.add(grid(lambda u, v: long(u, v, .010), 24, 16, (1, 1), flip=True), hangs, NIGHT)
    rim = [long(0, k / 16) for k in range(17)] + [long(k / 24, 1) for k in range(1, 25)] + [long(1, 1 - k / 16) for k in range(1, 17)]
    m.add(pipe(rim, .0105, 6, 1), hangs, BRAID)
    # The badge, large, on the back.
    size = b["side"] * .36
    spot = long(.5, .30)
    m.add(put(disc(size, .012, 28), q=both(turn((1, 0, 0), -6), turn((0, 1, 0), 180))), hangs, BADGE, add(spot, (0, 0, -.016)), shade=1.05)
    return m


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    picture = atlas(TILES, 1024, 4)
    png(out / "plus_porters_wardrobe_porter.png", picture)
    for body, b in BODIES.items():
        cap(b).write(out / f"cap_{body}.gltf")
        cape(b).write(out / f"cape_{body}.gltf")
    b = BODIES["human_m"]
    for name, model, more in (("cap", cap(b), dict(eye=(1.6, 2.5, 2.6), at=(0, 2.02, .04), wide=.52)), ("cape", cape(b), dict(eye=(-1.4, 1.9, -2.6), at=(0, 1.16, -.06), wide=1.30))):
        icon = model.picture(picture, 256, **more)
        for side in (128, 64, 32):
            png(out / f"plus_porters_wardrobe_{name}_icon_{side}.png", smaller(icon, 256 // side))
