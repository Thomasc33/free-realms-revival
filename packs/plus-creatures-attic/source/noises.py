"""What one hears in the attic: called by the things that make the noise."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools/fr-models"))
from sounds import *

NAME = "plus_creatures_attic_"


def jar(out):
    # The light hums to itself, a chord that never quite sits still. Whole waves only, so that it goes round.
    long = 6.0
    whole = lambda p: round(p * long) / long
    voices = [(whole(p), a, k) for k, (p, a) in enumerate(((523.25, .5), (659.26, .34), (783.99, .30), (1046.5, .16), (1318.5, .08)))]
    wav(out / f"{NAME}hum.wav", make(long, lambda t: sum(a * (.55 + .45 * math.sin(TAU * (k + 1) * t / long + k)) * math.sin(TAU * p * t) for p, a, k in voices)), .35)
    glass = lambda p, d: tone(d, p, fade(d, .002), ((1, 1), (2.71, .5), (5.2, .25)))
    wav(out / f"{NAME}knock.wav", mix(1.2, (0, 1, glass(1240, .5)), (.22, .8, glass(1240, .45)), (.40, .5, glass(1660, .8))), .5)


def bunny(out):
    squeak = lambda p, d, up: tone(d, lambda t: p + up * t + 25 * math.sin(TAU * 28 * t), lambda t: math.sin(math.pi * min(1, t / d)) ** .6, ((1, 1), (2, .35), (3, .12)))
    wav(out / f"{NAME}sneeze.wav", mix(1.25, (0, .35, squeak(700, .16, 900)), (.22, .5, squeak(820, .20, 1500)), (.52, 1.1, hiss(.34, 900, lambda t: 7000 - 14000 * min(t, .33), fade(.34), 3)), (.52, .5, squeak(1250, .20, -2600)), (.86, .22, squeak(900, .10, 300))), .7)
    wav(out / f"{NAME}hop_1.wav", hiss(.10, 90, 800, fade(.10), 1), .35)
    wav(out / f"{NAME}hop_2.wav", hiss(.10, 90, 620, fade(.10), 2), .35)
    wav(out / f"{NAME}eep.wav", squeak(1050, .20, 1700), .55)
    wav(out / f"{NAME}poof.wav", mix(.8, (0, 1, hiss(.7, 80, lambda t: 2600 * math.exp(-3 * t) + 100, fade(.7, .02), 7)), (.05, .35, squeak(900, .35, -1300))), .6)
    wav(out / f"{NAME}thump.wav", mix(.3, (0, 1, tone(.2, lambda t: 150 - 350 * min(t, .2), fade(.2))), (0, .5, hiss(.12, 200, 1500, fade(.12), 9))), .7)
