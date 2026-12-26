# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Material objects of the Solid style: 2:1 isometric, light from the top left, tones without
inner outlines (rules: tools/icons/RULES.md). World x runs down-right, y down-left, z up, in
32-grid units; 16 and 20 px have front views of their own on the 16 grid."""
from solid import element

INK = "#3D4657"
MAT = {  # top, left (middle), right (darkest), edge
    "brick": ("#F3C9AE", "#DB8A66", "#B5623F", "#9C5234"),
    "wood": ("#E6C69C", "#C69360", "#9C6E41", "#7F5730"),
    "conc": ("#ECEEF2", "#C6CBD4", "#98A0AE", "#7D8696"),
    "steel": ("#C3D0DD", "#8FA3B9", "#667A93", "#55667D"),
    "tile": ("#EDAE8E", "#CC6E4C", "#A24E32", "#8A3F27"),
    "glass": ("#DCEBFA", "#A9CBEE", "#7FA9D8", "#557FB0"),
    "green": ("#BFE0B4", "#86BC79", "#5E9457", "#487540"),
    "act": ("#9DBEF5", "#5C8EE0", "#3670D6", "#1E448F"),
    "ghost": ("#FFFFFF", "#E6EEFD", "#CFDDF9", "#3670D6"),
}


def lift(colour, by=0.16):
    """A dark tone raised so that it still stands off the dark panel."""
    return "#" + "".join(f"{round(v + (255 - v) * by):02X}" for v in bytes.fromhex(colour[1:]))


class Iso:
    def __init__(self, m, dark, ox=16, oy=16):
        self.m, self.dark, self.ox, self.oy = m, dark, ox, oy
        self.k = m / 32
        self.dx = self.dy = 0
        self.fit = 1
        self.halo, self.body, self.seen, self.boxes, self.faces = [], [], [], [], []

    def mat(self, name):
        top, left, right, edge = MAT[name]
        return (top, left, lift(right), lift(edge)) if self.dark else (top, left, right, edge)

    def p(self, x, y, z):
        sx, sy = self.ox + (x - y), self.oy + (x + y) / 2 - z
        return (16 + (sx - 16) * self.fit + self.dx, 16 + (sy - 16) * self.fit + self.dy)

    def d(self, pts):
        # every vertex on a whole pixel of the master: the 2:1 steps stay regular
        return "M" + "L".join(f"{round(a * self.k):g} {round(b * self.k):g}" for a, b in pts) + "Z"

    def face(self, pts3, fill, contour=True):
        flat_ = [self.p(*q) for q in pts3]
        self.seen += flat_
        d = self.d(flat_)
        self.faces.append(d)
        if contour:
            self.halo.append(d)
        self.put(d, fill, flat_)

    def put(self, d, fill, pts):
        """Joins an earlier path of the same fill when nothing drawn since covers this face."""
        xs, ys = zip(*pts)
        box = (min(xs), min(ys), max(xs), max(ys))
        head = '<path d="'
        for i in range(len(self.body) - 1, -1, -1):
            old, rest = self.body[i][len(head):].split('"', 1)
            if rest == f' fill="{fill}"/>':
                self.body[i] = f'{head}{old}{d}"{rest}'
                self.boxes[i].append(box)
                return
            if any(box[0] < b[2] and b[0] < box[2] and box[1] < b[3] and b[1] < box[3] for b in self.boxes[i]):
                break
        self.body.append(f'{head}{d}" fill="{fill}"/>')
        self.boxes.append([box])

    def line(self, a, b, colour, w=0.8):
        (x0, y0), (x1, y1) = self.p(*a), self.p(*b)
        k = self.k
        self.body.append(f'<path d="M{x0 * k:.2f} {y0 * k:.2f}L{x1 * k:.2f} {y1 * k:.2f}" stroke="{colour}" '
                         f'stroke-width="{max(w * k, 0.8):.2f}"/>')
        self.boxes.append([(min(x0, x1) - 1, min(y0, y1) - 1, max(x0, x1) + 1, max(y0, y1) + 1)])

    def prism(self, profile, x0, x1, mat, contour=True):
        """A (y, z) outline, counter-clockwise in y-right z-up, pushed along x; its end at x1 shows."""
        top, left, right, _ = self.mat(mat)
        edges = list(zip(profile, profile[1:] + profile[:1]))
        for (ya, za), (yb, zb) in sorted(edges, key=lambda e: e[0][0] + e[1][0] + e[0][1] + e[1][1]):
            ny, nz = zb - za, ya - yb
            if ny + nz > 0.01:  # turned to the viewer
                self.face([(x0, ya, za), (x1, ya, za), (x1, yb, zb), (x0, yb, zb)],
                          top if nz > ny * 0.6 else left, contour)
        self.face([(x1, y, z) for y, z in profile], right, contour)

    def slab(self, plan, z0, z1, mat, contour=True):
        """An (x, y) outline, clockwise on screen from the back corner, raised from z0 to z1."""
        top, left, right, _ = self.mat(mat)
        edges = list(zip(plan, plan[1:] + plan[:1]))
        for (xa, ya), (xb, yb) in sorted(edges, key=lambda e: e[0][0] + e[1][0] + e[0][1] + e[1][1]):
            nx, ny = yb - ya, xa - xb
            if nx + ny > 0.01:
                self.face([(xa, ya, z0), (xb, yb, z0), (xb, yb, z1), (xa, ya, z1)],
                          left if ny > nx else right, contour)
        self.face([(x, y, z1) for x, y in plan], top, contour)

    def box(self, x0, y0, z0, x1, y1, z1, mat, contour=True):
        top, left, right, _ = self.mat(mat)
        self.face([(x0, y1, z0), (x1, y1, z0), (x1, y1, z1), (x0, y1, z1)], left, contour)
        self.face([(x1, y0, z0), (x1, y1, z0), (x1, y1, z1), (x1, y0, z1)], right, contour)
        self.face([(x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)], top, contour)

    def mark(self, pts, fill):
        """A flat shape in screen space (32 grid) on the body: the tool's arrow."""
        self.seen += pts
        d = self.d(pts)
        self.halo.append(d)
        self.body.append(f'<path d="{d}" fill="{fill}" stroke="{MAT["act"][3] if not self.dark else "#BDD2FF"}"/>')
        self.boxes.append([(0, 0, 32, 32)])

    def parts(self):
        ink = [] if self.dark else [f'<path d="{"".join(self.halo)}" stroke="{INK}" stroke-width="2" fill="{INK}"/>']
        return ink + self.body


