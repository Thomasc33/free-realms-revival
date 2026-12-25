"""A dust bunny: what grows under a bed when nobody looks. python bunny.py OUT

Lint, crumbs and lost things, and it means well until you fetch a broom. One eye is a coat button,
the other a pearl. It fights by bumping and, worse, by sneezing."""
import math, random, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from shapes import *
import noises

FLUFF, DARK, TIP, INNER, BUTTON, PEARL, BLACK, PIN, THREAD, CRUMB, SPOOL, FEATHER, NOSE, MOUTH, TICKET, TOOTH = range(16)


def lint(low, high, seed):
    def f(u, v):
        k = .5 * noise(u * 7, v * 7, seed) + .3 * noise(u * 19, v * 19, seed + 1) + .2 * noise(u * 45, v * 45, seed + 2)
        c = mix(low, high, clamp(k * 1.5 - .25))
        hair = abs(math.sin((u * 5 + noise(u * 4, v * 4, seed + 3) * 2.2 + v * 2) * TAU))      # Threads that came along.
        return mix(c, (.96, .93, .98), .45) if hair < .05 else c
    return f


def button(u, v):
    x, y = u - .5, v - .5
    d = math.hypot(x, y) * 2
    c = mul((.24, .44, .62), .8 + .4 * v)
    if .74 < d: c = mul((.34, .58, .76), .85 + .35 * v)
    elif d > .68: c = (.14, .26, .38)
    if min(math.hypot(x - a, y - b) for a in (-.09, .09) for b in (-.09, .09)) < .05: c = (.07, .09, .12)
    if abs(abs(x) - abs(y)) < .022 and d < .34: c = (.93, .84, .62)
    return c


TILES = {
    FLUFF: lint((.50, .46, .57), (.72, .69, .78), 1), DARK: lint((.36, .33, .43), (.53, .49, .60), 5), TIP: lint((.70, .67, .77), (.90, .88, .94), 9),
    INNER: lint((.80, .58, .64), (.93, .75, .78), 13), BUTTON: button,
    PEARL: lambda u, v: mix((.80, .76, .86), (1, .99, .96), clamp(1.3 - 2.2 * math.hypot(u - .4, v - .65))),
    BLACK: lambda u, v: (.09, .08, .11), PIN: lambda u, v: mul((.78, .82, .88), .75 + .4 * v),
    THREAD: lambda u, v: mul((.90, .32, .30), .8 + .3 * abs(math.sin((u + v * 2) * TAU * 5))),
    CRUMB: lambda u, v: mul((.86, .62, .33), .75 + .45 * noise(u * 8, v * 8, 4)),
    SPOOL: lambda u, v: mul((.70, .47, .27), .8 + .3 * noise(u * 2, v * 22)),
    FEATHER: lambda u, v: mix((.98, .97, .93), (.55, .74, .84), clamp(v * 1.8 - .7)) if abs(u - .5) > .03 else (.80, .70, .55),
    NOSE: lambda u, v: mul((.93, .50, .56), .8 + .4 * v), MOUTH: lambda u, v: (.32, .12, .18),
    TICKET: lambda u, v: (.38, .34, .32) if (.25 < v < .32 or .45 < v < .52 or (.64 < v < .78 and u < .5)) and .14 < u < .86 else mul((.96, .85, .60), .92 + .1 * noise(u * 9, v * 9)),
    TOOTH: lambda u, v: mul((1, .98, .92), .85 + .2 * v),
}

LOW, TOP = "BODY", "HEAD"
CENTER, SIZE = (0, .37, 0), (.34, .32, .31)


def hold(p):
    """The fluff bends in the middle: feet and belly below, face above."""
    k = clamp((p[1] - .22) / .26)
    k = k * k * (3 - 2 * k)
    return {n: w for n, w in ((LOW, 1 - k), (TOP, k)) if w > 0}


def on(yaw, up, out=1.0):
    """A place on the fluff: degrees to its left from ahead, degrees up."""
    a, b = math.radians(yaw), math.radians(up)
    d = (math.sin(a) * math.cos(b), math.sin(b), math.cos(a) * math.cos(b))
    return add(CENTER, tuple(x * s * out for x, s in zip(d, SIZE))), d


