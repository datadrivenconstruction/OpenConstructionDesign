# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Example own reader: each line "x y z width depth height name" (metres) becomes a box."""
import struct
import sys

out = sys.stdout.buffer


def text(s):
    b = s.encode("utf-8")
    return struct.pack("<I", len(b)) + b


def many(items):
    return struct.pack("<I", len(items)) + b"".join(items)


def frame(tag, payload):
    out.write(struct.pack("<IB", len(payload) + 1, tag) + payload)


def box(number, x, y, z, w, d, h, name):
    points = [(x + w * (i & 1), y + d * (i >> 1 & 1), z + h * (i >> 2)) for i in range(8)]
    faces = [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4), (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)]
    index = [f[i] for f in faces for i in (0, 1, 2, 0, 2, 3)]
    # generic element: guid, no level, category, name, positions, triangle indices
    return (
        b"\x04" + text(f"box-{number}") + b"\x00" + text("box") + text(name)
        + many([struct.pack("<3d", *p) for p in points])
        + many([struct.pack("<I", i) for i in index])
    )


def main():
    path = sys.argv[sys.argv.index("--input") + 1]
    boxes, props = [], []
    with open(path, encoding="utf-8") as f:
        for line in f:
            part = line.split(maxsplit=6)
            if len(part) < 7:
                continue
            x, y, z, w, d, h = map(float, part[:6])
            boxes.append(box(len(boxes), x, y, z, w, d, h, part[6].strip()))
            # property: owner, key, value (tag 2 = number), unit
            volume = struct.pack("<Bd", 2, w * d * h)
            props.append(text(f"box-{len(props)}") + text("Volume") + volume + text("m3"))
    out.write(b"DDCB" + struct.pack("<H", 1))
    frame(1, struct.pack("<H", 1) + text("boxes example") + text("1") + many([text("boxes")]) + many([]))
    frame(3, struct.pack("<d", 1.0))
    frame(8, many(boxes))
    frame(9, many(props))
    frame(11, struct.pack("<QQ", len(boxes), 0))


main()
