"""The Express Snail: python snail.py OUT

Its house is a suitcase that nobody fetched. It carries post, it is never late, and it would like
people to stop saying things about snails. One steers it with a brass wheel; it goes where it likes."""
import math, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from shapes import *
import noises

SKIN, BELLY, LEATHER, STICKERS, BRASS, CUSHION, EYE, WOOD, STRAP, LETTER, CHEEK, IRON, SCARF, SIDE, LAMP, STICKERS2 = range(16)
moss, cream = (.62, .72, .42), (.96, .89, .68)


def skin(u, v):
    c = mix(mul(moss, .80), mix(moss, cream, .35), clamp(v * 1.05))
    spot = noise(u * 11, v * 7, 5)
    c = mix(c, (.44, .58, .36), .75 * clamp((spot - .60) * 9))
    return mul(c, .94 + .12 * noise(u * 30, v * 30, 2))


def leather(u, v):
    c = mul((.68, .38, .20), .80 + .22 * v + .16 * (noise(u * 7, v * 7, 9) - .5) + .10 * (noise(u * 36, v * 36, 3) - .5))
    k = noise(u * 5 + 3, v * 5, 17)
    return mix(c, (.86, .62, .40), clamp((k - .72) * 7))          # Rubbed pale where it was carried.


def edge(u, v):
    """The seam round a side of the case, stitched."""
    c = leather(u, v)
    e = min(u, v, 1 - u, 1 - v)
    if e < .075: c = mul((.45, .24, .14), .85 + .3 * v)
    if .078 < e < .094 and ((u + v) * 22 % 1) < .6: c = (.95, .84, .60)
    return c


def stamp(kind):
    """A side with luggage labels: pictures, for there is nothing to read that needs another language."""
    def f(u, v):
        c = edge(u, v)
        for x, y, r, a, back, what in kind:
            dx, dy = u - x, v - y
            px, py = (dx * math.cos(a) + dy * math.sin(a)) / r, (-dx * math.sin(a) + dy * math.cos(a)) / r
            if what in "sun moon" and math.hypot(px, py) > 1 or max(abs(px), abs(py) * 1.35) > 1:
                continue
            c = mul(back, .93 + .12 * noise(u * 20, v * 20))
            rim = math.hypot(px, py) if what in "sun moon" else max(abs(px), abs(py) * 1.35)
            if rim > .88: c = (1, .97, .88)
            d, w = math.hypot(px, py), math.atan2(py, px)
            if what == "sun" and (d < .36 or (d < .68 and math.cos(w * 8) > .35)): c = (1, .84, .30)
            if what == "moon" and d < .55 and math.hypot(px - .24, py - .12) > .42: c = (1, .95, .70)
            if what == "hill":
                if py < .34 - 1.0 * abs(px + .25): c = (.95, .97, 1) if py > .10 - .2 * abs(math.sin(px * 14)) else (.45, .55, .70)
                if py < .12 - .9 * abs(px - .35): c = (.38, .62, .44)
            if what == "ship":
                if py < -.34 + .05 * math.sin(px * 16): c = (.95, .97, 1)
                elif abs(px) < .52 - .5 * max(0, -.05 - py) and -.34 < py < -.06: c = (.80, .26, .22)
                elif 0 < py + .06 < .55 and 0 < px < .40 - .75 * (py + .06): c = (1, .97, .88)
                elif abs(px) < .03 and -.06 < py < .55: c = (.40, .26, .18)
        return c
    return f


def letter(u, v):
    c = mul((.98, .95, .86), .95 + .06 * noise(u * 9, v * 9))
    if abs(v - (.95 - .62 * (.5 - abs(u - .5)) * 1.7)) < .022 or min(u, v, 1 - u, 1 - v) < .02: c = (.74, .68, .58)
    if math.hypot(u - .5, v - .44) < .105 + .012 * math.sin(math.atan2(v - .44, u - .5) * 7): c = (.78, .20, .20)
    return c


