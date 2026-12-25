"""Mister Hush, the night porter: python hush.py OUT

Turned from old chair legs, painted once, long ago. He wears felt slippers so that nobody wakes, and
carries every key there is, except his own. Polite, quiet, a little sad."""
import math, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from shapes import *

COAT, COATFRONT, WOOD, FACE, BRASS, FELT, CAP, TROUSERS, GLOW, GLOVE, HAIR, RIBBON, IRON, SOLE, LID, BADGE = range(16)
navy, plum = (.20, .25, .42), (.45, .20, .30)


def worn(color, seed, much=.71):
    """Old paint: the wood shows where it was touched."""
    def f(u, v):
        wood = mul((.72, .50, .29), .82 + .3 * noise(u * 4, v * 30, seed + 5))
        k = noise(u * 6, v * 6, seed) * .6 + noise(u * 17, v * 17, seed + 1) * .4
        paint = mul(color, .86 + .24 * v + .08 * (noise(u * 3, v * 24, seed + 2) - .5))
        return mix(paint, wood, clamp((k - much) * 14))
    return f


def front(u, v):
    """The coat ahead: two rows of buttons, a lapel, a seam."""
    c = worn(navy, 3)(u, v)
    x = (u - .5)
    if v > .62 and abs(x) < (v - .62) * .42: c = mul((.93, .89, .80), .9 + .1 * v)
    if v > .60 and abs(abs(x) - (v - .60) * .42) < .025: c = mul(plum, .9 + .3 * v)
    if abs(x) < .006: c = mul(navy, .55)
    for y in (.16, .32, .48):
        for s in (-.11, .11):
            d = math.hypot((x - s) * 1.0, (v - y) * 1.0)
            if d < .040: c = mul((.95, .74, .32), 1.15 - d * 9 + (.15 if v > y else 0))
    return c


def face(u, v):
    """All of the head's front; u .5 is his nose."""
    wood = mul((.86, .64, .42), .88 + .16 * noise(u * 4, v * 26, 8) + .06 * v)
    x, y = (u - .5) * 2, v
    for s in (-1, 1):                                     # Round cheeks, once pink.
        wood = mix(wood, (.90, .47, .40), .55 * clamp(1 - math.hypot(x - s * .235, (y - .40) * 1.5) / .10))
        d = math.hypot((x - s * .125) * 1.15, (y - .545))
        if d < .072: wood = (.98, .96, .90)
        if math.hypot((x - s * .118) * 1.1, y - .525) < .040: wood = (.20, .26, .38)
        if math.hypot((x - s * .118) * 1.1, y - .525) < .020: wood = (.05, .06, .10)
        if math.hypot((x - s * .118) - .012, y - .541) < .010: wood = (1, 1, 1)
        if .070 < d < .082: wood = (.40, .25, .16)
        k = abs(x - s * .13)
        if abs(y - (.505 - .1 * abs(k - .03))) < .004 and k < .05 and y < .47: wood = (.55, .36, .22)
    if abs(x) < .05 and abs(y - (.265 - 5.2 * x * x)) < .011: wood = (.45, .16, .15)      # Hardly a mouth.
    if abs(x) < .0035 and y < .25: wood = mul(wood, .7)
    crack = abs(x + .30 + .05 * math.sin(y * 21) + .02 * math.sin(y * 55))
    if crack < .006 and y > .5: wood = mul(wood, .45)
    return wood


def badge(u, v):
    x, y = u - .5, v - .5
    c = mul((.95, .75, .33), .85 + .35 * v)
    if math.hypot(x, y - .12) < .13 or (abs(x) < .05 + .10 * (.1 - y) and -.30 < y < .1): c = (.16, .14, .20)   # A keyhole.
    return c


