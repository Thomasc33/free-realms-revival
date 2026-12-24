"""Make models out of simple shapes: joints, meshes and movement as one glTF, pictures as PNG.

Only Python's own library. The same script gives the same bytes. Metres, Y up, +Z ahead, +X left.
`Model.picture` draws what was made, so a design can be judged, and an icon made, without the game."""
import json, math, struct, zlib
from pathlib import Path

TAU = math.tau
add = lambda a, b: tuple(x + y for x, y in zip(a, b))
sub = lambda a, b: tuple(x - y for x, y in zip(a, b))
mul = lambda a, k: tuple(x * k for x in a)
dot = lambda a, b: sum(x * y for x, y in zip(a, b))
cross = lambda a, b: (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])
mix = lambda a, b, k: tuple(x + (y - x) * k for x, y in zip(a, b))
clamp = lambda x, a=0.0, b=1.0: max(a, min(b, x))


def unit(a):
    n = math.sqrt(dot(a, a))
    return mul(a, 1 / n) if n > 1e-12 else (0.0, 1.0, 0.0)


def turn(axis, degrees):
    """A turn as a quaternion, x y z w."""
    s, c = math.sin(math.radians(degrees) / 2), math.cos(math.radians(degrees) / 2)
    return (*mul(unit(axis), s), c)


def both(a, b):
    """First b, then a."""
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz)


def rotate(q, v):
    u = q[:3]
    t = mul(cross(u, v), 2)
    return add(add(v, mul(t, q[3])), cross(u, t))


# ---- Shapes. Each is a list of faces; a face is 3 or 4 corners (place, normal, (u, v)), counterclockwise.

def grid(f, nu, nv, repeat=(1, 1), flip=False):
    """A sheet from f(u, v) -> place or (place, normal), u and v from 0 to 1."""
    def point(i, j):
        got = f(i / nu, j / nv)
        if len(got) == 2:
            return got
        e = 1e-4
        du = sub(f(min(i / nu + e, 1 + e), j / nv), f(i / nu - e, j / nv))
        dv = sub(f(i / nu, j / nv + e), f(i / nu, j / nv - e))
        n = cross(du, dv)
        if dot(n, n) < 1e-18:   # A pole: look from just beside it.
            v = j / nv + (.01 if j == 0 else -.01)
            n = cross(sub(f(i / nu + e, v), f(i / nu - e, v)), sub(f(i / nu, v + e), f(i / nu, v - e)))
        return got, unit(n)
    P = [[point(i, j) for j in range(nv + 1)] for i in range(nu + 1)]
    out = []
    for i in range(nu):
        for j in range(nv):
            u, v = (i * repeat[0] / nu) % 1, (j * repeat[1] / nv) % 1
            ds, dt = repeat[0] / nu, repeat[1] / nv
            q = [(*P[i][j], (u, v)), (*P[i + 1][j], (u + ds, v)), (*P[i + 1][j + 1], (u + ds, v + dt)), (*P[i][j + 1], (u, v + dt))]
            q = [c for k, c in enumerate(q) if sum((a - b) ** 2 for a, b in zip(c[0], q[k - 1][0])) > 1e-14]
            if len(q) > 2:
                out.append([(p, mul(n, -1), t) for p, n, t in q][::-1] if flip else q)
    return out


def lathe(profile, sides=16, repeat=1, sharp=False):
    """A turned shape round Y: profile is (radius, height) from the bottom up."""
    out = []
    whole = [0.0]
    for a, b in zip(profile, profile[1:]):
        whole.append(whole[-1] + math.dist(a, b))
    normals = [unit((b[1] - a[1], a[0] - b[0], 0)) for a, b in zip(profile, profile[1:])]
    for k, (a, b) in enumerate(zip(profile, profile[1:])):
        def bent(i):
            near = [normals[m] for m in (i - 1, i) if 0 <= m < len(normals)]
            return normals[k] if sharp or (len(near) == 2 and dot(*near) < .6) else unit(tuple(map(sum, zip(*near))))
        na, nb = bent(k), bent(k + 1)
        va, vb = whole[k] / whole[-1], whole[k + 1] / whole[-1]
        for i in range(sides):
            face = []
            for s, (r, y), n, v in ((i, a, na, va), (i, b, nb, vb), (i + 1, b, nb, vb), (i + 1, a, na, va)):
                w = s * TAU / sides
                x, z = math.sin(w), math.cos(w)
                u = (i * repeat / sides) % 1 + (s - i) * repeat / sides
                face.append(((x * r, y, z * r), (x * n[0], n[1], z * n[0]), (u, v)))
            face = [c for m, c in enumerate(face) if math.dist(c[0], face[m - 1][0]) > 1e-7]
            if len(face) > 2:
                out.append(face[::-1])
    return out


