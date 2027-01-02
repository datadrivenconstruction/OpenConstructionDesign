# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Groups, selection, clipboard, levels, work planes and the 3D tools of the Solid style (see solid.py)."""
import math

from solid import glyph
from solid_arch import small
from solid_file import box, circle, free, many, pencil, stroke
from solid_iso import MAT, rc
from solid_manage import cube
from solid_modify import _cursor


def _dashed(g, x0, y0, x1, y1, tone="ink", n=3):
    """A dashed rectangle drawn as corners and mid dashes (32 grid)."""
    t = 2
    w = (x1 - x0 - t) / 4
    h = (y1 - y0 - t) / 4
    parts = []
    for y in (y0, y1 - t):
        parts += [box(x0, y, x0 + w, y + t), box(x0 + 1.6 * w, y, x0 + 2.6 * w, y + t), box(x1 - w, y, x1, y + t)]
    for x in (x0, x1 - t):
        parts += [box(x, y0 + t, x + t, y0 + h), box(x, y0 + 1.6 * h, x + t, y0 + 2.6 * h), box(x, y1 - h, x + t, y1 - t)]
    many(g, tone, parts)


# ---- creation in 3D ------------------------------------------------------
def _beam(g):
    g.box(0, 0, 0, 20, 5, 6, "steel")
    g.box(20, 0, 0, 23, 5, 6, "act")


small("beam-3d", _beam, [(rc(1, 6, 15, 11), MAT["steel"][1])],
      [(rc(1, 6, 15, 7), MAT["steel"][0]), (rc(11, 6, 15, 11), MAT["act"][2])])


def _column(g):
    g.box(0, 0, 0, 14, 14, 3, "act")
    g.box(3, 3, 3, 11, 11, 21, "conc")


small("column-3d", _column, [(rc(5, 1, 11, 12), MAT["conc"][1]), (rc(2, 12, 14, 15), MAT["act"][2])],
      [(rc(5, 1, 8, 12), MAT["conc"][0])])


def _wall(g):
    g.box(0, 0, 0, 22, 4, 3, "act")
    g.box(0, 0, 3, 22, 4, 15, "brick")


small("wall-3d", _wall, [(rc(1, 3, 15, 11), MAT["brick"][1]), (rc(1, 11, 15, 14), MAT["act"][2])],
      [(rc(1, 3, 15, 5), MAT["brick"][0])])


def _floor(g):
    g.box(0, 0, 0, 17, 17, 4, "conc")
    for x, y in ((0, 0), (14, 0), (0, 14), (14, 14)):
        g.box(x, y, 4, x + 3, y + 3, 7, "act")


small("floor-3d", _floor, [(rc(1, 4, 15, 13), MAT["conc"][1])],
      [(rc(1, 4, 15, 6), MAT["conc"][0]), (rc(1, 2, 5, 6), MAT["act"][2]), (rc(11, 2, 15, 6), MAT["act"][2]),
       (rc(1, 11, 5, 15), MAT["act"][2]), (rc(11, 11, 15, 15), MAT["act"][2])])


# ---- groups --------------------------------------------------------------
def _group(g, size=26):
    """Four corner brackets round a blue member."""
    a, b, t, n = 2, size, 3, 8
    many(g, "ink", [[(a, a), (n, a), (n, a + t), (a + t, a + t), (a + t, n), (a, n)],
                    [(b - n + a, a), (b, a), (b, n), (b - t, n), (b - t, a + t), (b - n + a, a + t)],
                    [(a, b - n + a), (a + t, b - n + a), (a + t, b - t), (n, b - t), (n, b), (a, b)],
                    [(b - t, b - n + a), (b, b - n + a), (b, b), (b - n + a, b), (b - n + a, b - t), (b - t, b - t)]])


def _member(g, size=26):
    c = (2 + size) / 2
    g.rect(c - 6, c - 6, c + 6, c + 6, "act")


for _name, _mark, _tone in (("group-add", "plus", "act"), ("group-delete", "cross", "red"),
                            ("group-cancel", "cross", "ink"), ("group-finish", "check", "act"),
                            ("group-remove", "minus", "ink")):
    def _draw(g, mark=_mark, tone=_tone):
        _group(g)
        _member(g)
        g.badge(mark, tone)

    glyph(_name)(_draw)