def flat(m, dark, solid_, detail=(), shown=None):
    """A front view on the 16 grid: (path, fill) pairs; `solid_` also makes the contour."""
    halo = "".join(d for d, _ in solid_)
    if dark:
        edges = {t[k] for t in MAT.values() for k in (2, 3)}
        solid_ = [(d, lift(f) if f in edges else f) for d, f in solid_]
        detail = [(d, lift(f) if f in edges else f) for d, f in detail]
    ink = [] if dark else [f'<path d="{halo}" stroke="{INK}" stroke-width="{32 / (shown or m):.3g}" fill="{INK}"/>']
    body = ink + [f'<path d="{d}" fill="{f}"/>' for d, f in list(solid_) + list(detail)]
    return body if m == 16 else [f'<g transform="scale({m / 16:g})">'] + body + ["</g>"]


def rc(x0, y0, x1, y1):
    return f"M{x0} {y0}H{x1}V{y1}H{x0}Z"


def wall_b(g):
    """Two walls meeting in a corner, seen from inside the room."""
    L, T, H = 14, 4, 13
    g.ox, g.oy = 16, 1 + H + 1
    g.box(0, 0, 0, L, T, H, "brick")
    g.box(0, T, 0, T, L, H, "brick")
    edge = g.mat("brick")[3]
    if g.m >= 24:
        for z in (4.5, 9):
            g.line((T, T, z), (L, T, z), edge)
            g.line((T, T, z), (T, L, z), edge)


def wall_16(m, dark):
    b = MAT["brick"]
    return flat(m, dark, [(rc(1, 3, 15, 14), b[1]), (rc(1, 3, 15, 5), b[0])],
                [(rc(1, 8, 15, 9), b[3]), (rc(1, 11, 15, 12), b[3]), (rc(7, 5, 8, 8), b[3]),
                 (rc(4, 9, 5, 11), b[3]), (rc(11, 9, 12, 11), b[3]), (rc(7, 12, 8, 14), b[3])])


# ---- door ----------------------------------------------------------------
def door_front(m, dark):
    """Front view: a thin frame, the dark opening and the leaf swung well out with its handle."""
    w, c = MAT["wood"], MAT["conc"]
    edge = lift(w[2]) if dark else w[2]
    body = flat(16, dark, shown=m, solid_=[("M2 1H14V15H12V3H4V15H2Z", c[1]), (rc(4, 3, 12, 15), INK if not dark else "#0E1013"),
                 ("M4 3L9 5V15L4 14Z", w[1])],
                detail=[(rc(2, 1, 14, 2), c[0]), ("M9 5L11 4V14L9 15Z", edge), ("M5 5L8 6.5V7.5L5 6.5Z", w[0]), ("M5 11L8 11.5V13.5L5 13Z", w[0]),
                 (rc(6, 9, 8, 11), INK)])
    shift = "translate(0 0.5) " if m == 24 else ""  # rows of the frame on whole pixels
    return [f'<g transform="{shift}scale({m / 16:g})">'] + body + ["</g>"]


