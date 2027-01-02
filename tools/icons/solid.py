# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Hand-drawn Solid glyphs (rules: tools/icons/RULES.md).

usage: python tools/icons/solid.py [<assets/icons_r>]
Coordinates are written on the 32 grid and snapped to whole pixels of each master, mirrored
about the centre; a glyph branches on `g.small` where 16 / 20 px need a simpler drawing."""
import math
import re
import sys
from pathlib import Path

MASTERS = (16, 20, 24, 32)
# (light, dark). act: result or active part; soft: a large result; red: deleting; faded: a cut-off end;
# body: the original; ink: tools and contours.
TONES = {
    "act": ("#3670D6", "#78A5F8"),
    "act_rim": ("#1E448F", "#BDD2FF"),
    "soft": ("#B9D0F7", "#35528A"),
    "faded": ("#B4BCC9", "#636D80"),
    "joined": ("#8DAEEC", "#4A70B4"),
    "paper": ("#FFFFFF", "#1D2025"),
    "body": ("#D5DCE6", "#4B566A"),
    "ink": ("#3A4354", "#D3DAE6"),
    "red": ("#C4453D", "#E5675E"),
    "red_rim": ("#80261F", "#F5A39C"),
    "amber": ("#F0A81E", "#F5BB45"),
    "amber_rim": ("#8A5A00", "#FFDD99"),
}
GLYPHS = {}
MONO = set()
CONTOUR = {"body": "ink", "soft": "act", "joined": "act"}  # pale fills keep a contour at every size


def glyph(*names):
    def add(fn):
        for n in names:
            assert n not in GLYPHS and n not in ELEMENTS, f"{n}: drawn twice"
            GLYPHS[n] = fn
        return fn

    return add


def mono(name):
    """A one-ink glyph (currentColor): the app paints it in the caller's colour, in every style."""

    def add(fn):
        MONO.add(name)
        return glyph(name)(fn)

    return add


ELEMENTS = {}


def element(*names):
    """A material object: fn(master, dark) returns the finished svg parts (solid_iso.py)."""

    def add(fn):
        for n in names:
            assert n not in GLYPHS and n not in ELEMENTS, f"{n}: drawn twice"
            ELEMENTS[n] = fn
        return fn

    return add


def short(m):
    """Two decimals are a 50th of a pixel: longer numbers only weigh the package."""
    return num(float(m[0]))


def svg_of(m, parts, own="1"):
    parts = [re.sub(r"-?\d+\.\d{3,}", short, p) for p in parts]
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{m}" height="{m}" viewBox="0 0 {m} {m}"'
            f' fill="none" stroke-linecap="round" stroke-linejoin="round" data-own="{own}">{"".join(parts)}</svg>')


def num(v):
    return f"{v:.2f}".rstrip("0").rstrip(".")


def inset(pts, d):
    """The polygon moved `d` inwards (mitred)."""
    pts = [p for i, p in enumerate(pts) if math.dist(p, pts[i - 1]) > 1e-6]
    area = sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(pts, pts[1:] + pts[:1]))
    s = 1 if area > 0 else -1
    lines = []
    for a, b in zip(pts, pts[1:] + pts[:1]):
        ux, uy = b[0] - a[0], b[1] - a[1]
        n = math.hypot(ux, uy)
        ux, uy = ux / n, uy / n
        lines.append(((a[0] - s * uy * d, a[1] + s * ux * d), (ux, uy)))
    out = []
    for (p, u), (q, v) in zip(lines[-1:] + lines[:-1], lines):
        cross = u[0] * v[1] - u[1] * v[0]
        if abs(cross) < 1e-9:
            out.append(q)
            continue
        t = ((q[0] - p[0]) * v[1] - (q[1] - p[1]) * v[0]) / cross
        out.append((p[0] + u[0] * t, p[1] + u[1] * t))
    return out


def poly_d(pts):
    return "M" + "L".join(f"{num(x)} {num(y)}" for x, y in pts) + "Z"


