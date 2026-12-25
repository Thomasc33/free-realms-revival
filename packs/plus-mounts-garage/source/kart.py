"""Nana Gasket's kart: far too small, with an engine that is far too big. python kart.py OUT

It has a face because Nana says a kart must see where it goes: round spectacles for lamps and a wide
grin. The seat is her good armchair, with the doily. The engine boils tea."""
import math, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from shapes import *
import noises

RED, CREAM, BRASS, IRON, STEEL, TREAD, HUB, FLOWERS, DOILY, CHECK, DIAL, FINS, COPPER, LAMP, BLACK, YARN, WOOD, GRIN, BELT, PATCH, TEAL, HOT = range(22)


# ---- Its picture.

def tone(color, soft=.10, grain=.05, seed=0):
    """Paint: lighter at the top, a little uneven."""
    def f(u, v):
        k = 1 - soft + 2 * soft * v + grain * (noise(u * 9, v * 9, seed) - .5) * 2
        return tuple(c * k for c in color)
    return f


def over(base, color, where):
    def f(u, v):
        k = clamp(where(u, v))
        return mix(base(u, v), color, k)
    return f


soft = lambda d, r, e=.03: clamp((r - d) / e + .5)
red, cream = (.86, .16, .13), (.98, .91, .74)


def tread(u, v):
    x = abs((u * 2 % 1) - .5) * 2
    groove = ((v * 6 + x * .8) % 1) < .24
    return mul((.17, .17, .20) if groove else (.30, .30, .34), .9 + .2 * noise(u * 20, v * 20))


def hub(u, v):
    d, w = math.hypot(u - .5, v - .5) * 2, math.atan2(v - .5, u - .5)
    if d > .86:
        return mul((.95, .78, .35), .8 + .3 * v)
    petal = .52 + .22 * abs(math.cos(w * 2.5))
    if d < .2:
        return mul((.98, .80, .32), 1.1 - d)
    return mul(cream, 1 - .25 * d) if d < petal else mul(red, .8 + .2 * v)


def flowers(u, v):
    c = mul((.36, .62, .60), .92 + .14 * v + .06 * noise(u * 30, v * 30))
    for x, y, r, col in ((.22, .24, .13, (.98, .62, .66)), (.70, .18, .10, (.99, .86, .45)), (.50, .55, .14, (.98, .93, .86)), (.15, .72, .10, (.99, .86, .45)), (.82, .66, .13, (.98, .62, .66)), (.46, .90, .09, (.98, .62, .66)), (.92, .40, .06, (.98, .93, .86))):
        d, w = math.hypot(u - x, v - y), math.atan2(v - y, u - x)
        c = mix(c, (.20, .46, .38), soft(math.hypot(u - x - r * .9, v - y + r * .8), r * .45))
        c = mix(c, col, soft(d, r * (.75 + .25 * math.cos(5 * w))))
        c = mix(c, (.93, .66, .22), soft(d, r * .28))
    return c


def doily(u, v):
    d, w = math.hypot(u - .5, v - .5) * 2, math.atan2(v - .5, u - .5)
    if d > .90 + .08 * math.cos(w * 12):
        return (*cream, 0)
    hole = (abs(d - .72) < .07 and math.cos(w * 18) > .1) or (abs(d - .46) < .07 and math.cos(w * 12) > .2) or (abs(d - .22) < .05 and math.cos(w * 6) > .2)
    return (.62, .52, .44, 1) if hole else (*mul((1, .97, .90), .94 + .06 * math.cos(d * 40)), 1)


def dial(u, v):
    d, w = math.hypot(u - .5, v - .5) * 2, math.degrees(math.atan2(v - .5, u - .5))
    if d > .92:
        return (.80, .60, .24)
    c = (.99, .96, .86)
    if .62 < d < .80:
        if -40 < w < 60: c = (.90, .25, .18)
        elif 60 <= w < 130: c = (.96, .74, .25)
        elif w >= 130 or w < -140: c = (.45, .72, .42)
    x, y = u - .5, v - .5   # The needle stands at far too much.
    along, off = x * .94 + y * .34, abs(-x * .34 + y * .94)
    if (0 < along < .36 and off < .035 - along * .05) or d < .16:
        c = (.18, .16, .18)
    return c


