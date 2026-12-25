"""Sprig, the littlest seed there is. python sprig.py OUT

It has not decided yet what it will be. It wears half of its shell as a helmet and walks on its first
two roots. Its two leaves say what it feels: up is glad, down is not."""
import math, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from shapes import *

SKIN, FACE, SHELL, LEAF, ROOT, INSIDE, STEM, EARTH = range(8)
green, pale = (.55, .80, .30), (.84, .95, .55)


def skin(u, v):
    c = mix(mul(green, .78), mix(green, pale, .35), clamp(v * 1.1))
    return mul(c, .94 + .12 * noise(u * 8, v * 8, 3) - (.10 if abs((u * 12 % 1) - .5) < .05 else 0))


def face(u, v):
    x, y = (u - .5) * 2, v
    c = mix(skin(u, v), pale, clamp(1 - math.hypot(x * 1.5, (y - .42) * 2.1)) ** .5 * .9)
    for s in (-1, 1):
        ex, ey = x - s * .200, (y - .54) * 1.25
        d = math.hypot(ex, ey)
        if d < .128: c = (.16, .11, .09)
        if d < .112: c = mix((.36, .20, .10), (.10, .06, .05), clamp((ey + .06) * 7))
        if math.hypot(ex + .035, ey - .045) < .040 or math.hypot(ex - .045, ey + .045) < .018: c = (1, 1, .98)
        c = mix(c, (.98, .60, .46), .65 * clamp(1 - math.hypot(x - s * .37, (y - .40) * 1.7) / .10))
    if abs(x) < .075 and abs(y - (.395 + 5 * x * x)) < .012: c = (.40, .20, .12)
    return c


def shell(u, v):
    c = mul((.62, .38, .20), .74 + .42 * v + .12 * noise(u * 9, v * 9, 7))
    k = abs(((u * 9 + .5 * math.sin(v * 5)) % 1) - .5)
    return mul(c, .66) if k < .06 else mix(c, (.86, .62, .36), .5 * clamp(1 - k / .14))


def leaf(u, v):
    c = mix((.24, .60, .22), (.62, .88, .32), .25 + .6 * v)
    if abs(u - .5) < .022: return (.82, .95, .56)
    if abs(((v * 6 - abs(u - .5) * 5) % 1) - .5) < .045: return mix(c, (.80, .95, .55), .7)
    return mul(c, .92 + .14 * noise(u * 8, v * 8, 2))


TILES = {SKIN: skin, FACE: face, SHELL: shell, LEAF: leaf, ROOT: lambda u, v: mul((.90, .84, .62), .76 + .3 * noise(u * 6, v * 20)), INSIDE: lambda u, v: (.88, .72, .48),
         STEM: lambda u, v: mul((.50, .76, .28), .8 + .3 * v), EARTH: lambda u, v: mul((.40, .27, .18), .7 + .6 * noise(u * 10, v * 10))}
C, R = (0, .185, 0), (.112, .125, .104)