TILES = {
    COAT: worn(navy, 1), COATFRONT: front, WOOD: lambda u, v: mul((.76, .54, .32), .82 + .32 * noise(u * 5, v * 34, 11)), FACE: face,
    BRASS: lambda u, v: mul((.95, .73, .31), .72 + .5 * v), FELT: lambda u, v: mul((.58, .30, .36), .85 + .3 * noise(u * 34, v * 34, 2)),
    CAP: worn(plum, 21, .74), TROUSERS: lambda u, v: mul((.86, .82, .72) if abs((u * 4 % 1) - .5) > .12 else plum, .84 + .2 * noise(u * 14, v * 14, 6)),
    GLOW: lambda u, v: mix((1, .80, .36), (1, .98, .80), clamp(1.4 - 2.4 * math.hypot(u - .5, v - .45))),
    GLOVE: lambda u, v: mul((.97, .95, .90), .84 + .2 * v), HAIR: lambda u, v: mul((.55, .53, .55), .75 + .5 * abs(math.sin(u * TAU * 5 + math.sin(v * 9)))),
    RIBBON: lambda u, v: mul((.95, .75, .33), .8 + .3 * abs(math.sin((u * 2 + v) * TAU * 6))), IRON: lambda u, v: mul((.42, .43, .50), .75 + .5 * v),
    SOLE: lambda u, v: (.28, .20, .20), LID: lambda u, v: mul((.80, .56, .36), .9 + .15 * v), BADGE: badge,
}

HIP, SHOULDER, NECK = .86, 1.36, 1.44