def lamp(u, v):
    d = math.hypot(u - .5, v - .5) * 2
    c = mix((1, .98, .82), (.98, .80, .42), clamp(d * 1.05) ** 2)
    c = mix(c, (.20, .16, .18), soft(math.hypot(u - .54, v - .47), .15, .02))     # It looks at you.
    return mix(c, (1, 1, 1), soft(math.hypot(u - .59, v - .55), .055, .02))


def yarn(u, v):
    k = math.sin((u * 1.0 + v * .55) * TAU * 7) * .5 + .5
    return mul(mix((.80, .30, .52), (.99, .60, .74), k), .92 + .12 * noise(u * 40, v * 40))


def grin(u, v):
    x = (u - .5) * 2
    low, high = .12 + .34 * x * x, .62 + .22 * x * x
    if not low < v < high:
        return tone(red)(u, v)
    if min(v - low, high - v) < .05:
        return mul((.95, .78, .35), .85 + .3 * v)
    return (.16, .12, .14) if (u * 9 % 1) < .22 or abs(v - (low + high) / 2) < .025 else mul((.97, .95, .88), .8 + .3 * (v - low) / (high - low))


def patch(u, v):
    x, y = u - .5, v - .5
    c = tone((.97, .77, .30))(u, v)
    d, w = math.hypot(x, y), math.atan2(y, x)
    if d < .30 + .05 * (math.cos(w * 9) > 0):     # A cog with a heart.
        c = (.24, .42, .46)
    a, b = x / .20, (y + .02) / .20
    if (a * a + b * b - .55) ** 3 - a * a * b ** 3 < 0:
        c = (.96, .45, .47)
    if max(abs(x), abs(y)) > .43 and int((u + v) * 14) % 2:
        c = (.99, .93, .78)
    return c


TILES = {
    RED: tone(red), CREAM: tone(cream, .06), BRASS: tone((.93, .70, .28), .22), IRON: tone((.27, .29, .36), .16, .08), STEEL: tone((.70, .74, .80), .20),
    TREAD: tread, HUB: hub, FLOWERS: flowers, DOILY: doily,
    CHECK: lambda u, v: (.99, .95, .86) if (int(u * 8) + int(v * 2)) % 2 else (.16, .15, .19),
    DIAL: dial, FINS: lambda u, v: mul((.80, .82, .86), .55 + .5 * abs(math.sin(v * math.pi * 6)) ** .5),
    COPPER: tone((.86, .46, .27), .22), LAMP: lamp, BLACK: tone((.15, .14, .17)), YARN: yarn,
    WOOD: lambda u, v: mul((.66, .42, .22), .82 + .3 * noise(u * 3, v * 26) + .08 * v), GRIN: grin,
    BELT: lambda u, v: mul((.22, .19, .18), 1.5 if (u * 12 % 1) < .16 else 1), PATCH: patch, TEAL: tone((.18, .56, .58)),
    HOT: lambda u, v: mix((.86, .46, .27), (1.0, .72, .30), clamp(v * 1.6 - .7)),
}

# ---- Its shape. All measures in metres.

SEAT = (0, .80, -.12)          # The rider's hips.
WHEEL = (0, .72, .50)          # The steering wheel, where the client's drivers hold it.
BIG, SMALL = .235, .175
WHEELS = {"WHEEL_BL": (.47, BIG, -.42), "WHEEL_BR": (-.47, BIG, -.42), "WHEEL_FL": (.40, SMALL, .66), "WHEEL_FR": (-.40, SMALL, .66)}
LIDS = [(.27, 1.72, -.72), (-.27, 1.60, -.72), (.27, 1.52, -.98), (-.27, 1.80, -.98)]
FAN = (0, 1.00, -1.23)
TILT = turn((1, 0, 0), -28)