@glyph("group-edit")
def group_edit(g):
    _group(g)
    if not g.small:
        _member(g)
    else:
        g.rect(8, 8, 18, 18, "act")
    pencil(g, 14, 31, 1.05, "ink")


@glyph("group-select")
def group_select(g):
    _group(g)
    _member(g)
    _cursor(g, 17, 13)


def _pin(g, cx, cy, r, tone):
    pts = circle(cx, cy, r, 14, 135, 405)
    free(g, pts + [(cx, cy + r * 1.9)], tone)


@glyph("group-place")
def group_place(g):
    _group(g, 30)
    _pin(g, 16, 13, 7, "act")
    if not g.small:
        g.disc(16, 13, 3, "paper")


# ---- selection -----------------------------------------------------------
@glyph("box-select")
def box_select(g):
    _dashed(g, 2, 2, 24, 24, "act")
    _cursor(g, 17, 13)


@glyph("sel-invert")
def sel_invert(g):
    g.rect(2, 2, 30, 30, "body")
    free(g, [(29, 3), (29, 29), (3, 29)], "act")


@glyph("sel-chain")
def sel_chain(g):
    g.poly([(2, 23), (13, 23), (13, 3), (27, 3), (27, 10), (20, 10), (20, 30), (2, 30)], "act")
    for x, y in ((6, 26), (26, 6)):
        g.disc(x, y, 4, "ink")


@glyph("sel-connected")
def sel_connected(g):
    stroke(g, "ink", [(16, 17), (6, 7)], [(16, 17), (26, 7)], [(16, 17), (16, 27)])
    for x, y in ((6, 7), (26, 7), (16, 26)):
        g.disc(x, y, 4, "ink")
    g.disc(16, 17, 6, "act")


@glyph("same-cat")
def same_cat(g):
    g.rect(2, 2, 13, 13, "act")
    g.rect(17, 2, 28, 13, "act")
    g.disc(8, 23, 6, "body")
    _cursor(g, 16, 12)


def _folder(g):
    g.poly([(2, 4), (12, 4), (15, 7), (30, 7), (30, 29), (2, 29)], "body")


@glyph("same-cat-project")
def same_cat_project(g):
    _folder(g)
    g.rect(6, 13, 15, 23, "act")
    g.rect(18, 13, 27, 23, "act")


@glyph("similar-project")
def similar_project(g):
    _folder(g)
    g.rect(6, 13, 15, 23, "act")
    free(g, [(22.5, 11), (28, 23), (17, 23)], "ink")


@glyph("set-save")
def set_save(g):
    _dashed(g, 2, 2, 24, 24)
    g.poly([(13, 11), (29, 11), (29, 30), (21, 24), (13, 30)], "act")


# ---- clipboard and properties --------------------------------------------
def _clipboard(g):
    g.rect(4, 4, 28, 30, "body")
    g.rect(11, 1, 21, 7, "ink")


@glyph("paste-params")
def paste_params(g):
    _clipboard(g)
    for y, x in ((14, 19), (22, 11)):
        g.rect(8, y - 1, 24, y + 1, "ink", radius=False)
        g.disc(x, y, 3.5, "act")


@glyph("paste-levels")
def paste_levels(g):
    _clipboard(g)
    for y in (13, 23):
        g.rect(8, y, 19, y + 2, "ink", radius=False)
        free(g, [(18, y - 4), (26, y - 4), (22, y + 2)], "act")


@glyph("copy-params")
def copy_params(g):
    g.rect(2, 2, 22, 22, "soft")
    g.rect(10, 10, 30, 30, "body")
    for y, x in ((16, 23), (24, 17)):
        g.rect(13, y - 1, 27, y + 1, "ink", radius=False)
        g.disc(x, y, 3, "act")


@glyph("match-type")
def match_type(g):
    g.rect(3, 3, 25, 13, "act")
    stroke(g, "ink", [(25, 8), (29, 8), (29, 18), (15, 18), (15, 21)])
    g.rect(12, 20, 18, 30, "ink")


# ---- levels, walls, curtain ----------------------------------------------
def _level(g, y):
    g.rect(2, y, 30, y + 2, "ink", radius=False)
    free(g, [(5, y - 9), (17, y - 9), (11, y)], "act")


@glyph("level-edit")
def level_edit(g):
    _level(g, 13)
    pencil(g, 14, 30, 1.0, "ink")


@glyph("level-delete")
def level_delete(g):
    _level(g, 12)
    g.badge("cross", "red")


