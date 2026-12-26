# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The start screen's own glyphs (see solid.py)."""
from solid import glyph, mono, rect_d
from solid_modify import question


@glyph("help")
def help_(g):
    g.disc(16, 16, 14, "body")
    question(g)


@mono("new-project")
def new_project(g):
    """One ink, so it takes the text colour of the button it sits on."""
    page = [(6, 2), (20, 2), (26, 8), (26, 30), (6, 30)]
    plus = [(14, 13), (18, 13), (18, 17), (22, 17), (22, 21), (18, 21), (18, 25), (14, 25), (14, 21),
            (10, 21), (10, 17), (14, 17)]
    d = "".join("M" + "L".join(f"{g.s(x):g} {g.s(y):g}" for x, y in p) + "Z" for p in (page, plus))
    g.path(d, "currentColor", ' fill-rule="evenodd"')
