# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Panel, status bar, menu and assistant glyphs of the Solid style (see solid.py). 32 grid."""
import math

from solid import arrow, glyph, num


def _w(g, k=1.0):
    """Stroke width: whole pixels, 2 px up to 24, 3 px at 32."""
    return max(1, round((3 if g.m == 32 else 2) * k))


def _even(g):
    """4 px at 32: an odd stroke on whole pixels blurs both edges."""
    return 1.34 if g.m == 32 else 1


def _l(g, tone, *lines, k=1.0):
    g.line([g.pts(p) for p in lines], tone, _w(g, k))


def _ring(g, cx, cy, r, tone="ink", fill="paper"):
    g.disc(cx, cy, r, tone)
    g.disc(cx, cy, r - (4 if g.m < 32 else 3), fill)


def _arrow(g, tip, way, tone="act", half=7, head=8, shaft=3, length=18):
    g.poly(arrow(tip, way, half, head, shaft, length), tone)


def _spark(g, cx, cy, r, tone="act"):
    k = r * 0.28
    g.poly([(cx, cy - r), (cx + k, cy - k), (cx + r, cy), (cx + k, cy + k), (cx, cy + r), (cx - k, cy + k),
            (cx - r, cy), (cx - k, cy - k)], tone)


def _cursor(g, x, y, k=1.0, tone="act"):
    pts = [(0, 0), (0, 17), (4.5, 13), (7.5, 19), (11.5, 17), (8.5, 11.5), (14, 11)]
    g.poly([(x + a * k, y + b * k) for a, b in pts], tone)


def _win(g):
    """A window frame with its title bar."""
    g.rect(2, 4, 30, 28, "ink")
    g.rect(4, 10, 28, 26, "paper", False)


# ---- assistant ------------------------------------------------------------
@glyph("ai-chat")
def ai_chat(g):
    g.poly([(3, 4), (29, 4), (29, 22), (16, 22), (8, 29), (8, 22), (3, 22)], "act")
    for x in (8, 14, 20):
        g.rect(x, 11, x + 4, 15, "paper", False)


@glyph("ai-build")
def ai_build(g):
    g.rect(3, 12, 21, 29, "body")
    g.rect(3, 12, 21, 17, "ink")
    _spark(g, 22, 10, 8)


@glyph("ai-review")
def ai_review(g):
    _ring(g, 13, 13, 11)
    _l(g, "ink", [(20, 20), (28, 28)], k=1.6)
    _spark(g, 13, 13, 6)


@glyph("attach")
def attach(g):
    _l(g, "ink", [(25, 9), (25, 28), (7, 28), (7, 4), (19, 4), (19, 22), (13, 22), (13, 10)], k=_even(g))


@glyph("picture")
def picture(g):
    g.rect(3, 5, 29, 27, "ink")
    g.rect(5, 7, 27, 25, "soft", False)
    g.disc(21, 12, 3, "amber")
    g.poly([(5, 25), (13, 14), (19, 22), (22, 19), (27, 25)], "act")


@glyph("tune")
def tune(g):
    for x in (6, 16, 26):
        g.rect(x - 1, 3, x + 1, 29, "ink", False)
    for x, y in ((6, 19), (16, 7), (26, 15)):
        g.rect(x - 4, y, x + 4, y + 7, "act")


# ---- messages and state ---------------------------------------------------
@glyph("info")
def info(g):
    g.disc(16, 16, 13, "act")
    g.rect(14, 7, 18, 11, "paper", False)
    g.rect(14, 14, 18, 25, "paper", False)


@glyph("error")
def error(g):
    g.poly([(10, 3), (22, 3), (29, 10), (29, 22), (22, 29), (10, 29), (3, 22), (3, 10)], "red")
    g.rect(14, 8, 18, 19, "paper", False)
    g.rect(14, 21, 18, 25, "paper", False)


@glyph("level-success")
def level_success(g):
    g.disc(16, 16, 13, "act")
    _l(g, "paper", [(9, 16), (14, 21), (23, 11)], k=1.4)


@glyph("issues")
def issues(g):
    g.rect(4, 3, 7, 29, "ink", False)
    g.poly([(7, 3), (28, 3), (22, 11), (28, 19), (7, 19)], "amber_rim")
    g.poly([(7, 5), (24, 5), (19, 11), (24, 17), (7, 17)], "amber")


@glyph("lock")
def lock(g):
    _l(g, "ink", [(10, 15), (10, 9), (13, 5), (19, 5), (22, 9), (22, 15)], k=1.4)
    g.rect(5, 14, 27, 29, "act")
    g.rect(14, 18, 18, 25, "paper", False)