def door_iso(g):
    """A frame standing on the plan and the leaf swung out of it, with its handle."""
    g.box(0, 0, 0, 3, 3, 20, "conc")
    g.box(3, 0, 17, 14, 3, 20, "conc")
    g.slab([(3, 2), (5.5, 2), (10.5, 12), (8, 12)], 0, 17, "wood")
    g.box(14, 0, 0, 17, 3, 20, "conc")
    g.face([(8.6, 8.6, 8), (9.6, 10.6, 8), (9.6, 10.6, 11), (8.6, 8.6, 11)], "#2E3849", False)


def _roof(g, L, W, H, t, mirror):
    tile, wood = g.mat("tile"), g.mat("wood")
    mid = W / 2
    ridge0, ridge1 = (0, mid, H), (L, mid, H)
    eave0, eave1 = (0, W, 0), (L, W, 0)
    back1 = (L, 0, 0)
    # the slope that faces the viewer, then the gable boards under both slopes, then the eaves edge
    g.face([ridge0, ridge1, eave1, eave0], tile[1])
    g.face([ridge1, eave1, (L, W, -t), (L, mid, H - t)], wood[2])
    g.face([ridge1, (L, mid, H - t), (L, 0, -t), back1], wood[1])
    g.face([eave0, eave1, (L, W, -t), (0, W, -t)], tile[2])
    g.line(ridge0, ridge1, tile[0], 1.4)
    if g.m >= 24:
        for f in ((1 / 3, 2 / 3) if g.m >= 32 else (0.5,)):
            y, z = mid + (W - mid) * f, H * (1 - f)
            g.line((0, y, z), (L, y, z), tile[2])


def roof_a(g):
    g.ox, g.oy = 13, 13
    _roof(g, 17, 14, 11, 2.5, False)


def roof_16(m, dark):
    t, w = MAT["tile"], MAT["wood"]
    return flat(m, dark, [("M8 3L16 11V13L14 13L8 7L2 13L0 13V11Z", t[1])],
                [("M8 3L16 11V12L8 4L0 12V11Z", t[0]), ("M3.5 13L8 8.5L12.5 13Z", w[0])])


def stair_a(g):
    """Solid flight of four steps with a side stringer."""
    n, run, rise, W = 4, 4.5, 4, 9
    g.ox, g.oy = 12, 17.5
    for i in range(n):  # the highest step stands at the back
        g.box(i * run, 0, 0, (i + 1) * run, W, (n - i) * rise, "conc")
    g.face([(0, W, n * rise - 4), (0, W, n * rise), (n * run, W, rise), (n * run, W, 0), (n * run - 4, W, 0)],
           g.mat("wood")[1], False)


def stair_16(m, dark):
    c, w = MAT["conc"], MAT["wood"]
    steps = "M15 14H1V11H4.5V8H8V5H11.5V2H15Z"
    return flat(m, dark, [(steps, c[1])],
                [(rc(1, 11, 4.5, 12), c[0]), (rc(4.5, 8, 8, 9), c[0]), (rc(8, 5, 11.5, 6), c[0]),
                 (rc(11.5, 2, 15, 3), c[0]), ("M4 14L15 4.5V7.5L7.5 14Z", w[1])])


def fitted(probe, g, paint):
    """The silhouette of `paint`, shrunk if needed so a pixel stays free round it."""
    xs, ys = zip(*probe.seen)
    size = max(max(xs) - min(xs), max(ys) - min(ys))
    if size > 28.5:
        probe.fit = g.fit = 28 / size
        probe.seen = []
        paint(probe)
        xs, ys = zip(*probe.seen)
    return xs, ys


def register(name, big, small):
    def draw(m, dark):
        if m <= 20 or big is None:
            return (small or big)(m, dark)
        probe = Iso(m, dark)
        big(probe)
        g = Iso(m, dark)
        xs, ys = fitted(probe, g, big)
        # drawn again with the bounding box on the centre, moved by whole pixels only
        g.dx, g.dy = (round((16 - (min(v) + max(v)) / 2) * g.k) / g.k for v in (xs, ys))
        big(g)
        return g.parts()

    element(name)(draw)


register("wall", wall_b, wall_16)
register("door", door_iso, door_front)
register("roof", roof_a, roof_16)
register("stair", stair_a, stair_16)
