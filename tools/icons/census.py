# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Numbers per icon of one style of `assets/icons_r`, against the rules of tools/icons/RULES.md.

Usage: python tools/icons/census.py [--root assets/icons_r] [--style solid_light] [--csv out.csv]
seam: pixels (at 4x) where the outline of one stroke covers the core of another.
parts: separate drawn elements. blobs: separate ink islands. dx, dy: ink box off centre, px.
soft: share of half-covered pixels at 1:1. edge: share of silhouette pixels with contrast >= 3."""
import argparse
import csv
import io
import os
import re
import sys

import numpy as np
import resvg_py
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import merge  # noqa: E402

BG = {"solid_light": (0xF7, 0xF8, 0xFA), "solid_dark": (0x1D, 0x20, 0x25)}
ELEMENT = re.compile(r"<(path|circle|rect|ellipse|polygon)\b[^>]*>")


def render(svg, px):
    png = bytes(resvg_py.svg_to_bytes(svg_string=svg, width=px, height=px))
    return np.asarray(Image.open(io.BytesIO(png)).convert("RGBA")).astype(float)


def parts(svg):
    body = re.sub(r"<mask\b.*?</mask>", "", svg, flags=re.S)
    els = [m.group(0) for m in ELEMENT.finditer(body)]
    ds = [re.search(r' d="([^"]+)"', e) for e in els]
    n, prev = 0, None
    for d in ds:
        key = d.group(1) if d else None
        n += 1 if key is None or key != prev else 0
        prev = key
    return n


def blobs(mask):
    seen = ~mask
    n = 0
    h, w = mask.shape
    for y, x in zip(*np.nonzero(mask)):
        if seen[y, x]:
            continue
        n += 1
        stack = [(y, x)]
        seen[y, x] = True
        while stack:
            cy, cx = stack.pop()
            for ny, nx in ((cy + 1, cx), (cy - 1, cx), (cy, cx + 1), (cy, cx - 1)):
                if 0 <= ny < h and 0 <= nx < w and not seen[ny, nx]:
                    seen[ny, nx] = True
                    stack.append((ny, nx))
    return n


def lum(rgb):
    c = rgb / 255.0
    c = np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)
    return c @ np.array([0.2126, 0.7152, 0.0722])


def edge_contrast(img, bg):
    a = img[..., 3:4] / 255.0
    over = img[..., :3] * a + np.array(bg) * (1 - a)
    ink = img[..., 3] > 127
    pad = np.pad(ink, 1)
    inner = pad[:-2, 1:-1] & pad[2:, 1:-1] & pad[1:-1, :-2] & pad[1:-1, 2:]
    edge = ink & ~inner
    if not edge.any():
        return 0.0
    hi, lo = lum(over[edge]), lum(np.array(bg, float))
    ratio = (np.maximum(hi, lo) + 0.05) / (np.minimum(hi, lo) + 0.05)
    return float((ratio >= 3.0).mean())


def measure(svg, m, bg):
    big = render(svg, m * 4)
    seam = int((np.abs(big - render(merge.merge(svg), m * 4)).max(axis=2) > 48).sum())
    one = render(svg, m)
    a = one[..., 3]
    soft = float(((a > 40) & (a < 215)).sum() / max((a > 40).sum(), 1))
    ink = big[..., 3] > 127
    ys, xs = np.nonzero(ink)
    dx = (xs.min() + xs.max() + 1) / 8 - m / 2 if len(xs) else 0.0
    dy = (ys.min() + ys.max() + 1) / 8 - m / 2 if len(ys) else 0.0
    return dict(seam=seam, parts=parts(svg), blobs=blobs(ink[::2, ::2]), dx=round(float(dx), 2),
                dy=round(float(dy), 2), soft=round(soft, 2), edge=round(edge_contrast(big, bg), 2))


def lookalikes(imgs, limit=0.035):
    names = sorted(imgs)
    stack = np.stack([imgs[n][..., :4].ravel() * np.repeat(1, imgs[n].size) for n in names]) / 255.0
    out = []
    for i, n in enumerate(names[:-1]):
        diff = np.abs(stack[i + 1:] - stack[i]).mean(axis=1)
        out += [(n, names[i + 1 + j], round(float(diff[j]), 3)) for j in np.nonzero(diff < limit)[0]]
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=os.path.join(HERE, "..", "..", "assets", "icons_r"))
    ap.add_argument("--style", default="solid_light")
    ap.add_argument("--csv")
    args = ap.parse_args()
    rows, small = [], {}
    base = os.path.join(args.root, args.style)
    for m in sorted(int(d) for d in os.listdir(base)):
        for f in sorted(os.listdir(os.path.join(base, str(m)))):
            svg = open(os.path.join(base, str(m), f), encoding="utf-8").read()
            rows.append(dict(name=f[:-4], size=m, **measure(svg, m, BG.get(args.style, BG["solid_light"]))))
            if m == 16:
                small[f[:-4]] = render(svg, 16)
    if args.csv:
        with open(args.csv, "w", newline="") as fh:
            w = csv.DictWriter(fh, list(rows[0]))
            w.writeheader()
            w.writerows(rows)
    names = {r["name"] for r in rows}
    print(f"{args.style}: {len(names)} icons, {len(rows)} files")
    limit = {16: 4, 20: 5, 24: 6, 32: 8}
    for title, test in [("seams", lambda r: r["seam"] > 0),
                        ("too many parts", lambda r: r["parts"] > limit[r["size"]]),
                        ("off centre > 0.5 px", lambda r: max(abs(r["dx"]), abs(r["dy"])) > 0.5),
                        ("soft > 45 %", lambda r: r["soft"] > 0.45),
                        ("weak edge < 60 %", lambda r: r["edge"] < 0.6)]:
        bad = [r for r in rows if test(r)]
        per = {m: sum(r["size"] == m for r in bad) for m in limit}
        print(f"  {title}: {len({r['name'] for r in bad})} icons; files per size {per}")
    alike = lookalikes(small)
    print(f"  look-alike pairs at 16 px: {len(alike)}", alike[:40])


if __name__ == "__main__":
    main()
