# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The Manage, Data, Massing and Systems tabs of the Solid style (see solid.py).

Operations are symbols (grey original, blue result); only the services equipment and the
material stack are isometric bodies."""
import math

from solid import arrow, glyph
from solid_file import _cross, _spin, box, circle, free, many, pencil, plus, stroke
from solid_iso import MAT, flat, rc, register
from solid_modify import _ring


def _turned(g, cx, cy, ro, ri, a0, a1, half, tone):
    k = g.m / 32
    g.poly([(x * k, y * k) for x, y in _ring(cx, cy, ro, ri, a0, a1, half)], tone, snap=False)


def _at45(g, cx, cy, pts, tone):
    k = math.sqrt(0.5)
    free(g, [(cx + (x - y) * k, cy + (x + y) * k) for x, y in pts], tone)


# ---- libraries -----------------------------------------------------------
@glyph("library")
def library(g):
    g.rect(2, 4, 10, 30, "body")
    g.rect(10, 2, 19, 30, "act")
    free(g, [(19, 8), (26, 6), (31, 28), (24, 30)], "ink")


@glyph("types")
def types(g):
    g.rect(2, 3, 10, 11, "act")
    if g.small:
        g.rect(2, 13, 10, 19, "ink")
        g.rect(2, 22, 10, 28, "ink")
    else:
        g.disc(6, 16, 4, "body")
        g.poly([(6, 21), (11, 29), (1, 29)], "body")
    many(g, "ink", [box(15, y, 30, y + 4) for y in (5, 14, 23)])


def _sliders(g, rows, x0, x1, knobs):
    many(g, "ink", [box(x0, y - 1, x1, y + 1) for y in rows])
    for y, x in zip(rows, knobs):
        g.rect(x - 3, y - 4, x + 3, y + 4, "act")


@glyph("params")
def params(g):
    _sliders(g, (6, 16, 26), 2, 30, (21, 9, 17))


@glyph("purge")
def purge(g):
    _at45(g, 16, 16, box(-2, -19, 2, 0), "ink")
    _at45(g, 16, 16, box(-7, -1, 7, 5), "body")
    _at45(g, 16, 16, [(-7, 5), (7, 5), (11, 17), (6, 14), (3, 18), (0, 14), (-4, 18), (-6, 14), (-11, 17)], "act")


# ---- families: one cube --------------------------------------------------
def cube(g, cx, cy, r, faces=("soft", "act", "joined")):
    """An isometric cube of flat tones: top, right, left."""
    h = r / 2
    top, right, left = faces
    free(g, [(cx, cy - r), (cx + r * 0.9, cy - h), (cx + r * 0.9, cy + h), (cx, cy + r), (cx - r * 0.9, cy + h),
             (cx - r * 0.9, cy - h)], "act")
    free(g, [(cx, cy - r + 1.5), (cx + r * 0.9 - 2, cy - h), (cx, cy - 0.8), (cx - r * 0.9 + 2, cy - h)], top)
    free(g, [(cx - r * 0.9 + 1.5, cy - h + 2), (cx - 0.8, cy + 1.2), (cx - 0.8, cy + r - 2),
             (cx - r * 0.9 + 1.5, cy + h - 1)], left)


@glyph("family-editor")
def family_editor(g):
    cube(g, 13, 15, 13)
    pencil(g, 16, 31, 1.0, "ink")


@glyph("family-new")
def family_new(g):
    if g.small:  # the slanted cube blurs beside the plus: its front and top, on whole pixels
        g.poly([(2, 10), (8, 4), (26, 4), (20, 10)], "soft")
        g.rect(2, 10, 20, 28, "act")
        g.poly([(20, 10), (26, 4), (26, 14), (20, 14)], "act")
    else:
        cube(g, 14, 15, 13)
    plus(g)


@glyph("family-flex")
def family_flex(g):
    cube(g, 16, 12, 11)
    g.poly([(2, 27), (8, 22), (8, 25.5), (24, 25.5), (24, 22), (30, 27), (24, 32), (24, 28.5), (8, 28.5), (8, 32)],
           "ink")


# ---- help ----------------------------------------------------------------
@glyph("tutorial")
def tutorial(g):
    g.poly([(1, 11), (16, 4), (31, 11), (16, 18)], "act")
    g.poly([(7, 17), (16, 21), (25, 17), (25, 25), (16, 29), (7, 25)], "body")
    g.rect(28, 12, 30, 25, "ink", radius=False)


@glyph("sample")
def sample(g):
    g.poly([(3, 14), (16, 3), (29, 14), (29, 29), (3, 29)], "body")
    free(g, [(12, 14), (24, 20.5), (12, 27)], "act")


@glyph("whats-new")
def whats_new(g):
    g.poly([(3, 14), (29, 14), (29, 30), (3, 30)], "body")
    g.rect(2, 9, 30, 15, "act")
    g.rect(14, 9, 18, 30, "act", radius=False)
    stroke(g, "ink", [(16, 9), (10, 3), (8, 6), (16, 9), (24, 6), (22, 3), (16, 9)], w=1.5 if g.small else 2.5)


@glyph("setup")
def setup(g):
    free(g, circle(21, 11, 10, 20, 0, 270) + [(19, 9), (23, 13)], "act")
    free(g, [(15, 11), (21, 17), (8, 30), (2, 24)], "act")


@glyph("keyboard")
def keyboard(g):
    g.rect(1, 7, 31, 25, "body")
    keys = [box(x, y, x + 3, y + 3) for y in (10, 15) for x in ((5, 11, 17, 23) if g.small else (4, 9, 14, 19, 25))]
    many(g, "ink", keys + [box(9, 20, 23, 23)])


# ---- links ---------------------------------------------------------------
def _chain(g, dx=0, dy=0, s=1.0):
    k = g.m / 32
    w = {16: 2, 20: 2.5, 24: 3, 32: 4}[g.m]
    for cx, cy, tone in ((11, 21, "ink"), (21, 11, "act")):
        r, half = 5.5, 4.5
        u = math.sqrt(0.5)
        pts = []
        for x, a0 in ((half, -90), (-half, 90)):
            pts += circle(x, 0, r, 8, a0, a0 + 180)
        pts = [((cx + (a + b) * u) * s + dx, (cy + (b - a) * u) * s + dy) for a, b in pts]
        g.line([[(x * k, y * k) for x, y in pts + pts[:1]]], tone, w)


@glyph("links")
def links(g):
    _chain(g)


@glyph("link-add")
def link_add(g):
    _chain(g, s=0.82)
    plus(g)


@glyph("reload")
def reload(g):
    if g.small:  # one broad arrow: two small heads are lost at 16
        _turned(g, 16, 17, 12, 7, -10, 270, 6, "act")
        return
    for a in (0, 180):
        _turned(g, 16, 16, 13, 9, a + 15, a + 145, 4.5, "act")


@glyph("reimport")
def reimport(g):
    g.poly([(4, 2), (18, 2), (26, 10), (26, 13), (12, 13), (12, 30), (4, 30)], "sheet")
    _turned(g, 22, 22, 8, 5, 30, 300, 3.5, "act")


@glyph("workplane")
def workplane(g):
    free(g, [(9, 14), (31, 14), (23, 29), (1, 29)], "soft")
    free(g, [(9, 14), (31, 14), (30, 16), (8, 16)], "act")
    g.poly(arrow((16, 2), (0, -1), 6, 7, 2, 20), "ink")


@glyph("open-big")
def open_big(g):
    g.poly([(2, 3), (12, 3), (15, 7), (30, 7), (30, 29), (2, 29)], "body")
    g.rect(6, 16, 26, 22, "sheet", radius=False)
    g.rect(6, 16, 19, 22, "act", radius=False)


@glyph("mesh-cache")
def mesh_cache(g):
    for y, tone in ((2, "act"), (12, "body"), (22, "body")):
        g.rect(3, y, 29, y + 8, tone)
    many(g, "ink", [box(7, y + 3, 11, y + 5) for y in (12, 22)])


# ---- project -------------------------------------------------------------
@glyph("project-info")
def project_info(g):
    g.poly([(5, 30), (5, 8), (16, 2), (27, 8), (27, 30)], "act")
    many(g, "sheet", [box(14, 10, 18, 14), box(14, 17, 18, 26)])


@glyph("project-params")
def project_params(g):
    g.poly([(2, 30), (2, 10), (16, 2), (30, 10), (30, 30)], "body")
    many(g, "ink", [box(6, y, 26, y + 2) for y in (14, 23)])
    g.rect(17, 11, 23, 18, "act")
    g.rect(9, 20, 15, 27, "act")


@glyph("phases")
def phases(g):
    """One schedule card with its three bars stepping along."""
    g.rect(2, 3, 30, 29, "body")
    g.rect(5, 7, 17, 12, "ink", radius=False)
    g.rect(10, 14, 23, 19, "act", radius=False)
    g.rect(16, 21, 27, 26, "ink", radius=False)


@glyph("options")
def options(g):
    stroke(g, "ink", [(9, 16), (16, 16), (16, 7), (23, 7)], [(16, 16), (16, 25), (23, 25)])
    g.rect(2, 11, 12, 21, "body")
    g.rect(20, 2, 30, 12, "act")
    g.rect(20, 20, 30, 30, "soft")


def _grid_table(g, pts, head):
    g.poly(pts, "sheet")
    g.rect(*head, "act", radius=False)


@glyph("schedules")
def schedules(g):
    g.rect(2, 4, 30, 28, "sheet")
    g.rect(2, 4, 30, 11, "act", radius=False)
    many(g, "ink", [box(3, 16, 29, 18), box(3, 22, 29, 24), box(11, 11, 13, 27)])


@glyph("table-open")
def table_open(g):
    g.rect(2, 8, 24, 30, "sheet")
    g.rect(2, 8, 24, 14, "ink", radius=False)
    many(g, "ink", [box(3, 21, 23, 23), box(12, 14, 14, 29)])
    free(g, _spin(arrow((0, 0), (1, 0), 6, 6, 2.2, 13), (31, 1)), "act")


@glyph("grid-edit")
def grid_edit(g):
    many(g, "ink", [box(7, 10, 9, 30), box(19, 10, 21, 18), box(2, 21, 16, 23)])
    g.disc(8, 7, 5, "ink" if g.small else "sheet")
    g.disc(20, 7, 5, "ink" if g.small else "sheet")
    pencil(g, 16, 31, 1.15 if g.small else 1.0)


# ---- settings ------------------------------------------------------------
@glyph("units")
def units(g):
    g.poly([(3, 2), (30, 29), (3, 29)], "body")
    g.poly([(9, 16), (16, 23), (9, 23)], "act")


@glyph("snaps")
def snaps(g):
    pts = [(4, 3), (12, 3), (12, 17)] + circle(16, 17, 4, 8, 180, 0)[1:] + [(20, 3), (28, 3), (28, 17)]
    pts += circle(16, 17, 12, 16, 0, 180)[1:]
    g.poly(pts, "act")
    many(g, "body", [box(4, 3, 12, 10), box(20, 3, 28, 10)])


@glyph("object-styles")
def object_styles(g):
    many(g, "ink", [box(2, 3, 30, 5), box(2, 10, 30, 14)])
    g.rect(2, 19, 17, 28, "body")
    pencil(g, 17, 31, 1.0)


@glyph("script")
def script(g):
    g.rect(2, 4, 30, 28, "sheet")
    stroke(g, "act", [(7, 10), (13, 16), (7, 22)])
    g.rect(16, 20, 25, 23, "ink", radius=False)


@glyph("record")
def record(g):
    g.disc(16, 16, 14, "body")
    g.disc(16, 16, 7, "red")


# ---- assistant and checks ------------------------------------------------
def _star(cx, cy, r):
    q = r * 0.36
    return [(cx, cy - r), (cx + q, cy - q), (cx + r, cy), (cx + q, cy + q), (cx, cy + r), (cx - q, cy + q),
            (cx - r, cy), (cx - q, cy - q)]


@glyph("spark-why")
def spark_why(g):
    g.poly([(2, 2), (30, 2), (30, 24), (15, 24), (7, 30), (9, 24), (2, 24)], "body")
    free(g, _star(16, 13, 9), "act")


@glyph("spark-fix")
def spark_fix(g):
    (g.poly if g.small else lambda p, t: free(g, p, t))(_star(20, 12, 11), "act")
    g.poly([(13, 13), (19, 19), (8, 30), (2, 24)], "ink")


@glyph("gen-rules")
def gen_rules(g):
    g.poly([(3, 2), (21, 2), (21, 15), (16, 30), (3, 30)], "sheet")
    many(g, "ink", [box(7, y, 17, y + 2) for y in (8, 14, 20)])
    free(g, _star(23, 22, 9), "act")


@glyph("versions")
def versions(g):
    g.rect(2, 2, 20, 20, "body")
    g.rect(7, 7, 25, 25, "soft")
    g.rect(12, 12, 30, 30, "act")


def _tick(cx, cy, s):
    return [(cx - s, cy - s * 0.1), (cx - s * 0.6, cy - s * 0.5), (cx - s * 0.2, cy - s * 0.1),
            (cx + s * 0.7, cy - s), (cx + s * 1.1, cy - s * 0.6), (cx - s * 0.2, cy + s * 0.7)]


@glyph("model-check")
def model_check(g):
    cube(g, 13, 14, 12, ("sheet", "body", "body"))
    g.disc(22, 22, 9, "act")
    free(g, _tick(21.5, 22.5, 5), "sheet")


@glyph("check-shield")
def check_shield(g):
    g.poly([(4, 4), (16, 2), (28, 4), (28, 17), (22, 26), (16, 30), (10, 26), (4, 17)], "act")
    free(g, _tick(15.5, 16, 8), "sheet")


@glyph("clash")
def clash(g):
    g.rect(2, 2, 19, 19, "body")
    g.rect(13, 13, 30, 30, "body")
    g.rect(12, 12, 20, 20, "red")


@glyph("clash-report")
def clash_report(g):
    g.rect(4, 3, 28, 30, "sheet")
    g.rect(10, 1, 22, 7, "ink")
    free(g, _cross(16, 18, 9, 2.4), "red")


@glyph("coordination")
def coordination(g):
    for cx, cy, tone in ((16, 8, "act"), (8, 23, "body"), (24, 23, "body")):
        g.disc(cx, cy, 7, tone)
    stroke(g, "ink", [(13, 13), (10, 17)], [(19, 13), (22, 17)], [(14, 23), (18, 23)])


@glyph("query")
def query(g):
    _at45(g, 13, 13, box(10, -2.5, 25, 2.5), "ink")
    g.disc(13, 13, 11, "ink")
    g.disc(13, 13, 8, "sheet")
    g.rect(9, 9, 17, 17, "act")


@glyph("classify")
def classify(g):
    g.poly([(2, 7), (20, 7), (30, 16), (20, 25), (2, 25)], "act")
    g.disc(20, 16, 3, "sheet")


@glyph("globe")
def globe(g):
    g.disc(16, 16, 14, "act")
    w = 1 if g.m < 24 else 1.5 if g.m == 24 else 2
    oval = [(16 + 6 * math.cos(a * math.pi / 12), 16 + 10 * math.sin(a * math.pi / 12)) for a in range(25)]
    stroke(g, "sheet", [(7, 16), (25, 16)], oval, w=w)


# ---- meshes and sources --------------------------------------------------
def _mesh(g, pts, lines):
    free(g, pts, "body")
    stroke(g, "ink", pts + pts[:1], *lines, w={16: 1, 20: 1, 24: 1.5, 32: 2}[g.m])


@glyph("mesh-convert")
def mesh_convert(g):
    g.rect(2, 2, 30, 30, "body")
    g.rect(16, 2, 30, 30, "act")
    stroke(g, "ink", [(3, 3), (16, 16), (3, 29)], [(3, 16), (16, 16)], w={16: 1, 20: 1, 24: 1.5, 32: 2}[g.m])


@glyph("mesh-edit")
def mesh_edit(g):
    _mesh(g, [(2, 22), (10, 3), (24, 8), (14, 24)], [[(10, 3), (14, 24)]])
    pencil(g, 16, 31, 1.0)


@glyph("deliver")
def deliver(g):
    g.poly([(2, 12), (16, 6), (30, 12), (30, 26), (16, 31), (2, 26)], "body")
    free(g, [(2, 12), (16, 18), (30, 12), (16, 6)], "soft")
    free(g, [(14, 17), (18, 17), (18, 30), (14, 30)], "ink")
    g.poly(arrow((16, 1), (0, -1), 7, 6, 2.5, 13), "act")


@glyph("merge-file")
def merge_file(g):
    many(g, "body", [box(2, 2, 12, 12), box(20, 2, 30, 12)])
    stroke(g, "ink", [(7, 12), (7, 16), (16, 20)], [(25, 12), (25, 16), (16, 20)])
    g.rect(10, 19, 22, 30, "act")


@glyph("merge-conflict")
def merge_conflict(g):
    g.rect(2, 3, 11, 29, "body")
    g.rect(21, 3, 30, 29, "act")
    free(g, [(12, 8), (20, 14), (16, 16), (20, 18), (12, 24), (15, 17), (12, 16), (15, 15)], "red")


@glyph("source")
def source(g):
    pts = [(4, 7), (8, 4), (16, 2), (24, 4), (28, 7), (28, 25), (24, 28), (16, 30), (8, 28), (4, 25)]
    g.poly(pts, "body")
    free(g, [(4, 7), (8, 4), (16, 2), (24, 4), (28, 7), (24, 10), (16, 12), (8, 10)], "act")
    stroke(g, "ink", [(4, 16), (8, 19), (16, 20), (24, 19), (28, 16)], w={16: 1, 20: 1, 24: 1.5, 32: 2}[g.m])


# ---- massing: forms ------------------------------------------------------
@glyph("void-form")
def void_form(g):
    g.rect(2, 2, 30, 30, "body")
    g.rect(8, 8, 24, 24, "act")
    g.rect(12, 12, 20, 20, "sheet", radius=False)


@glyph("push-pull")
def push_pull(g):
    g.rect(3, 20, 29, 30, "body")
    g.rect(3, 16, 29, 20, "act", radius=False)
    g.poly(arrow((16, 1), (0, -1), 7, 7, 2.5, 14), "act")


@glyph("fillet")
def fillet(g):
    pts = [(3, 29), (3, 17)] + circle(17, 17, 14, 12, 180, 270)[1:] + [(29, 3), (29, 29)]
    g.poly(pts, "body")
    stroke(g, "act", circle(17, 17, 13, 12, 180, 270),
           w={16: 2.5, 20: 3, 24: 3.5, 32: 5}[g.m])


@glyph("chamfer")
def chamfer(g):
    g.poly([(3, 29), (3, 16), (16, 3), (29, 3), (29, 29)], "body")
    free(g, [(3, 16), (16, 3), (19, 6), (6, 19)], "act")


@glyph("shell")
def shell(g):
    g.poly([(3, 3), (10, 3), (10, 22), (22, 22), (22, 3), (29, 3), (29, 29), (3, 29)], "act")


@glyph("offset-face")
def offset_face(g):
    g.rect(2, 8, 18, 30, "body")
    g.rect(26, 2, 30, 30, "act", radius=False)
    g.poly(arrow((25, 19), (1, 0), 5, 5, 2, 9), "ink")


@glyph("split-face")
def split_face(g):
    g.rect(2, 2, 30, 30, "body")
    free(g, [(20, 3), (29, 3), (29, 29), (10, 29)], "soft")
    free(g, [(18, 2), (23, 2), (13, 30), (8, 30)], "act")


@glyph("push-region")
def push_region(g):
    g.poly([(2, 18), (10, 18), (10, 10), (22, 10), (22, 18), (30, 18), (30, 30), (2, 30)], "body")
    g.rect(10, 7, 22, 12, "act", radius=False)
    g.poly(arrow((16, 1), (0, -1), 4, 3, 1.5, 6), "ink")


@glyph("draft")
def draft(g):
    free(g, [(9, 4), (23, 4), (29, 29), (3, 29)], "body")
    free(g, [(23, 4), (29, 29), (25, 29), (19, 4)], "act")
    stroke(g, "ink", [(29, 3), (29, 20)], w=1 if g.m < 24 else 2)


@glyph("paint")
def paint(g):
    g.rect(3, 3, 25, 12, "act")
    stroke(g, "ink", [(25, 7), (29, 7), (29, 16), (15, 18), (15, 21)])
    g.rect(12, 20, 18, 30, "ink")


# ---- massing: elements by face -------------------------------------------
def _mass(g, pts):
    g.poly(pts, "body")


@glyph("wall-face")
def wall_face(g):
    _mass(g, [(12, 6), (29, 6), (29, 29), (12, 29)])
    g.rect(3, 2, 12, 30, "act", radius=False)


@glyph("curtain-face")
def curtain_face(g):
    _mass(g, [(14, 6), (29, 6), (29, 29), (14, 29)])
    many(g, "act", [box(2, y, 8, y + 8) for y in (2, 12, 22)])
    many(g, "act", [box(9, y, 14, y + 8) for y in (2, 12, 22)])


@glyph("slab-face")
def slab_face(g):
    _mass(g, [(6, 2), (26, 2), (26, 20), (6, 20)])
    g.rect(2, 20, 30, 30, "act", radius=False)


@glyph("roof-face")
def roof_face(g):
    _mass(g, [(6, 17), (16, 9), (26, 17), (26, 30), (6, 30)])
    g.poly([(16, 2), (31, 14), (27, 18), (16, 10), (5, 18), (1, 14)], "act")


@glyph("mass-floors")
def mass_floors(g):
    _mass(g, [(6, 2), (26, 2), (26, 30), (6, 30)])
    many(g, "act", [box(2, y, 30, y + 3) for y in (8, 17, 26)])


@glyph("custom-shape")
def custom_shape(g):
    pts = [(4, 26), (5, 12), (12, 4), (19, 9), (28, 6), (27, 20), (20, 28)]
    free(g, pts, "soft")
    stroke(g, "act", pts + pts[:1], w={16: 1, 20: 1.5, 24: 2, 32: 2}[g.m])
    many(g, "ink", [box(x - 2, y - 2, x + 2, y + 2) for x, y in ((4, 26), (12, 4), (28, 6), (20, 28))])


@glyph("panelize")
def panelize(g):
    g.rect(2, 4, 30, 28, "soft")
    g.rect(11, 16, 21, 28, "act", radius=False)
    many(g, "act", [box(10, 5, 12, 27), box(20, 5, 22, 27), box(3, 15, 29, 17)])


@glyph("surface-shell")
def surface_shell(g):
    top = circle(16, 22, 14, 16, 180, 360)
    low = circle(16, 25, 6, 16, 360, 180)
    pts = top + [(30, 25)] + low + [(2, 25)]
    if g.small:
        g.poly(pts, "act")
    else:
        free(g, pts, "act")


@glyph("thicken")
def thicken(g):
    g.rect(2, 20, 30, 24, "ink", radius=False)
    g.rect(2, 24, 30, 30, "act", radius=False)
    g.poly(arrow((16, 2), (0, -1), 6, 6, 2.5, 15), "act")


@glyph("timeline-family")
def timeline_family(g):
    cube(g, 16, 10, 9)
    many(g, "ink", [box(2, 25, 30, 27), box(2, 22, 10, 30), box(22, 22, 30, 30)])
    g.rect(12, 22, 20, 30, "act")


def _union(g):
    return [(2, 2), (20, 2), (20, 12), (30, 12), (30, 30), (12, 30), (12, 20), (2, 20)]


@glyph("mass-union")
def mass_union(g):
    g.poly(_union(g), "act")


@glyph("mass-subtract")
def mass_subtract(g):
    g.poly([(2, 2), (20, 2), (20, 12), (12, 12), (12, 20), (2, 20)], "act")
    g.rect(12, 12, 30, 30, "frame")


@glyph("mass-intersect")
def mass_intersect(g):
    g.rect(2, 2, 21, 21, "frame")
    g.rect(11, 11, 30, 30, "frame")
    g.rect(11, 11, 21, 21, "act", radius=False)


@glyph("unjoin-geom")
def unjoin_geom(g):
    g.rect(2, 2, 17, 17, "body")
    g.rect(17, 17, 30, 30, "act")
    free(g, [(27, 2), (30, 5), (24, 11), (21, 8)], "ink")
    free(g, [(8, 21), (11, 24), (5, 30), (2, 27)], "ink")


# ---- systems: symbols ----------------------------------------------------
@glyph("connect")
def connect(g):
    g.rect(2, 11, 10, 21, "body")
    g.rect(22, 11, 30, 21, "body")
    g.rect(10, 8, 22, 24, "act")


@glyph("disconnect")
def disconnect(g):
    g.rect(2, 12, 11, 20, "body")
    g.rect(21, 12, 30, 20, "body")
    for y0, y1 in ((3, 9), (29, 23)):
        free(g, [(9, y0), (13, y0), (17, y1), (13, y1)], "act")
        free(g, [(19, y0), (23, y0), (19, y1), (15, y1)], "act") if False else None


@glyph("system")
def system(g):
    stroke(g, "ink", [(16, 9), (16, 16), (6, 16), (6, 23)], [(16, 16), (26, 16), (26, 23)], [(16, 16), (16, 23)])
    g.rect(10, 2, 22, 11, "act")
    for x in (2, 12, 22):
        g.rect(x, 22, x + 8, 30, "body")


@glyph("route")
def route(g):
    stroke(g, "act", [(7, 25), (16, 25), (16, 7), (25, 7)], w={16: 2, 20: 3, 24: 4, 32: 4}[g.m])
    g.rect(2, 20, 12, 30, "body")
    g.rect(20, 2, 30, 12, "body")


@glyph("system-browser")
def system_browser(g):
    stroke(g, "ink", [(6, 9), (6, 26), (13, 26)], [(6, 16), (13, 16)])
    g.rect(2, 2, 16, 9, "act")
    g.rect(14, 12, 30, 20, "body")
    g.rect(14, 22, 30, 30, "body")


# ---- material objects ----------------------------------------------------
def _sm(m, dark, solid_, detail=()):
    """`flat` with the contour a whole pixel wide: pale steel and concrete vanish without it."""
    parts_ = flat(16, dark, solid_, detail)
    if not dark:
        parts_[0] = parts_[0].replace('stroke-width="1"', 'stroke-width="2"')
    return parts_ if m == 16 else [f'<g transform="scale({m / 16:g})">'] + parts_ + ["</g>"]


def _tube(g, mat, r, x0, x1, cy, cz, cap=True):
    """A round run along x: three bands by the light and the open end."""
    top, left, right, _ = g.mat(mat)
    at = lambda x, a: (x, cy + r * math.cos(math.radians(a)), cz + r * math.sin(math.radians(a)))
    for a0, a1, tone in ((-45, 15, right), (15, 65, left), (65, 135, top)):
        arc = [a0 + (a1 - a0) * i / 5 for i in range(6)]
        g.face([at(x0, a) for a in arc] + [at(x1, a) for a in arc[::-1]], tone)
    if cap:
        g.face([at(x1, a) for a in range(0, 360, 20)], left)


def pipe_b(g):
    g.ox, g.oy = 16, 16
    _tube(g, "steel", 5, -10, 10, 0, 0)
    _tube(g, "steel", 7, 6, 10, 0, 0)
    g.face([(10.2, 3.5 * math.cos(a * math.pi / 9), 3.5 * math.sin(a * math.pi / 9)) for a in range(18)],
           "#2E3849", False)


def _bands(y0, y1, x0, x1, mat):
    t, l, r, _ = MAT[mat]
    third = (y1 - y0) // 3
    return [(rc(x0, y0, x1, y1), l)], [(rc(x0, y0, x1, y0 + third), t), (rc(x0, y1 - third, x1, y1), r)]


def pipe_s(m, dark):
    a, b = _bands(5, 11, 1, 12, "steel")
    flange = (rc(11, 3, 15, 13), MAT["steel"][2])
    return _sm(m, dark, a + [flange], b + [(rc(11, 3, 15, 6), MAT["steel"][1])])


def conduit_b(g):
    g.ox, g.oy = 16, 16
    for y in (-6, 6):
        _tube(g, "steel", 4, -11, 11, y, 0)
        g.face([(11.2, y + 2 * math.cos(a * math.pi / 6), 2 * math.sin(a * math.pi / 6)) for a in range(12)],
               "#2E3849", False)


def conduit_s(m, dark):
    s = MAT["steel"]
    runs = [(rc(1, 3, 15, 6), s[1]), (rc(1, 10, 15, 13), s[1])]
    return _sm(m, dark, runs + [(rc(9, 2, 12, 14), s[2])], [(rc(1, 3, 9, 4), s[0]), (rc(1, 10, 9, 11), s[0])])


def duct_b(g):
    g.ox, g.oy = 14, 17
    g.box(-9, -6, -6, 9, 6, 6, "steel")
    g.box(9, -7, -7, 12, 7, 7, "steel")
    g.face([(12, -4, -4), (12, 4, -4), (12, 4, 4), (12, -4, 4)], "#2E3849", False)


def duct_s(m, dark):
    s = MAT["steel"]
    return _sm(m, dark, [(rc(1, 4, 12, 12), s[1]), (rc(11, 2, 15, 14), s[2])],
               [(rc(1, 4, 11, 6), s[0]), (rc(4, 6, 5, 12), s[2]), (rc(7, 6, 8, 12), s[2])])


def tray_b(g):
    g.ox, g.oy = 16, 15
    g.box(-11, -7, -4, 11, -5, 2, "steel")
    for x in (-8, 0, 8):
        g.box(x - 2, -5, -4, x + 2, 6, -2, "conc")
    g.box(-11, 6, -4, 11, 8, 2, "steel")


def tray_s(m, dark):
    s, c = MAT["steel"], MAT["conc"]
    rails = [(rc(1, 2, 15, 5), s[1]), (rc(1, 11, 15, 14), s[2])]
    rungs = [(rc(x, 5, x + 2, 11), c[2]) for x in (3, 7, 11)]
    return _sm(m, dark, rails + rungs, [(rc(1, 2, 15, 3), s[0])])


def fitting_s(m, dark):
    s = MAT["steel"]
    elbow = "M2 3H7C11.5 3 14 6 14 10V13H8V10.5Q8 9 6.5 9H2Z"
    return _sm(m, dark, [(elbow, s[1]), (rc(1, 2, 3, 10), s[2]), (rc(7, 12, 15, 14), s[2])],
               [("M3 3H7C11.5 3 14 6 14 10V12H12V10Q12 5 7 5H3Z", s[0])])


def equipment_b(g):
    g.ox, g.oy = 16, 17
    g.box(-10, -7, -7, 10, 7, 7, "steel")
    ring = lambda r, y=7.2: [(-2 + r * math.cos(a * math.pi / 10), y, r * math.sin(a * math.pi / 10))
                             for a in range(20)]
    g.face(ring(5.5), "#2E3849", False)
    g.face(ring(2), g.mat("conc")[1], False)
    g.box(-6, -4, 7, 2, 4, 10, "conc")


def equipment_s(m, dark):
    s, c = MAT["steel"], MAT["conc"]
    return _sm(m, dark, [(rc(1, 4, 15, 14), s[1]), (rc(4, 2, 12, 4), c[2])],
               [(rc(1, 4, 15, 6), s[0]), ("M6 6.5A3.5 3.5 0 1 1 5.99 6.5Z", "#2E3849"), (rc(5, 9, 7, 11), c[0]),
                (rc(11, 8, 13, 9), s[3]), (rc(11, 11, 13, 12), s[3])])


def terminal_b(g):
    g.ox, g.oy = 16, 16
    g.box(-11, -11, -2, 11, 11, 2, "conc")
    for d, col in ((8, g.mat("steel")[2]), (5.5, g.mat("conc")[0]), (3, g.mat("steel")[2])):
        g.face([(-d, -d, 2.1), (d, -d, 2.1), (d, d, 2.1), (-d, d, 2.1)], col, False)


def terminal_s(m, dark):
    c, s = MAT["conc"], MAT["steel"]
    return _sm(m, dark, [(rc(1, 1, 15, 15), c[1])],
               [(rc(3, 3, 13, 13), s[2]), (rc(5, 5, 11, 11), c[0]), (rc(7, 7, 9, 9), s[2])])


def fixture_b(g):
    """A wash basin with its tap."""
    g.ox, g.oy = 16, 17
    g.box(-9, -10, 0, 9, -7, 6, "conc")
    g.box(-9, -7, -5, 9, 8, 2, "conc")
    g.face([(-6, -4, 2.1), (6, -4, 2.1), (6, 5, 2.1), (-6, 5, 2.1)], g.mat("steel")[0], False)
    g.box(-1.5, -9, 6, 1.5, -6, 11, "steel")
    g.box(-1.5, -6, 9, 1.5, -2, 11, "steel")


def fixture_s(m, dark):
    c, s = MAT["conc"], MAT["steel"]
    bowl = "M1 8H15V10Q14 15 8 15Q2 15 1 10Z"
    return _sm(m, dark, [(bowl, c[1]), ("M7 2H12V5H10V4H9V8H7Z", s[2])], [(rc(1, 8, 15, 10), c[0])])


def light_b(g):
    """A recessed panel luminaire seen from below, with its glow."""
    g.ox, g.oy = 16, 16
    g.box(-10, -7, 0, 10, 7, 4, "steel")
    g.face([(-8, 7.1, 0.8), (8, 7.1, 0.8), (8, 7.1, 3.2), (-8, 7.1, 3.2)], "#F6D36B", False)
    g.face([(10.1, -5, 0.8), (10.1, 5, 0.8), (10.1, 5, 3.2), (10.1, -5, 3.2)], "#E0B440", False)


def light_s(m, dark):
    s = MAT["steel"]
    shade = "M5 5H11L15 12H1Z"
    return _sm(m, dark, [(rc(7, 1, 9, 5), s[2]), (shade, s[1]), ("M4 12H12Q11 15 8 15Q5 15 4 12Z", "#A87F14")],
               [("M5 5H11L11.5 6H4.5Z", s[0])])


def device_b(g):
    """A socket outlet plate."""
    g.ox, g.oy = 16, 16
    g.box(-10, -3, -10, 10, 1, 10, "conc")
    disc = lambda cx, cz, r: [(cx + r * math.cos(a * math.pi / 10), 1.1, cz + r * math.sin(a * math.pi / 10))
                              for a in range(20)]
    g.face(disc(0, 0, 7), g.mat("conc")[2], False)
    for x in (-3, 3):
        g.face(disc(x, 0, 1.6), "#2E3849", False)


def device_s(m, dark):
    c = MAT["conc"]
    return _sm(m, dark, [(rc(2, 2, 14, 14), c[1])],
               [("M8 4A4 4 0 1 1 7.99 4Z", c[0]), (rc(5, 7, 7, 9), "#2E3849"), (rc(9, 7, 11, 9), "#2E3849")])


for _name, _big, _small in (("pipe", pipe_b, pipe_s), ("conduit", conduit_b, conduit_s), ("duct", duct_b, duct_s),
                            ("tray", tray_b, tray_s), ("fitting", None, fitting_s),
                            ("equipment", equipment_b, equipment_s), ("air-terminal", terminal_b, terminal_s),
                            ("fixture", fixture_b, fixture_s), ("light", light_b, light_s),
                            ("device", device_b, device_s)):
    register(_name, _big, _small)


def material_b(g):
    g.ox, g.oy = 16, 19
    for z, mat in ((-9, "conc"), (-2, "wood"), (5, "brick")):
        g.box(-7, -7, z, 7, 7, z + 6, mat)


def material_s(m, dark):
    b, w, c = MAT["brick"], MAT["wood"], MAT["conc"]
    return _sm(m, dark, [(rc(2, 1, 14, 6), b[1]), (rc(2, 6, 14, 10), w[1]), (rc(2, 10, 14, 15), c[2])],
               [(rc(2, 1, 14, 3), b[0]), (rc(2, 6, 14, 7), w[0]), (rc(2, 10, 14, 11), c[0])])


register("material", material_b, material_s)