def make():
    m = Model(4)
    m.joint("ROOT")
    m.joint("BODY", "ROOT", (0, .10, 0))
    m.joint("HEAD", "BODY", (0, .19, 0))
    m.joint("SHELL", "HEAD", (0, .255, -.02))
    m.joint("STEM", "HEAD", (0, .305, -.01))
    for s, side in ((1, "L"), (-1, "R")):
        m.joint(f"{side}_LEAF1", "STEM", (s * .008, .375, -.01))
        m.joint(f"{side}_LEAF2", f"{side}_LEAF1", (s * .085, .420, -.01))
        m.joint(f"{side}_ARM", "BODY", (s * .100, .165, .015))
        m.joint(f"{side}_FOOT", "ROOT", (s * .045, .065, .0))
    def hold(p):
        k = clamp((p[1] - .13) / .10); k = k * k * (3 - 2 * k)
        return {n: w for n, w in (("BODY", 1 - k), ("HEAD", k)) if w > 0}
    dim = lambda p: .74 + .32 * clamp(p[1] / .22)
    pear = lambda p: (p[0] * (1 + .10 * clamp(-p[1] / .1)), p[1], p[2])
    for f in bend(ball(R, 24, 16), pear):
        ahead = all(p[2] > -.001 for p, _, _ in f)
        m.add([[(p, n, (.5 + math.atan2(p[0], p[2]) / math.pi, (p[1] + R[1]) / R[1] / 2)) for p, n, _ in f]] if ahead else [f], hold, FACE if ahead else SKIN, C, shade=dim)
    # Half a shell, chipped at the edge, pushed back a little.
    q = turn((1, 0, 0), -16)
    edge = lambda p: (p[0], p[1] + (.013 * math.sin(math.atan2(p[0], p[2]) * 7) if p[1] < .02 else 0), p[2])
    dome = [(.121, .0), (.119, .035), (.100, .070), (.062, .094), (.020, .104), (0, .106)]
    m.add(put(bend(lathe(dome, 24, 2), edge), q=q), "SHELL", SHELL, (0, .232, -.012))
    m.add(put(bend([f[::-1] for f in lathe([(r * .95, y) for r, y in dome], 24)], edge), q=q), "SHELL", INSIDE, (0, .232, -.012), shade=.55)
    m.add(put(bend(ring(.118, .006, 24, 5), edge), q=q), "SHELL", INSIDE, (0, .234, -.012))
    # The stem comes out of a crack; two leaves, never the same size.
    m.add(pipe([(0, .315, -.03), (.006, .345, -.018), (0, .382, -.010)], [.012, .009, .008], 7, 4), "STEM", STEM)
    for s, side, size in ((1, "L", 1.0), (-1, "R", .80)):
        def blade(u, v, s=s, size=size):
            w = .040 * size * math.sin(math.pi * clamp(v, 1e-6, 1) ** .75) * (u - .5) * 2
            x = .150 * size * v
            return (s * x, .058 * math.sin(v * 2.6) * size + abs(u - .5) * .018, w * s)
        def bends(p, s=s, side=side):
            k = clamp((abs(p[0]) - .055) / .05)
            return {n: w for n, w in ((f"{side}_LEAF1", 1 - k), (f"{side}_LEAF2", k)) if w > 0}
        sheet = grid(blade, 6, 10)
        up = [f for f in sheet]
        m.add(up, bends, LEAF, (s * .004, .376, -.010), shade=1.05)
        m.add([[(add(p, (0, -.0015, 0)), mul(n, -1), t) for p, n, t in f][::-1] for f in up], bends, LEAF, (s * .004, .376, -.010), shade=.8)
        # A root for an arm, a root for a leg.
        m.add(pipe([(s * .092, .165, .015), (s * .128, .145, .030), (s * .140, .115, .050)], [.020, .015, .013], 8, 4), f"{side}_ARM", SKIN)
        m.add(ball(.020, 8, 6), f"{side}_ARM", SKIN, (s * .141, .110, .053), shade=1.06)
        m.add(pipe([(s * .045, .085, 0), (s * .050, .045, .004), (s * .052, .018, .020), (s * .054, .016, .052)], [.024, .020, .019, .012], 8, 4), f"{side}_FOOT", ROOT, shade=.95)
        m.add(pipe([(s * .052, .020, .015), (s * .078, .012, .034), (s * .090, .008, .046)], [.012, .008, .003], 6, 3), f"{side}_FOOT", ROOT)
        m.add(pipe([(s * .050, .020, .0), (s * .052, .012, -.026), (s * .060, .007, -.040)], [.012, .008, .003], 6, 3), f"{side}_FOOT", ROOT)
    m.add(ball((.026, .016, .02), 7, 5), "SHELL", EARTH, (.055, .322, .015))       # Some of the ground it came from.
    m.add(ball((.014, .010, .012), 6, 4), "SHELL", EARTH, (-.050, .325, -.055))
    move(m)
    return m


