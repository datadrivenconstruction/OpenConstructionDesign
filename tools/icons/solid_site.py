# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Symbols of the Architecture and Structure tabs (line and fill, see solid.py): datums,
rooms, form tools, site and analysis. Material objects are in solid_arch.py."""
import math

from solid import arrow, glyph
from solid_iso import MAT, lift
from solid_modify import _cross, _cursor


def W(g):
    """Stroke width of a symbol's line, whole pixels."""
    return {16: 1, 20: 1, 24: 2, 32: 2}[g.m]


def ln(g, pts, tone="ink", w=None):
    w = w or W(g)
    half = 0.5 if w % 2 else 0
    g.line([[(g.s(x) + half, g.s(y) + half) for x, y in pts]], tone, w)


def together(g, draw):
    """Runs `draw` and folds paths of one paint into one element (the shapes do not overlap)."""
    start, by = len(g.out), {}
    draw()
    for p in g.out[start:]:
        d, rest = p[len('<path d="'):].split('"', 1)
        by[rest] = by.get(rest, "") + d
    g.out[start:] = [f'<path d="{d}"{rest}' for rest, d in by.items()]


def free(g, pts, tone):
    k = g.m / 32
    g.poly([(x * k, y * k) for x, y in pts], tone, snap=False)


def dashed(g, pts, closed=True, tone="act", step=7.0, w=2):
    """Dashes along a polyline, ends on whole pixels; every corner is inked."""
    segs = []
    for (x0, y0), (x1, y1) in zip(pts, pts[1:] + (pts[:1] if closed else [])):
        n = max(1, round(math.dist((x0, y0), (x1, y1)) / step))
        at = lambda t: (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t)
        for i in range(n):
            if i == n - 1:
                segs += [(at(i / n), at((i + 0.2) / n)), (at((i + 0.45) / n), at(1))]
            else:
                segs.append((at(i / n), at((i + 0.55) / n)))
    g.line([[(g.s(x), g.s(y)) for x, y in s] for s in segs], tone, w)


def raw(g, pts, colour):
    g.path("M" + "L".join(f"{g.s(x):g} {g.s(y):g}" for x, y in pts) + "Z", colour)


def green(g, pts):
    top, _, right, edge = MAT["green"]
    raw(g, pts, lift(edge) if g.dark else edge)
    k = g.m / 32
    cx, cy = (sum(v) / len(pts) for v in zip(*pts))
    r = max(math.dist((cx, cy), p) for p in pts)
    inner = [(x + (cx - x) * 2.6 / r, y + (cy - y) * 2.6 / r) for x, y in pts]
    g.path("M" + "L".join(f"{x * k:.2f} {y * k:.2f}" for x, y in inner) + "Z", MAT["green"][1])


# ---- datums ---------------------------------------------------------------
@glyph("level")
def level(g):
    ln(g, [(2, 22), (29, 22)])
    free(g, [(11, 8), (27, 8), (19, 22)], "act")


@glyph("grid")
def grid(g):
    ln(g, [(16, 12), (16, 30)])
    ln(g, [(3, 22), (29, 22)])
    g.disc(16, 9, 7, "body")


@glyph("grid-set")
def grid_set(g):
    for x in (8, 24):
        ln(g, [(x, 10), (x, 29)])
        g.disc(x, 8, 6, "body")
    ln(g, [(2, 22), (30, 22)], "act")


@glyph("grid-pick")
def grid_pick(g):
    ln(g, [(10, 12), (10, 30)])
    g.disc(10, 9, 7, "body")
    _cursor(g, 17, 12)


@glyph("at-grids")
def at_grids(g):
    for v in (8, 24):
        ln(g, [(v, 2), (v, 30)])
        ln(g, [(2, v), (30, v)])
    together(g, lambda: [g.rect(x - 4, y - 4, x + 4, y + 4, "act") for x in (8, 24) for y in (8, 24)])


@glyph("ref-plane")
def ref_plane(g):
    pts = [(9, 7), (30, 7), (23, 25), (2, 25)]
    free(g, pts, "paper")
    dashed(g, pts)


# ---- rooms and zones ------------------------------------------------------
@glyph("zone")
def zone(g):
    g.poly([(3, 4), (20, 4), (20, 14), (29, 14), (29, 28), (3, 28)], "soft")


@glyph("room-sep")
def room_sep(g):
    g.rect(2, 4, 9, 28, "body")
    g.rect(23, 4, 30, 28, "body")
    dashed(g, [(10, 16), (22, 16)], False, step=5, w=W(g) + 1)


@glyph("wall-room")
def wall_room(g):
    g.rect(3, 3, 29, 29, "body")
    g.rect(9, 9, 23, 23, "paper")
    g.disc(16, 16, 4, "act")


