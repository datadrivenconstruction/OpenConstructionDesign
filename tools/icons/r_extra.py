# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Draws the R-set glyphs the imported pack does not have (polish_r.py runs it).

usage: python tools/icons/r_extra.py [<assets/icons_r>]
Each glyph is drawn on the 16, 20 and 24 grids; the 32 master is the 16 drawing at scale 2,
as in the pack. Solid colours are written for light and mapped to dark."""
import math
import re
import sys
from pathlib import Path

LINE, SOFT, EDGE = "#2F3745", "#3A4150", "#939598"
WHITE, GLASS = "#FFFFFF", "#ADC5F2"
TOP, LEFT, RIGHT, SEAM = "#B7C4D2", "#9AACBF", "#768698", "#6B7B8C"
AMBER, AMBER_HI = "#EFBF5C", "#F3D28B"
BLUE, BLUE_HI, GREEN, GREEN_HI = "#2D55A1", "#9DBAF0", "#3B7851", "#A8DDBA"
DARK = {LINE: "#E3E8F1", SOFT: "#D5D9E0", EDGE: "#D5D9E0", WHITE: "#3E4552", GLASS: "#45639A",
        TOP: "#A5B3C2", LEFT: "#8194AA", RIGHT: "#5F7185", SEAM: "#9DACBC", AMBER: "#F3CA71",
        AMBER_HI: "#F7D99A", BLUE: "#5E87DD", BLUE_HI: "#C7D9FF", GREEN: "#57A471",
        GREEN_HI: "#D4F2DF", "#4F82E3": "#7BA5FF", "#ffffff": "#FFFFFF"}

# Shapes: ("body", d, fill) filled face with its outline; ("face", d, fill) fill only;
# ("line", d, colour); ("tube", d, outer, inner) two-tone stroke; lines styles draw one ink and
# add the accent body; a glyph may list its own one-ink paths.
ARROW = {16: ("M10.5 5.5L14.5 1.5", "M11.5 1.5H14.5V4.5"),
         20: ("M12.5 7.5L17.5 2.5", "M13.5 2.5H17.5V6.5"),
         24: ("M15.5 8.5L21.5 2.5", "M17.5 2.5H21.5V6.5")}


def out_arrow(m):
    return [("tube", d, BLUE, BLUE_HI) for d in ARROW[m]]


def box(top, left, right, seam, outline):
    """Three faces, the light inner seam and the dark silhouette of the pack's solids."""
    return [("face", top, TOP), ("face", left, LEFT), ("face", right, RIGHT),
            ("line", seam, SEAM), ("line", outline, LINE)]


def model_check(m):
    cube = {
        16: ("M6.5 1.5L11.5 4L6.5 6.5L1.5 4Z", "M1.5 4L6.5 6.5V12.5L1.5 10Z",
             "M11.5 4L6.5 6.5V12.5L11.5 10Z", "M6.5 6.5L11.5 4M6.5 6.5L1.5 4M6.5 6.5V12.5",
             "M6.5 1.5L11.5 4V10L6.5 12.5L1.5 10V4Z"),
        20: ("M8 1.5L14.5 5L8 8.5L1.5 5Z", "M1.5 5L8 8.5V16.5L1.5 13Z",
             "M14.5 5L8 8.5V16.5L14.5 13Z", "M8 8.5L14.5 5M8 8.5L1.5 5M8 8.5V16.5",
             "M8 1.5L14.5 5V13L8 16.5L1.5 13V5Z"),
        24: ("M10 2.5L17.5 6.5L10 10.5L2.5 6.5Z", "M2.5 6.5L10 10.5V19.5L2.5 15.5Z",
             "M17.5 6.5L10 10.5V19.5L17.5 15.5Z", "M10 10.5L17.5 6.5M10 10.5L2.5 6.5M10 10.5V19.5",
             "M10 2.5L17.5 6.5V15.5L10 19.5L2.5 15.5V6.5Z"),
    }[m]
    tick = {16: "M8.5 11.5L10.5 13.5L14.5 9", 20: "M10.5 14.5L13 17L17.5 11.5",
            24: "M12.5 17.5L15.5 20.5L21.5 13.5"}[m]
    # one ink cannot cover, so the line styles leave the cube open where the tick sits
    seam, open_outline = {
        16: ("M1.5 4L6.5 6.5L11.5 4M6.5 6.5V12.5", "M6.5 12.5L1.5 10V4L6.5 1.5L11.5 4V7"),
        20: ("M1.5 5L8 8.5L14.5 5M8 8.5V16.5", "M8 16.5L1.5 13V5L8 1.5L14.5 5V9"),
        24: ("M2.5 6.5L10 10.5L17.5 6.5M10 10.5V19.5", "M10 19.5L2.5 15.5V6.5L10 2.5L17.5 6.5V11"),
    }[m]
    return box(*cube) + [("tube", tick, GREEN, GREEN_HI)], cube[4], [seam, open_outline, tick]