def eye(u, v):
    x, y = (u - .5) * 2, (v - .5) * 2
    d = math.hypot(x, y)
    c = mix((1, 1, .96), (.86, .88, .84), d * .5)
    if d < .46: c = (.86, .55, .20) if d > .26 else (.08, .07, .08)
    if math.hypot(x + .14, y - .20) < .10: c = (1, 1, 1)
    if y > .34: c = mul(moss, .86)                                  # A lid: it has seen a lot of roads.
    elif y > .28: c = (.36, .42, .24)
    return c


TILES = {
    SKIN: skin, BELLY: lambda u, v: mul(cream, .78 + .22 * abs(math.sin(u * TAU * 7)) ** .4), LEATHER: leather,
    STICKERS: stamp([(.27, .62, .17, .20, (.36, .62, .82), "hill"), (.66, .70, .125, 0, (.88, .38, .30), "sun"), (.62, .32, .17, -.14, (.44, .74, .82), "ship"), (.27, .27, .105, .1, (.26, .28, .52), "moon")]),
    STICKERS2: stamp([(.70, .60, .17, -.18, (.44, .74, .82), "ship"), (.30, .68, .125, 0, (.26, .28, .52), "moon"), (.36, .30, .17, .12, (.95, .72, .46), "hill"), (.74, .27, .10, 0, (.88, .38, .30), "sun")]),
    BRASS: lambda u, v: mul((.95, .73, .31), .72 + .5 * v), SIDE: edge,
    CUSHION: lambda u, v: mul((.80, .30, .32) if (int(u * 6) + int(v * 6)) % 2 else (.96, .88, .74), .86 + .18 * v + .08 * noise(u * 30, v * 30)),
    EYE: eye, WOOD: lambda u, v: mul((.62, .39, .20), .8 + .36 * noise(u * 3, v * 26)), STRAP: lambda u, v: mul((.34, .20, .14), .8 + .3 * v) if .16 < u < .84 else (.88, .74, .50),
    LETTER: letter, CHEEK: lambda u, v: mix(skin(u, v), (.93, .55, .46), .7 * clamp(1.2 - 2.4 * math.hypot(u - .5, v - .5))),
    IRON: lambda u, v: mul((.30, .31, .36), .75 + .5 * v), SCARF: lambda u, v: mul((.26, .46, .68) if (v * 7 % 1) < .55 else (.97, .92, .80), .84 + .24 * noise(u * 40, v * 40)),
    LAMP: lambda u, v: mix((1, .80, .36), (1, .98, .82), clamp(1.4 - 2.4 * math.hypot(u - .5, v - .45))),
}

SEAT, WHEEL = (0, 1.02, -.20), (0, .94, .42)


