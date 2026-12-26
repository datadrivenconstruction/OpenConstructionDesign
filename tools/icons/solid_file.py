# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""File menu, quick access bar and the file formats of the Solid style (see solid.py).

A format is one page with a band that spells it; the arrow above says out (up) or in (down).
"New" is a plus and "edit" a pencil, always in the bottom right corner."""
import math

from solid import CONTOUR, TONES, arrow, glyph, inset, poly_d
from solid_modify import _cross, _free, _ring

# a white sheet needs its contour on the light panel, unlike the plain "paper" highlight
TONES.setdefault("sheet", TONES["paper"])
CONTOUR.setdefault("sheet", "ink")


def box(x0, y0, x1, y1):
    return [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]


def many(g, tone, polys):
    """Several shapes of one tone as one element (two with a contour); 32-grid points."""
    shapes = [g.pts(p) for p in polys]
    rim = CONTOUR.get(tone)
    if rim:
        g.path("".join(poly_d(p) for p in shapes), g.tone(rim))
        shapes = [inset(p, 1) for p in shapes]
    g.path("".join(poly_d(p) for p in shapes), g.tone(tone))


def free(g, pts, tone):
    """A slanted or round polygon on the 32 grid: scaled, not snapped."""
    _free(g, pts, tone)


def circle(cx, cy, r, n=28, a0=0, a1=360):
    return [(cx + r * math.cos(math.radians(a0 + (a1 - a0) * i / n)),
             cy + r * math.sin(math.radians(a0 + (a1 - a0) * i / n))) for i in range(n + 1 if a1 - a0 < 360 else n)]


def stroke(g, tone, *lines, w=None):
    k = g.m / 32
    w = w or {16: 1.5, 20: 2, 24: 2, 32: 3}[g.m]
    g.line([[(x * k, y * k) for x, y in p] for p in lines], tone, w)


# ---- corner badges -------------------------------------------------------
def plus(g):
    t = {16: 2, 20: 2, 24: 2, 32: 4}[g.m]
    x = y = g.s(23)
    a = g.s(30) - x
    g.path(f"M{x - t / 2} {y - a}h{t}V{y - t / 2}H{x + a}v{t}H{x + t / 2}V{y + a}h-{t}V{y + t / 2}"
           f"H{x - a}v-{t}H{x - t / 2}Z", g.tone("act"))


def pencil(g, x=15, y=31, size=1.0, tone="act"):
    """Tip at (x, y), body up and to the right."""
    k = math.sqrt(0.5) * size
    at = lambda pts: [(x + (u + v) * k, y + (v - u) * k) for u, v in pts]
    free(g, at([(0, 0), (6, -3.6), (17, -3.6), (17, 3.6), (6, 3.6)]), tone)
    if not g.small:
        free(g, at([(0, 0), (4.5, -2.7), (4.5, 2.7)]), "ink")


# ---- pages ---------------------------------------------------------------
PIXELS = {
    "I": ["1", "1", "1", "1", "1"], "F": ["111", "100", "110", "100", "100"],
    "C": ["111", "100", "100", "100", "111"], "4": ["101", "101", "111", "001", "001"],
    "X": ["101", "101", "010", "101", "101"], "2": ["111", "001", "111", "100", "111"],
    "3": ["111", "001", "111", "001", "111"], "G": ["111", "100", "101", "101", "111"],
    "L": ["100", "100", "100", "100", "111"], "B": ["110", "101", "110", "101", "110"],
    "S": ["111", "100", "111", "001", "111"], "T": ["111", "010", "010", "010", "010"],
    "O": ["111", "101", "101", "101", "111"], "J": ["001", "001", "001", "101", "111"],
    "P": ["111", "101", "111", "100", "100"], "D": ["110", "101", "101", "101", "110"],
    "A": ["010", "101", "111", "101", "101"],
    "l": ["10", "10", "10", "10", "11"],
    "M": ["10001", "11011", "10101", "10001", "10001"],
    "W": ["10001", "10001", "10101", "11011", "10001"],
}


def letters(g, word, cy):
    """Pixel letters centred on the row `cy` (master pixels), in the panel colour."""
    u = {16: 1, 20: 1, 24: 1.5, 32: 2}[g.m]
    wide = sum(len(PIXELS[c][0]) for c in word) + len(word) - 1
    x = round((g.m - wide * u) / 2)
    y = round(cy - 2.5 * u)
    d = ""
    for c in word:
        for row, bits in enumerate(PIXELS[c]):
            for col, on in enumerate(bits):
                if on == "1":
                    d += f"M{x + col * u:g} {y + row * u:g}h{u:g}v{u:g}h-{u:g}Z"
        x += (len(PIXELS[c][0]) + 1) * u
    g.path(d, "#FFFFFF" if not g.dark else "#10151F")


def band_page(g, word, tone):
    """The page of a format; its top half stays free for the mark."""
    g.poly([(6, 2), (21, 2), (26, 7), (26, 18), (6, 18)], "sheet")
    m = g.m
    top, bottom = {16: (8, 15), 20: (10, 19), 24: (12, 23), 32: (16, 30)}[m]
    e = 1 if m == 32 else 0  # a free pixel at the sides
    g.path(f"M{e} {top}H{m - e}V{bottom}H{e}Z", g.tone(tone))
    letters(g, word, (top + bottom) / 2)


def mark(g, kind):
    """The mark in the free half of a format page."""
    top = {16: 2, 20: 2, 24: 3, 32: 4}[g.m]
    low = {16: 7, 20: 9, 24: 11, 32: 15}[g.m]
    c, h = g.m / 2, low - top
    half = {16: 3, 20: 4, 24: 5, 32: 6}[g.m]
    stem = {16: 1, 20: 1, 24: 1.5, 32: 2}[g.m]
    head = {16: 3, 20: 4, 24: 4, 32: 6}[g.m]
    if kind in ("up", "down"):
        tip, way = ((c, top), (0, -1)) if kind == "up" else ((c, low), (0, 1))
        g.poly(arrow(tip, way, half, head, stem, h), "ink", snap=False)
    elif kind == "delta":  # plus over minus: rows added and removed
        t = {16: 1, 20: 1, 24: 2, 32: 2}[g.m]
        a = {16: 2, 20: 3, 24: 3.5, 32: 4.5}[g.m]
        x, y = c - t / 2, top + a - t / 2
        g.path(f"M{x:g} {top}h{t}V{y:g}H{c + a:g}v{t}H{x + t:g}V{top + 2 * a:g}h-{t}V{y + t:g}H{c - a:g}v-{t}H{x:g}Z"
               f"M{c - a:g} {low - t}H{c + a:g}V{low}H{c - a:g}Z", g.tone("ink"))
    else:  # sync: two arrows passing each other
        for y, way, x in ((top + h * 0.25, 1, c + half + stem), (top + h * 0.8, -1, c - half - stem)):
            g.poly(arrow((x, y), (way, 0), head * 0.55, head * 0.7, stem / 2 + 0.1, 2 * (half + stem)), "ink",
                   snap=False)


def _format(name, word, kind):
    def draw(g):
        # what comes in wears a dark band, so in and out differ before the arrow is read
        band_page(g, word, "ink" if kind == "down" else "act")
        mark(g, kind)

    glyph(name)(draw)


for _name, _word, _kind in (
        ("ifc-out", "IFC", "up"), ("ifc-out-4", "IFC4", "up"), ("ifc-out-4x3", "4X3", "up"),
        ("ifc-out-2x3", "2X3", "up"), ("ifc-delta", "IFC", "delta"), ("gltf-out", "GLB", "up"),
        ("stl-out", "STL", "up"), ("obj-out", "OBJ", "up"), ("step-out", "STP", "up"), ("3mf-out", "3MF", "up"),
        ("pdf-out", "PDF", "up"), ("pdf", "PDF", "down"), ("dxf-out", "DWG", "up"), ("cad", "CAD", "down"),
        ("gbxml-out", "XML", "up"), ("idf-out", "IDF", "up"), ("xlsx-out", "XlSX", "up"),
        ("xlsx-in", "XlSX", "down"), ("xlsx-sync", "XlSX", "sync"), ("xlsx-delta", "XlSX", "delta")):
    _format(_name, _word, _kind)


@glyph("render-out")
def render_out(g):
    g.rect(2, 8, 24, 30, "sheet")
    g.poly([(4, 28), (11, 17), (15, 23), (18, 20), (22, 28)], "act")
    g.disc(17, 14, 3, "ink")
    free(g, _spin(arrow((0, 0), (1, 0), 6, 6, 2.2, 13), (30, 2)), "act")


def _spin(pts, tip, deg=-45):
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    return [(tip[0] + x * c - y * s, tip[1] + x * s + y * c) for x, y in pts]


@glyph("import")
def import_(g):
    g.poly([(2, 18), (8, 18), (8, 24), (24, 24), (24, 18), (30, 18), (30, 30), (2, 30)], "body")
    g.poly(arrow((16, 20), (0, 1), 9, 9, 3, 18), "act")


# ---- documents -----------------------------------------------------------
@glyph("file-new")
def file_new(g):
    g.poly([(2, 2), (16, 2), (24, 10), (24, 30), (2, 30)], "sheet")
    g.badge("plus")


@glyph("open")
def open_(g):
    g.poly([(2, 5), (13, 5), (16, 9), (27, 9), (27, 27), (2, 27)], "body")
    g.poly([(8, 15), (30, 15), (25, 27), (2, 27)], "act")


DISK = [(3, 3), (24, 3), (29, 8), (29, 29), (3, 29)]


def disk(g, pts=DISK, tone="act", label=True):
    g.poly(pts, tone)
    g.rect(9, 4 if g.small else 5, 22, 12, "sheet", radius=False)
    if label:
        g.rect(8, 18, 24, 28 if g.m < 24 else 29, "sheet", radius=False)


@glyph("save")
def save(g):
    disk(g)


@glyph("save-as")
def save_as(g):
    g.poly([(2, 2), (21, 2), (26, 7), (26, 13), (14, 26), (2, 26)], "act")
    g.rect(7, 4, 18, 11, "sheet", radius=False)
    g.rect(6, 16, 15, 26, "sheet", radius=False)
    pencil(g, 16, 31, 1.05, "ink")


@glyph("autosave")
def autosave(g):
    g.poly([(2, 2), (21, 2), (26, 7), (26, 14), (14, 14), (14, 26), (2, 26)], "body")
    g.rect(7, 4, 18, 11, "sheet", radius=False)
    g.disc(22, 22, 9, "act")
    stroke(g, "sheet", [(22, 16), (22, 22), (27, 22)], w={16: 1.5, 20: 1.5, 24: 2, 32: 2.5}[g.m])


# ---- history -------------------------------------------------------------
def _turn(g, flip):
    """A u-turn arrow pointing left (undo); mirrored for redo."""
    if g.small:  # its own drawing: a thin turn with an open eye
        pts = [(2, 10), (10, 2), (10, 8), (22, 8), (30, 14), (30, 22), (22, 28), (10, 28), (10, 24), (22, 24),
               (26, 20), (26, 16), (22, 12), (10, 12), (10, 18)]
    else:
        pts = [(2, 12), (12, 3), (12, 9), (20, 9)] + circle(20, 18, 9, 14, -90, 90)[1:] + [(10, 27), (10, 21), (20, 21)]
        pts += circle(20, 18, 3, 8, 90, -90)[1:] + [(12, 15), (12, 21)]
    if flip:
        pts = [(32 - x, y) for x, y in pts][::-1]
    g.poly(pts, "act")


@glyph("undo")
def undo(g):
    _turn(g, False)


@glyph("redo")
def redo(g):
    _turn(g, True)


@glyph("history")
def history(g):
    k = g.m / 32
    half = {16: 3.5, 20: 3.5, 24: 4, 32: 4}[g.m]
    pts = _ring(16, 16, 14, 10, -130, 150, half)
    g.poly([(x * k, y * k) for x, y in pts], "act", snap=False)
    stroke(g, "ink", [(16, 9), (16, 17), (22, 17)])


@glyph("select-all")
def select_all(g):
    a, b, t = 2, 30, 3 if g.small else 2.5
    seg = []
    for x0, x1 in ((a, 9), (13, 19), (23, b)):
        seg += [box(x0, a, x1, a + t), box(x0, b - t, x1, b)]
    for y0, y1 in ((a + t, 9), (13, 19), (23, b - t)):
        seg += [box(a, y0, a + t, y1), box(b - t, y0, b, y1)]
    many(g, "ink", seg)
    g.rect(8, 8, 18, 18, "act")
    g.disc(21, 21, 5, "act")


@glyph("settings")
def settings(g):
    teeth = 8 if not g.small else 6
    pts = []
    for i in range(teeth):
        a = 360 * i / teeth - 90
        step = 360 / teeth
        for d, r in ((-0.30, 10), (-0.18, 14.5), (0.18, 14.5), (0.30, 10)):
            pts.append((16 + r * math.cos(math.radians(a + d * step)), 16 + r * math.sin(math.radians(a + d * step))))
    free(g, pts, "ink")
    g.disc(16, 16, 5, "sheet")