@glyph("wall-edit")
def wall_edit(g):
    g.poly([(2, 3), (30, 3), (30, 15), (2, 15)], "body")
    if not g.small:
        for x in (8, 17):
            free(g, [(x, 13), (x + 8, 5), (x + 11, 5), (x + 3, 13)], "ink")
    pencil(g, 12, 31, 1.05, "act")


@glyph("curtain-edit")
def curtain_edit(g):
    g.rect(2, 2, 22, 22, "ink")
    many(g, "soft", [box(5, 5, 11, 11), box(13, 5, 19, 11), box(5, 13, 11, 19), box(13, 13, 19, 19)])
    pencil(g, 15, 31, 1.0, "act")


@glyph("wall-attach")
def wall_attach(g):
    g.poly([(2, 12), (16, 2), (30, 12), (30, 16), (16, 6), (2, 16)], "ink")
    g.rect(8, 22, 24, 30, "body")
    free(g, [(16, 10), (23, 17), (18.5, 17), (18.5, 22), (13.5, 22), (13.5, 17), (9, 17)], "act")


@glyph("switch-join")
def switch_join(g):
    """A corner of two walls in one piece, one running through, and the arrow that changes places."""
    g.poly([(2, 2), (12, 2), (12, 20), (30, 20), (30, 30), (2, 30)], "body")
    g.rect(2, 2, 12, 30, "act", radius=False)
    free(g, [(30, 2), (30, 11), (27, 8), (21, 14), (24, 17), (15, 17), (15, 8), (18, 11), (24, 5), (21, 2)], "ink")


@glyph("demolish")
def demolish(g):
    g.poly([(2, 3), (16, 3), (11, 11), (17, 17), (12, 29), (2, 29)], "body")
    many(g, "red", [box(20, 3, 24, 6), box(27, 3, 30, 6), box(27, 10, 30, 16), box(27, 20, 30, 29),
                    box(17, 26, 23, 29)])


# ---- arranging -----------------------------------------------------------
@glyph("distribute")
def distribute(g):
    g.rect(2, 2, 30, 5, "ink", radius=False)
    g.rect(2, 27, 30, 30, "ink", radius=False)
    for x in (2, 12, 22):
        g.rect(x, 11, x + 8, 21, "act")


@glyph("divide")
def divide(g):
    g.rect(2, 14, 30, 18, "ink", radius=False)
    many(g, "act", [box(x, 7, x + 4, 25) for x in (9, 19)])


@glyph("wall-unite")
def wall_unite(g):
    """Two pieces above, the one wall they make below."""
    g.rect(2, 3, 13, 11, "body")
    g.rect(19, 3, 30, 11, "body")
    g.rect(2, 19, 30, 29, "act")


@glyph("flip")
def flip(g):
    g.rect(2, 13, 30, 19, "body")
    free(g, [(16, 1), (23, 9), (9, 9)], "act")
    free(g, [(16, 31), (23, 23), (9, 23)], "act")


@glyph("flip-hand")
def flip_hand(g):
    g.rect(13, 2, 19, 30, "body")
    free(g, [(1, 16), (9, 9), (9, 23)], "act")
    free(g, [(31, 16), (23, 9), (23, 23)], "act")


@glyph("gizmo")
def gizmo(g):
    free(g, [(10, 2), (16, 10), (12, 10), (12, 22), (8, 22), (8, 10), (4, 10)], "act")
    free(g, [(30, 22), (22, 28), (22, 24), (10, 24), (10, 20), (22, 20), (22, 16)], "ink")
    if not g.small:
        g.disc(10, 22, 4, "body")


# ---- visibility and snapping in 3D ---------------------------------------
def _cube_at(g, cx, cy, r, faces=("soft", "act", "joined")):
    if g.small:  # front and top only, on whole pixels
        h = r * 0.4
        g.poly([(cx - r, cy - h), (cx - r / 2, cy - r), (cx + r, cy - r), (cx + r / 2, cy - h)], faces[0])
        g.rect(cx - r, cy - h, cx + r / 2, cy + r, faces[1], radius=False)
        g.poly([(cx + r / 2, cy - h), (cx + r, cy - r), (cx + r, cy + h), (cx + r / 2, cy + r)], faces[2])
    else:
        cube(g, cx, cy, r, faces)