def make():
    m = Model(4)
    m.joint("ROOT")
    m.joint("BODY", "ROOT", (0, .22, 0))
    m.joint("MID", "BODY", (0, .16, -.10))
    m.joint("TAIL1", "MID", (0, .16, -.62))
    m.joint("TAIL2", "TAIL1", (0, .12, -.98))
    m.joint("FRONT", "MID", (0, .16, .42))
    m.joint("NECK", "FRONT", (0, .30, .72))
    m.joint("HEAD", "NECK", (0, .56, .90))
    for s, side in ((1, "L"), (-1, "R")):
        m.joint(f"{side}_STALK1", "HEAD", (s * .085, .72, .93))
        m.joint(f"{side}_STALK2", f"{side}_STALK1", (s * .125, .90, .94))
        m.joint(f"{side}_FEELER", "HEAD", (s * .06, .53, 1.07))
    m.joint("CASE", "BODY", (0, .36, -.18))
    m.joint("SEAT0", "CASE", SEAT)
    m.joint("STEER", "CASE", WHEEL)
    m.joint("LAMP", "CASE", (.36, .86, .26))
    m.joint("SCARF1", "NECK", (-.13, .50, .74))
    m.joint("SCARF2", "SCARF1", (-.20, .44, .56))
    dim = lambda p: .72 + .34 * clamp(p[1] / .5)
    path = [(0, .035, -1.30), (0, .075, -1.02), (0, .125, -.66), (0, .160, -.15), (0, .165, .34), (0, .235, .66), (0, .44, .84), (0, .62, .93)]
    radii = [.012, .070, .135, .200, .200, .165, .125, .150]

    def along(p):
        """How far along the body: height counts at the neck."""
        z, y = p[2], p[1]
        return z if z < .55 or y < .22 else .55 + (z - .55) * .45 + (y - .22) * .75
    marks = [("TAIL2", -1.0), ("TAIL1", -.62), ("MID", -.08), ("FRONT", .45), ("NECK", .72), ("HEAD", .93)]
    def hold(p):
        a = along(p)
        for (n, x), (o, y) in zip(marks, marks[1:]):
            if a < y:
                k = clamp((a - x) / (y - x)); k = k * k * (3 - 2 * k)
                return {j: w for j, w in ((n, 1 - k), (o, k)) if w > 0}
        return {"HEAD": 1.0}
    flat = lambda p: (p[0] * 1.10, max(p[1], .010 + .10 * max(0, p[2] - .66)), p[2])
    m.add(bend(pipe(path, radii, 18, 5, 2), flat), hold, SKIN, shade=dim)
    # The foot: a wavy hem all round.
    def hem(u, v):
        a = u * TAU
        z = -.30 + .98 * math.cos(a)
        w = .285 * math.sin(a) * clamp(1.25 - .55 * abs(z + .1)) 
        r = .55 + .45 * v
        return (w * r * (1 + .05 * math.sin(a * 16) * v), .055 - .045 * v + .012 * math.sin(a * 16) * v, -.30 + (z + .30) * (.75 + .25 * v))
    m.add(grid(hem, 64, 3, (4, 1)), hold, BELLY, shade=.88)

    # Head.
    H = (0, .640, .955)
    m.add(bend(ball((.155, .135, .165), 18, 12), lambda p: (p[0] * (1 + .15 * clamp(-p[1] / .1)), p[1], p[2])), "HEAD", SKIN, H, shade=1.02)
    m.add(ball((.115, .070, .060), 14, 8), "HEAD", BELLY, (0, .580, 1.070), shade=1.05)
    m.add(pipe([(-.085, .600, 1.098), (-.04, .578, 1.126), (0, .573, 1.132), (.04, .578, 1.126), (.095, .612, 1.090)], .0065, 5, 3), "HEAD", STRAP, shade=.6)      # Half a smile.
    for s, side in ((1, "L"), (-1, "R")):
        m.add(put(disc(.045, .012, 12), q=turn((0, 1, 0), s * 42)), "HEAD", CHEEK, (s * .115, .625, 1.062))
        up = .92 if s > 0 else .87
        def stalk(p, side=side):
            k = clamp((p[1] - .76) / .12)
            return {n: w for n, w in ((f"{side}_STALK1", 1 - k), (f"{side}_STALK2", k)) if w > 0}
        m.add(pipe([(s * .075, .72, .92), (s * .100, .80, .945), (s * .125, up, .945)], [.034, .024, .026], 9, 5), stalk, SKIN)
        m.add(ball(.060, 14, 10), f"{side}_STALK2", SKIN, (s * .127, up + .045, .940))
        m.add(put(disc(.052, .024, 16), q=both(turn((0, 1, 0), s * 7), turn((1, 0, 0), -6))), f"{side}_STALK2", EYE, (s * .131, up + .047, .978), shade=1.12)
        m.add(pipe([(s * .050, .535, 1.06), (s * .078, .500, 1.12), (s * .092, .480, 1.135)], [.017, .012, .016], 7, 3), f"{side}_FEELER", SKIN)
    # A postman's cap would be too much. A scarf is not.
    m.add(put(bend(ring(.150, .036, 20, 8, (3, 1)), lambda p: (p[0], p[1] + .012 * math.sin(p[0] * 30), p[2])), q=turn((1, 0, 0), 22)), "NECK", SCARF, (0, .475, .855))
    def tails(p):
        k = clamp((.72 - p[2]) / .16)
        return {n: w for n, w in (("SCARF1", 1 - k), ("SCARF2", k)) if w > 0}
    for dy in (0, -.055):
        m.add(bend(box((.012, .075, .36), .005, 1), lambda p: (p[0] + .02 * math.sin(p[2] * 14), p[1], p[2])), tails, SCARF, (-.165 - .4 * abs(dy), .475 + dy, .60 + dy))

    # The suitcase, strapped on, one catch not quite shut.
    c, size = (0, .60, -.18), (.60, .46, .74)
    for f in box(size, .035, 2):
        nx = sum(n[0] for _, n, _ in f) / len(f)
        tile = STICKERS if nx > .95 else STICKERS2 if nx < -.95 else LEATHER
        m.add([f], "CASE", tile, c, shade=lambda p: .80 + .25 * clamp((p[1] - .37) / .4))
    for z in (-.36, .0):
        m.add(box((.625, .485, .055), .018, 1), "CASE", STRAP, (0, .60, z), shade=.95)
        m.add(box((.07, .07, .02), .008, 1), "CASE", BRASS, (0, .855, z), turn((1, 0, 0), 90))
    for x in (-1, 1):
        for y in (.385, .815):
            for z in (-.535, .175):
                m.add(ball((.045, .045, .045), 8, 6), "CASE", BRASS, (x * .278, y, z))
        m.add(box((.09, .06, .018), .006, 1), "CASE", BRASS, (x * .17, .66, -.558))
    m.add(pipe([(-.09, .60, -.555), (-.085, .61, -.600), (.085, .61, -.600), (.09, .60, -.555)], .016, 8, 3), "CASE", STRAP)     # Its handle, at the back now.
    # Seat: two cushions and a rolled rug to lean on.
    m.add(box((.46, .10, .40), .046, 3), "CASE", CUSHION, (0, .872, -.20))
    m.add(put(lathe([(0, -.24), (.075, -.24), (.088, -.21), (.088, .21), (.075, .24), (0, .24)], 14, 2), q=turn((0, 0, 1), 90)), "CASE", SCARF, (0, .945, -.44))
    for s in (1, -1):
        m.add(put(ring(.090, .012, 14, 5), q=turn((0, 0, 1), 90)), "CASE", STRAP, (s * .14, .945, -.44))
        m.add(box((.13, .030, .20), .012, 1), "CASE", WOOD, (s * .27, .345, .50))           # Where the feet go.
        m.add(pipe([(s * .235, .42, .17), (s * .25, .36, .26), (s * .27, .330, .42), (s * .27, .330, .58)], .013, 6, 3), "CASE", IRON)
    # The wheel: from a very small ship.
    m.add(pipe([(0, .80, .16), (0, .88, .24), (0, .90, .34), WHEEL], [.024, .022, .020, .018], 8, 4), "CASE", BRASS)
    q = turn((1, 0, 0), 62)
    m.add(put(ring(.115, .014, 20, 6, (4, 1)), q=q), "STEER", WOOD, WHEEL)
    m.add(put(lathe([(0, -.02), (.034, -.018), (.036, .012), (0, .026)], 12), q=q), "STEER", BRASS, WHEEL)
    for a in range(6):
        d = rotate(q, (math.sin(a * TAU / 6), 0, math.cos(a * TAU / 6)))
        m.add(pipe([add(WHEEL, mul(d, .02)), add(WHEEL, mul(d, .115)), add(WHEEL, mul(d, .165))], [.008, .009, .013], 6, 2), "STEER", WOOD)
    # A lamp for the night post, and the night post.
    L = (.36, .86, .26)
    m.add(pipe([(.29, .78, .12), (.34, .84, .20), L], .010, 6, 4), "CASE", IRON)
    m.add(lathe([(.012, -.012), (.045, -.040), (.048, -.052), (.040, -.055)][::-1], 12), "LAMP", BRASS, L)
    m.add(lathe([(.024, -.150), (.040, -.138), (.042, -.090), (.034, -.055)], 12), "LAMP", LAMP, L, shade=1.5)
    m.add(lathe([(0, -.168), (.042, -.165), (.042, -.150), (.024, -.146)], 12), "LAMP", BRASS, L)
    for i, (x, z, a, b) in enumerate(((-.335, -.05, 8, -4), (-.350, -.10, -10, 5), (-.342, .02, 20, -9))):
        m.add(put(box((.008, .13, .19), .002, 1), (0, .055, 0), both(turn((1, 0, 0), a), turn((0, 0, 1), b))), "CASE", LETTER, (x, .56, z))
    m.add(box((.075, .17, .33), .020, 1), "CASE", LEATHER, (-.338, .515, -.05), shade=.85)
    m.add(box((.02, .08, .335), .008, 1), "CASE", STRAP, (-.372, .555, -.05))
    move(m)
    return m


