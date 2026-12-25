"""Sounds from nothing but arithmetic, in plain Python. A sound is a list of numbers from -1 to 1."""
import math, random, struct
from pathlib import Path

RATE, TAU = 44100, 2 * math.pi


def make(seconds, f):
    """f(time in seconds) -> loudness now."""
    return [f(i / RATE) for i in range(int(seconds * RATE))]


def tone(seconds, pitch, loud=lambda t: 1.0, parts=((1, 1.0),)):
    """`pitch` and `loud` may change with time; `parts` are (times the pitch, how loud)."""
    out, w = [], 0.0
    for i in range(int(seconds * RATE)):
        t = i / RATE
        w += (pitch(t) if callable(pitch) else pitch) / RATE
        out.append(loud(t) * sum(a * math.sin(TAU * w * k) for k, a in parts))
    return out


def hiss(seconds, low, high, loud=lambda t: 1.0, seed=1):
    """Noise between two pitches; both may change with time."""
    rng, out, a, b = random.Random(seed), [], 0.0, 0.0
    get = lambda x, t: x(t) if callable(x) else x
    for i in range(int(seconds * RATE)):
        t, n = i / RATE, rng.uniform(-1, 1)
        a += (n - a) * (1 - math.exp(-TAU * get(high, t) / RATE))
        b += (a - b) * (1 - math.exp(-TAU * get(low, t) / RATE))
        out.append((a - b) * loud(t) * 2)
    return out


def fade(length, start=.004):
    """Up at once, then down to silence at `length`."""
    return lambda t: min(1, t / start) * max(0, 1 - t / length) ** 2


def mix(seconds, *parts, around=False):
    """parts: (when, how loud, sound). `around`: what hangs over the end goes on at the start, for a loop."""
    n = int(seconds * RATE)
    out = [0.0] * n
    for at, loud, sound in parts:
        k = int(at * RATE)
        for i, x in enumerate(sound):
            if around or k + i < n:
                out[(k + i) % n] += x * loud
    return out


def wav(path, sound, peak=.8):
    top = max(map(abs, sound)) or 1
    data = b"".join(struct.pack("<h", round(x / top * peak * 32767)) for x in sound)
    Path(path).write_bytes(b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, RATE, RATE * 2, 2, 16) + b"data" + struct.pack("<I", len(data)) + data)
