"""A light somebody forgot, kept in a jam jar with a tag, so that it can be fetched. python jar.py OUT

It comes in amber, mint and rose: only the picture of glass and light changes."""
import math, sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from shapes import *
import noises

CORK, STRING, TAG, CLOTH = range(4)


def tag(u, v):
    c = mul((.97, .90, .72), .9 + .12 * noise(u * 6, v * 6))
    if math.hypot(u - .5, v - .90) < .05: return (.35, .28, .24)
    if abs(v - .70) < .02 and .15 < u < .85: return (.55, .44, .36)
    x, y = (u - .5) * 2, (v - .36) * 2          # A question mark, for: whose?
    d, w = math.hypot(x, y - .22), math.degrees(math.atan2(y - .22, x))
    if (.20 < d < .33 and not -170 < w < -60) or (abs(x) < .065 and -.24 < y < -.02) or math.hypot(x, y + .40) < .08:
        return (.72, .28, .28)
    return c


TILES = {
    CORK: lambda u, v: mul((.80, .60, .38), .70 + .45 * noise(u * 14, v * 9)) if noise(u * 22, v * 22, 4) > .22 else (.45, .31, .20),
    STRING: lambda u, v: mul((.88, .80, .62), .7 + .4 * abs(math.sin((u * 2 + v) * TAU * 4))),
    TAG: tag, CLOTH: lambda u, v: (.97, .94, .88) if (int(u * 10) + int(v * 10)) % 2 else (.36, .55, .66),
}
COLORS = {"amber": ((1, .62, .14), (1, .93, .62)), "mint": ((.20, .82, .58), (.80, 1, .88)), "rose": ((.95, .34, .56), (1, .84, .88))}


def glow(low, high):
    """Left half: glass, a rim of light. Right half: the light and its sleepy face."""
    def f(u, v):
        if u < .5:
            return mix(mul(low, .55), high, .5 * abs(math.sin(v * math.pi)) + .25 * noise(u * 6, v * 6))
        x, y = (u - .75) * 4, (v - .5) * 2
        c = mix(high, low, clamp(math.hypot(x, y) * .8) ** 2)
        for s in (-1, 1):                                       # Eyes that are nearly shut.
            if abs(y - (.06 + .9 * (x - s * .26) ** 2)) < .035 and abs(x - s * .26) < .13: c = mul(low, .35)
            c = mix(c, (1, .55, .5), .5 * clamp(1 - math.hypot(x - s * .42, y + .12) / .12))
        if math.hypot(x, y + .13) < .045: c = mul(low, .3)
        return c
    return f


def make():
    m = Model(2)
    m.edge = .03
    m.joint("ROOT")
    m.joint("JAR", "ROOT", (0, 0, 0))
    m.joint("LIGHT", "JAR", (0, .15, 0))
    for i in range(4):
        m.joint(f"SPARK{i}", "JAR", (0, .15, 0))
    m.joint("TAG", "JAR", (.085, .285, .06))
    # Inside first, for glass is drawn over it.
    left = lambda faces: [[(p, n, (.02 + u * .46, v)) for p, n, (u, v) in f] for f in faces]
    face = [[(p, n, (.75 + p[0] / .075 * .245, .5 + p[1] / .075 * .49)) for p, n, _ in f] for f in ball((.068, .064, .068), 16, 11)]
    whole = m.tiles
    m.tiles, m.edge = 1, 0
    m.add(face, "LIGHT", 0, (0, .15, 0), shade=1.7, material="b_light")
    m.add([[(p, n, (.75, .5)) for p, n, _ in f] for f in pipe([(0, .06, 0), (.012, .085, 0), (.0, .11, .006)], [.010, .007, .001], 6, 3)], "LIGHT", 0, (0, .15, 0), shade=1.7, material="b_light")
    for i in range(4):
        a = i * math.pi / 2 + .4
        m.add([[(p, n, (.75, .62)) for p, n, _ in f] for f in ball(.009 + .002 * (i % 3), 6, 4)], f"SPARK{i}", 0, (.092 * math.sin(a), .09 + .045 * i, .092 * math.cos(a)), shade=1.8, material="b_light")
    glass = [(0, .008), (.105, .008), (.128, .022), (.136, .06), (.136, .19), (.125, .235), (.092, .265), (.090, .285), (.100, .292), (.100, .305)]
    m.add(left(lathe(glass, 22)), "JAR", 0, shade=1.0, material="c_glass")
    m.tiles, m.edge = whole, .03
    m.add(lathe([(.078, .270), (.086, .310), (.092, .335), (.084, .347), (0, .350)], 16, 2), "JAR", CORK, material="a_paint")
    m.add(ring(.099, .008, 18, 6, (6, 1)), "JAR", STRING, (0, .278, 0), material="a_paint")
    m.add(bend(lathe([(.140, .318), (.120, .336), (.092, .354), (0, .360)], 22, 3), lambda p: (p[0], p[1] + .010 * math.sin(math.atan2(p[0], p[2]) * 9) * clamp((math.hypot(p[0], p[2]) - .09) / .05), p[2])), "JAR", CLOTH, material="a_paint")
    m.add(pipe([(.080, .280, .060), (.100, .262, .078), (.108, .235, .090)], .0035, 5, 3), "TAG", STRING, material="a_paint")
    m.add(put(box((.075, .095, .004), .0015, 1), (0, -.045, 0), turn((0, 1, 0), 42)), "TAG", TAG, (.112, .235, .100), turn((0, 0, 1), -6), material="a_paint")
    X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
    wave = lambda t, n=1, s=0.0: math.sin((t * n + s) * TAU)
    def drift(t):
        out = {"LIGHT": ((.012 * wave(t, 1), .016 * wave(t, 2), .012 * wave(t, 1, .25)), both(turn(Y, 24 * wave(t, 1)), turn(Z, 7 * wave(t, 2, .2)))), "TAG": (None, turn(X, 3 * wave(t, 2)))}
        for i in range(4):
            out[f"SPARK{i}"] = ((0, .030 * wave(t, 1 + i % 2, i * .23), 0), turn(Y, (360 if i % 2 else -360) * t))
        return out
    m.clip("drift", 6.0, drift, 20)
    def knock(t):
        """Tap the glass and it wakes."""
        k = math.exp(-4 * t) * (1 - t)
        out = drift(0)
        out["JAR"] = ((0, .02 * abs(wave(t, 3)) * k, 0), turn(Z, 9 * wave(t, 3) * k))
        out["LIGHT"] = ((0, .05 * abs(wave(t, 2)) * (1 - t), 0), turn(Y, 360 * (t * t * (3 - 2 * t))))
        return out
    m.clip("knock", 1.6, knock)
    return m


if __name__ == "__main__":
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    noises.jar(out)
    jar = make()
    jar.write(out / "jar.gltf")
    solid = atlas(TILES, 256, 2)
    png(out / "plus_creatures_attic_jar.png", solid)
    for name, (low, high) in COLORS.items():
        png(out / f"plus_creatures_attic_jar_{name}.png", atlas({0: glow(low, high)}, 128, 1))
    if "front" in sys.argv[2:]:         # The picture maker knows no glass: leave it out, and look at the parts.
        parts = {"a_paint": solid, "b_light": atlas({0: glow(*COLORS["amber"])}, 128, 1)}
        every = jar.faces
        for part, picture in parts.items():
            jar.faces = [f for f in every if f[0] == part]
            png(out / f"look_{part}.png", jar.picture(picture, 300, eye=(.6, .5, 1.5), at=(0, .18, 0), wide=.5, back=(120, 150, 175)))
