# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The Annotate tab of the Solid style (see solid.py), and the shapes it shares with the View tab.

Coordinates are on the 32 grid; 16 and 20 px take their own numbers where `g.small` says so."""
import math

from solid import arrow, glyph, inset, poly_d, rect_d
from solid_modify import _free


# ---- shared shapes ------------------------------------------------------
def box_d(g, x0, y0, x1, y1, r=0, grow=0):
    """A snapped rectangle; `grow` moves its sides outwards by pixels of the master."""
    return rect_d(g.s(x0) - grow, g.s(y0) - grow, g.s(x1) + grow, g.s(y1) + grow, r)


def fill(g, tone, boxes, extra=""):
    """Several rectangles as one element."""
    g.path("".join(box_d(g, *b) for b in boxes), g.tone(tone), extra)


def card(g, x0, y0, x1, y1, tone="paper"):
    """A sheet, window or panel: 1 px ink contour around `tone`."""
    g.path(box_d(g, x0, y0, x1, y1, g.r), g.tone("ink"))
    g.path(box_d(g, x0, y0, x1, y1, g.r - 1, -1), g.tone(tone))


def ring(g, cx, cy, ro, ri, tone):
    """A flat annulus about a point of the 32 grid."""
    k = g.m / 32
    d = "".join(rect_d((cx - r) * k, (cy - r) * k, (cx + r) * k, (cy + r) * k, r * k) for r in (ro, ri))
    g.path(d, g.tone(tone), ' fill-rule="evenodd"')


def dot(g, cx, cy, r, tone):
    k = g.m / 32
    g.path(rect_d((cx - r) * k, (cy - r) * k, (cx + r) * k, (cy + r) * k, r * k), g.tone(tone))


def bar(g, a, b, width, tone):
    """A straight bar between two points, filled."""
    (x0, y0), (x1, y1) = a, b
    n = math.hypot(x1 - x0, y1 - y0)
    u, v = -(y1 - y0) / n * width / 2, (x1 - x0) / n * width / 2
    _free(g, [(x0 + u, y0 + v), (x1 + u, y1 + v), (x1 - u, y1 - v), (x0 - u, y0 - v)], tone)


def plus_pts(cx, cy, arm, w):
    return [(cx - w, cy - arm), (cx + w, cy - arm), (cx + w, cy - w), (cx + arm, cy - w), (cx + arm, cy + w),
            (cx + w, cy + w), (cx + w, cy + arm), (cx - w, cy + arm), (cx - w, cy + w), (cx - arm, cy + w),
            (cx - arm, cy - w), (cx - w, cy - w)]


def new_badge(g):
    """The plus of every "new" glyph: top right."""
    g.poly(plus_pts(24, 8, 8 if g.small else 7, 2 if g.small else 2.2), "act")


def spark(cx, cy, r):
    w = r * 0.3
    return [(cx, cy - r), (cx + w, cy - w), (cx + r, cy), (cx + w, cy + w), (cx, cy + r), (cx - w, cy + w),
            (cx - r, cy), (cx - w, cy - w)]


def double_arrow(x0, x1, y, half, head, shaft):
    return [(x0, y), (x0 + head, y - half), (x0 + head, y - shaft), (x1 - head, y - shaft), (x1 - head, y - half),
            (x1, y), (x1 - head, y + half), (x1 - head, y + shaft), (x0 + head, y + shaft), (x0 + head, y + half)]


# ---- dimensions: ink witness lines, a blue dimension line ----------------
def _dim(g, top, bottom, y):
    fill(g, "ink", [(2, top, 4, bottom), (28, top, 30, bottom)])
    g.poly(double_arrow(4, 28, y, 6 if g.small else 5, 6 if g.small else 7, 2 if g.small else 1.6), "act")


@glyph("dimension")
def dimension(g):
    _dim(g, 6, 26, 16)


@glyph("dim-auto")
def dim_auto(g):
    _dim(g, 14, 30, 22)
    _free(g, spark(16, 9, 8), "act")


@glyph("dim-chain")
def dim_chain(g):
    """One blue run through three witness lines, a node at each."""
    fill(g, "ink", [(2, 6, 4, 26), (28, 6, 30, 26)])
    fill(g, "act", [(4, 14, 28, 18)])
    fill(g, "ink", [(14, 6, 18, 26)])
    if not g.small:
        for x in (5, 16, 27):
            dot(g, x, 16, 3.5, "act")


@glyph("dim-angular")
def dim_angular(g):
    g.poly([(2, 28), (20, 2), (24, 2), (8, 24), (30, 24), (30, 28)], "ink")
    at = lambda r, a: (3 + r * math.cos(math.radians(a)), 27 - r * math.sin(math.radians(a)))
    step = [8 + i * 4 for i in range(12)]
    outer, inner = (23, 18) if g.small else (22, 19)
    _free(g, [at(outer, a) for a in step] + [at(inner, a) for a in step[::-1]], "act")


@glyph("dim-radial")
def dim_radial(g):
    g.disc(16, 16, 14, "soft")
    a = arrow((0, 0), (1, 0), 8, 7, 2.6 if g.small else 2.2, 14)
    k = math.sqrt(0.5)
    _free(g, [(26 + (x + y) * k, 6 + (y - x) * k) for x, y in a], "act")
    dot(g, 16, 16, 3.5, "ink")


# ---- spot marks ----------------------------------------------------------
@glyph("spot-elev")
def spot_elev(g):
    """The level mark: a triangle standing on its line, with a shelf for the value."""
    fill(g, "ink", [(2, 24, 30, 28), (12, 6, 30, 10)])
    _free(g, [(2, 6), (22, 6), (12, 24)], "act")


@glyph("spot-coord")
def spot_coord(g):
    fill(g, "ink", [(15, 1, 17, 31), (1, 15, 31, 17)])
    ring(g, 16, 16, 10, 6 if g.small else 7, "act")


# ---- text, tags, leaders -------------------------------------------------
@glyph("text")
def text(g):
    g.poly([(4, 2), (28, 2), (28, 10), (24, 10), (24, 8), (18, 8), (18, 26), (22, 26), (22, 30), (10, 30),
            (10, 26), (14, 26), (14, 8), (8, 8), (8, 10), (4, 10)], "act")


def _tag(g, dx, dy, k, tone, hole=True):
    pts = [(2, 16), (10, 6), (30, 6), (30, 26), (10, 26)]
    g.poly([(dx + x * k, dy + y * k) for x, y in pts], tone)
    if hole:
        dot(g, dx + 10.5 * k, dy + 16 * k, 3.2 * k if g.small else 2.8 * k, "paper")


@glyph("tag")
def tag(g):
    _tag(g, 0, 0, 1, "act")


@glyph("tag-all")
def tag_all(g):
    for dy, tone in ((-1, "body"), (13, "act")):
        g.poly([(2, dy + 9), (10, dy + 2), (30, dy + 2), (30, dy + 16), (10, dy + 16)], tone)
        dot(g, 10, dy + 9, 2.6, "paper" if tone == "act" else "ink")


@glyph("leader")
def leader(g):
    tone = "act_rim" if g.small else "act"
    w = 4 if g.small else 3.4
    _free(g, [(2, 30), (4, 15), (8, 19), (16, 2), (30, 2), (30, 2 + w), (19, 2 + w), (12, 22), (17, 28)], tone)


@glyph("numbering")
def numbering(g):
    g.rect(4, 2, 28, 30, "act")
    if g.small:
        fill(g, "paper", [(14, 8, 18, 24), (10, 10, 14, 12)])
    else:
        g.poly([(14, 7), (19, 7), (19, 22), (22, 22), (22, 25), (11, 25), (11, 22), (14, 22), (14, 12),
                (11, 14), (10, 11)], "paper")


# ---- 2D detail symbols ---------------------------------------------------
@glyph("detail-comp")
def detail_comp(g):
    g.poly([(4, 2), (28, 2), (28, 10), (20, 10), (20, 22), (28, 22), (28, 30), (4, 30), (4, 22), (12, 22),
            (12, 10), (4, 10)], "soft")
    if not g.small:
        for y in (6, 26):
            fill(g, "act", [(8, y - 1, 24, y + 1)])


@glyph("region")
def region(g):
    g.rect(2, 4, 30, 28, "soft")
    w = 4 if g.small else 3
    k = g.m / 32
    d = ""
    for c in (20, 34, 48) if g.small else (18, 29, 40, 51):
        # the strip x + y = c .. c + w, clipped to the inside of the square
        pts = [(4, 6), (28, 6), (28, 26), (4, 26)]
        for sign, lim in ((1, c), (-1, -(c + w))):
            out = []
            for a, b in zip(pts, pts[1:] + pts[:1]):
                fa, fb = sign * (a[0] + a[1]) - lim, sign * (b[0] + b[1]) - lim
                if fa >= 0:
                    out.append(a)
                if fa * fb < 0:
                    t = fa / (fa - fb)
                    out.append((a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t))
            pts = out
        if pts:
            d += poly_d([(x * k, y * k) for x, y in pts])
    g.path(d, g.tone("act"))


@glyph("detail-line")
def detail_line(g):
    bar(g, (7, 25), (25, 7), 4 if g.small else 3, "act")
    g.rect(2, 22, 10, 30, "body")
    g.rect(22, 2, 30, 10, "body")


def _scallops(cx, cy, rx, ry, n, bulge):
    """A closed run of `n` outward arcs on an ellipse, as a polygon."""
    pts = []
    for i in range(n):
        a0, a1 = (2 * math.pi * (i + j) / n for j in (0, 1))
        p = (cx + rx * math.cos(a0), cy + ry * math.sin(a0))
        q = (cx + rx * math.cos(a1), cy + ry * math.sin(a1))
        am = (a0 + a1) / 2
        nx, ny = math.cos(am) / rx, math.sin(am) / ry
        ln = math.hypot(nx, ny)
        for t in (0, 0.2, 0.4, 0.6, 0.8):
            b = bulge * math.sin(math.pi * t)
            pts.append((p[0] + (q[0] - p[0]) * t + nx / ln * b, p[1] + (q[1] - p[1]) * t + ny / ln * b))
    return pts


@glyph("cloud")
def cloud(g):
    """A revision cloud: a blue scalloped band around an empty middle."""
    k = g.m / 32
    n, bulge, band = (6, 4.6, 2) if g.small else (8, 3.6, 2)
    pts = _scallops(16, 16, 11.5 if g.small else 12, 9 if g.small else 9.5, n, bulge)
    xs, ys = zip(*pts)
    dx, dy = 16 - (min(xs) + max(xs)) / 2, 16 - (min(ys) + max(ys)) / 2
    p = [((x + dx) * k, (y + dy) * k) for x, y in pts]
    g.path(poly_d(p), g.tone("act_rim" if g.small else "act"))
    g.path(poly_d(inset(p, band)), g.tone("paper"))


@glyph("legend")
def legend(g):
    card(g, 2, 2, 30, 30)
    fill(g, "act", [(6, 6, 12, 12), (6, 20, 12, 26)])
    if g.small:
        fill(g, "ink", [(16, 8, 26, 10), (16, 22, 26, 24), (16, 14, 26, 18), (6, 14, 12, 18)])
    else:
        fill(g, "soft", [(6, 13, 12, 19)])
        fill(g, "ink", [(16, 8, 26, 10), (16, 15, 26, 17), (16, 22, 26, 24)])


@glyph("to-detail")
def to_detail(g):
    """A marked region called out into an enlarged bubble."""
    g.rect(2, 2, 14, 14, "frame")
    bar(g, (10, 10), (18, 18), 3, "ink")
    g.disc(20, 20, 10, "soft")
    fill(g, "act", [(14, 18, 26, 22)] if g.small else [(14, 17, 26, 19), (14, 21, 22, 23)])