def make():
    m = Model()
    m.joint("ROOT")
    m.joint("BODY", "ROOT", (0, .30, 0))
    m.joint("SEAT0", "BODY", SEAT)
    m.joint("STEER", "BODY", WHEEL)
    m.joint("ENGINE", "BODY", (0, .55, -.80))
    m.joint("FAN", "ENGINE", FAN)
    m.joint("KETTLE", "ENGINE", (0, 1.40, -.85))
    for i, at in enumerate(LIDS):
        m.joint(f"LID{i}", "ENGINE", at)
    for name, at in WHEELS.items():
        if name.startswith("WHEEL_F"):
            m.joint("AXLE_" + name[-2:], "ROOT", at)
            m.joint(name, "AXLE_" + name[-2:], at)
        else:
            m.joint(name, "ROOT", at)
    m.joint("WHIP1", "BODY", (.30, .62, -.28))
    m.joint("WHIP2", "WHIP1", (.30, 1.05, -.34))
    m.joint("WHIP3", "WHIP2", (.30, 1.45, -.46))

    low = lambda p: .72 + .28 * clamp((p[1] - .12) / .45)     # Darker near the ground.
    B, E = "BODY", "ENGINE"

    # The tub: a bath with a snout.
    def tub(p):
        x, y, z = p
        front = clamp((z - .1) / .75)
        return (x * (1 - .34 * front ** 1.6) * (1 + .10 * y / .2), y * (1 - .10 * front) + .05 * front ** 2, z)
    m.add(bend(box((.72, .30, 1.36), .13, 4), tub), B, RED, (0, .36, .12), shade=low)
    m.add(bend(box((.76, .055, 1.40), .027, 2), tub), B, CREAM, (0, .515, .12), shade=low)
    m.add(box((.50, .04, .56), .015, 1), B, WOOD, (0, .225, .34), shade=.7)
    # A bonnet, and the face on it.
    m.add(bend(ball((.27, .17, .30), 18, 9), lambda p: (p[0], max(p[1], -.02), p[2])), B, RED, (0, .52, .56), shade=low)
    m.add(put(plate([(-.21, -.10), (.21, -.10), (.235, 0), (.21, .11), (-.21, .11), (-.235, 0)], .05), q=turn((1, 0, 0), -6)), B, GRIN, (0, .39, .815), shade=1.08)
    for s in (1, -1):
        eye = (s * .135, .605, .80)
        m.add(lathe([(.102, -.05), (.112, 0), (.102, .03)], 18), B, BRASS, eye, turn((1, 0, 0), 90))
        m.add(disc(.10, .035), B, LAMP, eye, shade=1.15)
        m.add(put(ring(.108, .014, 18, 6), q=turn((1, 0, 0), 90)), B, BRASS, add(eye, (0, 0, .025)))
        m.add(pipe([(s * .24, .61, .81), (s * .30, .63, .70), (s * .31, .60, .48)], .012, 6), B, BRASS)     # The arms of the spectacles.
        m.add(put(box((.12, .035, .03), .012, 1), q=turn((0, 0, 1), s * -16)), B, IRON, (s * .14, .755, .80))          # Eyebrows.
        # Mudguards, axles, and a running board.
        m.add(bend(box((.17, .03, .42), .014, 2), lambda p: (p[0], p[1] - 1.5 * p[2] ** 2, p[2])), B, RED, (s * .47, .53, -.42), shade=.95)
        m.add(put(lathe([(.035, -.12), (.035, .12)], 10), q=turn((0, 0, 1), 90)), B, IRON, (s * .34, BIG, -.42), shade=.6)
        m.add(put(lathe([(.028, -.10), (.028, .10)], 10), q=turn((0, 0, 1), 90)), B, IRON, (s * .27, SMALL + .03, .66), shade=.6)
        m.add(box((.10, .025, .46), .01, 1), B, CHECK, (s * .40, .24, .14), shade=.95)
    m.add(pipe([(-.03, .60, .84), (0, .625, .85), (.03, .60, .84)], .012, 6), B, BRASS)
    m.add(put(box((.62, .06, .06), .028, 2)), B, BRASS, (0, .235, .86))

    # Nana's armchair.
    m.add(box((.46, .14, .42), .06, 3), B, FLOWERS, (0, .60, -.13))
    m.add(bend(box((.48, .56, .13), .06, 3), lambda p: (p[0] * (1 + .14 * p[1] / .28), p[1], p[2] - .12 * p[1])), B, FLOWERS, (0, .86, -.37))
    m.add(grid(lambda u, v: ((u - .5) * .40, (v - .5) * .30, .075 + .055 * -(v - .5)), 4, 4), B, DOILY, (0, .985, -.375), material="lace")
    for s in (1, -1):
        m.add(put(lathe([(0, -.20), (.045, -.20), (.062, -.18), (.062, .18), (.045, .20), (0, .20)], 12), q=turn((1, 0, 0), 90)), B, FLOWERS, (s * .27, .735, -.15))
        m.add(box((.07, .16, .36), .025, 2), B, FLOWERS, (s * .27, .64, -.15), shade=.9)
        m.add(ball(.026, 8, 6), B, BRASS, (s * .27, .735, .055))

    # Steering: a teacup saucer of a wheel, on a bent stalk.
    m.add(pipe([(0, .50, .66), (0, .60, .60), WHEEL], .022, 8), B, IRON)
    m.add(put(ring(.135, .019, 20, 7, (8, 1)), q=turn((1, 0, 0), 62)), "STEER", WOOD, WHEEL)
    m.add(put(lathe([(.045, -.012), (.04, .016), (0, .024)], 12), q=turn((1, 0, 0), -118 + 90)), "STEER", BRASS, WHEEL)
    for a in (90, 210, 330):
        d = rotate(turn((1, 0, 0), 62), (.13 * math.cos(math.radians(a)), 0, -.13 * math.sin(math.radians(a))))
        m.add(pipe([WHEEL, add(WHEEL, d)], .010, 6, ends=False), "STEER", BRASS)
    m.add(put(lathe([(.07, -.03), (.07, .02), (0, .02)], 16), q=turn((1, 0, 0), 60)), B, BRASS, (.20, .60, .42))
    m.add(put(disc(.06), q=turn((1, 0, 0), -30)), B, DIAL, (.20, .624, .435))

    # The engine: as tall as a rider and wider than the kart.
    m.add(box((.66, .46, .56), .05, 2), E, IRON, (0, .66, -.86), shade=low)
    m.add(box((.72, .07, .62), .03, 2), E, BRASS, (0, .90, -.86))
    m.add(box((.50, .10, .46), .03, 2), E, TEAL, (0, .97, -.86))
    m.add(put(box((.22, .22, .02), .008, 1), q=turn((0, 1, 0), 90)), E, PATCH, (.335, .67, -.86))
    m.add(put(box((.22, .22, .02), .008, 1), q=turn((0, 1, 0), -90)), E, PATCH, (-.335, .67, -.86))
    for s in (1, -1):                                         # Four pots in a V, with fins.
        for z in (-.72, -.98):
            fins = [(.115, 0)]
            for k in range(5):
                y = .03 + k * .055
                fins += [(.085, y), (.12, y + .012), (.12, y + .030), (.085, y + .042)]
            m.add(put(lathe(fins + [(.09, .32), (.105, .34), (.07, .37), (0, .375)], 14, sharp=True), q=turn((0, 0, 1), s * -24)), E, FINS, (s * .15, .98, z), shade=1.02)
            m.add(put(ball((.035, .05, .035), 8, 6), q=turn((0, 0, 1), s * -24)), E, RED, (s * .305, 1.36, z))
    # Every pipe has its own opinion about up.
    for i, (x, y, z) in enumerate(LIDS):
        s = 1 if x > 0 else -1
        z0 = -.72 if i < 2 else -.98
        m.add(pipe([(s * .24, 1.10, z0), (s * .44, 1.12, z0), (s * .47, 1.28, z), (x + s * .02, y - .16, z), (x, y, z)], [.045, .048, .050, .052, .066], 10, 5), E, HOT, shade=1.02)
        m.add(put(ring(.066, .013, 14, 6), (x, y, z)), E, BRASS)
        m.add(lathe([(.075, .0), (.066, .018), (.03, .034), (.012, .04), (.02, .058), (0, .07)], 12), f"LID{i}", COPPER, add((x, y, z), (0, .012, 0)))
    # The kettle that cools it, or the other way round.
    k = (0, 1.05, -.85)
    m.add(lathe([(.10, .0), (.155, .03), (.18, .11), (.165, .20), (.10, .27), (.085, .285)], 18), "KETTLE", COPPER, k)
    m.add(lathe([(.095, .28), (.085, .30), (.04, .33), (.016, .335), (.028, .36), (.02, .38), (0, .385)], 14), "KETTLE", BRASS, k)
    m.add(pipe([add(k, p) for p in ((0, .10, .15), (0, .13, .25), (0, .24, .29), (0, .28, .35))], [.045, .036, .026, .022], 9), "KETTLE", COPPER)
    m.add(pipe([add(k, p) for p in ((0, .24, .10), (0, .40, .10), (0, .45, 0), (0, .40, -.10), (0, .24, -.10))], .016, 7, 5), "KETTLE", BLACK)
    # A fan at the back, and its belt.
    m.add(put(lathe([(0, -.05), (.06, -.05), (.07, 0), (.05, .04), (0, .06)], 12), q=turn((1, 0, 0), -90)), "FAN", BRASS, FAN)
    for a in range(5):
        blade = bend(box((.10, .24, .016), .007, 1), lambda p: (p[0] * (1 + 1.2 * (p[1] + .12)), p[1], p[2] + p[0] * .5))
        q = turn((0, 0, 1), a * 72)
        m.add(put(blade, rotate(q, (0, .17, 0)), q), "FAN", TEAL if a else YARN, FAN)
    m.add(put(ring(.315, .016, 24, 6, (6, 1)), q=turn((1, 0, 0), 90)), E, BRASS, FAN)
    for a in range(4):
        q = turn((0, 0, 1), a * 90 + 45)
        m.add(pipe([add(FAN, rotate(q, (0, .08, .06))), add(FAN, rotate(q, (0, .315, 0)))], .009, 5, ends=False), E, BRASS)
    m.add(put(lathe([(.09, -.03), (.09, .03), (0, .03)], 16), q=turn((1, 0, 0), -90)), E, STEEL, (0, .62, -1.16))
    for s in (1, -1):
        m.add(box((.012, .34, .045), 0, 1), E, BELT, (s * .085, .80, -1.17))
    # Knitting for the road, on a hook.
    m.add(ball(.115, 14, 9, 2), E, YARN, (-.43, .56, -.86))
    m.add(ball(.08, 12, 8, 2), E, TEAL, (-.44, .73, -.80))
    for a in (25, -20):
        m.add(put(lathe([(.007, -.17), (.007, .15), (.017, .155), (.017, .175), (0, .18)], 6), q=both(turn((1, 0, 0), a), turn((0, 0, 1), 15))), E, STEEL, (-.45, .66, -.86))

    # Wheels.
    for name, at in WHEELS.items():
        r, w = (BIG, .085) if name[-2] == "B" else (SMALL, .065)
        s = 1 if at[0] > 0 else -1
        side = [(r * .62, -w), (r * .90, -w), (r, -w * .55), (r, w * .55), (r * .90, w), (r * .62, w)]
        m.add(put(lathe(side, 22, 11), q=turn((0, 0, 1), -90)), name, TREAD, at, shade=.95)
        for t in (1, -1):
            m.add(put(disc(r * .68, .03, 20), q=turn((0, 1, 0), t * 90)), name, HUB, add(at, (t * w * .93, 0, 0)), shade=1.05 if t == s else .6)

    # A whip with a pompom.
    joints = (("WHIP1", .62), ("WHIP2", 1.05), ("WHIP3", 1.45))
    def hold(p):
        for (a, ya), (b, yb) in zip(joints, joints[1:]):
            if p[1] < yb:
                k = clamp((p[1] - ya) / (yb - ya)); k = k * k * (3 - 2 * k)
                return {n: w for n, w in ((a, 1 - k), (b, k)) if w > 0}
        return {"WHIP3": 1.0}
    m.add(pipe([(.30, .58, -.28), (.30, .85, -.30), (.30, 1.05, -.34), (.30, 1.28, -.40), (.30, 1.50, -.48), (.30, 1.66, -.56)], [.010, .009, .008, .007, .006, .005], 6, 3), hold, STEEL)
    m.add(ball(.062, 12, 8, 2), "WHIP3", YARN, (.30, 1.70, -.58))
    move(m)
    return m