@glyph("diff-added")
def diff_added(g):
    g.rect(4, 4, 28, 28, "act")
    g.rect(14, 8, 18, 24, "paper", False)
    g.rect(8, 14, 24, 18, "paper", False)


@glyph("diff-changed")
def diff_changed(g):
    g.poly([(16, 2), (30, 16), (16, 30), (2, 16)], "ink")
    g.poly([(16, 5), (27, 16), (16, 27), (5, 16)], "amber")
    g.disc(16, 16, 4, "paper")


@glyph("diff-deleted")
def diff_deleted(g):
    g.rect(4, 4, 28, 28, "red")
    g.rect(8, 14, 24, 18, "paper", False)


@glyph("diff-refused")
def diff_refused(g):
    _ring(g, 16, 16, 13)
    _l(g, "ink", [(8, 24), (24, 8)], k=1.4)


# ---- find, go, arrows -----------------------------------------------------
@glyph("find")
def find(g):
    _ring(g, 13, 13, 11, "ink", "soft")
    _l(g, "ink", [(20, 20), (27, 27)], k=1.9)


@glyph("where-is")
def where_is(g):
    g.rect(14, 2, 18, 30, "ink", False)
    g.rect(2, 14, 30, 18, "ink", False)
    _ring(g, 16, 16, 10)
    g.disc(16, 16, 4, "act")


@glyph("arrow-right")
def arrow_right(g):
    _arrow(g, (29, 16), (1, 0), half=11, head=12, shaft=4, length=26)


@glyph("goto")
def goto(g):
    _arrow(g, (23, 16), (1, 0), half=9, head=9, shaft=3, length=20)
    g.rect(25, 4, 29, 28, "ink", False)


@glyph("next-tab")
def next_tab(g):
    g.poly([(3, 13), (15, 13), (18, 17), (29, 17), (29, 29), (3, 29)], "body")
    _arrow(g, (29, 9), (1, 0), half=6, head=7, shaft=2, length=15)


@glyph("close-tab")
def close_tab(g):
    g.poly([(3, 6), (15, 6), (18, 10), (29, 10), (29, 27), (3, 27)], "body")
    _l(g, "ink", [(11, 15), (20, 23)], [(20, 15), (11, 23)])


@glyph("repeat")
def repeat(g):
    _l(g, "act", [(6, 16), (6, 9), (22, 9)], [(26, 16), (26, 23), (10, 23)], k=_even(g))
    g.poly([(20, 3), (29, 9), (20, 15)], "act")
    g.poly([(12, 17), (3, 23), (12, 29)], "act")


@glyph("sort-asc", "sort-desc")
def sort(g):
    up = g.name == "sort-asc"
    for i, x1 in enumerate((9, 13, 17) if up else (17, 13, 9)):
        g.rect(3, 6 + 8 * i, x1, 10 + 8 * i, "ink", False)
    _arrow(g, (24, 4 if up else 28), (0, -1 if up else 1), half=6, head=8, shaft=2, length=24)


# ---- panels and layout ----------------------------------------------------
@glyph("context-menu")
def context_menu(g):
    for y in (6, 14, 22):
        g.rect(4, y, 28, y + 4, "ink", False)


@glyph("browser")
def browser(g):
    g.rect(3, 3, 13, 9, "act")
    _l(g, "ink", [(7, 9), (7, 25), (13, 25)], [(7, 15), (13, 15)])
    g.rect(13, 12, 29, 18, "body")
    g.rect(13, 22, 29, 28, "body")


@glyph("properties")
def properties(g):
    g.rect(4, 3, 28, 9, "act")
    for y in (13, 19, 25):
        g.rect(4, y, 11, y + 3, "ink", False)
        g.rect(15, y, 28, y + 3, "ink", False)


@glyph("dock-side")
def dock_side(g):
    _win(g)
    g.rect(19, 10, 28, 26, "act", False)


@glyph("layout-context")
def layout_context(g):
    _win(g)
    g.rect(7, 13, 19, 18, "act")


@glyph("layout-table")
def layout_table(g):
    _win(g)
    g.rect(4, 17, 28, 20, "act", False)
    g.rect(4, 22, 28, 24, "ink", False)
    g.rect(15, 17, 17, 26, "ink", False)


@glyph("layout-prev")
def layout_prev(g):
    _win(g)
    _arrow(g, (7, 18), (-1, 0), half=6, head=7, shaft=2, length=17)


@glyph("hud")
def hud(g):
    g.rect(2, 4, 30, 28, "ink")
    g.rect(4, 6, 28, 26, "paper", False)
    g.rect(15, 16, 26, 23, "act")


