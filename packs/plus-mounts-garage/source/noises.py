"""What the garage sounds like: called by kart.py and snail.py."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from sounds import *

NAME = "plus_mounts_garage_"


def putter(beats, seconds, low, tin):
    """An engine that is mostly a biscuit tin: every fourth beat it forgets something."""
    parts = []
    for k in range(beats):
        at, soft = k * seconds / beats, (1, .82, .92, .60)[k % 4]
        parts.append((at, .9 * soft, tone(.11, lambda t: low * (1.7 - 5 * min(t, .1)), fade(.11), ((1, 1), (2, .45), (3, .2)))))
        parts.append((at + .012, .30 * soft, hiss(.07, 300, 2200, fade(.07), k)))
        parts.append((at + .5 * seconds / beats, tin, tone(.05, 1850 + 140 * (k % 3), fade(.05), ((1, 1), (2.76, .5)))))
    return mix(seconds, *parts, around=True)


def kart(out):
    wav(out / f"{NAME}idle.wav", putter(8, 1.0, 62, .045), .55)
    wav(out / f"{NAME}drive.wav", putter(16, 1.0, 88, .060), .60)
    # The kettle: it is ready.
    rise = lambda t: 1150 + 900 * min(1, t / .8) + 18 * math.sin(TAU * 23 * t)
    loud = lambda t: min(1, t / .5) * min(1, max(0, 1.5 - t) / .25)
    wav(out / f"{NAME}kettle.wav", mix(1.6, (0, .5, tone(1.5, rise, loud, ((1, 1), (2, .16)))), (0, .5, hiss(1.5, 1800, 5200, loud))), .5)
    # A cough, a cough, and a bang that surprises even the kart.
    cough = lambda k: hiss(.16, 160, 900, fade(.16), k)
    wav(out / f"{NAME}cough.wav", mix(1.5, (0, .7, cough(3)), (.30, .8, cough(4)), (.72, 1.2, hiss(.45, 60, 1400, fade(.45), 5)), (.72, 1, tone(.3, lambda t: 120 - 200 * min(t, .3), fade(.3)))), .8)
    wav(out / f"{NAME}boing.wav", tone(.55, lambda t: 170 + 260 * t + 60 * math.sin(TAU * 15 * t) * (1 - t), fade(.55), ((1, 1), (2, .4), (3, .25))), .6)


def snail(out):
    def squish(k, wet):
        return hiss(.17, lambda t: 250 + 900 * t, lambda t: 700 + 5200 * t, lambda t: math.sin(math.pi * min(1, t / .17)) ** 2 * wet, k)
    drop = lambda p: tone(.07, lambda t: p + 5200 * t, fade(.07))
    wav(out / f"{NAME}slide.wav", mix(1.0, (0, .8, squish(1, 1)), (.13, .30, drop(420)), (.5, .7, squish(2, .9)), (.66, .24, drop(560)), around=True), .45)
    wav(out / f"{NAME}express.wav", mix(.92, *[(k * .23, .8, squish(5 + k, 1)) for k in range(4)], *[(k * .23 + .1, .3, drop(480 + 90 * (k % 2))) for k in range(4)], around=True), .5)
    # A post horn, very small.
    horn = lambda p, d: tone(d, lambda t: p * (1 - .05 * math.exp(-t * 40)) + 4 * math.sin(TAU * 6 * t), lambda t: min(1, t / .02) * min(1, max(0, d - t) / .05), ((1, 1), (2, .7), (3, .5), (4, .3), (5, .15)))
    wav(out / f"{NAME}posthorn.wav", mix(1.6, (0, 1, horn(523, .16)), (.19, 1, horn(523, .10)), (.32, 1, horn(659, .16)), (.52, 1, horn(784, .60)), (.55, .35, horn(1046, .5))), .6)
    wav(out / f"{NAME}knot.wav", mix(1.2, *[(k * .12, .8, tone(.13, lambda t, k=k: 260 + 60 * k + 700 * t, fade(.13), ((1, 1), (2, .3)))) for k in range(7)], (.98, 1, drop(300))), .55)