def assembly_sheet(m):
    sheet = {16: "M2.5 2.5H13.5Q14.5 2.5 14.5 3.5V12.5Q14.5 13.5 13.5 13.5H2.5Q1.5 13.5 1.5 12.5V3.5Q1.5 2.5 2.5 2.5Z",
             20: "M3 3.5H17Q18.5 3.5 18.5 5V15Q18.5 16.5 17 16.5H3Q1.5 16.5 1.5 15V5Q1.5 3.5 3 3.5Z",
             24: "M4 3.5H20Q21.5 3.5 21.5 5V19Q21.5 20.5 20 20.5H4Q2.5 20.5 2.5 19V5Q2.5 3.5 4 3.5Z"}[m]
    cube = {
        16: ("M6 4.5L8.5 6L6 7.5L3.5 6Z", "M3.5 6L6 7.5V11.5L3.5 10Z",
             "M8.5 6L6 7.5V11.5L8.5 10Z", "M6 7.5L8.5 6M6 7.5L3.5 6M6 7.5V11.5",
             "M6 4.5L8.5 6V10L6 11.5L3.5 10V6Z"),
        20: ("M7 5.5L10.5 7.5L7 9.5L3.5 7.5Z", "M3.5 7.5L7 9.5V14.5L3.5 12.5Z",
             "M10.5 7.5L7 9.5V14.5L10.5 12.5Z", "M7 9.5L10.5 7.5M7 9.5L3.5 7.5M7 9.5V14.5",
             "M7 5.5L10.5 7.5V12.5L7 14.5L3.5 12.5V7.5Z"),
        24: ("M8.5 6.5L12.5 8.5L8.5 10.5L4.5 8.5Z", "M4.5 8.5L8.5 10.5V17.5L4.5 15.5Z",
             "M12.5 8.5L8.5 10.5V17.5L12.5 15.5Z", "M8.5 10.5L12.5 8.5M8.5 10.5L4.5 8.5M8.5 10.5V17.5",
             "M8.5 6.5L12.5 8.5V15.5L8.5 17.5L4.5 15.5V8.5Z"),
    }[m]
    marks = {16: ["M10.5 5.5H12.5", "M10.5 7.5H12.5", "M9.5 13.5V10.5H14.5"],
             20: ["M12.5 6.5H15.5", "M12.5 9.5H15.5", "M11.5 16.5V12.5H18.5"],
             24: ["M15.5 7.5H18.5", "M15.5 10.5H18.5", "M14.5 20.5V15.5H21.5"]}[m]
    shapes = [("face", sheet, WHITE)] + box(*cube) + [("line", d, SOFT) for d in marks]
    return shapes + [("line", sheet, EDGE)], sheet, [cube[3], cube[4], *marks, sheet]