def box(size, r=.02, seg=2):
    """A box with round edges, `size` in whole lengths."""
    h = mul(size, .5)
    r = min(r, min(h) * .999)
    out = []
    for a in range(3):
        for sign in (1, -1):
            b, c = (a + 1) % 3, (a + 2) % 3
            def line(m):
                edge = [r * (1 - math.tan((1 - k / seg) * math.pi / 4)) for k in range(seg + 1)] if r else [0]
                return [-h[m] + e for e in edge] + [h[m] - e for e in edge[::-1]]
            def at(p, q):
                v = [0.0] * 3
                v[a], v[b], v[c] = sign * h[a], p, q
                inner = tuple(clamp(x, -(l - r), l - r) for x, l in zip(v, h))
                n = unit(sub(v, inner))
                return add(inner, mul(n, r)), n, ((p / h[b] + 1) / 2, (q / h[c] + 1) / 2)
            lb, lc = line(b), line(c)
            for i in range(len(lb) - 1):
                for j in range(len(lc) - 1):
                    f = [at(lb[i], lc[j]), at(lb[i + 1], lc[j]), at(lb[i + 1], lc[j + 1]), at(lb[i], lc[j + 1])]
                    # Upright faces have the picture upright too.
                    turned = [(p, n, t if c == 1 else (t[1], t[0])) for p, n, t in f]
                    out.append(turned if sign > 0 else turned[::-1])
    return out


def ball(r=1.0, sides=16, rings=10, repeat=1):
    r = r if isinstance(r, tuple) else (r, r, r)
    def f(u, v):
        w, t = u * TAU, (v - .5) * math.pi
        x, y, z = math.sin(w) * math.cos(t), math.sin(t), math.cos(w) * math.cos(t)
        return (x * r[0], y * r[1], z * r[2]), unit((x / r[0], y / r[1], z / r[2]))
    return grid(f, sides, rings, (repeat, 1))


def ring(big, small, sides=20, tube=8, repeat=(4, 1)):
    """A ring that lies flat, round Y."""
    def f(u, v):
        w, t = u * TAU, v * TAU
        n = (math.sin(w) * math.cos(t), math.sin(t), math.cos(w) * math.cos(t))
        return add((math.sin(w) * big, 0, math.cos(w) * big), mul(n, small)), n
    return grid(f, sides, tube, repeat)


def disc(r, dome=0.0, sides=18):
    """A round picture that faces +Z, `dome` higher in its middle."""
    def at(k, w):
        x, y = k * math.sin(w), k * math.cos(w)
        return (x * r, y * r, dome * (1 - k * k)), unit((2 * dome * x / r, 2 * dome * y / r, 1)), (.5 + x / 2, .5 + y / 2)
    out = []
    for i in range(sides):
        a, b = -i * TAU / sides, -(i + 1) * TAU / sides
        out += [[at(0, 0), at(.6, a), at(.6, b)], [at(.6, a), at(1, a), at(1, b), at(.6, b)]]
    return out


