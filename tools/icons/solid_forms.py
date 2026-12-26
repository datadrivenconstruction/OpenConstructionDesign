# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The form tools as one figure each: an isometric body with the tool's arrow on it. A solid is
steel; a void is the same body in paper with dashed blue edges."""
import math

from solid import element
from solid_iso import Iso, MAT, fitted, flat, rc

BLUE, PALE = "#3670D6", "#9DBEF5"


def arc_arrow(cx, cy, rx, a0, a1, w, head):
    """A clockwise band on a 2:1 ellipse with its head at the end, as one outline."""
    at = lambda r, a: (cx + r * math.cos(math.radians(a)), cy + r / 2 * math.sin(math.radians(a)))
    step = [a0 + (a1 - a0) * i / 24 for i in range(25)]
    tip = at(rx, a1 + 38)
    return ([at(rx + w, a) for a in step] + [at(rx + w + head, a1), tip, at(rx - w - head, a1)]
            + [at(rx - w, a) for a in step[::-1]])


def extrude(g, mat):
    g.box(0, 0, 0, 14, 14, 7, mat, mat != "ghost")
    x, y = g.p(7, 7, 7)
    g.mark([(x, y - 14), (x + 7, y - 7), (x + 2.5, y - 7), (x + 2.5, y + 1), (x - 2.5, y + 1), (x - 2.5, y - 7),
            (x - 7, y - 7)], g.arrow)


def blend(g, mat):
    top, left, right, _ = g.mat(mat)
    lo = [(0, 0, 0), (16, 0, 0), (16, 16, 0), (0, 16, 0)]
    hi = [(4, 4, 15), (12, 4, 15), (12, 12, 15), (4, 12, 15)]
    c = mat != "ghost"
    g.face([lo[3], lo[2], hi[2], hi[3]], left, c)
    g.face([lo[1], lo[2], hi[2], hi[1]], right, c)
    g.face(hi, g.arrow if c else top, c)


def revolve(g, mat):
    n = 20 if mat != "ghost" else 8  # fewer facets: each one is a dashed edge
    plan = [(8 + 8 * math.cos(2 * math.pi * i / n), 8 + 8 * math.sin(2 * math.pi * i / n)) for i in range(n)]
    g.slab(plan, 0, 13, mat, mat != "ghost")
    x, y = g.p(8, 8, 13)
    g.mark(arc_arrow(x, y, 7, 160, 370, 1.3, 2.4), g.arrow)


_L = [(0, 0), (19, 0), (19, 7), (7, 7), (7, 19), (0, 19)]


def sweep(g, mat):
    g.slab(_L, 0, 8, mat, mat != "ghost")
    pts = [g.p(x, y, 8) for x, y in ((1.5, 17), (1.5, 1.5), (12, 1.5), (12, -1.5), (20, 3.5), (12, 8.5),
                                     (12, 5.5), (5.5, 5.5), (5.5, 17))]
    g.mark(pts, g.arrow)


def swept_blend(g, mat):
    sweep(g, mat)
    plan = [(19 + 5 * math.cos(2 * math.pi * i / 14), 3.5 + 5 * math.sin(2 * math.pi * i / 14)) for i in range(14)]
    g.slab(plan, 0, 11, "act" if mat != "ghost" else "ghost", mat != "ghost")


def _arrow16(x, top):
    return f"M{x} {top}L{x + 4} {top + 4}H{x + 1}V{top + 8}H{x - 1}V{top + 4}H{x - 4}Z"


# 16-grid front views: (body path, arrow path)
SMALL = {
    "extrude": (rc(2, 8, 14, 15), _arrow16(8, 1)),
    "blend": ("M5 2H11L15 14H1Z", rc(5, 1, 11, 4)),
    "revolve": ("M2 5H14V12C14 15 2 15 2 12Z", "M3 4C3 0 13 0 13 4H15L12 7L9 4H11C11 2.5 5 2.5 5 4Z"),
    "sweep": ("M1 3H7V7H15V13H1Z", "M3 4H5V10H10V8L14 10.5L10 13V11H3Z"),
    "swept-blend": ("M1 2H6V8H10V14H1Z", "M12 6A4 4 0 1 1 11.9 6Z"),
}


def form(name, big, void):
    mat = "ghost" if void else "steel"

    def draw(m, dark):
        body, mark = SMALL[name.split("-", 1)[1]]
        if m <= 20:
            tone = MAT["steel"][1]
            if not void:
                return flat(m, dark, [(body, tone)], [(mark, "#78A5F8" if dark else BLUE)])
            fill = "#26344F" if dark else "#E6EEFD"
            line = "#78A5F8" if dark else BLUE
            parts = [f'<path d="{body}" fill="{fill}" stroke="{line}" stroke-width="2" stroke-dasharray="4 1"/>',
                     f'<path d="{mark}" fill="{line}"/>']
            return [f'<g transform="scale({m / 16:g})">'] + parts + ["</g>"]

        def paint(g):
            g.arrow = "#78A5F8" if dark else BLUE
            big(g, mat)

        probe = Iso(m, dark)
        paint(probe)
        g = Iso(m, dark)
        xs, ys = fitted(probe, g, paint)
        g.dx, g.dy = (round((16 - (min(v) + max(v)) / 2) * g.k) / g.k for v in (xs, ys))
        paint(g)
        parts = g.parts()
        if void:
            edges = "".join(g.faces)
            parts.insert(len(parts) - 1, f'<path d="{edges}" stroke="{g.arrow}" stroke-width="2"'
                                         f' stroke-dasharray="{5 * g.k:g} {1 * g.k:g}"/>')
        return parts

    element(name)(draw)


for _n, _fn in (("extrude", extrude), ("blend", blend), ("revolve", revolve), ("sweep", sweep),
                ("swept-blend", swept_blend)):
    form(f"solid-{_n}", _fn, False)
    form(f"void-{_n}", _fn, True)


def load_box(g, mat):
    g.box(0, 0, 0, 15, 15, 8, mat)
    x, y = g.p(7.5, 7.5, 8)
    g.mark([(x, y + 2), (x - 7, y - 5), (x - 2.5, y - 5), (x - 2.5, y - 14), (x + 2.5, y - 14), (x + 2.5, y - 5),
            (x + 7, y - 5)], g.arrow)


SMALL["family"] = (rc(2, 8, 14, 15), "M8 11L4 7H7V1H9V7H12Z")
form("load-family", load_box, False)