# ---- Its movement.

def move(m):
    X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
    wave = lambda t, n, shift=0.0: math.sin((t * n + shift) * TAU)

    def alive(t, beats, shake, lean=0.0, nose=0.0, hop=0.0):
        """What the engine does to everything. `beats` a loop, all whole, so that the loop closes."""
        pose = {
            "BODY": ((0, hop + shake * (.010 * wave(t, beats) + .005 * wave(t, beats * 2, .2)), 0), both(turn(Z, lean + shake * .8 * wave(t, beats, .1)), turn(X, nose + shake * .5 * wave(t, beats, .4)))),
            "ENGINE": ((shake * .009 * wave(t, beats * 2), shake * .012 * abs(wave(t, beats)), 0), both(turn(Z, shake * 2.2 * wave(t, beats, .3)), turn(X, shake * 1.2 * wave(t, beats, .6)))),
            "KETTLE": ((0, shake * .012 * abs(wave(t, beats, .2)), 0), both(turn(Z, shake * 3 * wave(t, beats, .5)), turn(X, shake * 2 * wave(t, beats, .8)))),
            "WHIP1": (None, turn(Z, 3 * shake * wave(t, beats, .1) - lean)),
            "WHIP2": (None, turn(Z, 6 * shake * wave(t, beats, .0) - lean)),
            "WHIP3": (None, turn(Z, 9 * shake * wave(t, beats, -.1) - lean)),
        }
        for i in range(4):
            up = max(0, wave(t, beats, i / 4))
            pose[f"LID{i}"] = ((0, .055 * shake ** .5 * up, 0), turn(X, -34 * min(shake, 1.2) * up))
        return pose

    def roll(pose, t, turns, steer=0.0):
        for name in WHEELS:
            k = turns if name[-2] == "B" else round(turns * BIG / SMALL)
            pose[name] = (None, turn(X, 360 * k * t))
        for side in ("FL", "FR"):
            pose["AXLE_" + side] = (None, turn(Y, steer))
        pose["STEER"] = (None, turn(rotate(turn(X, 62), Y), steer * 1.8))
        return pose

    def fan(pose, t, turns):
        pose["FAN"] = (None, turn(Z, 360 * turns * t))
        return pose

    def drive(turns, beats, shake, fans, steer=0, lean=0, nose=0):
        return lambda t: fan(roll(alive(t, beats, shake, lean, nose), t, turns, steer), t, fans)

    m.clip("stand", 2.0, drive(0, 6, .7, 3))
    m.clip("walk", 1.0, drive(3, 5, .9, 3))
    m.clip("run", .6, drive(4, 4, 1.25, 3, nose=-2.5))
    m.clip("backpedal", 1.0, drive(-2, 5, .9, 3, nose=1.5))
    m.clip("turn_left", 1.0, drive(1, 5, .9, 3, steer=26, lean=2))
    m.clip("turn_right", 1.0, drive(1, 5, .9, 3, steer=-26, lean=-2))
    m.clip("bank_left", .6, drive(4, 4, 1.25, 3, steer=17, lean=6, nose=-2))
    m.clip("bank_right", .6, drive(4, 4, 1.25, 3, steer=-17, lean=-6, nose=-2))

    def air(t, turns, droop, nose, hop=0.0):
        pose = fan(roll(alive(t, 4, 1.3, 0, nose, hop), t, turns), t, 3)
        for name in WHEELS:
            q = pose[name][1]
            if name[-2] == "F":
                pose["AXLE_" + name[-2:]] = ((0, -droop, 0), None)
            else:
                pose[name] = ((0, -droop, 0), q)
        return pose
    ease = lambda t: t * t * (3 - 2 * t)
    m.clip("jump", .7, lambda t: air(t, 3, .09 * ease(min(1, t * 3)), -14 * math.sin(math.pi * min(1, t * 1.1)) ** 2 if t < .9 else -14 * math.sin(math.pi * .99) ** 2, -.10 * math.sin(math.pi * min(1, t * 4)) if t < .25 else 0))
    m.clip("fall", .6, lambda t: air(t, 3, .09, 3))
    m.clip("land", .5, lambda t: air(t, 2, .09 * max(0, 1 - t * 6), 3 * (1 - t), -.13 * math.sin(math.pi * min(1, t * 2.2)) + .03 * math.sin(math.pi * max(0, t * 1.8 - .8))))

    def float_(t, spin, nose, steer=0.0, beats=4):
        """In water the wheels lie down and paddle."""
        pose = fan(alive(t, beats, .8, 3 * wave(t, 1), nose + 2 * wave(t, 1, .25), .05 + .035 * wave(t, 1)), t, 3)
        for name, (x, y, z) in WHEELS.items():
            s = 1 if x > 0 else -1
            flat = both(turn(Z, s * 90), turn(X, 360 * spin * t * s))
            if name[-2] == "F":
                pose["AXLE_" + name[-2:]] = ((s * .06, .04, 0), None)
                pose[name] = (None, flat)
            else:
                pose[name] = ((s * .06, .0, 0), flat)
        pose["STEER"] = (None, turn(rotate(turn(X, 62), Y), steer * 1.8))
        return pose
    m.clip("swim", 1.4, lambda t: float_(t, 4, -5))
    m.clip("swim_stand", 2.0, lambda t: float_(t, 2, 0))
    m.clip("swim_backpedal", 1.4, lambda t: float_(t, -3, 4))
    m.clip("swim_turn_left", 1.4, lambda t: float_(t, 3, 0, 20))
    m.clip("swim_turn_right", 1.4, lambda t: float_(t, 3, 0, -20))

    def cough(t):
        """The engine holds its breath, then does not."""
        hold, bang = math.exp(-((t - .30) / .10) ** 2), max(0, 1 - abs(t - .52) / .07) + .6 * max(0, 1 - abs(t - .68) / .05)
        pose = fan(roll(alive(t, 12, .7 * (1 - .9 * hold) + 1.6 * bang), t, 0), t, 5)
        p, q = pose["BODY"]
        pose["BODY"] = (add(p, (0, .10 * bang - .03 * hold, 0)), both(q, turn(X, -9 * bang + 2 * hold)))
        for i in range(4):
            pose[f"LID{i}"] = ((0, .05 * (1 - hold) * max(0, wave(t, 12, i / 4)) + .26 * bang * (1 + .2 * i), 0), turn(X, -70 * min(1, bang)))
        return pose
    m.clip("fidget_01", 3.0, cough)

    def boil(t):
        """The kettle has something to say."""
        k = clamp(t * 4) * clamp((1 - t) * 4)
        pose = fan(roll(alive(t, 10, .7), t, 0), t, 5)
        pose["KETTLE"] = ((0, k * .07 * abs(wave(t, 9)), 0), both(turn(Y, 24 * k * wave(t, 3)), turn(X, 20 * k * abs(wave(t, 3)))))
        return pose
    m.clip("fidget_02", 3.0, boil)

    def peek(t):
        """It looks left, looks right, and waggles its wheels."""
        s = math.sin(t * TAU) * math.sin(t * math.pi)
        return fan(roll(alive(t, 9, .7, 3 * s), t, 0, 30 * s), t, 4)
    m.clip("fidget_03", 3.0, peek)


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    noises.kart(out)
    kart, skin = make(), atlas(TILES)
    kart.write(out / "kart.gltf")
    png(out / "plus_mounts_garage_kart.png", skin)
    icon = kart.picture(skin, 256, eye=(2.0, 1.3, 2.5), at=(0, .86, -.12), wide=2.35)
    for side in (128, 64, 32):
        png(out / f"plus_mounts_garage_kart_icon_{side}.png", smaller(icon, 256 // side))
    for name, more in (("front", {}), ("back", dict(eye=(-2.2, 1.6, -2.8))), ("side", dict(eye=(4, .9, 0)))):
        if name in sys.argv[2:]:
            png(out / f"look_{name}.png", kart.picture(skin, 420, at=(0, .85, -.1), wide=2.3, back=(150, 190, 215), **more))
