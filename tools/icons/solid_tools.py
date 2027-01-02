# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Solid glyphs of the commands met in the palette, in menus and in windows: measuring, wall
types, orbiting, view panes, services and exports (see solid.py)."""
from solid import arrow, glyph
from solid_annotate import bar, card, double_arrow, ring
from solid_file import _spin, box, circle, free, many, stroke
from solid_modify import _ring


def thin(g):
    return {16: 2, 20: 2, 24: 2, 32: 3}[g.m]


def _down(g, x, y0, y1, half=7, head=7, shaft=2.5):
    g.poly(arrow((x, y1), (0, 1), half, head, shaft, y1 - y0), "act")


# ---- walls ---------------------------------------------------------------
@glyph("wall-attach-base")
def wall_attach_base(g):
    g.rect(8, 2, 24, 10, "body")
    free(g, [(16, 24), (23, 17), (18.5, 17), (18.5, 10), (13.5, 10), (13.5, 17), (9, 17)], "act")
    g.rect(2, 26, 30, 30, "ink", radius=False)


def _layers(g, x):
    """A wall cut through: its three layers side by side, one body."""
    g.rect(x, 2, x + 14, 30, "body")
    g.rect(x + 4, 2, x + 10, 30, "act", radius=False)


@glyph("wall-type-library")
def wall_type_library(g):
    _layers(g, 2)
    many(g, "ink", [box(19, y, 30, y + 4) for y in (4, 14, 24)])


@glyph("wall-type-swap")
def wall_type_swap(g):
    _layers(g, 2)
    g.poly(arrow((24, 2), (0, -1), 6, 7, 2, 13), "act")
    g.poly(arrow((24, 30), (0, 1), 6, 7, 2, 13), "ink")


@glyph("host-change")
def host_change(g):
    """The opening of the upper wall goes to the lower one."""
    many(g, "ink", [box(2, 2, 10, 8), box(22, 2, 30, 8)])
    g.rect(2, 24, 30, 30, "body")
    _down(g, 16, 2, 23)


# ---- measuring: the ruler, or the thing between its two ends --------------
def _ruler(g):
    g.rect(2, 18, 30, 30, "body")
    many(g, "ink", [box(x, 18, x + 2, 24) for x in ((9, 15, 21) if g.small else (7, 11, 15, 19, 23))])


@glyph("measure-distance")
def measure_distance(g):
    _ruler(g)
    g.poly(double_arrow(2, 30, 9, 7, 8, 2), "act")


@glyph("measure-gap")
def measure_gap(g):
    many(g, "body", [box(2, 2, 9, 30), box(23, 2, 30, 30)])
    g.poly(double_arrow(9, 23, 16, 6, 6, 2), "act")


@glyph("measure-angle")
def measure_angle(g):
    free(g, [(4, 28), *circle(4, 28, 19, a0=-56, a1=0)], "act")
    w = thin(g) * 32 / g.m
    bar(g, (4, 28), (21, 3), w, "ink")
    g.rect(2, 26, 30, 30, "ink", radius=False)


@glyph("measure-area")
def measure_area(g):
    g.rect(8, 8, 30, 30, "soft")
    many(g, "ink", [box(8, 2, 30, 4), box(2, 8, 4, 30)])
    if not g.small:
        many(g, "ink", [box(8, 1, 10, 5), box(28, 1, 30, 5), box(1, 8, 5, 10), box(1, 28, 5, 30)])


@glyph("measure-volume")
def measure_volume(g):
    free(g, [(16, 2), (29, 9), (29, 23), (16, 30), (3, 23), (3, 9)], "ink")
    p = 3 if g.small else 2
    free(g, [(16, 2 + p), (28 - p, 9.2), (16, 16 - p / 2), (4 + p, 9.2)], "soft")
    free(g, [(3 + p, 11.5), (15, 17), (15, 30 - p), (3 + p, 23)], "act")
    free(g, [(29 - p, 11.5), (17, 17), (17, 30 - p), (29 - p, 23)], "body")


@glyph("measure-slope")
def measure_slope(g):
    g.poly([(2, 30), (30, 13), (30, 30)], "body")
    free(g, _spin(arrow((0, 0), (1, 0), 6, 7, 2, 28), (28, 3), -31.3), "act")


@glyph("measure-chain")
def measure_chain(g):
    pts = [(5, 26), (12, 7), (20, 22), (27, 6)]
    stroke(g, "act", pts, w=thin(g))
    for x, y in pts:
        g.disc(x, y, 3 if not g.small else 4, "ink")


# ---- structure and services ----------------------------------------------
@glyph("modal-run")
def modal_run(g):
    """A tower on its base, swung out of the plumb."""
    many(g, "body", [box(4, 2, 12, 27)])
    free(g, [(12, 27), (13.5, 18), (18, 9), (24, 2), (31, 6), (25.5, 12), (22, 19), (20.5, 27)], "act")
    g.rect(2, 27, 30, 30, "ink", radius=False)


@glyph("rebar-host")
def rebar_host(g):
    g.rect(2, 2, 14, 30, "body")
    many(g, "ink", [box(5, 5, 7, 27), box(9, 5, 11, 27)] if not g.small else [box(6, 6, 10, 26)])
    g.poly(arrow((30, 16), (1, 0), 8, 8, 3, 14), "act")


@glyph("circuit")
def circuit(g):
    g.rect(2, 2, 30, 30, "body")
    free(g, [(18, 4), (8, 18), (15, 18), (13, 28), (24, 13.5), (17, 13.5)], "act")


@glyph("room-loads")
def room_loads(g):
    g.rect(2, 2, 30, 30, "body")
    many(g, "act", [box(14, 6, 18, 22)])
    g.disc(16, 22, 4 if g.small else 5, "act")


@glyph("services-3d")
def services_3d(g):
    """The building as a pale ghost, its services in colour."""
    g.poly([(16, 2), (30, 13), (30, 30), (2, 30), (2, 13)], "body")
    many(g, "act", [[(7, 14), (18, 14), (18, 22), (25, 22), (25, 27), (13, 27), (13, 19), (7, 19)]])


# ---- views ---------------------------------------------------------------
def _orbit(g):
    k = g.m / 32
    half = {16: 3, 20: 3.5, 24: 4, 32: 4.5}[g.m]
    w = {16: 1.8, 20: 2, 24: 2.4, 32: 3}[g.m]
    ro = 13 * k
    g.poly(_ring(16 * k, 17 * k, ro, ro - w, -20, 270, half), "ink", snap=False)


@glyph("orbit-center")
def orbit_center(g):
    _orbit(g)
    g.rect(11, 12, 21, 22, "act")


@glyph("orbit-auto")
def orbit_auto(g):
    _orbit(g)
    free(g, [(12, 10), (23, 17), (12, 24)], "act")


@glyph("panes")
def panes(g):
    g.rect(2, 2, 30, 30, "body")
    g.rect(2, 2, 15, 15, "act")
    many(g, "ink", [box(15, 2, 17, 30), box(2, 15, 30, 17)])


@glyph("pane-max")
def pane_max(g):
    g.rect(2, 2, 30, 30, "body")
    g.rect(2, 2, 14, 14, "act")
    free(g, _spin(arrow((0, 0), (1, 0), 6.5, 7, 2.2, 15), (26, 26), 45), "act")


@glyph("share")
def share(g):
    w = {16: 2, 20: 2, 24: 2.5, 32: 3}[g.m]
    stroke(g, "ink", [(25, 7), (8, 16), (25, 25)], w=w)
    for x, y in ((24, 7), (24, 25)):
        g.disc(x, y, 5, "act")
    g.disc(8, 16, 6, "act")


@glyph("pointcloud")
def pointcloud(g):
    """A scanned corner: dots thinning out towards the edge."""
    if g.small:
        ink = [(4, 14), (4, 22), (12, 10), (12, 18), (12, 26), (20, 14), (20, 22), (28, 10), (28, 18)]
        act = [(4, 6), (20, 6), (28, 26)]
        s, d = 4, 0
    else:
        ink = [(4, 14), (4, 20), (10, 11), (10, 17), (10, 23), (16, 14), (16, 20), (16, 26), (22, 11), (22, 17),
               (22, 23), (28, 14), (28, 20)]
        act = [(10, 5), (16, 8), (22, 5), (16, 2), (4, 8), (28, 8)]
        s, d = 4, 2
    many(g, "ink", [box(x - s / 2, y + d - s / 2, x + s / 2, y + d + s / 2) for x, y in ink])
    many(g, "act", [box(x - s / 2, y + d - s / 2, x + s / 2, y + d + s / 2) for x, y in act])


# ---- project and exports -------------------------------------------------
@glyph("scope")
def scope(g):
    """A clipboard with one thing ticked."""
    g.rect(4, 4, 28, 30, "body")
    g.rect(10, 2, 22, 8, "ink")
    bar(g, (9, 19), (14, 25), 4, "act")
    bar(g, (12.5, 25), (24, 13), 4, "act")


@glyph("scene-out")
def scene_out(g):
    many(g, "body", [box(2, 20, 11, 30), box(11, 20, 21, 30), box(21, 20, 30, 30)])
    g.poly(arrow((16, 2), (0, -1), 8, 8, 3, 16), "act")


@glyph("documents-out")
def documents_out(g):
    g.rect(2, 2, 18, 24, "body")
    card(g, 7, 8, 23, 30)
    many(g, "ink", [box(10, 13, 17, 15), box(10, 23, 20, 25)])
    g.poly(arrow((30, 19), (1, 0), 6, 6, 2, 16), "act")


@glyph("plug")
def plug(g):
    g.poly([(9, 3), (13, 3), (13, 11), (19, 11), (19, 3), (23, 3), (23, 11), (25, 11), (25, 18), (20, 23),
            (18, 23), (18, 29), (14, 29), (14, 23), (12, 23), (7, 18), (7, 11), (9, 11)], "act")