def gbxml_out(m):
    """A house split into two thermal zones."""
    roof, zone_a, zone_b, split, outline = {
        16: ("M1.5 9.5L6 5.5L10.5 9.5Z", "M1.5 9.5H6V14.5H1.5Z", "M6 9.5H10.5V14.5H6Z",
             "M1.5 9.5H10.5M6 9.5V14.5", "M1.5 9.5L6 5.5L10.5 9.5V14.5H1.5Z"),
        20: ("M1.5 11.5L7.5 6.5L13.5 11.5Z", "M1.5 11.5H7.5V17.5H1.5Z", "M7.5 11.5H13.5V17.5H7.5Z",
             "M1.5 11.5H13.5M7.5 11.5V17.5", "M1.5 11.5L7.5 6.5L13.5 11.5V17.5H1.5Z"),
        24: ("M2.5 13.5L9.5 7.5L16.5 13.5Z", "M2.5 13.5H9.5V21.5H2.5Z", "M9.5 13.5H16.5V21.5H9.5Z",
             "M2.5 13.5H16.5M9.5 13.5V21.5", "M2.5 13.5L9.5 7.5L16.5 13.5V21.5H2.5Z"),
    }[m]
    return [("face", roof, LEFT), ("face", zone_a, GLASS), ("face", zone_b, AMBER_HI),
            ("line", split, LINE), ("line", outline, LINE)] + out_arrow(m), outline, None


def idf_out(m):
    """An energy bolt (EnergyPlus input)."""
    bolt = {16: "M4.5 5.5H9L6.5 9H9.5L2.5 14.5L4 10.5H1.5Z",
            20: "M5.5 6.5H11.5L8.5 11H12.5L3.5 18.5L5.5 13H2.5Z",
            24: "M7 7.5H13.5L10 13H15L4.5 21.5L6.5 15.5H3Z"}[m]
    return [("body", bolt, AMBER)] + out_arrow(m), bolt, None


def check_shield(m):
    shield = {16: "M8 1.5L13.5 3.5V7.5C13.5 11 11 13.5 8 14.5C5 13.5 2.5 11 2.5 7.5V3.5Z",
              20: "M10 1.5L17 4V9.5C17 14 14 17 10 18.5C6 17 3 14 3 9.5V4Z",
              24: "M12 2.5L20.5 5.5V11.5C20.5 16.5 17 20 12 21.5C7 20 3.5 16.5 3.5 11.5V5.5Z"}[m]
    tick = {16: "M5.5 7.5L7.5 9.5L11 6", 20: "M6.5 9.5L9 12L13.5 7", 24: "M8 11.5L11 14.5L16.5 9"}[m]
    return [("body", shield, GLASS), ("tube", tick, GREEN, GREEN_HI)], shield, None


def layout_reset(m):
    """A window of panels with a turn-back arrow cut into its corner."""
    body, frame, split, arc, head = {
        16: ("M2.5 2.5H11.5Q12.5 2.5 12.5 3.5V6H6V12.5H2.5Q1.5 12.5 1.5 11.5V3.5Q1.5 2.5 2.5 2.5Z",
             "M6 12.5H2.5Q1.5 12.5 1.5 11.5V3.5Q1.5 2.5 2.5 2.5H11.5Q12.5 2.5 12.5 3.5V6",
             "M5.5 2.5V12.5", "M8.5 11.5A3 3 0 1 0 9.5 9.2", "M9 7V9.5H11.5"),
        20: ("M3 3.5H14Q15.5 3.5 15.5 5V7.5H7.5V15.5H3Q1.5 15.5 1.5 14V5Q1.5 3.5 3 3.5Z",
             "M7.5 15.5H3Q1.5 15.5 1.5 14V5Q1.5 3.5 3 3.5H14Q15.5 3.5 15.5 5V7.5",
             "M6.5 3.5V15.5", "M10.5 14A4 4 0 1 0 12 11", "M11.5 8V11.5H15"),
        24: ("M4 3.5H17Q18.5 3.5 18.5 5V9.5H9.5V18.5H4Q2.5 18.5 2.5 17V5Q2.5 3.5 4 3.5Z",
             "M9 18.5H4Q2.5 18.5 2.5 17V5Q2.5 3.5 4 3.5H17Q18.5 3.5 18.5 5V9.5",
             "M8.5 3.5V18.5", "M12.5 17A5 5 0 1 0 14.3 13", "M13.5 9.5V13.5H17.5"),
    }[m]
    return [("face", body, WHITE), ("line", split, SOFT), ("line", frame, EDGE),
            ("tube", arc, BLUE, BLUE_HI), ("tube", head, BLUE, BLUE_HI)], body, None


