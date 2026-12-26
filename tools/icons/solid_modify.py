# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The Modify tab of the Solid style (see solid.py).

Grey is the original, blue the result or the active part, red only deleting."""
import math

from solid import arrow, glyph


def _free(g, pts, tone):
    """A polygon with slanted edges: scaled from the 32 grid, not snapped."""
    k = g.m / 32
    g.poly([(x * k, y * k) for x, y in pts], tone, snap=False)


@glyph("move")
def move(g):
    c = g.m / 2
    s, h, t = {16: (1, 3, 1), 20: (1, 4, 1), 24: (2, 5, 2), 32: (2, 6, 2)}[g.m]
    a, b = t, h
    # one quarter, then turned three times: the arrows cannot differ
    q = [(c - s, c - s), (c - s, a + b), (c - b, a + b), (c, a), (c + b, a + b),
         (c + s, a + b), (c + s, c - s)]
    pts = []
    for _ in range(4):
        pts += q
        q = [(2 * c - y, x) for x, y in q]
    g.poly(pts, "act", snap=False)


@glyph("copy")
def copy(g):
    g.rect(3, 2, 21, 22, "body")
    g.rect(11, 10, 29, 30, "act")


def _axis(g, ends):
    x = g.m / 2
    w = 1 if g.m < 32 else 2
    x0 = x - w / 2 if w == 2 else x - 0.5
    g.path(f"M{x0} {g.s(2)}h{w}V{g.s(30)}h-{w}Z", g.tone("ink"))
    if ends:
        for y in (4, 28):
            g.disc(16, y, 2, "act")


@glyph("mirror", "mirror-draw")
def mirror(g):
    if g.m == 16:  # whole-pixel steps: a 16 px diagonal fades into the panel
        g.path("M6 3V13H1V11H2V9H3V7H4V5H5V3Z", g.tone("ink"))
        g.path("M10 3H11V5H12V7H13V9H14V11H15V13H10Z", g.tone("act"))
    else:
        g.poly([(12, 6), (12, 26), (2, 26)], "body")
        g.poly([(20, 6), (30, 26), (20, 26)], "act")
    _axis(g, g.name == "mirror-draw")


def _ring(cx, cy, ro, ri, a0, a1, half):
    """Clockwise annular arc with one arrow head at its end, as one polygon."""
    rm = (ro + ri) / 2
    step = [a0 + (a1 - a0) * i / 36 for i in range(37)]
    at = lambda r, a: (cx + r * math.cos(math.radians(a)), cy + r * math.sin(math.radians(a)))
    end = math.radians(a1)
    tang = (-math.sin(end), math.cos(end))
    base = at(rm, a1)
    tip = (base[0] + tang[0] * half, base[1] + tang[1] * half)
    return [at(ro, a) for a in step] + [at(rm + half, a1), tip, at(rm - half, a1)] + [at(ri, a) for a in step[::-1]]


@glyph("rotate")
def rotate(g):
    cx, cy, ro, ri, half = {16: (8, 9, 6, 4, 3), 20: (10, 11, 8, 6, 4), 24: (12, 13.5, 9, 6, 4.5),
                            32: (16, 18, 12, 8, 6)}[g.m]
    g.poly(_ring(cx, cy, ro, ri, 0, 270, half), "act", snap=False)
    g.disc(16, cy * 32 / g.m, 3, "ink")


@glyph("array")
def array(g):
    for x, y, tone in ((3, 3, "body"), (19, 3, "soft"), (3, 19, "soft"), (19, 19, "soft")):
        g.rect(x, y, x + 10, y + 10, tone)


@glyph("align")
def align(g):
    g.rect(3, 2, 5, 30, "ink", radius=False)
    g.rect(5, 6, 29, 14, "body")
    g.rect(5, 18, 21, 26, "act")


@glyph("trim-extend")
def trim(g):
    g.poly([(4, 8), (24, 8), (24, 28), (16, 28), (16, 16), (4, 16)], "act")
    g.rect(26, 8, 30, 16, "faded", radius=False)
    g.rect(16, 2, 24, 6, "faded", radius=False)


@glyph("extend")
def extend(g):
    g.rect(24, 2, 28, 30, "ink", radius=False)
    g.poly(arrow((24, 16), (1, 0), 8, 8, 3, 20), "act")


@glyph("offset")
def offset(g):
    # the same L twice, 6 units apart on both legs
    g.poly([(2, 2), (8, 2), (8, 24), (30, 24), (30, 30), (2, 30)], "body")
    g.poly([(14, 2), (20, 2), (20, 12), (30, 12), (30, 18), (14, 18)], "act")


@glyph("split")
def split(g):
    g.rect(2, 11, 12, 21, "body")
    g.rect(20, 11, 30, 21, "body")
    g.rect(14, 3, 18, 29, "act", radius=False)


@glyph("scale")
def scale(g):
    g.rect(2, 16, 16, 30, "body")
    a = arrow((0, 0), (1, 0), 7, 8, 2.6, 16)  # stops short of the box
    k = math.sqrt(0.5)
    tip = (29, 3)
    g.poly([(tip[0] + (x + y) * k, tip[1] + (y - x) * k) for x, y in a], "act")


def _pin(g, tone, dx=0):
    dy = 2 if g.m == 16 else 0  # the thin point does not count as ink at 16 px
    g.poly([(x + dx, y + dy) for x, y in [(8, 2), (24, 2), (24, 6), (20, 6), (20, 14), (26, 18), (26, 22),
                                     (6, 22), (6, 18), (12, 14), (12, 6), (8, 6)]], tone)
    _free(g, [(14 + dx, 22 + dy), (18 + dx, 22 + dy), (16 + dx, 31 + dy)], "ink")


@glyph("pin")
def pin(g):
    _pin(g, "act")


def _cross(cx, cy, arm, w):
    """An x as one polygon."""
    k = math.sqrt(0.5)
    plus = [(-w, -arm), (w, -arm), (w, -w), (arm, -w), (arm, w), (w, w), (w, arm), (-w, arm), (-w, w),
            (-arm, w), (-arm, -w), (-w, -w)]
    return [(cx + (x - y) * k, cy + (x + y) * k) for x, y in plus]


@glyph("unpin")
def unpin(g):
    _pin(g, "body", -5)
    _free(g, _cross(26, 7, 5, 1.6), "ink")


@glyph("delete")
def delete(g):
    g.poly([(11, 2), (21, 2), (21, 6), (28, 6), (28, 10), (4, 10), (4, 6), (11, 6)], "red")
    g.poly([(6, 12), (26, 12), (24, 30), (8, 30)], "red")
    if not g.small:
        hole = "#5A1712" if g.dark else "#FFFFFF"
        for x in (12, 18):
            x0, x1, y0, y1 = g.s(x), g.s(x + 2), g.s(16), g.s(26)
            g.path(f"M{x0} {y0}H{x1}V{y1}H{x0}Z", hole)


@glyph("join")
def join(g):
    g.poly([(2, 2), (20, 2), (20, 12), (30, 12), (30, 30), (12, 30), (12, 20), (2, 20)], "joined")


@glyph("cut-geom")
def cut_geom(g):
    g.poly([(2, 2), (22, 2), (22, 12), (12, 12), (12, 22), (2, 22)], "body")
    g.rect(14, 14, 30, 30, "frame")


def _board(g, x0, y0, x1, y1):
    g.rect(x0, y0 + 2, x1, y1, "body")
    mid = (x0 + x1) / 2
    g.rect(mid - 6, y0 - 2, mid + 6, y0 + 6, "ink")


@glyph("paste")
def paste(g):
    _board(g, 3, 4, 23, 28)
    g.rect(13, 14, 29, 30, "act")


@glyph("clip-copy")
def clip_copy(g):
    _board(g, 6, 4, 26, 30)
    g.poly(arrow((16, 26), (0, 1), 8, 8, 3, 14), "act")


@glyph("cut")
def cut(g):
    w = {16: 1.5, 20: 2, 24: 2, 32: 3}[g.m]
    k = g.m / 32
    p = lambda *v: [(x * k, y * k) for x, y in v]
    ring = lambda cx: p(*[(cx + 4.5 * math.cos(a * math.pi / 12), 25 + 4.5 * math.sin(a * math.pi / 12))
                          for a in range(25)])
    g.line([p((8, 3), (21, 21)), p((24, 3), (11, 21)), ring(8), ring(24)], "ink", w)


@glyph("match")
def match(g):
    k = math.sqrt(0.5)
    # u runs from the glass tip up to the rubber bulb, v across
    at = lambda pts: [(17 + (u + v) * k, 15 + (v - u) * k) for u, v in pts]
    _free(g, at([(-14, -1), (-10, -3), (4, -3), (4, 3), (-10, 3), (-14, 1)]), "body")
    _free(g, at([(3, -7), (7, -7), (7, 7), (3, 7)]), "ink")
    _free(g, at([(7, -3), (10, -5), (15, -5), (17, -2), (17, 2), (15, 5), (10, 5), (7, 3)]), "ink")
    drop = [(5 + 3 * math.cos(math.radians(a)), 28 + 3 * math.sin(math.radians(a))) for a in range(-30, 211, 20)]
    _free(g, drop + [(5, 22)], "act")


def _pair(g):
    g.rect(7, 7, 18, 18, "body")
    g.rect(14, 14, 25, 25, "act")


@glyph("group")
def group(g):
    g.rect(2, 2, 30, 30, "frame")
    _pair(g)


@glyph("ungroup")
def ungroup(g):
    g.rect(2, 2, 14, 14, "body")
    g.rect(18, 18, 30, 30, "act")
    g.poly([(20, 2), (30, 2), (30, 12), (28, 12), (28, 4), (20, 4)], "ink")
    g.poly([(12, 30), (2, 30), (2, 20), (4, 20), (4, 28), (12, 28)], "ink")


def _eye(g, lids, pupil, ring=None):
    top = []
    for i in range(25):
        x = -14 + 28 * i / 24
        top.append((16 + x, 16 - 10 * (1 - (x / 14) ** 2)))
    _free(g, top + [(x, 32 - y) for x, y in top[-2:0:-1]], lids)
    if ring:
        g.disc(16, 16, 7, ring)
    g.disc(16, 16, 4, pupil)


@glyph("hide")
def hide(g):
    _eye(g, "body", "ink")
    r = math.sqrt(0.5)
    bar = [(-18, -1.8), (18, -1.8), (18, 1.8), (-18, 1.8)]
    _free(g, [(16 + (x + y) * r, 16 + (y - x) * r) for x, y in bar], "ink")


@glyph("reveal")
def reveal(g):
    _eye(g, "act_rim" if g.small else "act", "ink", ring="paper")


@glyph("isolate")
def isolate(g):
    for dx, dy in ((0, 0), (1, 0), (0, 1), (1, 1)):
        x, y = (30 if dx else 2), (30 if dy else 2)
        u, v = (-1 if dx else 1), (-1 if dy else 1)
        g.poly([(x, y), (x + 8 * u, y), (x + 8 * u, y + 2 * v), (x + 2 * u, y + 2 * v), (x + 2 * u, y + 8 * v),
                (x, y + 8 * v)], "ink")
    g.rect(10, 10, 22, 22, "act")


@glyph("measure")
def measure(g):
    g.rect(2, 10, 30, 22, "body")
    for x in (8, 14, 20) if g.small else (6, 11, 16, 21, 26):
        x0 = x if not g.small else x + 1
        g.rect(x0, 10, x0 + 2, 17 if x0 in (16, 15) else 15, "ink", radius=False)


@glyph("swap-type")
def swap_type(g):
    g.poly(arrow((30, 9), (1, 0), 7, 7, 3, 26), "act")
    g.poly(arrow((2, 23), (-1, 0), 7, 7, 3, 26), "body" if not g.small else "ink")


def _cursor(g, x, y):
    g.poly([(x, y), (x + 14, y + 9), (x + 8, y + 10), (x + 11, y + 16), (x + 7, y + 18), (x + 4, y + 12),
            (x, y + 16)], "ink")


@glyph("select-similar")
def select_similar(g):
    g.rect(2, 2, 14, 14, "body")
    g.rect(18, 2, 30, 14, "act")
    g.rect(2, 18, 14, 30, "act")
    _cursor(g, 16, 12)


@glyph("filter")
def filter_(g):
    g.poly([(2, 4), (30, 4), (20, 16), (20, 26), (12, 30), (12, 16)], "body")


@glyph("why")
def why(g):
    g.poly([(2, 2), (30, 2), (30, 24), (14, 24), (6, 30), (8, 24), (2, 24)], "body")
    question(g, -3)


def question(g, lift=0):
    k = g.m / 32
    w = {16: 1.5, 20: 2, 24: 2.5, 32: 3}[g.m]
    q = [(x, y + lift) for x, y in
         [(12, 12), (13, 9), (16, 8), (19, 9), (20, 12), (19, 15), (16, 17), (16, 19)]]
    g.line([[(x * k, y * k) for x, y in q]], "ink", w)
    g.path(f"M{16 * k - w / 2} {(24 + lift) * k - w / 2}h{w}v{w}h-{w}Z", g.tone("ink"))