def pipe(path, r, sides=10, steps=4, repeat=1, ends=True):
    """A pipe through the points of `path`, bent softly. `r` is a number or one for each point."""
    rs = r if isinstance(r, (list, tuple)) else [r] * len(path)
    P, R = [], []
    n = len(path)
    for i in range(n - 1):
        a, b, c, d = (path[clamp(k, 0, n - 1)] for k in (i - 1, i, i + 1, i + 2))
        for s in range(steps if n > 2 else 1):
            t = s / steps
            P.append(tuple(.5 * (2 * q + (c_ - p) * t + (2 * p - 5 * q + 4 * c_ - d_) * t * t + (3 * q - p - 3 * c_ + d_) * t ** 3)
                           for p, q, c_, d_ in zip(a, b, c, d)))
            R.append(rs[i] + (rs[i + 1] - rs[i]) * t)
    P.append(path[-1]); R.append(rs[-1])
    along = [unit(sub(P[min(i + 1, len(P) - 1)], P[max(i - 1, 0)])) for i in range(len(P))]
    side = unit(cross(along[0], (0, 0, 1) if abs(along[0][2]) < .9 else (1, 0, 0)))
    frames = []
    for d in along:
        side = unit(sub(side, mul(d, dot(side, d))))
        frames.append((side, cross(d, side)))
    def corner(i, s):
        w = s * TAU / sides
        o = add(mul(frames[i][0], math.cos(w)), mul(frames[i][1], math.sin(w)))
        return add(P[i], mul(o, R[i])), o
    out = []
    m = len(P) - 1
    for i in range(m):
        for s in range(sides):
            u, du = (s * repeat / sides) % 1, repeat / sides
            q = [(*corner(i, s), (u, i / m)), (*corner(i, s + 1), (u + du, i / m)), (*corner(i + 1, s + 1), (u + du, (i + 1) / m)), (*corner(i + 1, s), (u, (i + 1) / m))]
            out.append(q)
    if ends:
        for i, sign in ((0, -1), (m, 1)):
            if R[i] > 1e-5:
                d = mul(along[i], sign)
                for s in range(sides):
                    f = [(P[i], d, (.5, .5))] + [(corner(i, k)[0], d, (.5 + .5 * math.cos(k * TAU / sides), .5 + .5 * math.sin(k * TAU / sides))) for k in (s, s + 1)]
                    out.append(f if sign > 0 else f[::-1])
    return out


def plate(points, thick, edge=0.0):
    """A flat piece: a convex outline in X and Y, counterclockwise seen from +Z, `thick` along Z."""
    xs, ys = [p[0] for p in points], [p[1] for p in points]
    uv = lambda p: ((p[0] - min(xs)) / (max(xs) - min(xs)), (p[1] - min(ys)) / (max(ys) - min(ys)))
    out = []
    h = thick / 2
    mid = (sum(xs) / len(xs), sum(ys) / len(ys))
    for a, b in zip(points, points[1:] + points[:1]):
        for z, n in ((h, (0, 0, 1)), (-h, (0, 0, -1))):
            f = [((*p, z), n, uv(p)) for p in (mid, a, b)]
            out.append(f if z > 0 else f[::-1])
        n = unit((b[1] - a[1], a[0] - b[0], 0))
        out.append([((*a, -h), n, uv(a)), ((*b, -h), n, uv(b)), ((*b, h), n, uv(b)), ((*a, h), n, uv(a))])
    return out


def bend(faces, f):
    """Move every point by f(place) -> place; normals follow."""
    def go(p, n):
        e = 1e-4
        J = [mul(sub(f(add(p, d)), f(sub(p, d))), 1 / (2 * e)) for d in ((e, 0, 0), (0, e, 0), (0, 0, e))]
        c = (cross(J[1], J[2]), cross(J[2], J[0]), cross(J[0], J[1]))
        return f(p), unit(tuple(sum(c[k][i] * n[k] for k in range(3)) for i in range(3)))
    return [[(*go(p, n), t) for p, n, t in face] for face in faces]


def put(faces, at=(0, 0, 0), q=(0, 0, 0, 1)):
    return [[(add(rotate(q, p), at), rotate(q, n), t) for p, n, t in face] for face in faces]


# ---- A model.