def render_out(m):
    """The glTF ball lit by a small sun: the scene written for a renderer."""
    ball, shine, sun = {
        16: ("M1.5 10.5a4 4 0 1 0 8 0a4 4 0 1 0 -8 0z", "M3 9.5A3 3 0 0 1 5.5 7.5", "M4 1.5V4.5M2.5 3H5.5"),
        20: ("M2 13a5 5 0 1 0 10 0a5 5 0 1 0 -10 0z", "M3.8 12A3.5 3.5 0 0 1 7 9.8", "M5 2V6M3 4H7"),
        24: ("M3 16a6 6 0 1 0 12 0a6 6 0 1 0 -12 0z", "M5 15A4.5 4.5 0 0 1 9 12", "M6 2V8M3 5H9"),
    }[m]
    return [("body", ball, "#4F82E3"), ("line", shine, "#ffffff"), ("tube", sun, BLUE, BLUE_HI)] + out_arrow(m), ball, None


def coordination(m):
    """Three models laid over each other."""
    left, right, front = {
        16: ("M1.5 1.5H9.5V9.5H1.5Z", "M6.5 1.5H14.5V9.5H6.5Z", "M4.5 6.5H11.5V14.5H4.5Z"),
        20: ("M1.5 1.5H11.5V11.5H1.5Z", "M8.5 1.5H18.5V11.5H8.5Z", "M5.5 8.5H14.5V18.5H5.5Z"),
        24: ("M2.5 2.5H14.5V14.5H2.5Z", "M9.5 2.5H21.5V14.5H9.5Z", "M6.5 10.5H17.5V21.5H6.5Z"),
    }[m]
    return [("body", left, GLASS), ("body", right, LEFT), ("body", front, AMBER_HI)], front, None


def view_back(m):
    """The magnifier of the zoom commands with an arrow to the view before."""
    lens, *rest = {
        16: ("M1.5 6.5a5 5 0 1 0 10 0a5 5 0 1 0 -10 0z", "M10.2 10.2L14.5 14.5", "M4 6.5H9", "M6 4.5L4 6.5L6 8.5"),
        20: ("M2.5 8.5a6 6 0 1 0 12 0a6 6 0 1 0 -12 0z", "M13 13L17.5 17.5", "M5.5 8.5H11.5", "M8 6L5.5 8.5L8 11"),
        24: ("M3 10a8 8 0 1 0 16 0a8 8 0 1 0 -16 0z", "M16.8 15.8L22 21", "M7 10H15", "M10 7L7 10L10 13"),
    }[m]
    return [("body", lens, WHITE)], lens, [lens, *rest]


def on_grid(d, m):
    """Path data drawn on the 24 grid (absolute M L H V Z only) moved to the half pixels of `m`; the
    2 px stroke of the 24 master is sharp on whole pixels."""
    if m == 24:
        return re.sub(r"[\d.]+", lambda v: f"{math.floor(float(v[0])) + 1}", d)
    return re.sub(r"[\d.]+", lambda v: f"{math.floor(float(v[0]) * m / 24) + 0.5:g}", d)