def make():
    m = Model(4)
    m.joint("ROOT")
    m.joint("HIPS", "ROOT", (0, HIP, 0))
    m.joint("SPINE", "HIPS", (0, .98, 0))
    m.joint("HEAD", "SPINE", (0, NECK, 0))
    m.joint("LIDS", "HEAD", (0, 1.665, .06))
    for s, side in ((1, "L"), (-1, "R")):
        m.joint(f"{side}_ARM", "SPINE", (s * .225, SHOULDER, 0))
        m.joint(f"{side}_ELBOW", f"{side}_ARM", (s * .265, 1.08, 0))
        m.joint(f"{side}_HAND", f"{side}_ELBOW", (s * .275, .83, .01))
        m.joint(f"{side}_LEG", "HIPS", (s * .10, .82, 0))
        m.joint(f"{side}_KNEE", f"{side}_LEG", (s * .10, .46, 0))
        m.joint(f"{side}_FOOT", f"{side}_KNEE", (s * .10, .10, 0))
    m.joint("LANTERN", "L_HAND", (.275, .765, .02))
    m.joint("KEYS", "HIPS", (-.20, .90, .06))
    m.joint("KEYS2", "KEYS", (-.225, .73, .06))
    dim = lambda p: .74 + .32 * clamp(p[1] / 1.0)
    baluster = lambda a, b, r: [(r * .55, a), (r * .9, a + (b - a) * .05), (r * .55, a + (b - a) * .12), (r * .75, a + (b - a) * .3), (r, a + (b - a) * .62), (r * .7, a + (b - a) * .85), (r * .95, a + (b - a) * .93), (r * .6, b)]

    # Body: a coat turned on a lathe, with its picture on the front.
    def flat(p):
        return (p[0], p[1], p[2] * .74)
    front_ = lambda faces: [f for f in faces if sum(p[2] for p, _, _ in f) > 0]
    def coat(profile, sides=24):
        faces = lathe(profile, sides)
        low, high = profile[0][1], profile[-1][1]
        wide = max(r for r, _ in profile)
        for f in bend(faces, flat):
            if all(p[2] > -.001 for p, _, _ in f):
                yield COATFRONT, [(p, n, (.5 + p[0] / wide / 2, (p[1] - low) / (high - low))) for p, n, _ in f]
            else:
                yield COAT, f
    trunk = [(.155, .98), (.165, 1.05), (.19, 1.18), (.222, 1.30), (.215, 1.36), (.15, 1.415), (.08, 1.435)]
    for tile, f in coat(trunk):
        m.add([f], "SPINE", tile, shade=dim)
    def skirt(p):
        """The coat's tails follow the legs a little."""
        k = .45 * clamp((.92 - p[1]) / .35) * clamp(abs(p[0]) / .05)
        return {"HIPS": 1 - k, ("L_LEG" if p[0] > 0 else "R_LEG"): k} if k > .01 else {"HIPS": 1.0}
    m.add(bend(lathe([(.235, .56), (.225, .70), (.185, .88), (.158, .99)], 24, 2), flat), skirt, COAT, shade=dim)
    m.add(bend(lathe([(.158, .99), (.185, .88), (.225, .70), (.232, .56)], 24, 2), flat), skirt, CAP, shade=.6)
    m.add(bend(ring(.236, .012, 24, 5), flat), skirt, RIBBON, (0, .562, 0))
    m.add(bend(ring(.168, .026, 22, 7), flat), "HIPS", CAP, (0, .985, 0))
    m.add(box((.075, .065, .02), .008, 1), "HIPS", BADGE, (0, .985, .147))
    for s in (1, -1):                                       # Epaulettes, brushed every night.
        m.add(bend(ball((.085, .028, .075), 12, 6), lambda p: (p[0], max(p[1], -.012), p[2])), "SPINE", BRASS, (s * .20, 1.392, 0))
        for k in range(7):
            a = math.radians(-90 + k * 30)
            m.add(pipe([(s * (.20 + .080 * math.cos(a)), 1.388, .07 * math.sin(a)), (s * (.205 + .088 * math.cos(a)), 1.335, .078 * math.sin(a))], .010, 5), "SPINE", RIBBON)
    m.add(put(ring(.082, .022, 16, 6), (0, 1.43, 0)), "SPINE", CAP)

    # Head: an egg of maple. The front half carries the face.
    skull = (0, 1.635, 0)
    egg = lambda p: (p[0] * (1 - .20 * clamp(-p[1] / .2) ** 2), p[1], p[2])
    for f in bend(ball((.150, .20, .150), 24, 16), egg):
        ahead = all(p[2] > -.001 for p, _, _ in f)
        m.add([[(p, n, (.5 + math.atan2(p[0], p[2]) / math.pi, (p[1] + .2) / .4)) for p, n, _ in f]] if ahead else [f], "HEAD", FACE if ahead else WOOD, skull, shade=1.04 if ahead else .92)
    m.add(lathe([(.055, 0), (.045, .03), (.06, .055)], 12), "HEAD", WOOD, (0, 1.425, 0), shade=.75)
    m.add(put(lathe([(.030, -.03), (.024, .03), (.034, .055), (.024, .078), (0, .085)], 10), q=turn((1, 0, 0), 84)), "HEAD", WOOD, (0, 1.625, .135), shade=1.1)
    for s in (1, -1):
        m.add(ball((.022, .042, .030), 8, 7), "HEAD", WOOD, (s * .148, 1.63, -.005))
        # Heavy lids, and brows that slope the sad way.
        m.add(bend(ball((.046, .040, .030), 10, 6), lambda p: (p[0], max(p[1], -.004), p[2])), "LIDS", LID, (s * .056, 1.668, .125), turn((0, 1, 0), s * 24))
        m.add(put(ball((.050, .013, .016), 9, 5), q=both(turn((0, 1, 0), s * 26), turn((0, 0, 1), -s * 22))), "HEAD", HAIR, (s * .066, 1.732, .128))
        m.add(pipe([(s * .008, 1.583, .158), (s * .050, 1.578, .152), (s * .090, 1.555, .130), (s * .105, 1.520, .118)], [.017, .021, .014, .004], 7, 4), "HEAD", HAIR)      # Moustache.
        m.add(ball((.03, .07, .05), 8, 6), "HEAD", HAIR, (s * .135, 1.68, -.03))
    # A round cap with a strap, a size too small and a little crooked.
    q, at = turn((0, 0, 1), -8), (.012, 1.80, -.012)
    m.add(put(lathe([(.118, -.035), (.122, .0), (.116, .075), (.105, .088), (0, .094)], 20, 2), q=q), "HEAD", CAP, at)
    m.add(put(ring(.121, .009, 20, 5), q=q), "HEAD", RIBBON, add(at, (0, .058, 0)))
    m.add(put(ring(.122, .010, 20, 5), q=q), "HEAD", RIBBON, add(at, (0, -.022, 0)))
    m.add(ball(.016, 8, 6), "HEAD", BRASS, add(at, (.013, .098, 0)))
    m.add(put(disc(.030, .004, 12), q=turn((0, 1, 0), 0)), "HEAD", BADGE, add(at, (.0, .018, .124)))
    m.add(pipe([(.122, 1.80, .03), (.140, 1.62, .055), (.075, 1.455, .105), (0, 1.438, .115), (-.075, 1.455, .105), (-.140, 1.62, .055), (-.115, 1.80, .03)], .0065, 5, 4), "HEAD", IRON)

    # Arms and legs: spindles between wooden balls.
    for s, side in ((1, "L"), (-1, "R")):
        x = lambda y: s * (.225 + (SHOULDER - y) * .14)
        m.add(ball(.058, 12, 8), f"{side}_ARM", COAT, (s * .225, SHOULDER - .01, 0))
        m.add(put(lathe(baluster(-.25, -.02, .055), 12), q=turn((0, 0, 1), s * 8)), f"{side}_ARM", COAT, (s * .225, SHOULDER, 0), shade=dim)
        m.add(ball(.042, 10, 7), f"{side}_ELBOW", WOOD, (s * .265, 1.08, 0))
        m.add(put(lathe(baluster(-.20, -.02, .048), 12), q=turn((0, 0, 1), s * 3)), f"{side}_ELBOW", COAT, (s * .265, 1.08, 0), shade=dim)
        m.add(put(lathe([(.058, -.015), (.062, .015), (.05, .03)], 12), (s * .275, .875, .0)), f"{side}_ELBOW", RIBBON)
        m.add(ball((.036, .052, .046), 10, 7), f"{side}_HAND", GLOVE, (s * .277, .815, .01))
        for k in range(3):
            m.add(pipe([(s * .285, .79, -.016 + k * .026), (s * .285, .752, -.012 + k * .026), (s * .262, .735, -.010 + k * .026)], [.015, .014, .011], 6, 3), f"{side}_HAND", GLOVE)
        m.add(pipe([(s * .262, .82, .046), (s * .250, .785, .062), (s * .245, .765, .050)], [.014, .013, .010], 6, 3), f"{side}_HAND", GLOVE)
        m.add(ball(.062, 10, 7), f"{side}_LEG", WOOD, (s * .10, .80, 0), shade=.7)
        m.add(put(lathe(baluster(-.33, -.02, .066), 12), (s * .10, .82, 0)), f"{side}_LEG", TROUSERS, shade=.86)
        m.add(ball(.047, 10, 7), f"{side}_KNEE", WOOD, (s * .10, .46, 0), shade=.9)
        m.add(put(lathe(baluster(-.33, -.03, .055), 12), (s * .10, .46, 0)), f"{side}_KNEE", TROUSERS, shade=.86)
        # Slippers, the quietest there are, each with a bobble.
        m.add(bend(ball((.070, .062, .145), 14, 9), lambda p: (p[0], max(p[1], -.038) + .25 * max(0, p[2] - .05), p[2])), f"{side}_FOOT", FELT, (s * .105, .060, .055))
        m.add(bend(ball((.074, .020, .148), 14, 5), lambda p: (p[0], p[1], p[2])), f"{side}_FOOT", SOLE, (s * .105, .020, .052), shade=.8)
        m.add(put(ring(.052, .020, 12, 6), (s * .10, .110, -.012)), f"{side}_FOOT", GLOVE)
        m.add(ball(.026, 8, 6), f"{side}_FOOT", GLOVE, (s * .108, .148, .150))

    # The night light in his left hand.
    L = (.275, .755, .02)
    m.add(put(ring(.045, .006, 14, 5), add(L, (0, -.02, 0)), turn((1, 0, 0), 90)), "LANTERN", IRON)
    m.add(lathe([(.012, -.055), (.055, -.09), (.062, -.10), (.058, -.108)][::-1], 12), "LANTERN", BRASS, L)
    m.add(lathe([(.030, -.225), (.050, -.21), (.056, -.165), (.050, -.115), (.040, -.105)], 14), "LANTERN", GLOW, L, shade=1.5)
    for a in range(4):
        w = math.radians(45 + 90 * a)
        m.add(pipe([add(L, (.054 * math.sin(w), -.105, .054 * math.cos(w))), add(L, (.064 * math.sin(w), -.165, .064 * math.cos(w))), add(L, (.050 * math.sin(w), -.222, .050 * math.cos(w)))], .0055, 5, 3), "LANTERN", IRON)
    m.add(lathe([(.045, -.25), (.060, -.245), (.060, -.225), (.03, -.218)], 12), "LANTERN", BRASS, L)
    # The ring of keys, as big as a plate, on his right hip.
    K = (-.225, .80, .10)
    m.add(put(ring(.095, .008, 24, 6), q=turn((0, 0, 1), 90)), "KEYS", BRASS, add(K, (0, .0, 0)))
    m.add(pipe([(-.165, .955, .05), (-.215, .945, .08), (-.225, .895, .10)], .010, 6, 3), "KEYS", IRON)
    for i in range(9):
        a = math.radians(-68 + i * 17)
        top = add(K, (0, -.095 * math.cos(a), .095 * math.sin(a)))
        n, tile = .075 + .022 * (i * 5 % 4), (BRASS, IRON, RIBBON)[i % 3]
        x0 = (i % 3 - 1) * .012
        key = put(ring(.019, .0055, 10, 5), q=turn((0, 0, 1), 90)) + pipe([(0, -.02, 0), (0, -.02 - n, 0)], .006, 6)
        key += put(box((.007, .017, .030), .002, 1), (0, -.012 - n, .016)) + put(box((.007, .010, .020), .002, 1), (0, -.042 - n + .055, .012))
        m.add(key, "KEYS2" if i % 2 else "KEYS", tile, add(top, (x0, -.012, 0)), turn((1, 0, 0), -math.degrees(a) * .35))
    move(m)
    return m