def rect_d(x0, y0, x1, y1, r):
    r = max(0, min(r, (x1 - x0) / 2, (y1 - y0) / 2))
    if not r:
        return f"M{num(x0)} {num(y0)}H{num(x1)}V{num(y1)}H{num(x0)}Z"
    a = f"A{num(r)} {num(r)} 0 0 1 "
    return (f"M{num(x0 + r)} {num(y0)}H{num(x1 - r)}{a}{num(x1)} {num(y0 + r)}V{num(y1 - r)}"
            f"{a}{num(x1 - r)} {num(y1)}H{num(x0 + r)}{a}{num(x0)} {num(y1 - r)}V{num(y0 + r)}"
            f"{a}{num(x0 + r)} {num(y0)}Z")


class Canvas:
    def __init__(self, m, dark):
        self.m, self.dark = m, int(dark)
        self.small = m <= 20
        self.r = {16: 1, 20: 1, 24: 1.5, 32: 2}[m]
        self.out = []

    def tone(self, name):
        return TONES[name][self.dark]

    def s(self, v):
        """32-grid coordinate to a whole pixel, mirrored about the centre."""
        d = (v - 16) * self.m / 32
        return self.m / 2 + math.copysign(math.floor(abs(d) + 0.5), d)

    def pts(self, pts):
        return [(self.s(x), self.s(y)) for x, y in pts]

    def path(self, d, fill, extra=""):
        self.out.append(f'<path d="{d}" fill="{fill}"{extra}/>')

    def poly(self, pts, tone, snap=True):
        """One silhouette: flat up to 20 px, a 1 px rim of the darker tone from 24 px."""
        p = self.pts(pts) if snap else pts
        if tone in CONTOUR:
            self.path(poly_d(p), self.tone(CONTOUR[tone]))
            self.path(poly_d(inset(p, 1)), self.tone(tone))
        elif tone + "_rim" in TONES and not self.small:
            self.path(poly_d(p), self.tone(tone + "_rim"))
            self.path(poly_d(inset(p, 1)), self.tone(tone))
        else:
            self.path(poly_d(p), self.tone(tone))

    def rect(self, x0, y0, x1, y1, tone, radius=True):
        x0, y0, x1, y1 = self.s(x0), self.s(y0), self.s(x1), self.s(y1)
        r = self.r if radius else 0
        if tone == "frame":  # an old position or a container: contour only
            self.path(rect_d(x0, y0, x1, y1, r) + rect_d(x0 + 1, y0 + 1, x1 - 1, y1 - 1, r - 1),
                      self.tone("ink"), ' fill-rule="evenodd"')
            return
        rim = CONTOUR.get(tone) or (tone + "_rim" if tone + "_rim" in TONES and not self.small else None)
        if rim:
            self.path(rect_d(x0, y0, x1, y1, r), self.tone(rim))
            self.path(rect_d(x0 + 1, y0 + 1, x1 - 1, y1 - 1, r - 1), self.tone(tone))
        else:
            self.path(rect_d(x0, y0, x1, y1, r), self.tone(tone))

    def disc(self, cx, cy, rad, tone):
        cx, cy, r = self.s(cx), self.s(cy), self.s(16 + rad) - self.m / 2
        rim = CONTOUR.get(tone) or (tone + "_rim" if tone + "_rim" in TONES and not self.small else None)
        if rim:
            self.path(rect_d(cx - r, cy - r, cx + r, cy + r, r), self.tone(rim))
            r -= 1
        self.path(rect_d(cx - r, cy - r, cx + r, cy + r, r), self.tone(tone))

    def line(self, d_pts, tone, width):
        """Open strokes of one colour (several polylines, one element)."""
        d = "".join("M" + "L".join(f"{num(x)} {num(y)}" for x, y in p) for p in d_pts)
        self.out.append(f'<path d="{d}" stroke="{self.tone(tone)}" stroke-width="{num(width)}"/>')

    def badge(self, mark, tone="act"):
        """A corner modifier: a disc cut free of the glyph, the mark cut out of the disc.
        `mark`: plus, cross, check or minus."""
        m = self.m
        c, r = {16: (11, 4), 20: (14, 5), 24: (17, 6), 32: (23, 8)}[m]
        gap, w = (2, 3) if m == 32 else (1, 2)
        u = r / 2 if mark != "cross" else r * (0.5 if m == 16 else 0.4)
        if m == 16 and mark == "cross":
            w = 1.3  # a 2 px cross leaves a hollow ring
        d = {"plus": f"M{num(c - u - 0.5)} {c}H{num(c + u + 0.5)}M{c} {num(c - u - 0.5)}V{num(c + u + 0.5)}",
             "minus": f"M{num(c - u - 0.5)} {c}H{num(c + u + 0.5)}",
             "cross": f"M{num(c - u)} {num(c - u)}L{num(c + u)} {num(c + u)}M{num(c + u)} {num(c - u)}"
                      f"L{num(c - u)} {num(c + u)}",
             "check": f"M{num(c - u - 0.5)} {c}L{num(c - 0.5)} {num(c + u)}L{num(c + u + 0.5)} {num(c - u + 0.5)}"}[mark]

        def mask(key, inner):
            return (f'<mask id="{key}-{self.name}-{m}" maskUnits="userSpaceOnUse" x="0" y="0" width="{m}" '
                    f'height="{m}"><rect width="{m}" height="{m}" fill="#fff"/>{inner}</mask>')

        hole = mask("rc", f'<path d="{rect_d(c - r - gap, c - r - gap, c + r + gap, c + r + gap, r + gap)}" fill="#000"/>')
        cut = mask("rk", f'<path d="{d}" stroke="#000" stroke-width="{w}" stroke-linecap="butt"/>')
        self.out = [hole, cut, f'<g mask="url(#rc-{self.name}-{m})">', *self.out, "</g>",
                    f'<g mask="url(#rk-{self.name}-{m})"><path d="{rect_d(c - r, c - r, c + r, c + r, r)}" '
                    f'fill="{self.tone(tone)}" data-badge="1"/></g>']

    def svg(self):
        return svg_of(self.m, self.out)