# ERP tab, line styles only (Solid: solid_erp.py): accent body, other strokes.
ERP = {
    "erp-connect": ("M14.5 5.5H21.5V18.5H14.5Z", "M9.5 7.5H2.5V16.5H9.5Z", "M9.5 9.5H14.5M9.5 14.5H14.5"),
    "erp-disconnect": ("M15.5 2.5H21.5V11.5H15.5Z", "M7.5 3.5H2.5V11.5H7.5Z", "M7.5 5.5H10.5M7.5 9.5H10.5",
                       "M14.5 15.5L20.5 21.5M20.5 15.5L14.5 21.5"),
    "program-get": ("M2.5 2.5H21.5V21.5H2.5Z", "M2.5 7.5H21.5", "M12.5 10.5V18.5", "M9.5 15.5L12.5 18.5L15.5 15.5"),
    "erp-send": ("M2.5 10.5L21.5 2.5L15.5 21.5L9.5 14.5Z", "M21.5 2.5L9.5 14.5"),
    "erp-last": ("M2.5 3.5H20.5V11.5H2.5Z", "M20.5 11.5V3.5H2.5V19.5H9.5", "M9.5 3.5V8.5H13.5V3.5",
                 "M12.5 17.5L15.5 20.5L21.5 14.5"),
    "erp-revisions": ("M2.5 10.5H15.5V21.5H2.5Z", "M5.5 10.5V6.5H18.5V17.5H15.5", "M8.5 6.5V2.5H21.5V13.5H18.5"),
    "erp-progress": ("M2.5 3.5H12.5V7.5H2.5Z", "M6.5 10.5H17.5V14.5H6.5Z", "M12.5 17.5H21.5V21.5H12.5Z"),
    "erp-element": ("M8.5 6.5L14.5 9.5V17.5L8.5 21.5L2.5 17.5V9.5Z", "M2.5 9.5L8.5 13.5L14.5 9.5M8.5 13.5V21.5",
                    "M16.5 7.5L21.5 2.5", "M17.5 2.5H21.5V6.5"),
    "erp-open": ("M2.5 6.5H18.5V21.5H2.5Z", "M10.5 6.5H2.5V21.5H18.5V14.5", "M2.5 10.5H8.5", "M12.5 11.5L21.5 2.5",
                 "M16.5 2.5H21.5V7.5"),
    "wall-unite": ("M2.5 14.5H21.5V20.5H2.5Z", "M2.5 3.5H9.5V8.5H2.5Z", "M14.5 3.5H21.5V8.5H14.5Z"),
}
# Tools of the palette, menus and windows, line styles only (Solid: solid_tools.py), same layout.
TOOLS = {
    "wall-attach-base": ("M6.5 2.5H18.5V8.5H6.5Z", "M12.5 8.5V17.5", "M9.5 14.5L12.5 17.5L15.5 14.5", "M2.5 21.5H21.5"),
    "wall-type-library": ("M5.5 2.5H9.5V21.5H5.5Z", "M2.5 2.5H12.5V21.5H2.5Z", "M15.5 5.5H21.5M15.5 12.5H21.5M15.5 18.5H21.5"),
    "wall-type-swap": ("M5.5 2.5H9.5V21.5H5.5Z", "M2.5 2.5H12.5V21.5H2.5Z", "M18.5 2.5V21.5",
                       "M15.5 5.5L18.5 2.5L21.5 5.5", "M15.5 18.5L18.5 21.5L21.5 18.5"),
    "host-change": ("M2.5 17.5H21.5V21.5H2.5Z", "M8.5 2.5H2.5V6.5H8.5", "M15.5 2.5H21.5V6.5H15.5", "M12.5 2.5V14.5",
                    "M9.5 11.5L12.5 14.5L15.5 11.5"),
    "measure-distance": ("M2.5 12.5H21.5V20.5H2.5Z", "M6.5 12.5V15.5M12.5 12.5V15.5M17.5 12.5V15.5", "M2.5 6.5H21.5",
                         "M5.5 3.5L2.5 6.5L5.5 9.5", "M18.5 3.5L21.5 6.5L18.5 9.5"),
    "measure-gap": ("M17.5 2.5H21.5V21.5H17.5Z", "M2.5 2.5H6.5V21.5H2.5Z", "M8.5 12.5H15.5",
                    "M10.5 9.5L8.5 12.5L10.5 15.5", "M14.5 9.5L15.5 12.5L14.5 15.5"),
    "measure-angle": ("M2.5 20.5L9.5 9.5L13.5 12.5L15.5 20.5Z", "M14.5 2.5L2.5 20.5H21.5", "M9.5 9.5L13.5 12.5L15.5 20.5"),
    "measure-area": ("M7.5 7.5H21.5V21.5H7.5Z", "M7.5 2.5H21.5", "M2.5 7.5V21.5"),
    "measure-volume": ("M2.5 6.5L12.5 11.5V21.5L2.5 17.5Z", "M12.5 2.5L21.5 6.5V17.5L12.5 21.5L2.5 17.5V6.5Z",
                       "M2.5 6.5L12.5 11.5L21.5 6.5M12.5 11.5V21.5"),
    "measure-slope": ("M2.5 21.5L21.5 11.5V21.5Z", "M3.5 12.5L18.5 3.5", "M13.5 2.5L18.5 3.5L17.5 8.5"),
    "measure-chain": ("M2.5 17.5H6.5V21.5H2.5Z", "M5.5 17.5L8.5 6.5L14.5 15.5L18.5 6.5", "M17.5 2.5H21.5V6.5H17.5Z"),
    "modal-run": ("M9.5 21.5L10.5 14.5L17.5 2.5L21.5 6.5L16.5 14.5L15.5 21.5Z", "M5.5 21.5V2.5", "M2.5 21.5H21.5"),
    "rebar-host": ("M2.5 2.5H11.5V21.5H2.5Z", "M6.5 5.5V18.5", "M14.5 12.5H21.5", "M18.5 8.5L21.5 12.5L18.5 15.5"),
    "circuit": ("M2.5 2.5H21.5V21.5H2.5Z", "M14.5 5.5L8.5 12.5H15.5L9.5 18.5"),
    "room-loads": ("M2.5 2.5H21.5V21.5H2.5Z", "M12.5 5.5V14.5", "M9.5 14.5H15.5V18.5H9.5Z"),
    "services-3d": ("M2.5 9.5L12.5 2.5L21.5 9.5V21.5H2.5Z", "M6.5 11.5H12.5V17.5H18.5"),
    "orbit-center": ("M9.5 9.5H15.5V15.5H9.5Z", "M20.5 9.5L21.5 14.5L18.5 19.5L12.5 21.5L6.5 19.5L2.5 14.5L3.5 8.5L7.5 4.5L14.5 3.5",
                     "M11.5 1.5L14.5 3.5L12.5 6.5"),
    "orbit-auto": ("M9.5 8.5L16.5 12.5L9.5 16.5Z", "M20.5 9.5L21.5 14.5L18.5 19.5L12.5 21.5L6.5 19.5L2.5 14.5L3.5 8.5L7.5 4.5L14.5 3.5",
                   "M11.5 1.5L14.5 3.5L12.5 6.5"),
    "panes": ("M2.5 2.5H12.5V12.5H2.5Z", "M2.5 2.5H21.5V21.5H2.5Z", "M12.5 2.5V21.5M2.5 12.5H21.5"),
    "pane-max": ("M2.5 2.5H9.5V9.5H2.5Z", "M2.5 2.5H21.5V21.5H2.5Z", "M12.5 12.5L18.5 18.5", "M18.5 13.5V18.5H13.5"),
    "share": ("M2.5 9.5H8.5V15.5H2.5Z", "M15.5 2.5H21.5V8.5H15.5Z", "M15.5 15.5H21.5V21.5H15.5Z",
              "M8.5 11.5L15.5 6.5M8.5 14.5L15.5 18.5"),
    "pointcloud": ("M8.5 2.5H15.5V8.5H8.5Z", "M12.5 5.5V6.5M5.5 8.5V9.5M18.5 8.5V9.5M12.5 12.5V13.5M5.5 15.5V16.5M18.5 15.5V16.5"
                   "M12.5 18.5V19.5M2.5 12.5V13.5M21.5 12.5V13.5"),
    "scope": ("M3.5 4.5H20.5V21.5H3.5Z", "M8.5 2.5H15.5V6.5H8.5Z", "M8.5 13.5L11.5 16.5L16.5 10.5"),
    "scene-out": ("M2.5 14.5H21.5V21.5H2.5Z", "M8.5 14.5V21.5M15.5 14.5V21.5", "M12.5 11.5V2.5", "M8.5 5.5L12.5 2.5L15.5 5.5"),
    "documents-out": ("M6.5 6.5H15.5V21.5H6.5Z", "M15.5 11.5V6.5H6.5V21.5H15.5V18.5", "M3.5 18.5H2.5V2.5H12.5V3.5",
                      "M9.5 15.5H21.5", "M18.5 12.5L21.5 15.5L18.5 18.5"),
    "plug": ("M6.5 2.5H9.5V7.5H14.5V2.5H17.5V7.5H18.5V13.5L15.5 16.5H13.5V21.5H10.5V16.5H8.5L5.5 13.5V7.5H6.5Z",),
}
# the accent body of these is cut by a mark, so its outline is not drawn
CUT = {"erp-last", "erp-open", "measure-angle", "documents-out", "pointcloud"}