def move(m):
    X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
    ease = lambda t: (lambda t: t * t * (3 - 2 * t))(clamp(t))
    bump = lambda t, a, b: math.sin(math.pi * clamp((t - a) / (b - a)))
    hold = lambda t, a, b, c, d: ease((t - a) / (b - a)) * (1 - ease((t - c) / (d - c)))
    wave = lambda t, n=1, shift=0.0: math.sin((t * n + shift) * TAU)

    def pose(down=0.0, ahead=0.0, sway=0.0, hips=(0, 0, 0), spine=(0, 0, 0), head=(0, 0, 0), lids=0.0, la=(0, 0, 0), le=0.0, ra=(0, 0, 0), re=0.0, ll=(0, 0, 0), rl=(0, 0, 0), keys=0.0, lamp=None, lh=0.0, rh=0.0):
        """Angles are (forward, out, across the body) in degrees; a leg is (thigh forward, knee, foot up)."""
        def go(a): return both(turn(Y, a[2]), both(turn(Z, a[1]), turn(X, a[0])))
        out = {"HIPS": ((sway, -down, ahead), go(hips)), "SPINE": (None, go(spine)), "HEAD": (None, go(head)), "LIDS": ((0, -.022 * lids, .004 * lids), turn(X, 10 * lids)),
               "KEYS": (None, turn(X, keys)), "KEYS2": (None, turn(X, keys * .6))}
        for s, side, a, e, leg, h in ((1, "L", la, le, ll, lh), (-1, "R", ra, re, rl, rh)):
            out[f"{side}_ARM"] = (None, both(turn(Y, -s * a[2]), both(turn(Z, s * a[1]), turn(X, -a[0]))))
            out[f"{side}_ELBOW"] = (None, turn(X, -e))
            out[f"{side}_HAND"] = (None, turn(X, -h))
            out[f"{side}_LEG"] = (None, turn(X, -leg[0]))
            out[f"{side}_KNEE"] = (None, turn(X, leg[1]))
            out[f"{side}_FOOT"] = (None, turn(X, -leg[2]))
        out["LANTERN"] = (None, turn(X, (la[0] + le + lh - spine[0] - hips[0]) if lamp is None else lamp))     # It hangs straight down.
        return out
    LIGHT = dict(la=(18, 10, 0), le=52)              # How he carries the light.

    breath = lambda t, n=2: dict(spine=(2 + .8 * wave(t, n), 0, 0), down=.004 + .004 * wave(t, n, .1))
    m.clip("stand", 4.0, lambda t: pose(**breath(t), head=(9 + 1.5 * wave(t, 2, -.1), 3 * wave(t, 1), 5 * wave(t, 1, .2)), lids=.35 + 1.0 * bump(t, .46, .52) + .3 * bump(t, .8, .95), la=(18, 10, 0), le=52 + 2 * wave(t, 2), ra=(3, 7, 0), re=12, keys=3 * wave(t, 2)))

    def step(t, thigh, knee, lift, lean, arm=14, bob=.02):
        """Heel, toe. A wooden walk on soft feet."""
        def leg(t):
            return (thigh * wave(t, 1, .25) + 6, 6 + knee * max(0, wave(t, 1, .02)) ** 1.3, 0)
        a, b = leg(t), leg(t + .5)
        foot = lambda l: (l[0], l[1], l[1] - l[0] * .8 + lift * 0)
        return dict(down=.018 + bob * abs(wave(t, 1, .25)), hips=(0, 2.5 * wave(t), 4 * wave(t, 1, .25)), spine=(lean, -2.5 * wave(t), -7 * wave(t, 1, .25)), head=(8 - lean * .5, 1.5 * wave(t), 3 * wave(t, 1, .25)),
                    ll=foot(a), rl=foot(b), la=(18 + 3 * wave(t), 11, 0), le=54, ra=(arm * wave(t, 1, .25), 8, 0), re=16 + 6 * wave(t, 1, .25), keys=12 * wave(t, 2, .1), lids=.35)
    m.clip("walk", 1.05, lambda t: pose(**step(t, 23, 46, 0, 5)))
    m.clip("run", .62, lambda t: pose(**step(t, 38, 78, 0, 15, 34, .035)))
    m.clip("backpedal", 1.05, lambda t: pose(**step(1 - t, 17, 38, 0, -2)))
    def shuffle(s):
        def f(t):
            p = step(t, 5, 34, 0, 3)
            p["head"] = (8, 0, s * 12)
            return pose(**p)
        return f
    m.clip("turn_left", .9, shuffle(1))
    m.clip("turn_right", .9, shuffle(-1))
    m.clip("jump", .5, lambda t: pose(down=.10 * bump(t, 0, .4), spine=(12 * bump(t, 0, .5), 0, 0), ll=(40 * ease(t * 2), 60 * ease(t * 2), 0), rl=(12 * ease(t * 2), 34 * ease(t * 2), 0), la=(40 * ease(t * 2), 30, 0), le=50, ra=(30 * ease(t * 2), 40 * ease(t * 2), 0), re=30, keys=-40 * ease(t * 2)))
    m.clip("fall", .6, lambda t: pose(spine=(6, 0, 0), ll=(34 + 4 * wave(t), 52, 0), rl=(10 - 4 * wave(t), 34, 0), la=(40, 34 + 4 * wave(t), 0), le=46, ra=(30, 50 + 5 * wave(t), 0), re=26, keys=-42 + 6 * wave(t), lids=-.3))
    m.clip("land", .45, lambda t: pose(down=.13 * bump(t, 0, .9), spine=(16 * bump(t, 0, .9), 0, 0), head=(8, 0, 0), ll=(42 * bump(t, 0, .9), 80 * bump(t, 0, .9), 38 * bump(t, 0, .9)), rl=(42 * bump(t, 0, .9), 80 * bump(t, 0, .9), 38 * bump(t, 0, .9)), la=(18, 12, 0), le=52, ra=(10, 14, 0), re=16, keys=20 * wave(t, 1.5) * (1 - t)))
    m.clip("swim", 1.4, lambda t: pose(hips=(48, 0, 0), spine=(4, 0, 0), head=(-34, 0, 0), la=(140, 8, 0), le=10, ra=(100 + 70 * wave(t), 18, 0), re=24, ll=(12 * wave(t, 2), 16, -30), rl=(-12 * wave(t, 2), 16, -30), keys=-40))
    m.clip("swim_stand", 1.8, lambda t: pose(down=.02 * wave(t), spine=(4, 0, 0), head=(-4, 0, 0), la=(150, 10, 0), le=6, ra=(30, 50 + 16 * wave(t, 2), 0), re=20, ll=(16 * wave(t, 2), 26, -20), rl=(-16 * wave(t, 2), 26, -20), keys=10 * wave(t)))

    def hush(t):
        """A finger to his lips. Listen. Nothing. Good."""
        k = hold(t, .06, .2, .72, .9)
        return pose(**breath(t), head=(9 - 3 * k, 0, 26 * hold(t, .32, .42, .56, .66) - 20 * hold(t, .52, .6, .7, .8)), lids=.35 - .5 * k, la=(18, 10, 0), le=52, ra=(3 + 50 * k, 7 - 14 * k, 30 * k), re=12 + 112 * k, keys=3 * wave(t, 2))
    m.clip("hush", 3.6, hush)
    def count(t):
        """He lifts the ring and counts, and one is missing."""
        k = hold(t, .05, .18, .80, .95)
        return pose(**breath(t), head=(9 + 14 * k, 0, -24 * k + 5 * k * wave(t, 4)), lids=.35 + .3 * k, la=(18 + 14 * k, 10, 0), le=52 + 16 * k, ra=(3 + 22 * k, 10, -10 * k), re=12 + 40 * k + 4 * k * wave(t, 6), rh=20 * k * wave(t, 6), keys=-34 * k + 7 * k * wave(t, 6))
    m.clip("count", 4.2, count)
    m.clip("bow", 2.0, lambda t: (lambda k: pose(down=.01 * k, spine=(2 + 44 * k, 0, 0), head=(9 + 10 * k, 0, 0), lids=.35 + .75 * k, la=(18 + 20 * k, 16, 0), le=52, ra=(3 + 34 * k, 6 - 10 * k, 34 * k), re=12 + 84 * k, keys=-20 * k))(hold(t, .05, .34, .58, .92)))
    m.clip("yawn", 3.0, lambda t: (lambda k: pose(**breath(t), head=(9 - 26 * k, 0, 0), lids=.35 + .8 * k, la=(18, 10, 0), le=52, ra=(3 + 66 * k, 6, 24 * k), re=12 + 104 * k, keys=2 * wave(t, 2)))(hold(t, .1, .35, .6, .85)))
    m.clip("sad", 3.4, lambda t: (lambda k: pose(down=.012 * k, spine=(2 + 13 * k + 2 * k * wave(t, 3), 0, 0), head=(9 + 22 * k, 5 * k * wave(t, 1), 0), lids=.35 + .55 * k, la=(18 - 8 * k, 8, 0), le=52 - 20 * k, ra=(3 + 4 * k, 5, 0), re=12, keys=3 * wave(t, 2)))(hold(t, .05, .3, .75, .95)))
    m.clip("talk", 3.0, lambda t: pose(**breath(t), head=(7 + 3 * wave(t, 4), 2.5 * wave(t, 2), 6 * wave(t, 1)), lids=.3 + .7 * bump(t, .3, .36), la=(18, 10, 0), le=52, ra=(20 + 9 * wave(t, 2), 9 + 6 * wave(t, 2, .2), 8), re=58 + 16 * wave(t, 2, .15), rh=12 * wave(t, 3), keys=4 * wave(t, 3)))
    m.clip("salute", 1.8, lambda t: (lambda k: pose(spine=(2 - 4 * k, 0, 0), head=(9 - 9 * k, 0, 0), lids=.35 - .2 * k, la=(18, 10, 0), le=52, ra=(3 + 62 * k, 7 + 28 * k, 34 * k), re=12 + 112 * k, keys=6 * wave(t, 2) * (1 - k)))(hold(t, .08, .25, .65, .88)))
    m.clip("dance", 2.0, lambda t: pose(down=.03 * abs(wave(t, 2)), sway=.035 * wave(t), hips=(0, 5 * wave(t), 8 * wave(t)), spine=(3, -7 * wave(t), 0), head=(6, 8 * wave(t), 0), lids=.7, la=(24, 14, 0), le=60 + 10 * wave(t, 2), ra=(36 + 14 * wave(t), 26, 0), re=70, ll=(9 * max(0, wave(t)), 28 * max(0, wave(t)), 0), rl=(9 * max(0, -wave(t)), 28 * max(0, -wave(t)), 0), keys=18 * wave(t, 2)))

    READY = dict(ll=(14, 20, 6), rl=(-8, 16, 24))
    m.clip("com_stand", 1.6, lambda t: pose(down=.030 + .010 * wave(t, 2), spine=(9 + 1.5 * wave(t, 2), 0, -14), head=(2, 0, 14), lids=.15, la=(56 + 3 * wave(t, 2), 12, 0), le=44, ra=(-14, 26 + 2 * wave(t, 2), 0), re=58, keys=6 * wave(t, 2), **READY))
    def swing(t):
        """The ring of keys comes round. He is sorry about it."""
        back, hit = bump(t, 0, .52), hold(t, .34, .48, .62, .95)
        return pose(down=.030 + .03 * hit, ahead=.10 * hit, spine=(9 + 12 * hit - 8 * back, 0, -14 - 34 * back * (1 - hit) + 46 * hit), head=(4, 0, 14 + 20 * back * (1 - hit) - 34 * hit), lids=.15 + .9 * hit,
                    la=(56 - 20 * hit, 12 + 20 * hit, 0), le=44, ra=(-14 - 40 * back * (1 - hit) + 88 * hit, 26 + 40 * back - 12 * hit, 0), re=58 - 40 * hit, keys=-80 * hit + 30 * back, ll=(14 + 14 * hit, 20 + 10 * hit, 0), rl=(-8 - 12 * hit, 16, 26 + 10 * hit))
    m.clip("swing", 1.1, swing)
    def shine(t):
        """The night light, held up very close: most things go to bed."""
        k = hold(t, .16, .40, .66, .94)
        return pose(down=.03, ahead=.05 * k, spine=(9 - 4 * k, 0, -14 + 34 * k), head=(4 - 6 * k, 0, 14 - 30 * k), lids=.15 - .5 * k, la=(56 + 46 * k + 2 * k * wave(t, 7), 12 - 10 * k, 0), le=44 - 38 * k, ra=(-14, 26, 0), re=58, keys=8 * wave(t, 2), **READY)
    m.clip("shine", 1.3, shine)
    m.clip("recoil_01", .6, lambda t: (lambda k: pose(down=.03 + .02 * k, ahead=-.08 * k, spine=(9 - 30 * k, 0, -14 + 10 * k), head=(2 - 22 * k, 0, 14), lids=.15 + 1.0 * k, la=(56 + 20 * k, 12 + 18 * k, 0), le=44, ra=(-14, 26 + 30 * k, 0), re=58, keys=40 * k * wave(t, 2), ll=(14 + 8 * k, 20, 6), rl=(-8 - 10 * k, 16 + 10 * k, 24)))(bump(t, 0, 1)))
    m.clip("recoil_02", .6, lambda t: (lambda k: pose(down=.03 + .02 * k, sway=.05 * k, spine=(9 + 8 * k, -20 * k, -14 + 30 * k), head=(2, -18 * k, 14 + 24 * k), lids=.15 + 1.0 * k, la=(56, 12 + 24 * k, 0), le=44, ra=(-14, 26 + 18 * k, 0), re=58, keys=-34 * k * wave(t, 2), **READY))(bump(t, 0, 1)))
    m.clip("stunned", 2.0, lambda t: pose(down=.05, sway=.03 * wave(t), hips=(3 * wave(t, 1, .25), 4 * wave(t), 0), spine=(12, 6 * wave(t, 1, .1), 0), head=(20 + 8 * wave(t, 1, .2), 14 * wave(t, 1, .05), 0), lids=1.0, la=(20, 12, 0), le=20, ra=(8, 10, 0), re=14, ll=(18, 34, 14), rl=(16, 34, 16), keys=10 * wave(t)))

    def sit(k, nod=0.0, jolt=0.0):
        """He sits down where he is, light beside him, and is off."""
        return pose(down=.60 * k - jolt, ahead=-.12 * k, hips=(-6 * k, 0, 0), spine=(2 + 22 * k + nod, 0, 0), head=(9 + 26 * k + nod * 1.5, 7 * k, 0), lids=.35 + .85 * k, la=(18 - 4 * k, 10 + 14 * k, 0), le=52 - 28 * k, ra=(3 + 14 * k, 7 + 14 * k, 0), re=12 + 20 * k,
                    ll=(84 * k, 12 * k, 14 * k), rl=(84 * k, 6 * k, 14 * k), keys=60 * k)
    m.clip("death", 2.4, lambda t: sit(ease(t * 1.9) if t < .53 else 1, 8 * bump(t, .55, .75), .10 * bump(t, .0, .25) + .035 * bump(t, .52, .64)))
    m.clip("asleep", 3.0, lambda t: sit(1, 2.0 * wave(t)))
    m.clip("knock_down", .8, lambda t: sit(ease(t * 2), 6 * bump(t, .4, .9), .12 * bump(t, 0, .4) + .04 * bump(t, .5, .7)))
    m.clip("get_up", 1.2, lambda t: sit(1 - ease(t * 1.3 - .2), -10 * bump(t, .1, .6)))
    m.clip("spawn", 1.4, lambda t: sit(1 - ease(t * 1.5 - .3), 10 * bump(t, .0, .4)))


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    hush, skin = make(), atlas(TILES, 1024, 4)
    hush.write(out / "hush.gltf")
    png(out / "plus_creatures_attic_hush.png", skin)
    look = dict(at=(0, .95, 0), wide=2.2, back=(150, 190, 215))
    for name, more in (("front", dict(eye=(.8, 1.3, 3))), ("back", dict(eye=(-2, 1.4, -2))), ("head", dict(eye=(.5, 1.75, 2), at=(0, 1.55, 0), wide=.8, clip="stand")), ("walk", dict(eye=(3, 1.2, .8), clip="walk", time=.25)), ("swing", dict(eye=(-1, 1.3, 3), clip="swing", time=.55)), ("shine", dict(eye=(2, 1.3, 2.4), clip="shine", time=.5)), ("hush", dict(eye=(.4, 1.3, 3), clip="hush", time=.4)), ("bow", dict(eye=(3, 1.2, 1.4), clip="bow", time=.45)), ("sleep", dict(eye=(2.4, 1.2, 2.2), clip="asleep"))):
        if name in sys.argv[2:]:
            png(out / f"look_{name}.png", hush.picture(skin, 380, **(look | more)))
