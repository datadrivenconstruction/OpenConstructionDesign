# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Symbol polish of the toolbar styles `assets/icons_r` (run after import_r.py; idempotent).

usage: python tools/icons/polish_r.py [<assets/icons_r>]
- Corner "+" and "x" marks become a badge disc: the base glyph is cut back by a gap ring, the disc
  carries the mark knocked out. The drawn crosses were off-centre.
- The plain plus and close glyphs are redrawn on the exact centre of the canvas (Solid: one
  flat stroke in place of the two-tone tube).
- "tune" tracks stop at the knobs (they used to cross them).
- Glyphs the pack lacks are drawn by r_extra.py.
- "attach" is the composer's paper clip; the roof-attach drawing moves to its command name wall-attach."""
import re
import sys
from pathlib import Path

import r_extra

MARK = 'data-badge="1"'
# Per master: stroke of the mark inside the disc, disc radius, gap ring, arm half-length.
DISC = {16: (1.5, 4.0, 1.0, 1.75), 20: (1.75, 4.75, 1.25, 2.1), 24: (2.0, 5.5, 1.5, 2.5),
        32: (2.5, 7.25, 2.0, 3.25)}
# Solid colours: (light disc, dark disc) per mark kind.
SOLID = {"plus": ("#2E7D4F", "#4FA36E"), "x": ("#B23A33", "#D2665E")}
LIGHT_GREEN = {"#3B7851", "#57A471"}
RED = {"#99423D", "#C8665F"}
PATH = re.compile(r'<path d="([^"]+)"([^>]*)/>')
NUM = r"(-?[\d.]+)"


def seg(d):
    """Endpoints of a one-segment path, or None."""
    m = re.fullmatch(rf"M{NUM} {NUM}([VHLl])(-?[\d.]+)(?: (-?[\d.]+))?", d.strip())
    if not m:
        return None
    x, y, op, a, b = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5)
    x, y, a = float(x), float(y), float(a)
    if op == "V":
        return (x, y, x, a)
    if op == "H":
        return (x, y, a, y)
    if b is None:
        return None
    b = float(b)
    return (x, y, x + a, y + b) if op == "l" else (x, y, a, b)


def transform(svg):
    """(tx, ty, k) of the one `translate() scale()` group a 32 master may wrap its 16 drawing in."""
    m = re.search(r'<g transform="([^"]*)">', svg)
    if not m:
        return (0.0, 0.0, 1.0)
    t = re.search(r"translate\(([-\d.]+)[ ,]([-\d.]+)\)", m.group(1))
    k = re.search(r"scale\(([\d.]+)\)", m.group(1))
    return (float(t.group(1)) if t else 0.0, float(t.group(2)) if t else 0.0,
            float(k.group(1)) if k else 1.0)


def fmt(v):
    s = f"{v:.3f}".rstrip("0").rstrip(".")
    return s if s not in ("-0", "") else "0"


def find_mark(svg, size, solid):
    """(kind, centre x, centre y, [path tags]) of a corner + or x, or None."""
    tx, ty, k = transform(svg)
    tags = [(m.group(0), m.group(1), m.group(2)) for m in PATH.finditer(svg)]
    segs = []
    for tag, d, attrs in tags:
        s = seg(d)
        if s is None:
            continue
        if solid:
            col = re.search(r'stroke="(#[0-9A-F]{6})" stroke-width="(?:3|2\.5)"', attrs)
            if not col or col.group(1) not in LIGHT_GREEN | RED:
                continue
        elif "fill=" in attrs or "dasharray" in attrs:
            continue
        x0, y0, x1, y1 = (tx + k * s[0], ty + k * s[1], tx + k * s[2], ty + k * s[3])
        segs.append(((x0, y0, x1, y1), d))
    for i, (a, da) in enumerate(segs):
        for b, db in segs[i + 1:]:
            la, lb = max(abs(a[2] - a[0]), abs(a[3] - a[1])), max(abs(b[2] - b[0]), abs(b[3] - b[1]))
            if not (0.12 * size <= la <= 0.42 * size) or abs(la - lb) > 0.05 * size:
                continue
            ca = ((a[0] + a[2]) / 2, (a[1] + a[3]) / 2)
            cb = ((b[0] + b[2]) / 2, (b[1] + b[3]) / 2)
            if abs(ca[0] - cb[0]) > 0.75 * size / 16 or abs(ca[1] - cb[1]) > 0.75 * size / 16:
                continue
            ortho = (a[0] == a[2] and b[1] == b[3]) or (a[1] == a[3] and b[0] == b[2])
            diag = a[0] != a[2] and a[1] != a[3] and b[0] != b[2] and b[1] != b[3]
            if not (ortho or diag):
                continue
            cx, cy = (ca[0] + cb[0]) / 2, (ca[1] + cb[1]) / 2
            if cx < 0.55 * size or not (cy > 0.55 * size or cy < 0.45 * size):
                continue  # only corner modifiers; a centred cross is a glyph of its own
            kind = "plus" if ortho else "x"
            drop = [t for t, d, _ in tags if d in (da, db)]
            return kind, cx, cy, drop
    return None