def aim(d):
    """The turn that takes +Y to d."""
    axis = cross((0, 1, 0), d)
    return turn(axis, math.degrees(math.acos(clamp(d[1], -1, 1)))) if dot(axis, axis) > 1e-9 else ((0, 0, 0, 1) if d[1] > 0 else turn((1, 0, 0), 180))


def tuft(length, wide, lean=0.0):
    """A lock that ends in a point."""
    return bend(lathe([(wide, 0), (wide * .7, length * .6), (0, length)], 5), lambda p: (p[0], p[1], p[2] + lean * max(0, p[1]) ** 2 / length))


def make():
    m = Model(4)
    r = random.Random(7)
    m.joint("ROOT")
    m.joint(LOW, "ROOT", (0, .18, 0))
    m.joint(TOP, LOW, (0, .40, 0))
    m.joint("JAW", TOP, (0, .33, .26))
    for s, side in ((1, "L"), (-1, "R")):
        m.joint(f"{side}_EAR1", TOP, (s * .12, .62, -.02))
        m.joint(f"{side}_EAR2", f"{side}_EAR1", (s * .17, .86, -.03))
        m.joint(f"{side}_FOOT", "ROOT", (s * .15, .08, .06))
        m.joint(f"{side}_PAW", LOW, (s * .26, .32, .15))
    m.joint("TAIL", LOW, (0, .28, -.28))
    ground = lambda p: .66 + .40 * clamp(p[1] / .45)

    # The fluff, lumpy, and its locks.
    def lump(p):
        d = unit(p)
        k = 1 + .10 * (noise(d[0] * 2.6 + 9, d[1] * 2.6 + d[2] * 3.1 + 9, 3) - .5) + .05 * (noise(d[0] * 7 + 20, d[2] * 7 + d[1] * 6 + 20, 4) - .5)
        return mul(p, k)
    m.add(bend(ball(SIZE, 24, 16, 2), lump), hold, FLUFF, CENTER, shade=ground)
    for i in range(230):
        up = math.degrees(math.asin(1 - 2 * (i + .5) / 230))
        yaw = i * 137.508
        p, d = on(yaw + r.uniform(-6, 6), up, .97)
        if d[2] > .60 and -.5 < d[1] < .62 and abs(d[0]) < .62:       # The face stays free.
            continue
        d = unit(add(mul(d, .62), (r.uniform(-.3, .3), -.75 + .5 * max(0, d[1]) ** 3, r.uniform(-.3, .3) - .2)))     # Fluff lies down.
        w = r.uniform(.05, .075)
        m.add(tuft(r.uniform(.10, .15), w, r.uniform(-.8, .8)), hold(p) and (lambda q, h=hold(p): h), r.choice((FLUFF, FLUFF, DARK, TIP)), p, aim(d), shade=ground(p) * r.uniform(.92, 1.08))
    for a, l in ((-22, .16), (0, .21), (20, .15)):      # A forelock.
        m.add(tuft(l, .05, .6), TOP, TIP, (a * .003, .67, .06), turn((0, 0, 1), -a), shade=1.05)

    # Face.
    p, d = on(24, 14, 1.05)
    m.add(lathe([(0, -.02), (.075, -.02), (.085, .0), (.075, .02)], 16), TOP, BLACK, p, aim(unit((d[0] * .5, d[1] * .6, d[2]))))
    m.add(disc(.078, .012), TOP, BUTTON, add(p, mul(unit((d[0] * .5, d[1] * .6, d[2])), .024)), turn((0, 1, 0), 12), shade=1.1)
    p, d = on(-24, 15, 1.0)
    m.add(ball(.062, 14, 9), TOP, PEARL, p, shade=1.12)
    m.add(ball((.026, .030, .012), 8, 6), TOP, BLACK, add(p, (-.004, -.002, .058)))
    for s, tilt in ((1, -20), (-1, 26)):                    # Brows of lint: worried on one side, cross on the other.
        p, _ = on(s * 23, 38, 1.03)
        m.add(put(ball((.075, .026, .032), 9, 6), q=turn((0, 0, 1), tilt * s)), TOP, DARK, p)
    m.add(bend(ball((.045, .032, .03), 10, 7), lambda p: (p[0] * (1 + p[1] * 9), p[1], p[2])), TOP, NOSE, (0, .425, .315), shade=1.05)
    m.add(ball((.085, .05, .03), 12, 7), "JAW", MOUTH, (0, .335, .275))
    m.add(ball((.09, .035, .05), 12, 7), "JAW", TIP, (0, .295, .27))
    for s in (1, -1):
        m.add(ball((.062, .045, .045), 10, 7), TOP, TIP, (s * .045, .375, .29), shade=1.03)
        m.add(box((.030, .045, .014), .005, 1), TOP, TOOTH, (s * .017, .335, .315), shade=1.1)
        for k in (-1, 0, 1):
            m.add(pipe([(s * .07, .38 + k * .012, .32), (s * .20, .39 + k * .05, .33), (s * .27, .37 + k * .085, .29)], [.004, .003, .0015], 4, 3), TOP, PIN)

    # Ears, feet, paws, tail.
    for s, side in ((1, "L"), (-1, "R")):
        long = 1.0 if s > 0 else .86
        def ear(p, s=s, long=long, side=side):
            k = clamp((p[1] - .70) / .20)
            return {n: w for n, w in ((f"{side}_EAR1", 1 - k), (f"{side}_EAR2", k)) if w > 0}
        def shape(p, s=s, long=long):
            y = (p[1] + .25) / .5
            return (p[0] * (.6 + .7 * math.sin(math.pi * (.15 + .75 * y))), p[1] * long, p[2] - .10 * y * y)
        at, q = (s * .165, .83 if s > 0 else .79, -.02), turn((0, 0, 1), -s * 13)
        m.add(bend(ball((.075, .25, .04), 12, 10), shape), ear, FLUFF, at, q, shade=1.0)
        m.add(bend(ball((.045, .19, .02), 10, 8), shape), ear, INNER, add(at, (0, 0, .030)), q)
        for _ in range(7):
            y = r.uniform(.66, 1.02) * long
            p = (s * (.13 + (y - .62) * .23) + r.uniform(-.05, .05), y, -.05)
            m.add(tuft(.09, .028, .5), (lambda q, h=ear(p): h), r.choice((TIP, DARK)), p, turn((0, 0, 1), r.uniform(-40, 40)))
        m.add(bend(ball((.095, .065, .15), 12, 8), lambda p: (p[0], max(p[1], -.055), p[2])), f"{side}_FOOT", TIP, (s * .16, .062, .11), shade=.9)
        for t in (-1, 0, 1):
            m.add(ball((.022, .02, .02), 7, 5), f"{side}_FOOT", INNER, (s * .16 + t * .045, .05, .245 - abs(t) * .012))
        m.add(ball((.055, .05, .075), 10, 7), f"{side}_PAW", TIP, (s * .235, .29, .215))
        m.add(ball((.05, .07, .06), 8, 6), f"{side}_PAW", FLUFF, (s * .255, .33, .15))
    m.add(ball(.105, 12, 8), "TAIL", TIP, (0, .28, -.35))
    for i in range(16):
        d = unit((r.uniform(-1, 1), r.uniform(-.8, 1), -r.uniform(0, 1)))
        m.add(tuft(.08, .03), "TAIL", r.choice((TIP, FLUFF)), add((0, .28, -.35), mul(d, .085)), aim(d))

    # What it swept up. None of it is for sale.
    p, d = on(68, 8, 1.04)
    m.add(pipe([add(p, q) for q in ((.01, .10, .05), (.03, .0, .06), (.02, -.09, .05), (.02, -.10, .02), (.02, 0, 0), (.0, .10, .02))], .007, 6, 4), hold, PIN)
    m.add(ball((.02, .03, .03), 7, 5), hold, PIN, add(p, (.005, .105, .035)))
    p, d = on(-72, -4, 1.03)
    m.add(put(lathe([(.05, -.055), (.05, -.04), (.03, -.038), (.03, .038), (.05, .04), (.05, .055), (0, .055)], 12), q=turn((0, 0, 1), 35)), hold, SPOOL, p)
    m.add(put(lathe([(.044, -.036), (.044, .036)], 12, 2), q=turn((0, 0, 1), 35)), hold, THREAD, p)
    m.add(pipe([p, add(p, (-.05, -.10, .06)), add(p, (.0, -.19, .10)), add(p, (.05, -.25, .16))], .006, 5, 4), hold, THREAD)
    p, d = on(150, 40, 1.0)
    m.add(bend(ball((.045, .16, .008), 8, 9), lambda p: (p[0] * (1 - .5 * p[1] / .16), p[1], p[2] + 1.6 * p[1] ** 2)), TOP, FEATHER, add(p, (0, .12, -.03)), turn((0, 0, 1), -18))
    p, d = on(205, 12, 1.04)
    m.add(put(box((.13, .09, .006), .002, 1), q=both(turn((0, 1, 0), 205), turn((0, 0, 1), 14))), hold, TICKET, p)
    for yaw, up, size in ((110, -22, .034), (-120, 25, .028), (52, 44, .022), (178, -20, .03), (-50, -24, .024)):
        p, d = on(yaw, up, 1.02)
        m.add(bend(ball(size, 7, 5), lambda p: mul(p, .8 + .5 * noise(p[0] * 40 + 9, p[1] * 40 + p[2] * 30 + 9))), hold, CRUMB, p)
    move(m)
    return m


