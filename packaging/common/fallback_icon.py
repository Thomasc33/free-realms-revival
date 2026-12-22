"""Draw a plain icon of our own (a gold star on green) for builds without packaging/icon/.

Usage: python3 fallback_icon.py SIZE OUTPUT.png    Standard library only.
"""

import math
import struct
import sys
import zlib


def pixel(x: float, y: float) -> tuple[int, int, int, int]:
    """Colour at (x, y), both from -1 to 1."""
    corner = 0.4
    dx, dy = max(abs(x) - (0.96 - corner), 0), max(abs(y) - (0.96 - corner), 0)
    if math.hypot(dx, dy) > corner:
        return 0, 0, 0, 0
    # A five-pointed star: the outline radius runs straight between tips and notches.
    angle = (math.atan2(x, -y) % (2 * math.pi / 5)) - math.pi / 5
    tip, notch, half = 0.72, 0.32, math.pi / 5
    near = half - abs(angle)  # 0 at a tip, `half` at a notch
    edge = tip * notch * math.sin(half) / (tip * math.sin(near) + notch * math.sin(half - near))
    if math.hypot(x, y) < edge:
        return 255, 209, 92, 255
    shade = int(30 * (y + 1) / 2)
    return 34, 120 - shade, 84 - shade, 255


def png(size: int) -> bytes:
    rows = bytearray()
    for row in range(size):
        rows.append(0)
        for column in range(size):
            samples = [
                pixel((column + i) / size * 2 - 1, (row + j) / size * 2 - 1)
                for i in (0.25, 0.75)
                for j in (0.25, 0.75)
            ]
            alpha = sum(s[3] for s in samples)
            rows += bytes(sum(s[c] * s[3] for s in samples) // alpha if alpha else 0 for c in range(3))
            rows.append(alpha // 4)

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")


if __name__ == "__main__":
    with open(sys.argv[2], "wb") as output:
        output.write(png(int(sys.argv[1])))