def mark_d(kind, cx, cy, arm):
    if kind == "plus":
        return [f"M{fmt(cx - arm)} {fmt(cy)}H{fmt(cx + arm)}", f"M{fmt(cx)} {fmt(cy - arm)}V{fmt(cy + arm)}"]
    a = arm * 0.85
    return [f"M{fmt(cx - a)} {fmt(cy - a)}L{fmt(cx + a)} {fmt(cy + a)}",
            f"M{fmt(cx + a)} {fmt(cy - a)}L{fmt(cx - a)} {fmt(cy + a)}"]


def circle(cx, cy, r):
    return (f"M{fmt(cx - r)} {fmt(cy)}A{fmt(r)} {fmt(r)} 0 1 1 {fmt(cx + r)} {fmt(cy)}"
            f"A{fmt(r)} {fmt(r)} 0 1 1 {fmt(cx - r)} {fmt(cy)}Z")


def badge(svg, size, style, name):
    if MARK in svg:
        return svg
    solid = style.startswith("solid")
    hit = find_mark(svg, size, solid)
    if not hit:
        return svg
    kind, cx, cy, drop = hit
    sw, r, gap, arm = DISC[size]
    # disc centre on the corner keyline: the disc edge sits half a pixel inside the canvas
    cx = size - r - 0.5
    cy = size - r - 0.5 if cy > size / 2 else r + 0.5
    for t in drop:
        svg = svg.replace(t, "", 1)
    head, body = svg.split(">", 1)
    body = body[: body.rindex("</svg>")]
    cut, knock = f"rc-{name}-{size}", f"rk-{name}-{size}"
    marks = mark_d(kind, cx, cy, arm)
    defs = (f'<mask id="{cut}" maskUnits="userSpaceOnUse" x="0" y="0" width="{size}" height="{size}">'
            f'<rect width="{size}" height="{size}" fill="#fff"/>'
            f'<path d="{circle(cx, cy, r + gap)}" fill="#000"/></mask>')
    # the mark is knocked out of the disc: the canvas shows through, so it reads in both themes
    fill = SOLID[kind][style == "solid_dark"] if solid else "currentColor"
    defs += (f'<mask id="{knock}" maskUnits="userSpaceOnUse" x="0" y="0" width="{size}" height="{size}">'
             f'<rect width="{size}" height="{size}" fill="#fff"/>'
             + "".join(f'<path d="{d}" stroke="#000" stroke-width="{fmt(sw)}"/>' for d in marks)
             + "</mask>")
    disc = f'<g mask="url(#{knock})"><path d="{circle(cx, cy, r)}" fill="{fill}" stroke="none" {MARK}/></g>'
    return f'{head}>{defs}<g mask="url(#{cut})">{body}</g>{disc}</svg>'


def centred(svg, size, name, style):
    """The plain plus and close glyph on the exact canvas centre, stroke kept."""
    tags = [m for m in PATH.finditer(svg)]
    if not tags or MARK in svg:
        return svg
    tx, ty, k = transform(svg)
    c = size / 2
    arm = {"plus": 0.3, "close": 0.24}[name] * size
    ds = mark_d("plus" if name == "plus" else "x", c, c, arm if name == "plus" else arm / 0.85)
    head = svg.split(">", 1)[0]
    out = []
    pairs = {}
    for m in tags:
        pairs.setdefault(m.group(1), []).append(m.group(2))
    variants = list(pairs.values())[0]  # every stroke of the glyph is drawn with the same layers
    if style.startswith("solid"):
        # one flat stroke in the mark colour instead of the two-tone tube
        col = SOLID["plus" if name == "plus" else "x"][style == "solid_dark"]
        variants = [f' stroke="{col}" stroke-width="{fmt(DISC[size][0] * 1.25)}"']
        k = 1
    for d in ds:
        for attrs in variants:
            w = re.search(r'stroke-width="([\d.]+)"', attrs)
            if w and k != 1:
                attrs = attrs.replace(w.group(0), f'stroke-width="{fmt(float(w.group(1)) * k)}"')
            out.append(f'<path d="{d}"{attrs}/>')
    return f'{head} {MARK}>' + "".join(out) + "</svg>"