class Model:
    def __init__(self, tiles=8):
        self.joints, self.faces, self.clips, self.tiles = {}, [], {}, tiles
        self.edge = .04

    def joint(self, name, parent=None, at=(0, 0, 0)):
        """`at` is from the origin, not from the parent. Joints do not turn at rest."""
        self.joints[name] = (parent, at)

    def add(self, faces, joint, tile, at=(0, 0, 0), q=(0, 0, 0, 1), shade=1.0, material="paint"):
        """`joint` is a name, or a function from a place to {name: weight}. `tile` counts the atlas from the top left."""
        e, n = self.edge, self.tiles
        for face in put(faces, at, q):
            corners = []
            for p, normal, (u, v) in face:
                u, v = e + (1 - 2 * e) * u, e + (1 - 2 * e) * (1 - v)
                uv = ((tile % n + u) / n, (tile // n + v) / n)
                corners.append((p, normal, uv, shade(p) if callable(shade) else shade, joint(p) if callable(joint) else {joint: 1.0}))
            self.faces.append((material, corners))

    def clip(self, name, seconds, pose, fps=30):
        """pose(time from 0 to 1) -> {joint: (move from rest, turn)}; either may be None."""
        frames = max(2, round(seconds * fps))
        self.clips[name] = (seconds, [(k * seconds / frames, pose(k / frames)) for k in range(frames + 1)])

    # -- glTF

    def write(self, path):
        path, blob, views, accessors = Path(path), bytearray(), [], []
        def numbers(rows, kind, code, ctype, **more):
            data = b"".join(struct.pack("<" + code * len(r), *r) for r in rows)
            views.append(dict(buffer=0, byteOffset=len(blob), byteLength=len(data)))
            blob.extend(data + bytes(-len(data) % 4))
            accessors.append(dict(bufferView=len(views) - 1, componentType=ctype, count=len(rows), type=kind, **more))
            return len(accessors) - 1
        names = list(self.joints)
        place = {n: at for n, (_, at) in self.joints.items()}
        materials, primitives = [], []
        for material in dict.fromkeys(m for m, _ in self.faces):
            seen, rows, order = {}, [], []
            for _, face in (f for f in self.faces if f[0] == material):
                index = []
                for p, n, uv, shade, holds in face:
                    r = lambda t, k: tuple(round(x, k) + 0.0 for x in t)
                    row = (r(p, 5), r(n, 3), r(uv, 5), round(clamp(shade * 128, 0, 255)), tuple(sorted(holds.items())))
                    if row not in seen:
                        seen[row] = len(rows)
                        rows.append(row)
                    index.append(seen[row])
                order += [(index[0], a, b) for a, b in zip(index[1:], index[2:]) if len({index[0], a, b}) == 3]
            low, high = ([f(r[0][k] for r in rows) for k in range(3)] for f in (min, max))
            at = dict(POSITION=numbers([r[0] for r in rows], "VEC3", "f", 5126, min=low, max=high),
                      NORMAL=numbers([r[1] for r in rows], "VEC3", "f", 5126), TEXCOORD_0=numbers([r[2] for r in rows], "VEC2", "f", 5126),
                      COLOR_0=numbers([(r[3],) * 3 + (255,) for r in rows], "VEC4", "B", 5121, normalized=True))
            if names:
                holds = [(list(r[4]) + [("", 0)] * 4)[:4] for r in rows]
                at["JOINTS_0"] = numbers([[names.index(n) if n else 0 for n, _ in h] for h in holds], "VEC4", "B", 5121)
                at["WEIGHTS_0"] = numbers([[w for _, w in h] for h in holds], "VEC4", "f", 5126)
            materials.append(dict(name=material))
            primitives.append(dict(attributes=at, indices=numbers([(i,) for t in order for i in t], "SCALAR", "H", 5123), material=len(materials) - 1))
        nodes = []
        for name, (parent, at) in self.joints.items():
            node = dict(name=name, translation=[round(x, 5) + 0.0 for x in (sub(at, place[parent]) if parent else at)])
            children = [names.index(n) for n, (p, _) in self.joints.items() if p == name]
            nodes.append(node | (dict(children=children) if children else {}))
        nodes.append(dict(name="mesh", mesh=0) | (dict(skin=0) if names else {}))
        doc = dict(asset=dict(version="2.0", generator="fr-models shapes.py"), scene=0, nodes=nodes, meshes=[dict(primitives=primitives)], materials=materials)
        doc["scenes"] = [dict(nodes=[i for i, n in enumerate(names) if not self.joints[n][0]] + [len(nodes) - 1])]
        if names:
            rest = [(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, *mul(place[n], -1), 1) for n in names]
            doc["skins"] = [dict(joints=list(range(len(names))), inverseBindMatrices=numbers(rest, "MAT4", "f", 5126))]
        if self.clips:
            doc["animations"] = []
        for clip, (_, frames) in self.clips.items():
            times = numbers([(round(t, 6),) for t, _ in frames], "SCALAR", "f", 5126, min=[0.0], max=[round(frames[-1][0], 6)])
            channels, samplers = [], []
            for i, name in enumerate(names):
                for k, what in enumerate(("translation", "rotation")):
                    values = [pose.get(name, (None, None))[k] for _, pose in frames]
                    if all(v is None for v in values):
                        continue
                    base = nodes[i]["translation"]
                    values = [add(base, v or (0, 0, 0)) if k == 0 else unit4(v or (0, 0, 0, 1)) for v in values]
                    samplers.append(dict(input=times, output=numbers([tuple(round(x, 6) + 0.0 for x in v) for v in values], "VEC4" if k else "VEC3", "f", 5126), interpolation="LINEAR"))
                    channels.append(dict(sampler=len(samplers) - 1, target=dict(node=i, path=what)))
            doc["animations"].append(dict(name=clip, channels=channels, samplers=samplers))
        doc |= dict(bufferViews=views, accessors=accessors, buffers=[dict(byteLength=len(blob), uri=path.with_suffix(".bin").name)])
        path.with_suffix(".bin").write_bytes(blob)
        path.write_bytes((json.dumps(doc, indent=1) + "\n").encode())
        print(path.name, "triangles", sum(len(f) - 2 for _, f in self.faces), "joints", len(names), "clips", len(self.clips))

    # -- Looking at it

    def places(self, clip=None, time=0.0):
        """Where each joint is: (place, turn)."""
        pose = {}
        if clip:
            _, frames = self.clips[clip]
            pose = frames[round(time * (len(frames) - 1))][1]
        out = {}
        for name, (parent, at) in self.joints.items():
            move, q = pose.get(name, (None, None))
            local = add(sub(at, self.joints[parent][1]) if parent else at, move or (0, 0, 0))
            q = unit4(q or (0, 0, 0, 1))
            if parent:
                pp, pq = out[parent]
                local, q = add(pp, rotate(pq, local)), both(pq, q)
            out[name] = (local, q)
        return out

    def picture(self, texture, size=512, eye=(2.2, 1.5, 2.6), at=(0, .7, 0), wide=2.4, clip=None, time=0.0, back=None, more=()):
        """The model as (width, height, RGBA bytes), flat view `wide` metres across, drawn at twice the size."""
        n = size * 2
        tw, th, texels = texture
        ahead = unit(sub(at, eye))
        right = unit(cross(ahead, (0, 1, 0)))
        up = cross(right, ahead)
        light, fill = unit((.45, .9, .35)), unit((-.6, .1, .5))
        depth = [1e9] * (n * n)
        out = bytearray((*(back or (0, 0, 0)), 255 if back else 0) * (n * n))
        k = n / wide
        for model in (self, *more):
            posed = model.places(clip if model is self else None, time)
            rest = {j: p for j, (_, p) in model.joints.items()}
            for _, face in model.faces:
                pts = []
                for p, normal, uv, shade, holds in face:
                    if posed:
                        w = [(posed[j], rest[j], a) for j, a in holds.items()]
                        p = tuple(map(sum, zip(*(mul(add(rotate(q, sub(p, r)), o), a) for (o, q), r, a in w))))
                        normal = unit(tuple(map(sum, zip(*(mul(rotate(q, normal), a) for (_, q), _, a in w)))))
                    d = sub(p, at)
                    lit = shade * (.52 + .55 * max(0, dot(normal, light)) + .16 * max(0, dot(normal, fill)))
                    pts.append((n / 2 + dot(d, right) * k, n / 2 - dot(d, up) * k, dot(d, ahead), *uv, lit))
                for a, b in zip(pts[1:], pts[2:]):
                    _triangle(pts[0], a, b, n, depth, out, tw, th, texels)
        small = bytearray()
        for y in range(size):
            for x in range(size):
                four = [out[(yy * n + xx) * 4:(yy * n + xx) * 4 + 4] for yy in (2 * y, 2 * y + 1) for xx in (2 * x, 2 * x + 1)]
                a = sum(p[3] for p in four)
                small += bytes((*(sum(p[c] * p[3] for p in four) // max(a, 1) for c in range(3)), a // 4))
        return size, size, bytes(small)


def _triangle(a, b, c, n, depth, out, tw, th, texels):
    area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    if area >= -1e-9:   # Y grows down here, so a front is negative.
        return
    for y in range(max(0, int(min(a[1], b[1], c[1]))), min(n - 1, int(max(a[1], b[1], c[1])) + 1) + 1):
        py = y + .5
        for x in range(max(0, int(min(a[0], b[0], c[0]))), min(n - 1, int(max(a[0], b[0], c[0])) + 1) + 1):
            px = x + .5
            w1 = ((px - a[0]) * (c[1] - a[1]) - (py - a[1]) * (c[0] - a[0])) / area
            w2 = ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) / area
            if w1 < 0 or w2 < 0 or w1 + w2 > 1:
                continue
            w0 = 1 - w1 - w2
            z = w0 * a[2] + w1 * b[2] + w2 * c[2]
            i = y * n + x
            if z >= depth[i]:
                continue
            u, v, lit = (w0 * a[m] + w1 * b[m] + w2 * c[m] for m in (3, 4, 5))
            t = (int(v * th) % th * tw + int(u * tw) % tw) * 4
            if texels[t + 3] < 100:
                continue
            depth[i] = z
            out[i * 4:i * 4 + 4] = bytes((*(min(255, int(texels[t + m] * lit)) for m in range(3)), 255))


def unit4(q):
    n = math.sqrt(sum(x * x for x in q))
    return tuple(x / n for x in q)


# ---- Pictures.

def noise(x, y, seed=0):
    """Soft noise from 0 to 1; whole numbers are its grid."""
    def spot(i, j):
        h = (i * 374761393 + j * 668265263 + seed * 2147483647) & 0xffffffff
        h = ((h ^ h >> 13) * 1274126177) & 0xffffffff
        return ((h ^ h >> 16) & 0xffff) / 65535
    i, j = math.floor(x), math.floor(y)
    fx, fy = x - i, y - j
    fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
    top = spot(i, j) + (spot(i + 1, j) - spot(i, j)) * fx
    low = spot(i, j + 1) + (spot(i + 1, j + 1) - spot(i, j + 1)) * fx
    return top + (low - top) * fy


def atlas(tiles, side=1024, across=8):
    """tiles: {number: f(u, v) -> (r, g, b) or (r, g, b, a), 0 to 1}, v from the bottom. Returns (w, h, RGBA)."""
    px = bytearray(side * side * 4)
    n = side // across
    for number, f in tiles.items():
        ox, oy = number % across * n, number // across * n
        for y in range(n):
            for x in range(n):
                c = f((x + .5) / n, 1 - (y + .5) / n)
                o = ((oy + y) * side + ox + x) * 4
                px[o:o + 4] = bytes(round(clamp(v) * 255) for v in (*c, 1.0)[:4])
    return side, side, bytes(px)


def png(path, picture):
    w, h, px = picture
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\0" + px[y * w * 4:(y + 1) * w * 4] for y in range(h))
    Path(path).write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def smaller(picture, times):
    """The picture at 1/times of its size."""
    w, h, px = picture
    out = bytearray()
    for y in range(h // times):
        for x in range(w // times):
            cells = [px[((y * times + j) * w + x * times + i) * 4:][:4] for j in range(times) for i in range(times)]
            a = sum(c[3] for c in cells)
            out += bytes((*(sum(c[k] * c[3] for c in cells) // max(a, 1) for k in range(3)), a // len(cells)))
    return w // times, h // times, bytes(out)