def arrow(tip, direction, half, head, shaft, length):
    """One filled arrow: 45 degree head, `shaft` half-width, `length` from the tip."""
    (x, y), (dx, dy) = tip, direction
    q = [(0, 0), (head, half), (head, shaft), (length, shaft), (length, -shaft), (head, -shaft), (head, -half)]
    return [(x - dx * a - dy * b, y - dy * a + dx * b) for a, b in q]


def draw(name, m, dark):
    if name in ELEMENTS:
        return svg_of(m, ELEMENTS[name](m, dark), "material")
    g = Canvas(m, dark)
    g.name = name
    GLYPHS[name](g)
    return g.svg()


def write(root):
    import solid_annotate  # noqa: F401  (registers its drawings)
    import solid_arch  # noqa: F401  (registers its drawings)
    import solid_erp  # noqa: F401  (registers its drawings)
    import solid_file  # noqa: F401  (registers its drawings)
    import solid_forms  # noqa: F401  (registers its drawings)
    import solid_iso  # noqa: F401  (registers its drawings)
    import solid_manage  # noqa: F401  (registers its drawings)
    import solid_modify  # noqa: F401  (registers its drawings)
    import solid_rest  # noqa: F401  (registers its drawings)
    import solid_site  # noqa: F401  (registers its drawings)
    import solid_start  # noqa: F401  (registers its drawings)
    import solid_tools  # noqa: F401  (registers its drawings)
    import solid_ui  # noqa: F401  (registers its drawings)
    import solid_view  # noqa: F401  (registers its drawings)

    root = Path(root)
    for style, dark in (("solid_light", False), ("solid_dark", True)):
        for m in MASTERS:
            (root / style / str(m)).mkdir(parents=True, exist_ok=True)
            for name in [*GLYPHS, *ELEMENTS]:
                (root / style / str(m) / f"{name}.svg").write_text(draw(name, m, dark), encoding="utf-8")
    for style in ("lines", "lines_active"):
        for m in (16, 20, 24, 32):
            for name in MONO:
                (root / style / str(m) / f"{name}.svg").write_text(draw(name, m, False), encoding="utf-8")
    print(len(GLYPHS) + len(ELEMENTS), "glyphs written")


if __name__ == "__main__":
    sys.modules["solid"] = sys.modules[__name__]
    sys.path.insert(0, str(Path(__file__).parent))
    write(sys.argv[1] if len(sys.argv) > 1 else "assets/icons_r")
