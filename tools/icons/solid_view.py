# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The View tab of the Solid style (see solid.py).

Families share a base: building views, the visual-style cube, the sheet, the window, the magnifier."""
import math

from solid import arrow, glyph, poly_d
from solid_annotate import bar, box_d, card, dot, fill, new_badge, plus_pts, spark
from solid_modify import _free, _ring


def _k(g, pts):
    return poly_d([(x * g.m / 32, y * g.m / 32) for x, y in pts])


def _edges(g, segs, tone, w):
    d = "".join(_k(g, _bar_pts(a, b, w)) for a, b in segs)
    g.path(d, g.tone(tone))


def _bar_pts(a, b, w):
    n = math.hypot(b[0] - a[0], b[1] - a[1])
    u, v = -(b[1] - a[1]) / n * w / 2, (b[0] - a[0]) / n * w / 2
    return [(a[0] + u, a[1] + v), (b[0] + u, b[1] + v), (b[0] - u, b[1] - v), (a[0] - u, a[1] - v)]


# ---- building views --------------------------------------------------------
@glyph("plan-view")
def plan_view(g):
    """An L-shaped floor: blue walls, one partition with a door gap."""
    g.poly([(2, 2), (18, 2), (18, 12), (30, 12), (30, 30), (2, 30)], "act")
    w = 4 if g.small else 3
    g.poly([(2 + w, 2 + w), (18 - w, 2 + w), (18 - w, 12 + w), (30 - w, 12 + w), (30 - w, 30 - w),
            (2 + w, 30 - w)], "paper")
    fill(g, "act", [(14, 18, 18, 28)] if g.small else [(14, 19, 17, 28)])


@glyph("elevation")
def elevation(g):
    g.rect(4, 2, 28, 28, "body")
    fill(g, "act", [(8, 6, 14, 12), (18, 6, 24, 12), (8, 16, 14, 22), (18, 16, 24, 28)])
    fill(g, "ink", [(1, 28, 31, 30)])


@glyph("section")
def section(g):
    """A building with the cut line through it, both ends showing the view direction."""
    g.poly([(16, 2), (26, 11), (26, 30), (6, 30), (6, 11)], "body")
    y = g.s(21)
    w = 2 if g.m < 32 else 3
    g.path(f"M{g.s(1)} {y}H{g.s(31)}V{y + w}H{g.s(1)}Z", g.tone("act"))
    for x in (1, 21):
        _free(g, [(x, 21), (x + 5, 12), (x + 10, 21)], "act")


@glyph("3d-view")
def view_3d(g):
    _free(g, [(2, 14), (8, 3), (23, 3), (30, 17), (30, 24), (15, 30), (2, 24)], "ink")
    for p, t in (([(9, 5), (22, 5), (28, 16), (15.5, 16)], "act"),
                 ([(3.5, 14), (8.5, 5.5), (14.5, 17.5), (14.5, 28), (3.5, 23)], "soft"),
                 ([(16, 18), (28.5, 18), (28.5, 23), (16, 28)], "act_rim")):
        g.path(_k(g, p), g.tone(t))


# ---- the visual-style cube ---------------------------------------------------
HEX = [(16, 1.5), (29, 8.5), (29, 23.5), (16, 30.5), (3, 23.5), (3, 8.5)]
TOP = [HEX[0], HEX[1], (16, 16), HEX[5]]
LEFT = [HEX[5], (16, 16), HEX[3], HEX[4]]
RIGHT = [(16, 16), HEX[1], HEX[2], HEX[3]]
FRONT_EDGES = [(HEX[5], (16, 16)), (HEX[1], (16, 16)), ((16, 16), HEX[3])]
BACK_EDGES = [(HEX[4], (16, 16)), (HEX[2], (16, 16)), ((16, 16), HEX[0])]
RIM = list(zip(HEX, HEX[1:] + HEX[:1]))


def _hexagon(g, tone):
    _free(g, HEX, tone)


def _inner(g, pts, by=None):
    by = by or (1.1 if g.m < 32 else 1.0)
    px = 32 / g.m * by
    s = 1 - px / 12.5
    return [(16 + (x - 16) * s, 16 + (y - 16) * s) for x, y in pts]


def _cube(g, top, left, right, rim="ink"):
    _hexagon(g, rim)
    for p, t in ((TOP, top), (LEFT, left), (RIGHT, right)):
        g.path(_k(g, _inner(g, p)), g.tone(t))


@glyph("style-shaded")
def style_shaded(g):
    _cube(g, "soft", "act", "act_rim", rim="act_rim")


@glyph("style-plain")
def style_plain(g):
    """No edges at all: three greys."""
    for p, t in ((TOP, "body"), (LEFT, "faded"), (RIGHT, "ink")):
        _free(g, p, t)
    g.path(_k(g, HEX), "none", f' stroke="{g.tone("ink")}" stroke-width="1"')


@glyph("style-consistent")
def style_consistent(g):
    _cube(g, "act", "act", "act", rim="act_rim")
    short = [tuple((16 + (x - 16) * 0.7, 16 + (y - 16) * 0.7) for x, y in e) for e in FRONT_EDGES]
    _edges(g, short, "paper", 3 if g.small else 2)


@glyph("style-hidden")
def style_hidden(g):
    _hexagon(g, "ink")
    g.path(_k(g, _inner(g, HEX)), g.tone("paper"))
    _edges(g, FRONT_EDGES, "ink", 2.4 if g.small else 1.6)


@glyph("style-wire")
def style_wire(g):
    """Every edge, the far ones too: two squares and the four joints."""
    w = 1 if g.m < 24 else 2
    d = ""
    for x0, y0, x1, y1 in ((2, 10, 22, 30), (10, 2, 30, 22)):
        a, b, c, e = g.s(x0), g.s(y0), g.s(x1), g.s(y1)
        d += f"M{a} {b}H{c}V{e}H{a}ZM{a + w} {b + w}V{e - w}H{c - w}V{b + w}Z"
    g.path(d, g.tone("ink"), ' fill-rule="evenodd"')
    _edges(g, [((3, 11), (11, 3)), ((21, 11), (29, 3)), ((3, 29), (11, 21)), ((21, 29), (29, 21))], "ink",
           2.4 if g.small else 2)


@glyph("style-xray")
def style_xray(g):
    _cube(g, "soft", "soft", "soft", rim="act")
    _edges(g, FRONT_EDGES + BACK_EDGES, "act", 2.4 if g.small else 1.5)


@glyph("style-realistic")
def style_realistic(g):
    """The cube in brick."""
    hexc = {False: ("#9C5234", "#F3C9AE", "#DB8A66", "#B5623F"),
            True: ("#C98062", "#F3C9AE", "#DB8A66", "#C27452")}[bool(g.dark)]
    g.path(_k(g, HEX), hexc[0])
    for p, c in zip((TOP, LEFT, RIGHT), hexc[1:]):
        g.path(_k(g, _inner(g, p)), c)
    if not g.small:
        mortar = "".join(_k(g, _bar_pts((3.5, y), (16, y + 7), 1.2)) + _k(g, _bar_pts((16, y + 7), (28.5, y), 1.2))
                          for y in (13.5, 18.5))
        g.path(mortar, hexc[0])


def _small_cube(g, cx, cy, k, top="soft", left="act", right="act_rim"):
    move = lambda p: [(cx + (x - 16) * k, cy + (y - 16) * k) for x, y in p]
    for p, t in ((TOP, top), (LEFT, left), (RIGHT, right)):
        _free(g, move(p), t)


@glyph("section-box")
def section_box(g):
    """A clipping box: corner brackets around the solid inside."""
    a, t = 8, 2
    d = []
    for x, y, u, v in ((2, 2, 1, 1), (30, 2, -1, 1), (30, 30, -1, -1), (2, 30, 1, -1)):
        d.append([(x, y), (x + a * u, y), (x + a * u, y + t * v), (x + t * u, y + t * v), (x + t * u, y + a * v),
                  (x, y + a * v)])
    g.path("".join(poly_d(g.pts(p)) for p in d), g.tone("ink"))
    _small_cube(g, 16, 16, 0.72)


@glyph("section-caps")
def section_caps(g):
    """A cut solid: the cap on its front face is filled and hatched."""
    _cube(g, "body", "act", "faded")
    if not g.small:
        for y in (15, 20):
            _free(g, _bar_pts((5, y - 1.5), (14.5, y + 3.5), 1.6), "paper")


@glyph("vg-3d")
def vg_3d(g):
    _small_cube(g, 12, 12, 0.75, "act", "act_rim", "ink")
    for half, rise, tone in ((11, 8, "ink"), (8, 5, "paper")):
        top = [(20 - half + i * half / 6, 23 - rise * (1 - ((i - 6) / 6) ** 2)) for i in range(13)]
        _free(g, top + [(x, 46 - y) for x, y in top[-2:0:-1]], tone)
    dot(g, 20, 23, 3.4, "act")


@glyph("projection")
def projection(g):
    """A box in perspective: the far end is smaller."""
    g.poly([(2, 10), (16, 4), (30, 4), (30, 18), (20, 28), (2, 28)], "ink")
    for p, t in (([(8, 10), (17, 6), (28, 6), (20, 10)], "soft"),
                 ([(22, 12), (28, 7), (28, 17), (22, 23)], "act_rim"),
                 ([(4, 12), (20, 12), (20, 26), (4, 26)], "act")):
        g.path(_k(g, p), g.tone(t))


@glyph("level-3d")
def level_3d(g):
    _free(g, [(16, 14), (31, 22), (16, 30), (1, 22)], "act")
    _free(g, [(16, 17), (27, 22), (16, 27), (5, 22)], "soft")
    _free(g, [(9, 3), (23, 3), (16, 15)], "ink")


@glyph("view-save")
def view_save(g):
    """A camera holding the view; the plus sits top right."""
    g.poly([(2, 12), (6, 12), (8, 8), (16, 8), (18, 12), (24, 18), (24, 30), (2, 30)], "body")
    dot(g, 13, 21, 6, "ink")
    dot(g, 13, 21, 3, "act")
    new_badge(g)


# ---- drafting views: a set square ------------------------------------------
def _set_square(g):
    g.poly([(2, 4), (28, 30), (2, 30)], "body")
    _free(g, [(7, 17), (15, 25), (7, 25)], "paper")


@glyph("drafting-open")
def drafting_open(g):
    _set_square(g)
    a = arrow((0, 0), (1, 0), 7, 8, 2.4, 14)
    k = math.sqrt(0.5)
    _free(g, [(30 + (x + y) * k, 2 + (y - x) * k) for x, y in a], "act")


# ---- graphics settings -----------------------------------------------------
@glyph("layers")
def layers(g):
    for y, rim, tone in ((22, "ink", "faded"), (16, "ink", "body"), (10, "act_rim", "act")):
        _free(g, [(14, y - 8), (18, y - 8), (31, y - 1), (31, y + 1), (18, y + 8), (14, y + 8), (1, y + 1),
                  (1, y - 1)], rim)
        _free(g, [(16, y - 5), (26, y), (16, y + 5), (6, y)], tone)


@glyph("template")
def template(g):
    """A drafting stencil with its cut-outs."""
    g.rect(2, 4, 30, 28, "act")
    fill(g, "paper", [(6, 8, 14, 16)])
    dot(g, 22, 12, 4, "paper")
    _free(g, [(16, 18), (23, 25), (9, 25)], "paper")


@glyph("detail-level")
def detail_level(g):
    """One square, its last quarter divided finer."""
    card(g, 2, 2, 30, 30, "soft")
    fill(g, "act", [(16, 16, 28, 28)])
    w = 2 if g.small else 1
    fill(g, "ink", [(16 - w, 4, 16 + w, 28), (4, 16 - w, 28, 16 + w)])
    fill(g, "paper", [(20, 18, 22, 28), (18, 22, 28, 24)] if g.small else [(21, 17, 23, 29), (17, 21, 29, 23)])


@glyph("shading")
def shading(g):
    """A lit ball: the shadow side is a dark crescent."""
    g.disc(16, 16, 14, "act")
    dot(g, 12.5, 12.5, 8, "soft")
    if not g.small:
        dot(g, 10.5, 10.5, 3, "paper")


@glyph("thin-lines")
def thin_lines(g):
    fill(g, "ink", [(2, 4, 30, 12)])
    fill(g, "act", [(2, 18, 30, 22), (2, 26, 30, 28)])


# ---- sheets ----------------------------------------------------------------
def _sheet(g, x0, y0, x1, y1, title=True):
    card(g, x0, y0, x1, y1)
    if title:
        fill(g, "act", [(x1 - 12, y1 - 8, x1 - 2, y1 - 2)])


@glyph("sheet")
def sheet(g):
    _sheet(g, 2, 4, 30, 28)


@glyph("sheet-duplicate")
def sheet_duplicate(g):
    card(g, 2, 2, 24, 22, "body")
    card(g, 8, 10, 30, 30, "soft")


@glyph("sheet-duplicate-title")
def sheet_duplicate_title(g):
    card(g, 2, 2, 24, 22, "body")
    card(g, 8, 10, 30, 30)
    fill(g, "act", [(10, 20, 28, 28)])


@glyph("sheet-set")
def sheet_set(g):
    card(g, 2, 2, 22, 20, "body")
    card(g, 6, 7, 26, 25, "body")
    _sheet(g, 10, 12, 30, 30)


@glyph("drawing-set")
def drawing_set(g):
    """Bound sheets: a spine down the left."""
    card(g, 4, 2, 28, 30)
    g.rect(4, 2, 10, 30, "act")
    fill(g, "ink", [(14, 8, 24, 10), (14, 14, 24, 16)])
    fill(g, "act", [(16, 20, 26, 28)])


@glyph("sheets-levels")
def sheets_levels(g):
    """A sheet carrying the level lines."""
    card(g, 2, 2, 30, 30)
    rows = (8, 16, 24)
    fill(g, "ink", [(14, y - 1, 26, y + 1) for y in rows])
    g.path("".join(_k(g, [(6, y - 4), (14, y), (6, y + 4)]) for y in rows), g.tone("act"))


@glyph("assembly-sheet")
def assembly_sheet(g):
    card(g, 2, 2, 30, 30)
    _small_cube(g, 13, 13, 0.6)
    fill(g, "ink", [(18, 22, 26, 26)])


@glyph("sheet-list")
def sheet_list(g):
    card(g, 4, 2, 28, 30)
    fill(g, "act", [(8, y, 12, y + 4) for y in (6, 14, 22)])
    fill(g, "ink", [(16, y, 24, y + 2) for y in (8, 16, 24)])


@glyph("place-view")
def place_view(g):
    card(g, 2, 4, 30, 28)
    g.rect(6, 8, 18, 20, "soft")
    g.poly(plus_pts(23, 20, 6, 2), "act")


@glyph("legend-place")
def legend_place(g):
    card(g, 2, 6, 22, 30)
    fill(g, "ink", [(6, 14, 10, 18), (12, 14, 18, 16), (6, 22, 10, 26), (12, 22, 18, 24)])
    new_badge(g)


@glyph("revision-issue")
def revision_issue(g):
    """A sheet with the revision triangle, amber like every revision mark."""
    g.poly([(4, 2), (20, 2), (28, 10), (28, 30), (4, 30)], "body")
    _free(g, [(16, 9), (27, 28), (5, 28)], "amber_rim")
    _free(g, [(16, 13), (24.5, 26), (7.5, 26)], "amber")


@glyph("table")
def table(g):
    card(g, 2, 4, 30, 28)
    fill(g, "act", [(2, 4, 30, 12)])
    fill(g, "ink", [(4, 18, 28, 20), (14, 12, 16, 26)])


@glyph("print")
def print_(g):
    card(g, 8, 2, 24, 12)
    g.rect(2, 10, 30, 24, "body")
    card(g, 8, 18, 24, 30)
    fill(g, "act", [(12, 22, 20, 24)] if g.small else [(11, 21, 21, 23), (11, 25, 18, 27)])


# ---- windows and layouts ---------------------------------------------------
def _window(g, x0=2, y0=4, x1=30, y1=28):
    card(g, x0, y0, x1, y1)
    fill(g, "ink", [(x0, y0, x1, y0 + 4)])


@glyph("tabs")
def tabs(g):
    g.rect(14, 4, 28, 14, "body")
    g.poly([(2, 4), (14, 4), (14, 12), (30, 12), (30, 28), (2, 28)], "soft")
    fill(g, "act", [(4, 6, 12, 10)])


@glyph("tile")
def tile(g):
    cells = ((2, 2), (18, 2), (2, 18), (18, 18))
    for i, (x, y) in enumerate(cells):
        card(g, x, y, x + 12, y + 12, "soft" if i == 0 else "paper")
    fill(g, "ink", [(x, y, x + 12, y + 4) for x, y in cells])


@glyph("layout-settings")
def layout_settings(g):
    _window(g, 2, 2, 26, 24)
    fill(g, "ink", [(10, 4, 12, 22)])
    teeth = []
    for i in range(16):
        a = math.radians(i * 22.5 - 11.25)
        r = 10 if i % 2 == 0 else 7
        teeth.append((22 + r * math.cos(a), 22 + r * math.sin(a)))
    _free(g, teeth, "act")
    dot(g, 22, 22, 3, "paper")


@glyph("layout-ribbon")
def layout_ribbon(g):
    card(g, 2, 4, 30, 28)
    fill(g, "act", [(2, 4, 30, 14)])
    if not g.small:
        fill(g, "paper", [(6, 7, 10, 11), (13, 7, 17, 11), (20, 7, 24, 11)])


@glyph("layout-split")
def layout_split(g):
    _window(g)
    fill(g, "act", [(16, 8, 28, 26)])


@glyph("layout-focus")
def layout_focus(g):
    card(g, 2, 4, 30, 28)
    g.rect(8, 10, 24, 22, "act")


@glyph("layout-next")
def layout_next(g):
    _window(g, 2, 2, 24, 22)
    g.poly(arrow((30, 23), (1, 0), 7, 7, 3, 20), "act")


@glyph("layout-reset")
def layout_reset(g):
    _window(g, 2, 2, 24, 22)
    cx, cy, ro, ri, half = 21, 21, 9, 5, 4
    _free(g, _ring(cx, cy, ro, ri, 0, 260, half), "act")


def _chevron(y, up):
    s = 1 if up else -1
    return [(8, y + 4 * s), (16, y - 4 * s), (24, y + 4 * s), (21, y + 6.5 * s), (16, y + 1.5 * s),
            (11, y + 6.5 * s)]


@glyph("fold-ribbon")
def fold_ribbon(g):
    card(g, 2, 2, 30, 30)
    fill(g, "act", [(2, 2, 30, 12)])
    _free(g, _chevron(20, True), "ink")


@glyph("fold-options")
def fold_options(g):
    card(g, 2, 2, 30, 30)
    fill(g, "ink", [(2, 2, 30, 10)])
    fill(g, "act", [(2, 12, 30, 18)])
    _free(g, _chevron(24, True), "ink")


@glyph("fold-status")
def fold_status(g):
    card(g, 2, 2, 30, 30)
    fill(g, "act", [(2, 24, 30, 30)])
    _free(g, _chevron(12, False), "ink")


@glyph("clean-screen")
def clean_screen(g):
    card(g, 2, 3, 30, 23, "soft")
    g.poly([(14, 23), (18, 23), (18, 26), (24, 26), (24, 30), (8, 30), (8, 26), (14, 26)], "ink")


@glyph("maximize")
def maximize(g):
    g.poly([(30, 2), (30, 14), (26, 10), (10, 26), (14, 30), (2, 30), (2, 18), (6, 22), (22, 6), (18, 2)], "act")


# ---- navigation ------------------------------------------------------------
def _lens(g, cx=13, cy=13, r=11):
    bar(g, (cx + r * 0.6, cy + r * 0.6), (29, 29), 5, "ink")
    dot(g, cx, cy, r, "ink")
    dot(g, cx, cy, r - (2.2 if g.small else 2), "paper")


@glyph("zoom-fit")
def zoom_fit(g):
    _lens(g, 13, 13, 12)
    g.path("".join(_k(g, p) for p in ([(13, 4), (17, 8), (9, 8)], [(13, 22), (9, 18), (17, 18)],
                                       [(4, 13), (8, 9), (8, 17)], [(22, 13), (18, 17), (18, 9)])), g.tone("act"))


@glyph("view-back")
def view_back(g):
    _lens(g, 13, 13, 12)
    g.poly(arrow((7 if g.small else 5, 13), (-1, 0), 6, 6, 2, 14 if g.small else 16), "act")


@glyph("zoom-sel")
def zoom_sel(g):
    d = [[(2, 2), (10, 2), (10, 4), (4, 4), (4, 10), (2, 10)],
         [(30, 2), (30, 10), (28, 10), (28, 4), (22, 4), (22, 2)],
         [(2, 30), (2, 22), (4, 22), (4, 28), (10, 28), (10, 30)]]
    g.path("".join(poly_d(g.pts(p)) for p in d), g.tone("act"))
    _lens(g, 15, 15, 9)


@glyph("zoom-sel-3d")
def zoom_sel_3d(g):
    _lens(g)
    _small_cube(g, 13, 13, 0.52)


@glyph("home-3d")
def home_3d(g):
    g.poly([(16, 2), (22, 8), (22, 4), (26, 4), (26, 12), (30, 16), (26, 16), (26, 30), (20, 30), (20, 20),
            (12, 20), (12, 30), (6, 30), (6, 16), (2, 16)], "act")


@glyph("level-up")
def level_up(g):
    fill(g, "ink", [(2, 2, 30, 6)])
    g.poly(arrow((16, 8), (0, -1), 10, 10, 4, 22), "act")


@glyph("level-down")
def level_down(g):
    fill(g, "ink", [(2, 26, 30, 30)])
    g.poly(arrow((16, 24), (0, 1), 10, 10, 4, 22), "act")


def _tray(g):
    g.poly([(2, 20), (6, 20), (6, 26), (26, 26), (26, 20), (30, 20), (30, 30), (2, 30)], "ink")


@glyph("move-up")
def move_up(g):
    _tray(g)
    g.poly(arrow((16, 2), (0, -1), 8, 8, 3, 20), "act")


@glyph("move-down")
def move_down(g):
    _tray(g)
    g.poly(arrow((16, 22), (0, 1), 8, 8, 3, 20), "act")


@glyph("arrow-left")
def arrow_left(g):
    g.poly(arrow((2, 16), (-1, 0), 12, 12, 4, 28), "act")


@glyph("underlay")
def underlay(g):
    """The plan below shows through, pale, behind the current one."""
    g.rect(2, 2, 22, 22, "body")
    g.rect(10, 10, 30, 30, "soft")
    fill(g, "act", [(18, 12, 22, 22), (12, 20, 22, 22)] if g.small else [(19, 11, 21, 21), (11, 19, 21, 21)])


@glyph("compare")
def compare(g):
    card(g, 2, 4, 14, 28, "body")
    card(g, 18, 4, 30, 28, "soft")
    fill(g, "ink", [(4, 10, 10, 12), (4, 16, 10, 18)])
    fill(g, "act", [(20, 10, 28, 12), (20, 16, 24, 18), (20, 22, 28, 24)])


@glyph("perf-stats")
def perf_stats(g):
    g.rect(2, 18, 10, 30, "body")
    g.rect(12, 2, 20, 30, "act")
    g.rect(22, 10, 30, 30, "body")


@glyph("walk")
def walk(g):
    dot(g, 18, 5, 4, "act")
    _free(g, [(13, 10), (20, 10), (23, 15), (28, 17), (26, 21), (20, 19), (19, 18), (18, 21), (22, 24), (23, 31),
              (19, 31), (18, 26), (14, 23), (11, 31), (6, 30), (10, 22), (12, 15), (10, 17), (10, 21), (6, 21),
              (6, 15)], "act")


# ---- visibility and state --------------------------------------------------
@glyph("hide-cat")
def hide_cat(g):
    """The crossed eye of "hide", over a whole class of squares."""
    top = [(3 + i * 26 / 16, 11 - 9 * (1 - ((i - 8) / 8) ** 2)) for i in range(17)]
    _free(g, top + [(x, 22 - y) for x, y in top[-2:0:-1]], "body")
    dot(g, 16, 11, 4, "ink")
    bar(g, (5, 20), (27, 2), 3, "ink")
    fill(g, "act", [(2, 24, 8, 30), (13, 24, 19, 30), (24, 24, 30, 30)])


@glyph("link")
def link(g):
    for (x, tone) in ((2, "ink"), (13, "act")):
        d = _k(g, _capsule(x, 9, x + 17, 23)) + _k(g, _capsule(x + 4, 13, x + 13, 19))
        g.path(d, g.tone(tone), ' fill-rule="evenodd"')


def _capsule(x0, y0, x1, y1):
    r = (y1 - y0) / 2
    cy = y0 + r
    right = [(x1 - r + r * math.cos(math.radians(a)), cy + r * math.sin(math.radians(a))) for a in range(-90, 91, 15)]
    left = [(x0 + r + r * math.cos(math.radians(a)), cy + r * math.sin(math.radians(a))) for a in range(90, 271, 15)]
    return right + left


@glyph("warning")
def warning(g):
    """Amber, its own signal colour beside red; the tip is a point at every size."""
    base = g.s(30) * 32 / g.m  # the bottom row on a whole pixel
    _free(g, [(16, 0), (31, base), (1, base)], "amber_rim")
    _free(g, [(16, 4), (29, 28), (3, 28)], "amber")
    g.path(f"M{g.s(14)} {g.s(11)}H{g.s(18)}V{g.s(20)}H{g.s(14)}Z"
           f"M{g.s(14)} {g.s(22)}H{g.s(18)}V{g.s(26)}H{g.s(14)}Z", "#3A2A00")


# ---- graphics presets ------------------------------------------------------
@glyph("gfx-auto")
def gfx_auto(g):
    _free(g, spark(13, 19, 12), "act")
    _free(g, spark(24, 8, 7), "act")


@glyph("gfx-speed")
def gfx_speed(g):
    _free(g, [(12, 1), (25, 1), (19, 12), (27, 12), (9, 31), (13, 18), (5, 18)], "act")


@glyph("gfx-lite")
def gfx_lite(g):
    """A feather."""
    _free(g, [(29, 3), (29, 10), (25, 17), (21, 17), (23, 19), (17, 24), (10, 24), (5, 30), (3, 28), (8, 22),
              (9, 14), (15, 7), (22, 3)], "act")
    if not g.small:
        bar(g, (7, 26), (23, 10), 2, "paper")


@glyph("gfx-balanced")
def gfx_balanced(g):
    """A pair of scales."""
    fill(g, "ink", [(14, 4, 18, 28), (4, 6, 28, 8), (8, 28, 24, 30)])
    for x in (8, 24):
        _free(g, [(x - 7, 18), (x + 7, 18), (x + 4, 23), (x - 4, 23)], "act")
        bar(g, (x, 7), (x - 5, 18), 1.6, "ink")
        bar(g, (x, 7), (x + 5, 18), 1.6, "ink")


@glyph("gfx-quality")
def gfx_quality(g):
    """A cut stone."""
    _free(g, [(8, 4), (24, 4), (31, 12), (16, 29), (1, 12)], "act")
    _free(g, [(9.5, 6), (22.5, 6), (26, 11), (6, 11)], "soft")
    _free(g, [(11, 13), (21, 13), (16, 25)], "soft")
