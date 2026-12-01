"""Draws the app icon, as normal and dimmed (for the paused tray), into
`wyndow.ico` and `wyndow-paused.ico` beside this file, and the README's
`docs/design/icon.png`. Standard library only:

    python crates/wyndow/assets/icon.py
"""

import pathlib
import struct
import zlib

SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
SAMPLES = 4

# Rounded rects on a 64 unit square: x, y, width, height, radius, colour.
SHAPES = [
    (0, 0, 64, 64, 14, (0x1E, 0x1F, 0x24)),
    (8, 8, 23, 48, 5, (0x8D, 0xBC, 0xFF)),
    (34, 8, 22, 23, 5, (0xA1, 0xA1, 0xA1)),
    (34, 34, 10, 22, 4, (0xA1, 0xA1, 0xA1)),
    (46, 34, 10, 22, 4, (0x6F, 0x71, 0x78)),
]


def inside(px, py, x, y, w, h, r):
    if not (x <= px < x + w and y <= py < y + h):
        return False
    dx = max(x + r - px, px - (x + w - r), 0)
    dy = max(y + r - py, py - (y + h - r), 0)
    return dx * dx + dy * dy <= r * r


def at(px, py):
    colour = None
    for *rect, fill in SHAPES:
        if inside(px, py, *rect):
            colour = fill
    return colour


def pixels(size, paused):
    scale = 64 / size
    rows = []
    for row in range(size):
        line = bytearray()
        for column in range(size):
            total = [0, 0, 0]
            hits = 0
            for sy in range(SAMPLES):
                for sx in range(SAMPLES):
                    colour = at(
                        (column + (sx + 0.5) / SAMPLES) * scale,
                        (row + (sy + 0.5) / SAMPLES) * scale,
                    )
                    if colour:
                        hits += 1
                        total = [t + c for t, c in zip(total, colour)]
            if not hits:
                line += bytes(4)
                continue
            red, green, blue = (t / hits for t in total)
            alpha = 255 * hits / (SAMPLES * SAMPLES)
            if paused:
                grey = 0.299 * red + 0.587 * green + 0.114 * blue
                red = green = blue = grey
                alpha *= 0.5
            line += bytes(round(v) for v in (red, green, blue, alpha))
        rows.append(bytes(line))
    return rows


def png(size, rows):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    data = zlib.compress(b"".join(b"\0" + row for row in rows), 9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", data) + chunk(b"IEND", b"")


def ico(paused):
    images = [png(size, pixels(size, paused)) for size in SIZES]
    offset = 6 + 16 * len(images)
    directory = struct.pack("<HHH", 0, 1, len(images))
    for size, image in zip(SIZES, images):
        side = size % 256
        directory += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(image), offset)
        offset += len(image)
    return directory + b"".join(images)


folder = pathlib.Path(__file__).parent
(folder / "wyndow.ico").write_bytes(ico(False))
(folder / "wyndow-paused.ico").write_bytes(ico(True))
(folder.parents[2] / "docs/design/icon.png").write_bytes(png(256, pixels(256, False)))