# The composer's "attach" is a paper clip; the pack's roof-attach drawing is the command wall-attach.
CLIP = ("M17.25 8.75V15.75A5.25 5.25 0 0 1 6.75 15.75V6.75A3 3 0 0 1 12.75 6.75V15.25"
        "A1.5 1.5 0 0 1 9.75 15.25V8.75")
LINE_W = {16: 1.25, 20: 1.5, 24: 2, 32: 2}
SOLID_W = {16: 1.25, 24: 1.5, 32: 2}
SOLID_INK = {"solid_light": "#2F3745", "solid_dark": "#E3E8F1"}


def clip(style, size):
    k = size / 24
    sc = lambda m: fmt(float(m.group(0)) * k)  # noqa: E731
    d = re.sub(r"-?\d+(?:\.\d+)?", sc, CLIP)
    # arc flags 0/1 must stay as they are
    d = re.sub(r"A([\d.]+) ([\d.]+) 0 [\d.]+ [\d.]+", lambda m: f"A{m.group(1)} {m.group(2)} 0 0 1", d)
    if style.startswith("solid"):
        w, ink = SOLID_W[size], f' stroke="{SOLID_INK[style]}"'
    else:
        w, ink = LINE_W[size], ' stroke="currentColor"'
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}" '
            f'fill="none" stroke-width="{fmt(w)}" stroke-linecap="round" stroke-linejoin="round" data-clip="1">'
            f'<path d="{d}"{ink}/></svg>\n')


def paper_clip(root: Path) -> int:
    n = 0
    for f in sorted(root.glob("*/*/attach.svg")):
        if "data-clip" in f.read_text(encoding="utf-8"):
            continue
        f.replace(f.with_name("wall-attach.svg"))
        f.write_text(clip(f.parent.parent.name, int(f.parent.name)), encoding="utf-8", newline="")
        n += 1
    al = root / "aliases.txt"
    raw = al.read_bytes().decode("utf-8")
    eol = "\r\n" if "\r\n" in raw else "\n"
    al.write_text("".join(x + eol for x in raw.splitlines() if x != "wall-attach=attach"),
                  encoding="utf-8", newline="")
    return n


# "tune" (answer settings): the tracks ran through the knobs and the knobs touched each other,
# so the glyph read as a grid. Tracks now stop at a knob, knobs are narrower.
TRACK = re.compile(rf'<path d="M{NUM} {NUM}V{NUM}"')
KNOB = re.compile(rf'd="M{NUM} {NUM}H{NUM}V{NUM}H{NUM}Z"')


def tune(svg):
    """Idempotent: a track already split has no single "Mx yV y" path left."""
    knobs = []
    for m in {m.group(0): m for m in KNOB.finditer(svg)}.values():  # Solid draws each knob twice
        x0, y0, x1, y1 = (float(m.group(i)) for i in (1, 2, 3, 4))
        knobs.append((x0, y0, x1, y1, m.group(0)))
    if len(knobs) != 3 or not TRACK.search(svg):
        return svg
    for x0, y0, x1, y1, d in knobs:
        cx, half = (x0 + x1) / 2, (x1 - x0) * 0.375
        a, b = fmt(cx - half), fmt(cx + half)
        svg = svg.replace(d, f'd="M{a} {fmt(y0)}H{b}V{fmt(y1)}H{a}Z"')

    def split(m):
        x, ya, yb = (float(m.group(i)) for i in (1, 2, 3))
        k = next(k for k in knobs if k[0] < x < k[2])
        return f'<path d="M{fmt(x)} {fmt(ya)}V{fmt(k[1])}M{fmt(x)} {fmt(k[3])}V{fmt(yb)}"'
    return TRACK.sub(split, svg)


def main(root: Path) -> None:
    r_extra.main(root)
    n = {"badge": 0, "centred": 0, "clip": paper_clip(root)}
    for f in sorted(root.glob("*/*/*.svg")):
        style, size, name = f.parent.parent.name, int(f.parent.name), f.stem
        s = f.read_text(encoding="utf-8")
        t = centred(s, size, name, style) if name in ("plus", "close") else badge(s, size, style, name)
        t = tune(t) if name == "tune" else t
        if t != s and s.endswith("\n") and not t.endswith("\n"):
            t += "\n"
        if t != s:
            f.write_text(t, encoding="utf-8", newline="")
            n["centred" if name in ("plus", "close") else "badge"] += 1
    print(n)


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "assets/icons_r"))
