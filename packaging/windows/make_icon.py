"""Writes pixie.ico: Pixie's mark (a white sparkle on a rounded violet tile)
at 16 to 256 px, drawn the same way as `picture` in crates/pixie/src/tray.rs.

    python packaging/windows/make_icon.py

The installer uses it for itself, the shortcuts and Installed apps.
"""

import os
import struct
import zlib

SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]


def picture(size):
    samples = 4
    s = float(size)
    out = bytearray()
    for py in range(size):
        out.append(0)  # PNG filter: none
        for px in range(size):
            tile = star = 0.0
            for sy in range(samples):
                for sx in range(samples):
                    x = ((px * samples + sx) + 0.5) / (s * samples) * 2 - 1
                    y = ((py * samples + sy) + 0.5) / (s * samples) * 2 - 1
                    r, half = 0.42, 0.94
                    qx = max(abs(x) - (half - r), 0.0)
                    qy = max(abs(y) - (half - r), 0.0)
                    if (qx * qx + qy * qy) ** 0.5 <= r:
                        tile += 1
                        if abs(x) ** 0.5 + abs(y) ** 0.5 <= 0.72 ** 0.5:
                            star += 1
            n = samples * samples
            tile, star = tile / n, star / n

            def mix(bg, fg):
                return bg + (fg - bg) * (star / tile) if tile > 0 else 0.0

            out += bytes([int(mix(124, 255)), int(mix(104, 255)), int(mix(240, 255)), int(tile * 255)])
    return bytes(out)


def png(size):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(picture(size), 9))
        + chunk(b"IEND", b"")
    )


def main():
    images = [png(s) for s in SIZES]
    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    for size, data in zip(SIZES, images):
        dim = 0 if size == 256 else size
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    out += b"".join(images)
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "pixie.ico")
    with open(path, "wb") as f:
        f.write(out)
    print(path)


if __name__ == "__main__":
    main()