def move(m):
    X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
    ease = lambda t: (lambda t: t * t * (3 - 2 * t))(clamp(t))
    bump = lambda t, a, b: math.sin(math.pi * clamp((t - a) / (b - a)))
    hold = lambda t, a, b, c, d: ease((t - a) / (b - a)) * (1 - ease((t - c) / (d - c)))
    wave = lambda t, n=1, s=0.0: math.sin((t * n + s) * TAU)

    def pose(squash=0.0, lift=0.0, pitch=0.0, roll=0.0, yaw=0.0, nod=0.0, tilt=0.0, look=0.0, leaves=0.0, flap=0.0, arms=(0, 0), out=(0, 0), step=(0, 0), feet=(0, 0), hat=0.0, ahead=0.0):
        """`leaves` up is glad; `step` lifts a foot, `feet` moves it ahead; the rest in degrees."""
        p = {"BODY": ((0, lift - squash * .4, ahead), both(turn(Y, yaw), both(turn(X, pitch), turn(Z, roll)))),
             "HEAD": ((0, -squash * .6, 0), both(turn(Y, look), both(turn(X, nod), turn(Z, tilt)))),
             "SHELL": ((0, hat * .035, 0), turn(X, -6 * hat)), "STEM": (None, both(turn(X, -nod * .5), turn(Z, -tilt * .6)))}
        for k, (s, side) in enumerate(((1, "L"), (-1, "R"))):
            p[f"{side}_LEAF1"] = (None, turn(Z, s * (leaves + flap)))
            p[f"{side}_LEAF2"] = (None, turn(Z, s * (leaves * .8 + flap * 1.4)))
            p[f"{side}_ARM"] = (None, both(turn(Z, s * out[k]), turn(X, -arms[k])))
            p[f"{side}_FOOT"] = ((0, lift + max(0, step[k]) * .035, feet[k] + ahead), turn(X, 26 * step[k]))
        return p
    m.clip("stand", 3.0, lambda t: pose(.004 + .004 * wave(t, 3), nod=1.5 * wave(t, 3, .1), tilt=4 * wave(t, 1), look=7 * wave(t, 1, .3), leaves=4 + 5 * wave(t, 3, -.1), arms=(5 * wave(t, 3), 5 * wave(t, 3)), out=(4, 4)))
    def step(t, far, lean, fast=1.0):
        """A waddle: the whole seed goes from side to side."""
        a, b = wave(t, 1, .25), wave(t, 1, .75)
        return pose(.004, .012 * fast * abs(wave(t)), lean, 9 * wave(t) * fast, 7 * wave(t, 1, .25), -lean * .5, -7 * wave(t) * fast, leaves=6 + 4 * fast, flap=12 * fast * wave(t, 2, .1), arms=(-34 * fast * a, 34 * fast * a), out=(14 * fast, 14 * fast), step=(max(0, wave(t)), max(0, -wave(t))), feet=(far * a, far * b))
    m.clip("walk", .56, lambda t: step(t, .035, 4))
    m.clip("run", .36, lambda t: step(t, .060, 13, 1.7))
    m.clip("backpedal", .60, lambda t: step(1 - t, .028, -5))
    spin = lambda s: lambda t: pose(.004, .010 * abs(wave(t)), roll=6 * wave(t), look=s * 14, leaves=6, flap=7 * wave(t, 2), step=(max(0, wave(t)), max(0, -wave(t))), out=(8, 8))
    m.clip("turn_left", .7, spin(1))
    m.clip("turn_right", .7, spin(-1))
    m.clip("jump", .5, lambda t: pose(.045 * bump(t, 0, .4), .03 * ease(t * 2), leaves=-40 * bump(t, 0, .4) + 46 * ease(t * 2.4 - .6), arms=(0, 0), out=(80 * ease(t * 2),) * 2, hat=.8 * ease(t * 2 - .3)))
    m.clip("fall", .5, lambda t: pose(-.008, .03, leaves=52 + 6 * wave(t, 1), flap=10 * wave(t, 2), out=(96 + 14 * wave(t, 1), 96 - 14 * wave(t, 1)), feet=(.014 * wave(t), -.014 * wave(t)), hat=1))
    m.clip("land", .4, lambda t: pose(.055 * bump(t, 0, .7), .03 * (1 - ease(t * 6)), leaves=52 * (1 - ease(t * 3)) - 26 * bump(t, .25, .8), out=(90 * (1 - ease(t * 3)),) * 2, hat=(1 - ease(t * 4)) - .25 * bump(t, .2, .6)))
    m.clip("swim", 1.0, lambda t: pose(0, .01 * wave(t), 44, nod=-38, leaves=12, flap=14 * wave(t, 2), arms=(90 + 80 * wave(t), 90 - 80 * wave(t)), step=(.7 * wave(t, 2), -.7 * wave(t, 2))))
    m.clip("swim_stand", 1.6, lambda t: pose(0, .012 * wave(t), roll=5 * wave(t), leaves=10, flap=8 * wave(t, 2), out=(60 + 22 * wave(t, 2),) * 2, step=(.5 * wave(t, 2), -.5 * wave(t, 2))))
    m.clip("grow", 2.8, lambda t: (lambda k: pose(.03 * bump(t, .03, .2) - .022 * k, nod=-10 * k, tilt=2 * k * wave(t, 14), leaves=30 * k + 4 * k * wave(t, 14), arms=(26 * k, 26 * k), out=(18 * k, 18 * k), hat=.3 * k * abs(wave(t, 10))))(hold(t, .15, .3, .62, .72)))       # It tries very hard to grow. Not today.
    m.clip("peek", 2.6, lambda t: (lambda k: pose(.01 * k, nod=16 * k, look=30 * hold(t, .18, .28, .42, .52) - 30 * hold(t, .46, .56, .7, .8), leaves=-20 * k, hat=-.4 * k, arms=(120 * k, 120 * k), out=(-10 * k, -10 * k)))(hold(t, .05, .18, .8, .95)))     # Under its helmet.
    m.clip("glad", 1.4, lambda t: pose(.035 * bump(t, 0, .2) + .03 * bump(t, .5, .66), .11 * bump(t, .16, .52) + .06 * bump(t, .62, .9), yaw=360 * ease((t - .14) / .4), leaves=40 * bump(t, .1, 1), flap=16 * wave(t, 5) * bump(t, 0, 1), out=(120 * bump(t, .1, .95),) * 2, hat=.8 * bump(t, .2, .6)))
    m.clip("sad", 3.0, lambda t: (lambda k: pose(.022 * k, nod=22 * k, tilt=5 * k * wave(t), leaves=-52 * k, arms=(10 * k, 10 * k), out=(-4 * k, -4 * k), hat=-.5 * k))(hold(t, .06, .25, .78, .96)))
    m.clip("talk", 2.0, lambda t: pose(.006 * abs(wave(t, 4)), .008 * abs(wave(t, 2)), nod=6 * wave(t, 4), tilt=7 * wave(t, 1), leaves=10 + 10 * wave(t, 2), flap=5 * wave(t, 4), arms=(50 + 30 * wave(t, 2), 50 - 30 * wave(t, 2)), out=(20, 20)))
    m.clip("dance", 1.2, lambda t: pose(.02 * abs(wave(t, 2)), .03 * abs(wave(t, 2, .25)), roll=14 * wave(t), yaw=18 * wave(t, 1, .25), tilt=-14 * wave(t), leaves=16, flap=26 * wave(t, 2), out=(70 + 50 * wave(t), 70 - 50 * wave(t)), step=(max(0, wave(t)), max(0, -wave(t)))))
    m.clip("sleep", 4.0, lambda t: pose(.040 + .006 * wave(t, 2), nod=20 + 2 * wave(t, 2), tilt=9, leaves=-46 + 5 * wave(t, 2), arms=(24, 24), out=(-6, -6), hat=-.7))
    m.clip("recoil", .5, lambda t: pose(.03 * bump(t, 0, .7), .02 * bump(t, .1, .6), -24 * bump(t, 0, .9), nod=-14 * bump(t, 0, .8), leaves=-50 * bump(t, 0, .7), out=(90 * bump(t, 0, .8),) * 2, hat=1.2 * bump(t, .05, .7), ahead=-.05 * bump(t, 0, 1)))


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    sprig, skin_ = make(), atlas(TILES, 512, 4)
    sprig.write(out / "sprig.gltf")
    png(out / "plus_creatures_attic_sprig.png", skin_)
    look = dict(at=(0, .22, 0), wide=.62, back=(150, 190, 215))
    for name, more in (("front", dict(eye=(.3, .5, 1.6))), ("back", dict(eye=(-1, .7, -1.2))), ("walk", dict(eye=(1.2, .5, 1), clip="walk", time=.25)), ("glad", dict(eye=(.3, .4, 1.6), clip="glad", time=.6)), ("sad", dict(eye=(.6, .4, 1.6), clip="sad", time=.5)), ("peek", dict(eye=(.3, .4, 1.6), clip="peek", time=.35))):
        if name in sys.argv[2:]:
            png(out / f"look_{name}.png", sprig.picture(skin_, 300, **look, **more))