@glyph("fold-ai-preview")
def fold_ai_preview(g):
    _l(g, "ink", [(9, 5), (16, 12), (23, 5)])
    g.rect(3, 16, 29, 28, "body")
    g.rect(7, 20, 18, 24, "act", False)


@glyph("fold-ai-work")
def fold_ai_work(g):
    _l(g, "ink", [(3, 9), (10, 16), (3, 23)])
    g.rect(16, 3, 29, 29, "body")
    for y in (8, 14, 20):
        g.rect(19, y, 26, y + 4, "act", False)


@glyph("palette")
def palette(g):
    g.rect(2, 7, 30, 25, "ink")
    _l(g, "paper", [(7, 11), (12, 16), (7, 21)])
    g.rect(15, 19, 25, 22, "paper", False)


@glyph("theme")
def theme(g):
    g.disc(16, 16, 13, "ink")
    g.disc(16, 16, 10, "paper")
    r = 10 if g.m == 32 else 9
    g.poly([(16 + r * math.sin(a), 16 - r * math.cos(a)) for a in (math.pi * i / 6 for i in range(7))], "ink")


@glyph("language")
def language(g):
    g.disc(16, 16, 13, "ink")
    g.disc(16, 16, 10, "soft")
    g.rect(6, 15, 26, 17, "ink", False)
    _l(g, "ink", [(16, 4), (11, 10), (11, 22), (16, 28), (21, 22), (21, 10), (16, 4)], k=0.67)


@glyph("recent")
def recent(g):
    _ring(g, 16, 16, 13)
    _l(g, "act", [(16, 9), (16, 16), (22, 19)])


@glyph("tips", "ctx-tips")
def tips(g):
    ctx = g.name == "ctx-tips"
    x = 12 if ctx else 16
    g.rect(x - 5, 17, x + 5, 24, "amber_rim", False)
    g.disc(x, 12, 10, "amber_rim")
    g.disc(x, 12, 8, "amber")
    g.rect(x - 3, 19, x + 3, 22, "amber", False)
    g.rect(x - 4, 26, x + 4, 29, "ink", False)
    if ctx:
        _cursor(g, 18, 12, 0.95)


@glyph("reference")
def reference(g):
    g.poly([(3, 5), (12, 5), (16, 8), (20, 5), (29, 5), (29, 26), (20, 26), (16, 29), (12, 26), (3, 26)], "ink")
    g.poly([(5, 8), (12, 8), (14, 10), (14, 25), (12, 23), (5, 23)], "paper")
    g.poly([(27, 8), (20, 8), (18, 10), (18, 25), (20, 23), (27, 23)], "paper")


# ---- selection ------------------------------------------------------------
@glyph("select")
def select(g):
    _cursor(g, 8, 3, 1.35)


@glyph("sel-prev")
def sel_prev(g):
    g.rect(3, 14, 19, 29, "soft")
    _l(g, "act", [(14, 7), (23, 7), (26, 10), (26, 22)])
    g.poly([(16, 1), (7, 7), (16, 13)], "act")


@glyph("sel-sets")
def sel_sets(g):
    for y in (4, 19):
        g.rect(3, y, 13, y + 10, "act")
        g.rect(17, y + 3, 29, y + 7, "ink", False)


# ---- edits ----------------------------------------------------------------
@glyph("paste-aligned")
def paste_aligned(g):
    g.rect(3, 5, 19, 25, "body")
    g.rect(7, 2, 15, 8, "ink")
    g.rect(22, 12, 28, 25, "act")
    g.rect(2, 27, 30, 30, "ink", False)


@glyph("asm-select")
def asm_select(g):
    g.rect(3, 3, 15, 15, "act")
    g.rect(13, 13, 24, 24, "soft")
    _cursor(g, 17, 12, 0.95, "ink")


@glyph("asm-disassemble")
def asm_disassemble(g):
    g.rect(2, 17, 11, 29, "body")
    g.rect(21, 17, 30, 29, "body")
    _arrow(g, (2, 8), (-1, 0), half=6, head=6, shaft=2, length=13)
    _arrow(g, (30, 8), (1, 0), half=6, head=6, shaft=2, length=13)


@glyph("asm-exclude")
def asm_exclude(g):
    g.rect(2, 12, 13, 28, "body")
    g.rect(19, 4, 30, 20, "act")


