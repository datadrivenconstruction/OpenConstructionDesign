# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Before / after contact sheet at real size and enlarged, light and dark.

Usage: python tools/icons/sheet.py <before assets/icons_r> <after assets/icons_r> <out.png> name..."""
import io
import os
import sys

import resvg_py
from PIL import Image, ImageDraw

BG = {"solid_light": (0xF7, 0xF8, 0xFA), "solid_dark": (0x1D, 0x20, 0x25)}
SIZES, ZOOM = (16, 24, 32), 4


def icon(root, style, m, name):
    path = os.path.join(root, style, str(m), name + ".svg")
    if not os.path.exists(path):
        return Image.new("RGBA", (m, m))
    with open(path, encoding="utf-8") as fh:
        png = bytes(resvg_py.svg_to_bytes(svg_string=fh.read(), width=m, height=m))
    return Image.open(io.BytesIO(png)).convert("RGBA")


def block(root, style, name):
    """16 24 32 at real size, then the same pixels enlarged."""
    w = sum(SIZES) + 8 * len(SIZES) + sum(SIZES) * ZOOM + 8 * len(SIZES)
    im = Image.new("RGB", (w, 32 * ZOOM + 8), BG[style])
    x = 4
    for zoom in (1, ZOOM):
        for m in SIZES:
            i = icon(root, style, m, name).resize((m * zoom, m * zoom), Image.NEAREST)
            im.paste(i, (x, 4), i)
            x += m * zoom + 8
    return im


def main(before, after, out, names):
    bw, bh = block(after, "solid_light", names[0]).size
    label = 110
    sheet = Image.new("RGB", (label + bw * 2 + 16, 2 * (20 + bh * len(names)) + 12), (255, 255, 255))
    draw = ImageDraw.Draw(sheet)
    y = 0
    for style in BG:
        draw.text((label, y + 4), f"BEFORE ({style})", fill=(0, 0, 0))
        draw.text((label + bw + 16, y + 4), f"AFTER ({style})", fill=(0, 0, 0))
        y += 20
        for name in names:
            draw.text((4, y + bh // 2 - 5), name, fill=(0, 0, 0))
            sheet.paste(block(before, style, name), (label, y))
            sheet.paste(block(after, style, name), (label + bw + 16, y))
            y += bh
        y += 6
    sheet.save(out)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:])