def move(m):
    X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
    ease = lambda t: (lambda t: t * t * (3 - 2 * t))(clamp(t))
    bump = lambda t, a, b: math.sin(math.pi * clamp((t - a) / (b - a)))      # Up and down once between a and b.

    def pose(squash=0.0, lift=0.0, pitch=0.0, roll=0.0, yaw=0.0, nod=0.0, tilt=0.0, ears=0.0, flop=0.0, jaw=0.0, feet=(0, 0), step=(0, 0), paws=0.0, tail=0.0, ahead=0.0):
        """`squash` in metres takes the head to the feet; `lift` raises everything; angles in degrees."""
        out = {
            LOW: ((0, lift - squash * .35, ahead), both(turn(Y, yaw), both(turn(X, pitch), turn(Z, roll)))),
            TOP: ((0, -squash * .65, 0), both(turn(X, nod), turn(Z, tilt))),
            "JAW": ((0, 0, 0), turn(X, jaw)), "TAIL": (None, both(turn(X, -tail * .4), turn(Y, tail))),
        }
        for k, (s, side) in enumerate(((1, "L"), (-1, "R"))):
            out[f"{side}_EAR1"] = (None, both(turn(X, -ears), turn(Z, -s * flop)))
            out[f"{side}_EAR2"] = (None, both(turn(X, -ears * 1.6), turn(Z, -s * flop * 1.5)))
            out[f"{side}_FOOT"] = ((0, max(0, step[k]) * .10 + lift, feet[k] + ahead), turn(X, -28 * step[k]))
            out[f"{side}_PAW"] = (None, turn(X, -paws - 14 * step[1 - k]))
        return out
    wave = lambda t, n=1, shift=0.0: math.sin((t * n + shift) * TAU)

    m.clip("stand", 2.4, lambda t: pose(.016 + .016 * wave(t, 2), nod=2 * wave(t, 1), tilt=2 * wave(t, 1, .3), ears=4 * wave(t, 2, -.15), flop=3 + 3 * wave(t, 1, .1), tail=10 * wave(t, 2)))
    def hop(t, high, far, lean):
        """One hop a loop: crouch, fly, land."""
        air, crouch = bump(t, .22, .80), bump(t, .80, 1.0) * .8 + bump(t, 0, .24)
        return pose(.10 * crouch - .035 * air, high * air, lean * (bump(t, .1, .5) - bump(t, .5, .95)), nod=-lean * .6 * bump(t, .1, .5) + 8 * crouch,
                    ears=46 * (bump(t, .15, .55) - .7 * bump(t, .55, .95)), flop=5, feet=(-far * bump(t, .1, .55) + far * bump(t, .5, .98),) * 2, step=(-.7 * bump(t, .15, .5) + .6 * bump(t, .5, .85),) * 2, paws=30 * air, tail=0)
    m.clip("walk", .62, lambda t: hop(t, .10, .06, -9))
    m.clip("run", .46, lambda t: hop(t, .22, .13, -17))
    m.clip("backpedal", .62, lambda t: hop(1 - t, .08, .05, -6))
    turn_ = lambda s: lambda t: pose(.03 * bump(t, 0, .5) + .03 * bump(t, .5, 1), .05 * bump(t, .1, .45) + .05 * bump(t, .55, .95), yaw=s * 6 * wave(t, 1), roll=s * 3, ears=10 * wave(t, 2), step=(bump(t, 0, .5), bump(t, .5, 1)))
    m.clip("turn_left", .8, turn_(1))
    m.clip("turn_right", .8, turn_(-1))
    m.clip("jump", .5, lambda t: pose(.10 * bump(t, 0, .35), .06 * ease(t * 2), -14 * ease(t * 2), ears=-50 * bump(t, 0, .3) + 40 * ease(t * 2 - .4), paws=50 * ease(t * 2)))
    m.clip("fall", .5, lambda t: pose(-.02, .06, 6, ears=-42 + 8 * wave(t), flop=8, paws=60 + 20 * wave(t), step=(wave(t) * .5, wave(t, 1, .5) * .5)))
    m.clip("land", .4, lambda t: pose(.14 * bump(t, 0, .7), .06 * (1 - ease(t * 6)), 6 * (1 - ease(t * 3)), ears=-42 * (1 - ease(t * 3)) + 14 * bump(t, .3, .9), nod=10 * bump(t, 0, .6)))
    m.clip("swim", 1.0, lambda t: pose(.02 + .02 * wave(t), .03 * wave(t, 1, .2), -12, nod=12, ears=18 + 8 * wave(t), flop=16, step=(wave(t, 2), wave(t, 2, .5)), paws=30 + 40 * wave(t, 2)))
    m.clip("swim_stand", 1.6, lambda t: pose(.02 + .02 * wave(t), .03 * wave(t, 1, .2), 0, ears=5 * wave(t), flop=22, step=(.6 * wave(t, 2), .6 * wave(t, 2, .5)), paws=25 + 25 * wave(t, 2)))

    def scratch(t):
        k = ease(t * 6) * ease((1 - t) * 6)
        p = pose(.03 * k, roll=-9 * k, tilt=-16 * k + 3 * k * wave(t, 12), ears=6 * wave(t, 2), flop=6 + 12 * k, tail=8 * wave(t, 4))
        p["L_FOOT"] = ((.10 * k, .30 * k + .035 * k * wave(t, 12), .02 * k), turn(X, -60 * k + 18 * k * wave(t, 12)))
        return p
    m.clip("fidget_01", 2.4, scratch)
    m.clip("fidget_02", 2.6, lambda t: pose(.02 * bump(t, 0, 1), nod=-10 * bump(t, .05, .45) + 14 * bump(t, .5, .95), yaw=16 * bump(t, .05, .4) - 16 * bump(t, .45, .9), ears=10 * abs(wave(t, 4)), jaw=0, tail=24 * wave(t, 5)))

    m.clip("com_stand", 1.0, lambda t: pose(.045 + .02 * wave(t, 2), .015 * abs(wave(t, 1)), 7, nod=-3, ears=26 + 5 * wave(t, 2), flop=2, paws=38 + 8 * wave(t, 2), step=(.25 * max(0, wave(t)), .25 * max(0, -wave(t))), tail=12 * wave(t, 2)))
    m.clip("bump", .9, lambda t: pose(.12 * bump(t, 0, .34) + .10 * bump(t, .44, .75), .13 * bump(t, .28, .56), -16 * bump(t, .0, .36) + 34 * bump(t, .30, .62), nod=-14 * bump(t, 0, .36) + 20 * bump(t, .34, .6),
                                          ears=-30 * bump(t, .0, .34) + 62 * bump(t, .30, .66), ahead=-.10 * bump(t, 0, .34) + .46 * bump(t, .28, .72), paws=38, jaw=0))
    def sneeze(t):
        """Ah. Ah. CHOO."""
        a, b, c = bump(t, .05, .28), bump(t, .28, .58), bump(t, .56, .78)
        return pose(-.02 * a - .04 * b + .15 * c, .07 * bump(t, .58, .74), -8 * a - 17 * b + 26 * c, nod=-14 * a - 30 * b + 34 * c, ears=16 * a + 34 * b - 70 * c, flop=10 * b, jaw=20 * a + 34 * b + 40 * c, paws=20 + 40 * b,
                    ahead=-.05 * b + .06 * c - .16 * bump(t, .70, 1), tail=30 * c)
    m.clip("sneeze", 1.5, sneeze)
    m.clip("recoil_01", .5, lambda t: pose(.08 * bump(t, 0, .7), .03 * bump(t, .1, .6), -20 * bump(t, 0, .8), nod=-16 * bump(t, .05, .8), ears=-34 * bump(t, 0, .6) + 20 * bump(t, .4, 1), ahead=-.13 * bump(t, 0, 1), jaw=26 * bump(t, 0, .6), paws=38))
    m.clip("recoil_02", .5, lambda t: pose(.07 * bump(t, 0, .7), .02 * bump(t, .1, .6), roll=20 * bump(t, 0, .8), tilt=18 * bump(t, .05, .9), ears=20 * wave(t), flop=24 * bump(t, 0, .8), jaw=22 * bump(t, 0, .6), paws=38))
    m.clip("stunned", 1.6, lambda t: pose(.05, 0, 5 * wave(t, 1), 7 * wave(t, 1, .25), nod=8 * wave(t, 1, -.1), tilt=11 * wave(t, 1, .15), ears=14 * wave(t, 1, .05), flop=26 + 8 * wave(t, 2), jaw=18))
    BACK = dict(squash=.05, pitch=-96, nod=-10, ears=10, flop=30, jaw=22, paws=70, ahead=-.10)
    def over(k, wiggle=0.0, puff=0.0):
        """From its feet (0) onto its back (1), feet in the air."""
        p = pose(**{n: v * k for n, v in BACK.items()}, lift=.12 * k + puff)
        for s, side in ((1, "L"), (-1, "R")):
            p[f"{side}_FOOT"] = ((0, (.29 + .03 * s * wiggle) * k + puff, -.07 * k), turn(X, -100 * k + 14 * s * wiggle * k))
        return p
    m.clip("knock_down", .8, lambda t: over(ease(t * 2.2), puff=.16 * bump(t, .0, .44) + .05 * bump(t, .46, .70)))
    m.clip("get_up", .9, lambda t: over(1 - ease(t * 1.6 - .25), 2 * wave(t, 3) * (1 - t), .14 * bump(t, .2, .75)))
    m.clip("death", 1.8, lambda t: over(ease(t * 3.2), wave(t, 5) * (1 - ease(t * 1.4)) * ease(t * 4), .26 * bump(t, 0, .31) + .06 * bump(t, .32, .46)))
    m.clip("lie", 1.0, lambda t: over(1))
    m.clip("spawn", 1.0, lambda t: pose(.16 * (1 - ease(t * 2)) + .10 * bump(t, .7, 1), -.55 * (1 - ease(t * 1.8)) + .22 * bump(t, .4, .82), yaw=360 * ease(t * 1.4), ears=-40 * bump(t, .3, .9), paws=50 * bump(t, .2, .9)))
    m.clip("dance", 1.6, lambda t: pose(.05 * abs(wave(t, 2)), .06 * abs(wave(t, 2, .25)), roll=13 * wave(t), yaw=20 * wave(t), tilt=-14 * wave(t), ears=22 * wave(t, 2), flop=16 * wave(t, 1, .2), step=(max(0, wave(t)), max(0, -wave(t))), paws=50 + 40 * wave(t, 2), tail=30 * wave(t, 2)))
    m.clip("talk", 2.0, lambda t: pose(.02 + .015 * wave(t, 3), nod=5 * wave(t, 3) - 3, tilt=5 * wave(t, 1), ears=8 * wave(t, 3), flop=6, jaw=14 * abs(wave(t, 5)) * (.5 + .5 * abs(wave(t, 1))), paws=25 + 18 * wave(t, 2)))


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    noises.bunny(out)
    bunny, skin = make(), atlas(TILES, 512, 4)
    bunny.write(out / "bunny.gltf")
    png(out / "plus_creatures_attic_bunny.png", skin)
    look = dict(at=(0, .5, 0), wide=1.5, back=(150, 190, 215))
    for name, more in (("front", dict(eye=(.9, .9, 2.6))), ("back", dict(eye=(-1.6, 1.1, -2.2))), ("bump", dict(eye=(3, .8, 1), clip="bump", time=.44)), ("sneeze", dict(eye=(2.4, .9, 1.8), clip="sneeze", time=.66)), ("lie", dict(eye=(2.4, 1.2, 1.4), clip="lie")), ("run", dict(eye=(3, .8, .8), clip="run", time=.45))):
        if name in sys.argv[2:]:
            png(out / f"look_{name}.png", bunny.picture(skin, 300, **look, **more))
