# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""One PNG under 130 KB per comparison of a shots run: `X-off` beside `X-on` from the branch,
every other picture as twin (left) beside branch (right). Needs Pillow."""
import io
import pathlib
import sys

from PIL import Image, ImageDraw

LIMIT = 130_000
# the middle of the window, where the 3D view looks at its target
CROP = (0.18, 0.2, 0.82, 0.92)


def middle(path):
    img = Image.open(path).convert("RGB")
    w, h = img.size
    return img.crop((int(w * CROP[0]), int(h * CROP[1]), int(w * CROP[2]), int(h * CROP[3])))


def pair(left, right, names, out):
    a, b = middle(left), middle(right)
    whole = Image.new("RGB", (a.width + b.width + 6, a.height), (255, 0, 255))
    whole.paste(a, (0, 0))
    whole.paste(b, (a.width + 6, 0))
    draw = ImageDraw.Draw(whole)
    for x, name in ((4, names[0]), (a.width + 10, names[1])):
        draw.rectangle((x, 4, x + 7 * len(name) + 6, 18), fill=(0, 0, 0))
        draw.text((x + 3, 5), name, fill=(255, 255, 255))
    scale = 1.0
    while True:
        img = whole.resize((int(whole.width * scale), int(whole.height * scale)), Image.LANCZOS)
        buf = io.BytesIO()
        img.quantize(256, method=Image.MEDIANCUT, dither=Image.FLOYDSTEINBERG).save(buf, "PNG", optimize=True)
        if buf.tell() < LIMIT or scale < 0.3:
            out.write_bytes(buf.getvalue())
            return
        scale *= 0.9


def main(branch, twin, out):
    branch, twin, out = map(pathlib.Path, (branch, twin, out))
    out.mkdir(parents=True, exist_ok=True)
    for shot in sorted(branch.glob("*.png")):
        stem = shot.stem
        if stem.endswith("-off"):
            on = shot.with_name(stem[:-4] + "-on.png")
            if on.exists():
                pair(shot, on, ("off", "on"), out / (stem[:-4] + "-options.png"))
        if (twin / shot.name).exists() and not stem.endswith("-off"):
            pair(twin / shot.name, shot, ("twin", "branch"), out / (stem + "-sides.png"))


if __name__ == "__main__":
    main(*sys.argv[1:4])