@glyph("hide-cat-3d")
def hide_cat(g):
    _cube_at(g, 16, 16, 12, ("body", "faded", "body"))
    free(g, [(26, 2), (30, 6), (6, 30), (2, 26)], "ink")


@glyph("isolate-cat-3d")
def isolate_cat(g):
    _cube_at(g, 13, 13, 11)
    many(g, "ink", [box(25, 14, 30, 19), box(25, 24, 30, 29), box(15, 26, 20, 31)])


def _eye_shape(g, cx, cy, rx, ry, tone):
    top = [(cx - rx + 2 * rx * i / 16, cy - ry * (1 - (2 * i / 16 - 1) ** 2)) for i in range(17)]
    free(g, top + [(x, 2 * cy - y) for x, y in top[-2:0:-1]], tone)


@glyph("reveal-3d")
def reveal_3d(g):
    _eye_shape(g, 15, 10, 13, 9, "ink")
    g.disc(15, 10, 4, "paper")
    _cube_at(g, 21, 23, 8)


@glyph("hide-apply")
def hide_apply(g):
    _eye_shape(g, 15, 13, 13, 10, "body")
    free(g, [(23, 2), (27, 5), (7, 26), (3, 23)], "ink")
    g.badge("check")


@glyph("snap-3d")
def snap_3d(g):
    _cube_at(g, 11, 11, 9, ("body", "ink", "body"))
    pts = [(14, 16), (19, 16), (19, 23)] + circle(22, 23, 3, 8, 180, 0) + [(25, 16), (30, 16), (30, 23)]
    pts += circle(22, 23, 8, 14, 0, 180) + [(14, 23)]
    free(g, pts, "act")


# ---- families ------------------------------------------------------------
@glyph("family-inplace")
def family_inplace(g):
    _group(g, 30)
    _cube_at(g, 16, 16, 9)


@glyph("family-make")
def family_make(g):
    _dashed(g, 2, 2, 17, 17)
    _cube_at(g, 21, 21, 10)


for _name, _mark, _tone in (("family-finish", "check", "act"), ("family-cancel", "cross", "ink")):
    def _draw(g, mark=_mark, tone=_tone):
        _cube_at(g, 14, 14, 12)
        g.badge(mark, tone)

    glyph(_name)(_draw)


@glyph("drafting-new")
def drafting_new(g):
    g.poly([(3, 3), (3, 29), (29, 29)], "body")
    g.poly([(8, 16), (8, 24), (16, 24)], "paper")
    g.badge("plus")


# ---- work planes ---------------------------------------------------------
def _plane(g, cy=21, ry=9):
    free(g, [(16, cy - ry - 1), (31, cy), (16, cy + ry + 1), (1, cy)], "act")
    free(g, [(16, cy - ry + 1), (28, cy), (16, cy + ry - 1), (4, cy)], "soft")


@glyph("wp-face")
def wp_face(g):
    _cube_at(g, 16, 16, 13, ("act", "ink", "ink"))


@glyph("wp-level")
def wp_level(g):
    _plane(g)
    free(g, [(10, 2), (24, 2), (17, 14)], "ink")


@glyph("wp-points")
def wp_points(g):
    _plane(g, 17, 10)
    for x, y in ((16, 6), (6, 19), (25, 21)):
        g.disc(x, y, 4, "ink")


@glyph("wp-ref")
def wp_ref(g):
    _plane(g, 17, 10)
    many(g, "ink", [box(14, 1, 18, 8), box(14, 12, 18, 21), box(14, 25, 18, 31)])


# ---- plus and close ------------------------------------------------------
def _cross_lines(g, tone, diagonal):
    c = g.m / 2
    a = ({16: 4, 20: 5, 24: 5.5, 32: 8} if diagonal else {16: 5, 20: 6, 24: 7, 32: 10})[g.m]
    w = ({16: 2.5, 20: 3, 24: 3.5, 32: 5} if diagonal else {16: 2, 20: 2, 24: 2, 32: 4})[g.m]
    ends = ([[(c - a, c - a), (c + a, c + a)], [(c + a, c - a), (c - a, c + a)]] if diagonal
            else [[(c - a, c), (c + a, c)], [(c, c - a), (c, c + a)]])
    g.line(ends, tone, w)


@glyph("plus")
def plus_(g):
    _cross_lines(g, "act", False)


@glyph("close")
def close_(g):
    _cross_lines(g, "ink", True)