@glyph("room-auto")
def room_auto(g):
    g.rect(2, 3, 30, 29, "body")
    rooms = ((5, 6, 27, 13), (5, 17, 14, 26), (18, 17, 27, 26))
    together(g, lambda: [g.rect(*r, "paper", radius=False) for r in rooms])
    together(g, lambda: [g.disc((x0 + x1) / 2, (y0 + y1) / 2, 2.5, "act") for x0, y0, x1, y1 in rooms])


# ---- form tools: solid is a grey body, void is dashed, the tool is blue ----
def _up(g, x):
    free(g, arrow((x, 3), (0, -1), 8, 6, 2.5, 22), "act")


@glyph("solid-extrude")
def solid_extrude(g):
    g.rect(2, 13, 18, 29, "body")
    _up(g, 25)


@glyph("void-extrude")
def void_extrude(g):
    dashed(g, [(3, 14), (18, 14), (18, 28), (3, 28)])
    _up(g, 25)


_TAPER = [(10, 4), (22, 4), (29, 28), (3, 28)]


@glyph("solid-blend")
def solid_blend(g):
    free(g, _TAPER, "body")
    g.rect(9, 3, 23, 8, "act")
    g.rect(3, 25, 29, 30, "act")


@glyph("void-blend")
def void_blend(g):
    free(g, _TAPER, "paper")
    dashed(g, _TAPER)


_CUP = [(3, 7), (29, 7), (22, 28), (10, 28)]


def _axis(g):
    ln(g, [(16, 1), (16, 31)])


@glyph("solid-revolve")
def solid_revolve(g):
    free(g, _CUP, "body")
    _axis(g)


@glyph("void-revolve")
def void_revolve(g):
    dashed(g, _CUP)
    _axis(g)


_PATH = [(8, 24), (8, 14), (11, 10), (17, 9), (22, 9)]


def _sweep(g, solid, blend):
    if solid:
        g.rect(2, 20, 14, 31, "body")
        ln(g, _PATH, "act", W(g) + 1)
    else:
        dashed(g, [(3, 20), (15, 20), (15, 30), (3, 30)])
        dashed(g, _PATH, False, step=5)
    if not blend:
        free(g, [(21, 2), (31, 9), (21, 16)], "act")
    elif solid:
        g.disc(24, 9, 6, "body")
    else:
        dashed(g, [(24 + 6 * math.cos(a * math.pi / 4), 9 + 6 * math.sin(a * math.pi / 4)) for a in range(8)],
               step=5)


@glyph("solid-sweep")
def solid_sweep(g):
    _sweep(g, True, False)


@glyph("void-sweep")
def void_sweep(g):
    _sweep(g, False, False)


@glyph("solid-swept-blend")
def solid_swept_blend(g):
    _sweep(g, True, True)


@glyph("void-swept-blend")
def void_swept_blend(g):
    _sweep(g, False, True)


@glyph("sweep-profiles")
def sweep_profiles(g):
    g.poly([(2, 3), (16, 3), (16, 9), (8, 9), (8, 17), (2, 17)], "body")
    g.poly([(14, 29), (14, 23), (20, 23), (20, 18), (25, 18), (25, 13), (30, 13), (30, 29)], "act")


# ---- site -----------------------------------------------------------------
_PLOT = [(3, 6), (22, 2), (30, 16), (25, 30), (3, 27)]


@glyph("site")
def site(g):
    green(g, _PLOT)
    g.rect(11, 11, 21, 21, "body")


@glyph("subregion")
def subregion(g):
    green(g, _PLOT)
    free(g, [(10, 11), (21, 10), (23, 21), (11, 22)], "act")


@glyph("contours")
def contours(g):
    green(g, [(12, 2), (25, 5), (30, 17), (23, 29), (9, 30), (2, 19), (4, 8)])
    edge = "#2F5A27" if not g.dark else "#1F3D1A"
    k = g.m / 32
    for r in ((8,) if g.small else (9, 4)):
        g.out.append(f'<path d="M{(16 - r) * k} {16 * k}a{r * k} {r * k} 0 1 0 {2 * r * k} 0a{r * k} {r * k} 0 1 0 '
                     f'{-2 * r * k} 0Z" stroke="{edge}" stroke-width="{W(g)}"/>')


@glyph("boundary")
def boundary(g):
    pts = [(6, 8), (21, 5), (27, 19), (15, 27), (5, 21)]
    dashed(g, pts, tone="ink")
    together(g, lambda: [g.disc(x, y, 3, "act") for x, y in pts])


@glyph("edit-points")
def edit_points(g):
    green(g, [(16, 4), (30, 28), (2, 28)])
    together(g, lambda: [g.disc(x, y, 3.5, "act") for x, y in ((16, 6), (27, 26), (5, 26), (16, 19))])


def _wave(g, y, amp, tone, w):
    k = g.m / 32
    pts = [(2 + i, y - amp * math.sin(i / 28 * 2 * math.pi)) for i in range(29)]
    g.line([[(x * k, v * k) for x, v in pts]], tone, w)


