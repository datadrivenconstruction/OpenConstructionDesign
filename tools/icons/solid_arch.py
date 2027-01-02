# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Material objects of the Architecture and Structure tabs: the isometric body from 24 px,
a front view on the 16 grid below that (helpers in solid_iso.py)."""
import math

from solid import Canvas, ELEMENTS, element
from solid_iso import MAT, flat, rc, register

B, W, C, S, T, G, N, A = (MAT[k] for k in ("brick", "wood", "conc", "steel", "tile", "glass", "green", "act"))


def poly(*pts):
    return "M" + "L".join(f"{x} {y}" for x, y in pts) + "Z"


def small(name, big, solid_, detail=()):
    register(name, big, lambda m, dark: flat(m, dark, solid_, detail))


def rect_plan(x0, y0, x1, y1):
    return [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]


def round_plan(cx, cy, r, n=10):
    return [(cx + r * math.cos(2 * math.pi * i / n), cy + r * math.sin(2 * math.pi * i / n)) for i in range(n)]


# ---- walls ---------------------------------------------------------------
def straight(g, h=13, L=18, t=5, mat="brick"):
    g.box(0, 0, 0, L, t, h, mat)


def courses(g, x0, x1, y, zs):
    if g.m >= 24:
        for z in zs:
            g.line((x0, y, z), (x1, y, z), g.mat("brick")[3])


def wall_window(g):
    straight(g, 15)
    g.face([(5, 5, 4), (13, 5, 4), (13, 5, 11), (5, 5, 11)], g.mat("glass")[1], False)
    g.face([(5, 5, 4), (13, 5, 4), (13, 4, 5), (5, 4, 5)], g.mat("conc")[0], False)


def wall_opening(g):
    straight(g, 15)
    g.face([(5, 5, 0), (13, 5, 0), (13, 5, 10), (5, 5, 10)], "#4A5266", False)
    g.face([(5, 5, 0), (7, 5, 0), (7, 5, 10), (5, 5, 10)], g.mat("brick")[2], False)


small("opening", wall_opening, [(rc(1, 3, 15, 14), B[1]), (rc(1, 3, 15, 5), B[0])],
      [(rc(5, 7, 11, 14), "#4A5266"), (rc(5, 7, 6, 14), B[2])])


def wall_sweep(g):
    straight(g, 15)
    g.box(0, 5, 6, 18, 7.5, 9, "act")


small("wall-sweep", wall_sweep, [(rc(2, 2, 14, 15), B[1]), (rc(2, 2, 14, 4), B[0]), (rc(1, 7, 15, 10), A[2])],
      [(rc(1, 7, 15, 8), A[0])])


def wall_cornice(g):
    straight(g, 13)
    g.prism([(0, 13), (5, 13), (9, 17), (0, 17)], 0, 18, "act")


small("wall-cornice", wall_cornice,
      [(rc(3, 5, 13, 15), B[1]), (poly((1, 2), (15, 2), (15, 4), (13, 6), (3, 6), (1, 4)), A[2])],
      [(rc(1, 2, 15, 3), A[0])])


def wall_reveal(g):
    g.box(0, 0, 0, 18, 5, 6, "brick")
    g.box(0, 0, 6, 18, 3, 9, "act")
    g.box(0, 0, 9, 18, 5, 15, "brick")


small("wall-reveal", wall_reveal, [(rc(2, 2, 14, 7), B[1]), (rc(2, 10, 14, 15), B[1]), (rc(3, 7, 13, 10), A[2])],
      [(rc(2, 2, 14, 3), B[0])])


def curtain(g):
    g.box(0, 0, 0, 18, 3, 16, "steel")
    glass = g.mat("glass")
    for i in range(3):
        for z0, z1 in ((1.5, 7.5), (8.5, 14.5)):
            x0, x1 = 1.5 + i * 5.5, 5.5 + i * 5.5
            g.face([(x0, 3, z0), (x1, 3, z0), (x1, 3, z1), (x0, 3, z1)], glass[1 if z0 < 8 else 0], False)


small("curtain", curtain, [(rc(1, 2, 15, 15), S[2])],
      [(rc(2, 3, 5, 8), G[0]), (rc(6, 3, 10, 8), G[0]), (rc(11, 3, 14, 8), G[0]),
       (rc(2, 9, 5, 14), G[1]), (rc(6, 9, 10, 14), G[1]), (rc(11, 9, 14, 14), G[1])])


def window(g):
    g.box(0, 0, 0, 16, 4, 17, "wood")
    glass = g.mat("glass")
    for x0 in (2, 9):
        g.face([(x0, 4, 2), (x0 + 5, 4, 2), (x0 + 5, 4, 15), (x0, 4, 15)], glass[1], False)
        g.face([(x0, 4, 15), (x0 + 5, 4, 15), (x0, 4, 7)], glass[0], False)
    g.box(-1, 4, -1.5, 17, 6, 0, "conc")


small("window", window, [(rc(2, 1, 14, 13), W[1]), (rc(1, 13, 15, 15), C[1])],
      [(rc(3, 2, 7, 12), G[1]), (rc(9, 2, 13, 12), G[1]), (poly((3, 2), (7, 2), (3, 8)), G[0]),
       (poly((9, 2), (13, 2), (9, 8)), G[0]), (rc(1, 13, 15, 14), C[0])])


# ---- column, floor, ceiling, slab ---------------------------------------
def column(g):
    g.slab(rect_plan(-5, -5, 5, 5), 0, 3, "conc")
    g.slab(round_plan(0, 0, 3.6, 12), 3, 18, "conc", False)
    g.slab(rect_plan(-5, -5, 5, 5), 18, 21, "conc")


small("column", column, [(rc(3, 1, 13, 4), C[1]), (rc(5, 4, 11, 12), C[1]), (rc(2, 12, 14, 15), C[1])],
      [(rc(3, 1, 13, 2), C[0]), (rc(9, 4, 11, 12), C[2]), (rc(2, 12, 14, 13), C[0])])


def floor(g):
    g.box(0, 0, 0, 14, 14, 3, "conc")
    g.box(0, 0, 3, 14, 14, 5, "wood")
    if g.m >= 24:
        for y in (3.5, 7, 10.5):
            g.line((0, y, 5), (14, y, 5), g.mat("wood")[3])


small("floor", floor, [(poly((3, 4), (13, 4), (15, 10), (1, 10)), W[0]), (rc(1, 10, 15, 13), C[1])],
      [(rc(1, 10, 15, 11), W[2]), (rc(3, 6, 13, 7), W[1]), (rc(2, 8, 14, 9), W[1])])


def slab_(g):
    g.box(0, 0, 0, 14, 14, 5, "conc")


small("slab", slab_, [(poly((3, 3), (13, 3), (15, 9), (1, 9)), C[0]), (rc(1, 9, 15, 13), C[1])])


def slab_edge(g):
    g.box(0, 0, 0, 14, 14, 4, "conc")
    g.box(0, 14, 0, 14, 17, 4, "act")
    g.box(14, 0, 0, 17, 17, 4, "act")


small("slab-edge", slab_edge, [(poly((3, 3), (13, 3), (15, 9), (1, 9)), C[0]), (rc(1, 9, 15, 13), A[2])],
      [(rc(1, 9, 15, 10), A[0])])


def slab_opening(g):
    g.box(0, 0, 0, 16, 16, 4, "conc")
    g.face([(5, 5, 4), (11, 5, 4), (11, 11, 4), (5, 11, 4)], "#4A5266", False)
    g.face([(5, 5, 4), (11, 5, 4), (11, 5, 1), (8, 5, 1)], g.mat("conc")[2], False)


small("slab-opening", slab_opening, [(rc(1, 3, 15, 14), C[1])],
      [(rc(1, 3, 15, 5), C[0]), (rc(4, 5, 12, 12), "#252C3C"), (rc(4, 5, 12, 6), C[2])])


def ceiling(g):
    g.box(0, 0, 8, 15, 15, 11, "conc")
    g.slab(round_plan(7.5, 7.5, 1.2, 8), 2, 8, "steel", False)
    g.slab(round_plan(7.5, 7.5, 3.6, 10), 0, 3, "act")


small("ceiling", ceiling, [(rc(1, 2, 15, 6), C[1]), (rc(7, 6, 9, 9), S[2]), (poly((5, 9), (11, 9), (13, 13), (3, 13)), A[2])],
      [(rc(1, 2, 15, 3), C[0]), (rc(3, 13, 13, 14), A[0])])


def ceiling_opening(g):
    g.box(0, 0, 0, 16, 16, 3, "conc")
    g.face([(4, 4, 3), (12, 4, 3), (12, 12, 3), (4, 12, 3)], "#4A5266", False)
    g.face([(4, 4, 3), (12, 4, 3), (12, 12, 3)], g.mat("act")[1], False)


small("ceiling-opening", ceiling_opening, [(rc(1, 2, 15, 14), C[1])],
      [(rc(1, 2, 15, 4), C[0]), (rc(3, 5, 13, 13), "#252C3C"), (poly((6, 5), (13, 5), (13, 12)), A[2])])


# ---- circulation ---------------------------------------------------------
def railing(g):
    for x in (0, 6, 12, 18):
        g.box(x, 0, 0, x + 2, 2, 11, "steel")
    g.box(-1, -0.5, 11, 21, 2.5, 14, "wood")


small("railing", railing, [(rc(1, 3, 15, 6), W[1]), (rc(2, 6, 4, 14), S[2]), (rc(7, 6, 9, 14), S[2]),
                           (rc(12, 6, 14, 14), S[2])], [(rc(1, 3, 15, 4), W[0])])


def ramp(g):
    g.prism([(0, 0), (20, 0), (0, 10)], 0, 9, "conc")


small("ramp", ramp, [(poly((1, 13), (15, 4), (15, 13)), C[1])], [(poly((1, 13), (15, 4), (15, 6), (4, 13)), C[0])])


def shaft(g):
    """Two floor slabs with one hole through both; the void between them is the blue volume."""
    def floor(z):
        g.box(0, 0, z, 16, 16, z + 3, "conc")
        g.face([(4, 4, z + 3), (12, 4, z + 3), (12, 12, z + 3), (4, 12, z + 3)], g.mat("act")[2], False)

    floor(0)
    g.box(4, 4, 3, 12, 12, 13, "act")
    floor(13)


small("shaft", shaft, [(rc(1, 3, 5, 7), C[1]), (rc(11, 3, 15, 7), C[1]), (rc(1, 9, 5, 13), C[1]),
                       (rc(11, 9, 15, 13), C[1]), (rc(6, 1, 10, 15), A[1])],
      [(rc(1, 3, 5, 4), C[0]), (rc(11, 3, 15, 4), C[0]), (rc(1, 9, 5, 10), C[0]), (rc(11, 9, 15, 10), C[0])])


def room(g):
    g.box(0, 0, 0, 16, 16, 2, "act")
    g.box(0, 0, 2, 16, 2, 12, "conc")
    g.box(0, 2, 2, 2, 16, 12, "conc")


small("room", room, [(rc(1, 2, 15, 14), C[1])], [(rc(3, 4, 15, 14), A[0]), (rc(1, 2, 15, 3), C[0])])


def component(g):
    for x, y in ((0, 0), (9, 0), (0, 9), (9, 9)):
        if (x, y) != (0, 0):
            g.box(x, y, 0, x + 2, y + 2, 7, "wood")
    g.box(0, 0, 9, 2.5, 11, 19, "wood")
    g.box(0, 0, 7, 11, 11, 10, "act")


small("component", component, [(rc(3, 1, 6, 9), W[1]), (rc(3, 8, 13, 11), A[2]), (rc(3, 11, 5, 15), W[2]),
                               (rc(11, 11, 13, 15), W[2])], [(rc(3, 8, 13, 9), A[0])])


# ---- roofs ----------------------------------------------------------------
def roof_of(profile, L=18, mat="tile"):
    def big(g):
        g.prism(profile, 0, L, mat)

    return big


small("roof-gable", roof_of([(0, 0), (14, 0), (7, 9)]),
      [("M8 2L15 10V13L13 13L8 7L3 13L1 13V10Z", T[1]), ("M3 13L8 7L13 13V14H3Z", W[0])],
      [("M8 2L15 10V11L8 3L1 11V10Z", T[0])])
small("roof-shed", roof_of([(0, 0), (14, 0), (0, 9)]), [(poly((1, 4), (15, 10), (15, 13), (1, 13)), T[1])],
      [(poly((1, 4), (15, 10), (15, 11), (1, 6)), T[0])])
small("roof-gambrel", roof_of([(0, 0), (16, 0), (14, 8), (8, 11), (2, 8)]),
      [(poly((1, 14), (2, 8), (8, 2), (14, 8), (15, 14)), T[2])], [(poly((2, 8), (8, 2), (14, 8)), T[0])])
_vault = [(0, 0), (16, 0)] + [(8 + 8 * math.cos(math.radians(a)), 8 * math.sin(math.radians(a))) for a in range(30, 180, 30)]
small("roof-barrel", roof_of(_vault), [("M1 13V11A7 7 0 0 1 15 11V13Z", T[1])],
      [("M8 4A7 7 0 0 1 15 11V13H12V11A5 7 0 0 0 8 4Z", T[2])])


def roof_hip(g):
    tile = g.mat("tile")
    a, b = (6, 7, 9), (14, 7, 9)
    g.face([(0, 0, 0), (20, 0, 0), b, a], tile[0])
    g.face([(0, 14, 0), (20, 14, 0), b, a], tile[1])
    g.face([(20, 0, 0), (20, 14, 0), b], tile[2])


small("roof-hip", roof_hip, [(poly((5, 4), (11, 4), (15, 13), (1, 13)), T[1])],
      [(poly((11, 4), (15, 13), (10, 13)), T[2]), (rc(5, 4, 11, 5), T[0])])


def roof_mansard(g):
    tile = g.mat("tile")
    lo = [(0, 0), (18, 0), (18, 16), (0, 16)]
    hi = [(4, 4), (14, 4), (14, 12), (4, 12)]
    g.face([(*lo[3], 0), (*lo[2], 0), (*hi[2], 8), (*hi[3], 8)], tile[1])
    g.face([(*lo[1], 0), (*lo[2], 0), (*hi[2], 8), (*hi[1], 8)], tile[2])
    g.face([(*p, 8) for p in hi], tile[0])


small("roof-mansard", roof_mansard, [(poly((1, 12), (4, 4), (12, 4), (15, 12)), T[1])],
      [(rc(4, 4, 12, 6), T[0]), (poly((12, 4), (15, 12), (11, 12)), T[2])])


def roof_taper(g):
    g.prism([(0, 0), (16, 0), (16, 3), (0, 9)], 0, 16, "conc")


small("roof-taper", roof_taper, [(poly((1, 4), (15, 10), (15, 13), (1, 13)), C[1])],
      [(poly((1, 4), (15, 10), (15, 12), (1, 6)), A[2])])


def dormer(g):
    g.prism([(0, 0), (16, 0), (0, 12)], 0, 18, "tile")
    g.box(6, 6, 3, 13, 12, 8, "conc")
    g.face([(8, 12, 4), (11, 12, 4), (11, 12, 7), (8, 12, 7)], g.mat("glass")[1], False)
    g.prism([(5, 8), (13, 8), (13, 8.6), (5, 8.6)], 6, 13, "tile", False)


small("dormer", dormer, [(poly((1, 14), (1, 9), (8, 3), (15, 9), (15, 14)), T[1])],
      [(poly((4, 14), (4, 9), (8, 6), (12, 9), (12, 14)), C[0]), (rc(6, 9, 10, 13), G[1])])


def skylight(g):
    g.prism([(0, 0), (16, 0), (0, 10)], 0, 18, "tile")
    g.face([(4, 4, 7.5), (13, 4, 7.5), (13, 11, 3.1), (4, 11, 3.1)], g.mat("conc")[0], False)
    g.face([(5, 5, 6.9), (12, 5, 6.9), (12, 10, 3.75), (5, 10, 3.75)], g.mat("glass")[1], False)


small("skylight", skylight, [(poly((3, 3), (15, 3), (13, 13), (1, 13)), T[1])],
      [(poly((6, 5), (12, 5), (11, 11), (5, 11)), C[0]), (poly((7, 6), (11, 6), (10, 10), (6, 10)), G[1])])


def roof_opening(g):
    g.prism([(0, 0), (16, 0), (0, 10)], 0, 18, "tile")
    g.face([(5, 5, 6.9), (13, 5, 6.9), (13, 11, 3.1), (5, 11, 3.1)], "#4A5266", False)


small("roof-opening", roof_opening, [(poly((3, 3), (15, 3), (13, 13), (1, 13)), T[1])],
      [(poly((6, 5), (12, 5), (11, 11), (5, 11)), "#4A5266")])


def roof_extrude(g):
    g.prism([(0, 0), (16, 0), (8, 9)], 0, 8, "tile")
    g.prism([(0, 0), (16, 0), (8, 9)], 8, 17, "act")


small("roof-extrude", roof_extrude, [(poly((1, 13), (8, 3), (15, 13), (12, 13), (8, 7), (4, 13)), A[2])],
      [(poly((1, 13), (8, 3), (8, 7), (4, 13)), T[1])])


def fascia(g):
    g.prism([(0, 3), (12, 3), (0, 12)], 0, 17, "conc")
    g.box(0, 12, 0, 17, 14.5, 5, "act")


small("fascia", fascia, [(poly((1, 3), (13, 9), (1, 9)), C[1]), (rc(12, 7, 15, 14), A[2])], [(rc(12, 7, 15, 8), A[0])])


def soffit(g):
    g.prism([(0, 4), (13, 4), (0, 13)], 0, 17, "conc")
    g.box(0, 3, 1.5, 17, 13, 4, "act")


small("soffit", soffit, [(poly((1, 2), (15, 9), (1, 9)), C[1]), (rc(3, 9, 15, 13), A[2])], [(rc(3, 9, 15, 10), A[0])])


def gutter(g):
    g.prism([(0, 7), (7, 7), (0, 13)], 0, 17, "tile")
    g.prism([(5, 8), (6, 3), (10, 0), (14, 3), (15, 8), (13, 8), (12, 4), (10, 3), (8, 4), (7, 8)], 0, 17, "act")


small("gutter", gutter, [(poly((1, 2), (10, 8), (1, 8)), T[1]), ("M7 8H15C15 15 7 15 7 8Z", A[2])],
      [(rc(7, 8, 15, 9), A[0])])


# ---- structure ------------------------------------------------------------
_I = [(0, 0), (10, 0), (10, 2.5), (6.5, 2.5), (6.5, 9.5), (10, 9.5), (10, 12), (0, 12), (0, 9.5), (3.5, 9.5),
      (3.5, 2.5), (0, 2.5)]


def beam(g):
    g.prism(_I, 0, 19, "steel")


small("beam", beam, [(poly((2, 2), (14, 2), (14, 5), (10, 5), (10, 11), (14, 11), (14, 14), (2, 14), (2, 11),
                           (6, 11), (6, 5), (2, 5)), S[1])], [(rc(2, 2, 14, 3), S[0]), (rc(2, 11, 14, 12), S[0])])


def column_str(g):
    h = [(0, 0), (3, 0), (3, 4), (8, 4), (8, 0), (11, 0), (11, 11), (8, 11), (8, 7), (3, 7), (3, 11), (0, 11)]
    g.slab(h, 0, 17, "steel")


small("column-str", column_str, [(poly((2, 2), (5, 2), (5, 6), (11, 6), (11, 2), (14, 2), (14, 14), (11, 14),
                                       (11, 10), (5, 10), (5, 14), (2, 14)), S[1])], [(rc(2, 2, 5, 3), S[0]),
                                                                                    (rc(11, 2, 14, 3), S[0])])


def wall_bearing(g):
    g.box(0, 0, 0, 16, 6, 11, "conc")
    g.box(-1, -1, 11, 17, 7, 14, "act")


small("wall-bearing", wall_bearing, [(rc(2, 6, 14, 15), C[1]), (rc(1, 2, 15, 6), A[2])], [(rc(1, 2, 15, 3), A[0])])


def footing(g):
    g.box(0, 0, 0, 16, 16, 5, "conc")
    g.box(5, 5, 5, 11, 11, 16, "conc")


small("footing", footing, [(rc(6, 2, 10, 10), C[1]), (rc(1, 10, 15, 14), C[1])],
      [(rc(6, 2, 10, 3), C[0]), (rc(1, 10, 15, 11), C[0]), (rc(8, 3, 10, 10), C[2])])


def footing_strip(g):
    g.prism([(0, 0), (13, 0), (13, 4), (9, 4), (9, 13), (4, 13), (4, 4), (0, 4)], 0, 17, "conc")


small("footing-strip", footing_strip, [(poly((5, 2), (11, 2), (11, 10), (15, 10), (15, 14), (1, 14), (1, 10), (5, 10)), C[1])],
      [(rc(5, 2, 11, 3), C[0]), (rc(1, 10, 5, 11), C[0]), (rc(11, 10, 15, 11), C[0]), (rc(9, 3, 11, 10), C[2])])


def raft(g):
    g.box(0, 0, 0, 17, 17, 4, "conc")
    for x, y in ((3, 3), (11, 3), (3, 11), (11, 11)):
        g.box(x, y, 4, x + 3, y + 3, 10, "act")


small("raft", raft, [(rc(3, 3, 6, 10), A[2]), (rc(10, 3, 13, 10), A[2]), (rc(1, 10, 15, 14), C[1])],
      [(rc(1, 10, 15, 11), C[0])])


def footing_all(g):
    for x, y in ((0, 0), (8, 0), (0, 8), (8, 8)):
        g.box(x, y, 0, x + 6, y + 6, 3, "conc")
    for x, y in ((0, 0), (8, 0), (0, 8), (8, 8)):
        g.box(x + 1.5, y + 1.5, 3, x + 4.5, y + 4.5, 7, "act")


small("footing-all", footing_all, [(rc(1, 4, 7, 7), C[1]), (rc(9, 4, 15, 7), C[1]), (rc(1, 11, 7, 14), C[1]),
                                   (rc(9, 11, 15, 14), C[1]), (rc(3, 2, 5, 4), A[2]), (rc(11, 2, 13, 4), A[2]),
                                   (rc(3, 9, 5, 11), A[2]), (rc(11, 9, 13, 11), A[2])])


def rebar(g):
    g.box(0, 0, 0, 14, 11, 10, "conc")
    for y, z in ((2.5, 2.5), (8.5, 2.5), (2.5, 7.5), (8.5, 7.5)):
        g.box(14, y - 1.2, z - 1.2, 21, y + 1.2, z + 1.2, "act")


small("rebar", rebar, [(rc(1, 2, 11, 14), C[1]), (rc(11, 4, 15, 6), A[2]), (rc(11, 10, 15, 12), A[2])],
      [(rc(1, 2, 11, 3), C[0]), (rc(3, 4, 5, 6), A[2]), (rc(7, 4, 9, 6), A[2]), (rc(3, 10, 5, 12), A[2]),
       (rc(7, 10, 9, 12), A[2])])


def brace(g):
    g.box(0, 0, 0, 3, 3, 18, "steel")
    g.face([(3, 3, 0), (7, 3, 0), (18, 3, 15), (14, 3, 15)], g.mat("act")[1])
    g.box(18, 0, 0, 21, 3, 18, "steel")
    g.box(0, 0, 18, 21, 3, 21, "steel")


small("brace", brace, [(rc(1, 1, 15, 4), S[1]), (rc(1, 4, 4, 15), S[2]), (rc(12, 4, 15, 15), S[2]),
                       (poly((4, 13), (4, 15), (6, 15), (12, 6), (12, 4), (10, 4)), A[2])], [(rc(1, 1, 15, 2), S[0])])


def truss(g):
    edge = g.mat("steel")
    g.box(0, 0, 0, 22, 3, 2.5, "steel")
    g.box(0, 0, 11, 22, 3, 13.5, "steel")
    for i in range(3):
        x = i * 7.0
        g.face([(x, 3, 2.5), (x + 2.5, 3, 2.5), (x + 5, 3, 11), (x + 2.5, 3, 11)], edge[1])
        g.face([(x + 3.5, 3, 11), (x + 6, 3, 11), (x + 8, 3, 2.5), (x + 5.5, 3, 2.5)], edge[2])


small("truss", truss, [(rc(1, 3, 15, 5), S[1]), (rc(1, 11, 15, 13), S[1]),
                       (poly((1, 11), (4, 5), (6, 5), (8, 9), (10, 5), (12, 5), (15, 11), (13, 11), (11, 7),
                             (9, 11), (7, 11), (5, 7), (3, 11)), S[2])])


def beam_system(g):
    for y in (0, 7, 14):
        g.box(0, y, 0, 19, y + 3, 4, "steel")


small("beam-system", beam_system, [(rc(1, 2, 15, 5), S[1]), (rc(1, 7, 15, 10), S[1]), (rc(1, 12, 15, 15), S[1])],
      [(rc(1, 2, 15, 3), S[0]), (rc(1, 7, 15, 8), S[0]), (rc(1, 12, 15, 13), S[0])])


# ---- ground and roof joins -------------------------------------------------
def toposolid(g):
    g.box(0, 0, 0, 16, 16, 4, "wood")
    g.box(0, 0, 4, 16, 16, 7, "green")
    g.box(4, 4, 7, 12, 12, 9, "green")


small("topo", toposolid, [(poly((1, 6), (5, 6), (6, 3), (10, 3), (11, 6), (15, 6), (15, 9), (1, 9)), N[1]),
                          (rc(1, 9, 15, 13), W[2])], [(poly((5, 6), (6, 3), (10, 3), (11, 6)), N[0])])


def pad(g):
    g.box(0, 0, 0, 18, 18, 3, "green")
    g.box(4, 4, 3, 14, 14, 7, "conc")


small("pad", pad, [(rc(4, 4, 12, 8), C[1]), (rc(1, 8, 15, 12), N[1])], [(rc(4, 4, 12, 5), C[0]), (rc(1, 8, 15, 9), N[0])])

_PITCH = [(0, 0), (12, 0), (6, 8)]


def roof_join(g):
    g.prism(_PITCH, 0, 18, "tile")
    g.slab([(4, 9), (10, 9), (10, 19), (4, 19)], 0, 3, "act")


small("roof-join", roof_join, [(poly((1, 13), (4, 3), (12, 3), (15, 13)), T[1])],
      [(poly((4, 13), (8, 7), (12, 13)), A[1]), (rc(4, 3, 12, 4), T[0])])


@element("roof-unjoin")
def roof_unjoin(m, dark):
    """`roof-join`, cancelled."""
    g = Canvas(m, dark)
    g.name = "roof-unjoin"
    up = {16: 1, 20: 1, 24: 4, 32: 6}[m]  # room for the badge, whole pixels
    g.out = [f'<g transform="translate(0 -{up})">', *ELEMENTS["roof-join"](m, dark), "</g>"]
    g.badge("cross")
    return g.out