def move(m):
    X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
    ease = lambda t: (lambda t: t * t * (3 - 2 * t))(clamp(t))
    bump = lambda t, a, b: math.sin(math.pi * clamp((t - a) / (b - a)))
    wave = lambda t, n=1, s=0.0: math.sin((t * n + s) * TAU)

    def pose(t, n=1, inch=0.0, sway=0.0, stretch=0.0, lift=0.0, nose=0.0, lean=0.0, steer=0.0, neck=0.0, look=0.0, back=0.0, bob=1.0, bounce=0.0, scarf=0.0, curl=0.0):
        """`inch`: the wave that runs through its foot. `back`: how far the wind lays its eyes back."""
        w = lambda s: wave(t, n, s)
        out = {
            "BODY": ((0, lift, 0), both(turn(X, nose), turn(Z, lean))),
            "MID": ((0, inch * .30 * max(0, w(.5)), stretch * .3 * w(0)), turn(Y, sway * w(0))),
            "TAIL1": ((0, inch * max(0, w(.75)), -stretch * w(.25)), both(turn(Y, -sway * 1.5 * w(-.12) - steer * .5), turn(X, curl * .5))),
            "TAIL2": ((0, inch * 1.2 * max(0, w(.0)), -stretch * w(.35)), both(turn(Y, -sway * 2.4 * w(-.25) - steer * .7), turn(X, curl))),
            "FRONT": ((0, inch * .8 * max(0, w(.25)), stretch * w(.5)), turn(Y, sway * w(.12) + steer * .45)),
            "NECK": (None, both(turn(Y, steer * .5 + look * .4), turn(X, neck + 3 * bob * w(.3)))),
            "HEAD": (None, both(turn(Y, steer * .3 + look * .6), turn(X, -neck * .8 - 4 * bob * w(.15)))),
            "CASE": ((0, bounce * abs(w(.1)), 0), both(turn(X, 1.8 * bob * w(.6)), turn(Z, 1.6 * bob * w(.85)))),
            "LAMP": (None, turn(X, 9 * bob * w(.2) + back * .3)),
            "STEER": (None, turn(rotate(turn(X, 62), Y), steer * 3)),
            "SCARF1": (None, both(turn(Y, 7 * scarf * w(.1)), turn(X, -46 * (1 - clamp(scarf))))),
            "SCARF2": (None, both(turn(Y, 16 * scarf * wave(t, 2 * n, .2)), turn(X, -30 * (1 - clamp(scarf)) + 9 * scarf * wave(t, 2 * n)))),
        }
        for s, side in ((1, "L"), (-1, "R")):
            k = 0 if s > 0 else .22
            out[f"{side}_STALK1"] = (None, both(turn(X, -back * .7 + 4 * bob * w(k)), turn(Z, -s * 3 * bob * w(k + .2) + look * .1)))
            out[f"{side}_STALK2"] = (None, both(turn(X, -back + 7 * bob * w(k - .1)), turn(Y, look * .7)))
            out[f"{side}_FEELER"] = (None, turn(X, 14 * w(k + .4)))
        return out

    m.clip("stand", 4.0, lambda t: pose(t, 2, .004, 0, .004, bob=.7, look=14 * wave(t, 1), scarf=.10))
    m.clip("walk", 1.0, lambda t: pose(t, 1, .035, 3, .040, neck=6, back=8, scarf=.6))
    m.clip("run", .46, lambda t: pose(t, 1, .055, 4, .060, neck=24, back=44, bob=1.4, bounce=.018, scarf=1.2))      # Express.
    m.clip("backpedal", 1.0, lambda t: pose(1 - t, 1, .030, 3, .030, neck=-7, back=-6, scarf=.2))
    for s, side in ((1, "left"), (-1, "right")):
        m.clip(f"turn_{side}", 1.0, lambda t, s=s: pose(t, 1, .022, 2, .015, steer=s * 24, look=s * 12, scarf=.2))
        m.clip(f"bank_{side}", .46, lambda t, s=s: pose(t, 1, .055, 3, .055, neck=22, back=42, steer=s * 20, lean=s * 7, bob=1.4, bounce=.018, scarf=1.2))
    m.clip("jump", .7, lambda t: pose(t, 1, 0, 0, 0, lift=-.07 * bump(t, 0, .3) + .02 * ease(t * 2), nose=-13 * bump(t, .1, 1.1), neck=-16 * ease(t * 3), back=-20 * bump(t, 0, .4) + 26 * ease(t * 2), curl=-26 * ease(t * 2.4), scarf=.8))
    m.clip("fall", .6, lambda t: pose(t, 1, 0, 2, 0, lift=.02, nose=4, neck=-16, back=-34, curl=-26 + 6 * wave(t), bob=1.5, scarf=1.1))
    m.clip("land", .5, lambda t: pose(t, 1, 0, 0, 0, lift=-.09 * bump(t, 0, .7), nose=4 * (1 - ease(t * 3)), neck=-16 * (1 - ease(t * 3)) + 16 * bump(t, .1, .8), back=-34 * (1 - ease(t * 4)) + 40 * bump(t, .1, .7), curl=-26 * (1 - ease(t * 4)), scarf=.4))
    swim = lambda t, n, steer=0.0, neck=0.0, back=0.0: pose(t, n, .012, 7, .012, lift=-.10 + .03 * wave(t, 1), nose=-5, neck=neck, back=back, steer=steer, bob=1.1, scarf=.5)
    m.clip("swim", 1.2, lambda t: swim(t, 1, 0, 4, 16))
    m.clip("swim_stand", 2.0, lambda t: swim(t, 1))
    m.clip("swim_backpedal", 1.2, lambda t: swim(1 - t, 1, 0, -8, -8))
    m.clip("swim_turn_left", 1.2, lambda t: swim(t, 1, 22))
    m.clip("swim_turn_right", 1.2, lambda t: swim(t, 1, -22))
    def tie(t):
        """Its eyes tie themselves in a knot, nearly."""
        k = ease(t * 4) * ease((1 - t) * 4)
        p = pose(t, 2, .004, 0, .004, bob=.5, scarf=.1)
        for s, side in ((1, "L"), (-1, "R")):
            p[f"{side}_STALK1"] = (None, both(turn(Y, 200 * k * wave(t, 1)), turn(Z, s * 24 * k)))
            p[f"{side}_STALK2"] = (None, turn(Z, s * 30 * k))
        return p
    m.clip("fidget_01", 3.0, tie)
    def proud(t):
        """It puts its nose up: a snail, yes, but an express one."""
        k = ease(t * 5) * ease((1 - t) * 5)
        return pose(t, 3, .004 + .012 * k, 0, .004, neck=-24 * k, look=24 * k * wave(t, 1), back=-10 * k, bob=.6, scarf=.1 + .5 * k)
    m.clip("fidget_02", 3.0, proud)
    m.clip("fidget_03", 2.4, lambda t: (lambda k: pose(t, 2, .004, bounce=.05 * k, neck=16 * k, look=-46 * k, back=12 * k, bob=.8 + 1.4 * k, scarf=.1))(bump(t, .1, .9)))    # Is somebody in the suitcase?


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    noises.snail(out)
    snail, picture = make(), atlas(TILES, 1024, 4)
    snail.write(out / "snail.gltf")
    png(out / "plus_mounts_garage_snail.png", picture)
    icon = snail.picture(picture, 256, eye=(2.2, 1.2, 2.2), at=(0, .52, .0), wide=2.0)
    for side in (128, 64, 32):
        png(out / f"plus_mounts_garage_snail_icon_{side}.png", smaller(icon, 256 // side))
    look = dict(at=(0, .55, -.1), wide=2.5, back=(150, 190, 215))
    for name, more in (("front", dict(eye=(2.0, 1.4, 2.8))), ("back", dict(eye=(-2.2, 1.4, -2.4))), ("run", dict(eye=(4, 1.0, .6), clip="run", time=.3)), ("fall", dict(eye=(4, 1.0, .6), clip="fall", time=.5))):
        if name in sys.argv[2:]:
            png(out / f"look_{name}.png", snail.picture(picture, 400, **look, **more))