@glyph("smooth")
def smooth(g):
    k = g.m / 32
    zig = [(2, 13), (8, 4), (14, 13), (20, 4), (26, 13), (30, 7)]
    g.line([[(x * k, y * k) for x, y in zig]], "ink", W(g) + (g.m == 32))
    _wave(g, 24, 4, "act", W(g) + (4 if g.m == 32 else 2))


@glyph("flatten")
def flatten(g):
    _wave(g, 6, 3.5, "ink", W(g))
    free(g, arrow((16, 24), (0, 1), 7, 7, 2.5, 13), "act")
    g.rect(2, 26, 30, 31, "body")


# ---- roofs in plan, picks ---------------------------------------------------
@glyph("roof-edges")
def roof_edges(g):
    g.rect(2, 5, 30, 27, "body")
    k = g.m / 32
    hips = [[(3, 6), (11, 16), (3, 26)], [(29, 6), (21, 16), (29, 26)], [(11, 16), (21, 16)]]
    g.line([[(x * k, y * k) for x, y in p] for p in hips], "act", W(g))


@glyph("wall-pick")
def wall_pick(g):
    top, left, right, edge = MAT["brick"]
    if g.dark:
        edge, left = left, lift(right)
    raw(g, [(3, 2), (15, 2), (15, 30), (3, 30)], edge)
    for y0, y1 in ((4, 10), (12, 20), (22, 28)):
        raw(g, [(5, y0), (13, y0), (13, y1), (5, y1)], left)
    _cursor(g, 16, 11)


@glyph("beam-pick")
def beam_pick(g):
    g.poly([(2, 3), (20, 3), (20, 8), (14, 8), (14, 23), (20, 23), (20, 28), (2, 28), (2, 23), (8, 23), (8, 8),
            (2, 8)], "body")
    _cursor(g, 17, 11)


# ---- analysis, rebar -------------------------------------------------------
@glyph("analytical")
def analytical(g):
    for x in (7, 25):
        ln(g, [(x, 8), (x, 29)])
    ln(g, [(7, 8), (25, 8)])
    together(g, lambda: [g.disc(x, 8, 5, "act") for x in (7, 25)])
    together(g, lambda: [g.rect(x - 4, 26, x + 4, 30, "body") for x in (7, 25)])


@glyph("analytical-out")
def analytical_out(g):
    ln(g, [(7, 8), (7, 25), (25, 25)])
    for x, y in ((7, 8), (7, 25), (25, 25)):
        g.disc(x, y, 5, "body")
    free(g, arrow((30, 2), (0.707, -0.707), 9, 7, 2.5, 20), "act")


@glyph("rebar-schedule")
def rebar_schedule(g):
    g.rect(2, 4, 30, 28, "body")
    g.rect(2, 4, 30, 11, "act")
    ln(g, [(3, 19), (29, 19)])
    ln(g, [(13, 12), (13, 27)])


@glyph("rebar-delete")
def rebar_delete(g):
    g.rect(2, 2, 24, 24, "body")
    for x in (8, 18):
        for y in (8, 18):
            g.disc(x, y, 3, "ink")
    g.disc(23, 23, 8, "red")
    free(g, _cross(23, 23, 5, 1.5), "paper")


@glyph("rebar-show")
def rebar_show(g):
    for v in (7, 16):
        ln(g, [(v, 2), (v, 22)])
        ln(g, [(2, v), (22, v)])
    free(g, [(11, 23), (16, 18), (21, 16), (26, 18), (31, 23), (26, 28), (21, 30), (16, 28)], "act")
    g.disc(21, 23, 3.5, "paper")


@glyph("gridshell")
def gridshell(g):
    k = g.m / 32
    dome = f"M{2 * k} {25 * k}A{14 * k} {18 * k} 0 0 1 {30 * k} {25 * k}Z"
    g.path(dome, g.tone("act"))
    g.path(f"M{2 * k + 1} {25 * k - 1}A{14 * k - 1} {18 * k - 1} 0 0 1 {30 * k - 1} {25 * k - 1}Z", g.tone("soft"))
    ribs = [f"M{16 * k} {8 * k}V{25 * k}", f"M{9 * k} {25 * k}C{9 * k} {16 * k} {12 * k} {9 * k} {16 * k} {8 * k}"
            f"C{20 * k} {9 * k} {23 * k} {16 * k} {23 * k} {25 * k}", f"M{5 * k} {17 * k}H{27 * k}"]
    g.out.append(f'<path d="{"".join(ribs)}" stroke="{g.tone("act")}" stroke-width="{W(g)}"/>')


@glyph("spark")
def spark(g):
    free(g, [(3, 5), (22, 5), (22, 25), (11, 25), (5, 30), (6, 25), (3, 25)], "act")
    free(g, [(24, 1), (26, 7), (31, 9), (26, 11), (24, 17), (22, 11), (17, 9), (22, 7)], "ink")