@glyph("asm-restore")
def asm_restore(g):
    g.rect(4, 19, 15, 29, "body")
    g.rect(17, 19, 28, 29, "act")
    _l(g, "act", [(12, 8), (22, 8), (25, 11), (25, 14)])
    g.poly([(14, 2), (5, 8), (14, 14)], "act")


@glyph("edge-accept")
def edge_accept(g):
    g.rect(3, 4, 29, 11, "body")
    _l(g, "act", [(8, 20), (14, 26), (25, 15)], k=1.5)


@glyph("edge-unlink")
def edge_unlink(g):
    g.rect(3, 3, 29, 10, "body")
    g.rect(3, 19, 13, 27, "ink")
    g.rect(19, 19, 29, 27, "ink")
    _l(g, "act", [(19, 14), (13, 30)])


@glyph("ortho")
def ortho(g):
    g.poly([(5, 3), (10, 3), (10, 22), (29, 22), (29, 27), (5, 27)], "ink")
    g.rect(10, 15, 18, 22, "act", False)


@glyph("parallel")
def parallel(g):
    g.poly([(3, 24), (18, 3), (24, 3), (9, 24)], "act")
    g.poly([(10, 29), (25, 8), (31, 8), (16, 29)] if g.m < 32 else [(9, 29), (24, 8), (29, 8), (14, 29)], "ink")


@glyph("wall-detach")
def wall_detach(g):
    _l(g, "ink", [(4, 11), (16, 4), (28, 11)])
    g.rect(8, 19, 24, 29, "body")
    _l(g, "act", [(8, 15), (13, 15)], [(19, 15), (24, 15)])


# ---- sketch and outline ----------------------------------------------------
@glyph("profile")
def profile(g):
    g.poly([(5, 11), (19, 5), (27, 11), (27, 27), (5, 27)], "body")
    for x, y in ((2, 8), (16, 2), (24, 24), (2, 24)):
        g.rect(x, y, x + 6, y + 6, "act")


@glyph("floor-shape")
def floor_shape(g):
    g.poly([(16, 8), (30, 19), (16, 29), (2, 19)], "body")
    g.rect(14, 8, 18, 19, "ink", False)
    g.disc(16, 7, 5, "act")


@glyph("floor-sketch")
def floor_sketch(g):
    g.poly([(3, 4), (20, 4), (20, 14), (29, 14), (29, 28), (3, 28)], "soft")
    g.poly([(14, 17), (25, 6), (30, 11), (19, 22), (13, 23)], "ink")


def _outline(g):
    g.poly([(3, 9), (13, 9), (13, 17), (29, 17), (29, 29), (3, 29)], "body")
    g.poly([(19, 2), (30, 2), (30, 13), (19, 13)] if g.m < 32 else [(19, 3), (29, 3), (29, 13), (19, 13)], "soft")


@glyph("outline-clean")
def outline_clean(g):
    _outline(g)
    _l(g, "act", [(21, 8), (23, 10), (28, 5)], k=0.7)


@glyph("outline-clean-ceiling")
def outline_clean_ceiling(g):
    g.rect(3, 12, 29, 29, "body")
    g.rect(15, 12, 17, 29, "ink", False)
    g.rect(3, 19, 29, 21, "ink", False)
    _spark(g, 23, 8, 7)


@glyph("outline-clean-shaft")
def outline_clean_shaft(g):
    g.rect(3, 9, 22, 29, "ink")
    g.rect(6, 12, 19, 26, "paper", False)
    _l(g, "ink", [(7, 25), (18, 13)], k=0.67)
    _spark(g, 24, 8, 7)


@glyph("mass")
def mass(g):
    g.rect(3, 20, 29, 29, "body")
    g.rect(8, 12, 24, 20, "body")
    g.rect(12, 3, 20, 12, "act")


@glyph("plan-grid")
def plan_grid(g):
    _l(g, "ink", *([(v, 11), (v, 29)] for v in (15, 25)), *([(11, v), (29, v)] for v in (15, 25)), k=_even(g))
    _l(g, "act", *([p, p] for p in ((15, 5), (25, 5), (5, 15), (5, 25))), k=1.7)


@glyph("plan-here")
def plan_here(g):
    g.rect(3, 3, 29, 29, "body")
    g.rect(15, 3, 17, 14, "ink", False)
    g.rect(3, 13, 17, 15, "ink", False)
    g.disc(21, 21, 6, "act")


@glyph("section-here")
def section_here(g):
    g.disc(16, 10, 8, "act")
    g.poly([(9, 13), (23, 13), (16, 23)], "act")
    g.disc(16, 10, 3, "paper")
    _l(g, "ink", [(4, 22), (4, 28), (28, 28), (28, 22)], k=_even(g))