def strokes(name, table):
    def draw(m):
        body, *rest = (on_grid(d, m) for d in table[name])
        lines = rest if name in CUT else [body, *rest]
        return [("body", body, WHITE)], body, lines

    return draw


def survey_point(m):
    """A station mark: the triangle with its point."""
    tri, dot = {16: ("M8 2L14.5 13.5H1.5Z", "M8 8A1.5 1.5 0 1 1 8 11A1.5 1.5 0 1 1 8 8Z"),
                20: ("M10 2.5L18 17H2Z", "M10 10A2 2 0 1 1 10 14A2 2 0 1 1 10 10Z"),
                24: ("M12 3L21.5 20.5H2.5Z", "M12 13A2 2 0 1 1 12 17A2 2 0 1 1 12 13Z")}[m]
    return [("body", tri, GLASS), ("body", dot, AMBER)], tri, None


GLYPHS = {"survey-point": survey_point, "model-check": model_check, "assembly-sheet": assembly_sheet, "gbxml-out": gbxml_out,
          "idf-out": idf_out, "check-shield": check_shield, "layout-reset": layout_reset,
          "render-out": render_out, "coordination": coordination, "view-back": view_back, **{n: strokes(n, t) for t in (ERP, TOOLS) for n in t}}


def svg(name, style, size):
    m = 16 if size == 32 else size
    k = size // m
    shapes, accent, drawn = GLYPHS[name](m)
    solid = style.startswith("solid")
    w = ({16: 1.25, 24: 1.5, 32: 1.75} if solid else {16: 1.25, 20: 1.5, 24: 2, 32: 2})[size]
    inner = round(w / k, 2)
    out = []
    # the pack's two-tone stroke is 3 over 1, and 5 over 3 on its 32 master
    outer, core = (5, 3) if size == 32 else (3, 1)
    if solid:
        col = (lambda c: DARK[c]) if style == "solid_dark" else (lambda c: c)
        for s in shapes:
            kind, d = s[0], s[1]
            if kind == "face":
                out.append(f'<path d="{d}" fill="{col(s[2])}"/>')
            elif kind == "body":
                out.append(f'<path d="{d}" fill="{col(s[2])}"/>')
                out.append(f'<path d="{d}" stroke="{col(LINE)}" stroke-width="{inner}"/>')
            elif kind == "line":
                out.append(f'<path d="{d}" stroke="{col(s[2])}" stroke-width="{inner}"/>')
            else:
                out.append(f'<path d="{d}" stroke="{col(s[2])}" stroke-width="{round(outer / k, 2)}"/>')
                out.append(f'<path d="{d}" stroke="{col(s[3])}" stroke-width="{round(core / k, 2)}"/>')
        ink = ""
    else:
        if style == "lines_active":
            out.append(f'<path d="{accent}" fill="#2457D6" stroke="none" fill-opacity=".2"/>')
        # one ink: faces are dropped and each outline is drawn once
        seen = drawn or list(dict.fromkeys(s[1] for s in shapes if s[0] != "face"))
        out += [f'<path d="{d}"/>' for d in seen]
        ink = ' stroke="currentColor"'
    body = "".join(out)
    if k != 1:
        body = f'<g transform="scale({k})">{body}</g>'
    group = w if k == 1 else inner
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" '
            f'viewBox="0 0 {size} {size}" fill="none"{ink} stroke-width="{group}" '
            f'stroke-linecap="round" stroke-linejoin="round">{body}</svg>\n')


def main(out: Path) -> None:
    for style in ("lines", "lines_active", "solid_light", "solid_dark"):
        sizes = (16, 24, 32) if style.startswith("solid") else (16, 20, 24, 32)
        for size in sizes:
            for name in GLYPHS:
                with open(out / style / str(size) / f"{name}.svg", "w", encoding="utf-8", newline="\n") as f:
                    f.write(svg(name, style, size))


if __name__ == "__main__":
    main(Path(sys.argv[1] if len(sys.argv) > 1 else "assets/icons_r"))
