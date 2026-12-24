# SPDX-License-Identifier: AGPL-3.0-only
# Draws the reducer's assembly section and end view from the dimensions of gearbox.lua, as
# detail lines, hatched regions, notes and dimensions of a 2D sheet. Writes drawingN.dxf and
# drawing.json:
#   python drawing.py        (it prints the dxf files to attach)
#   ddc new empty.ddc
#   ddc tool --batch drawing.json --project empty.ddc --out drawing.ddc --attach drawing1.dxf --attach drawing2.dxf --attach drawing3.dxf
import json
import math
import re

SCALE = 3
src = open("gearbox.lua", encoding="utf-8").read()


def P(name):
    v = re.search(r'param\("%s", "?([\d.]+)' % name, src).group(1)
    return float(v)


mn1, mn2 = P("module_1"), P("module_2")
z1, z2, z3, z4 = int(P("teeth_1")), int(P("teeth_2")), int(P("teeth_3")), int(P("teeth_4"))
a1, a2 = P("centre_distance_1"), P("centre_distance_2")
b1, b2 = P("face_width_1"), P("face_width_2")
beta1 = math.acos(mn1 * (z1 + z2) / (2 * a1))
beta2 = math.acos(mn2 * (z3 + z4) / (2 * a2))
r1, r2 = mn1 / math.cos(beta1) * z1 / 2, mn1 / math.cos(beta1) * z2 / 2
r3, r4 = mn2 / math.cos(beta2) * z3 / 2, mn2 / math.cos(beta2) * z4 / 2
Y1, Y2, Y3 = 0, a1, a1 + a2
XW, XB, XO, ZS = 66, 76, 92, 140

lines, regions, notes, dims = [], [], [], []


def line(a, b):
    lines.append((a, b))


def thick(a, b, w=0.45):
    """a visible or cut edge: three detail lines side by side print as one heavy line"""
    L = math.dist(a, b)
    if L < 1e-6:
        return
    nx, ny = (a[1] - b[1]) / L, (b[0] - a[0]) / L
    for o in (-w, 0, w):
        line((a[0] + nx * o, a[1] + ny * o), (b[0] + nx * o, b[1] + ny * o))


def poly(pts, close=True, edge=thick):
    for i in range(len(pts) - (0 if close else 1)):
        edge(pts[i], pts[(i + 1) % len(pts)])


def circle_pts(c, r, n=48, a0=0.0, a1_=2 * math.pi):
    return [(c[0] + r * math.cos(a0 + (a1_ - a0) * i / n), c[1] + r * math.sin(a0 + (a1_ - a0) * i / n))
            for i in range(n + 1)]


def hide_inside(c, r):
    """remove the parts of the lines drawn so far that a round part in front covers"""
    out = []
    for a, b in lines:
        d, f = (b[0] - a[0], b[1] - a[1]), (a[0] - c[0], a[1] - c[1])
        A, B, C = d[0] ** 2 + d[1] ** 2, 2 * (f[0] * d[0] + f[1] * d[1]), f[0] ** 2 + f[1] ** 2 - r * r
        D = B * B - 4 * A * C
        if A == 0 or D <= 0:
            out.append((a, b))
            continue
        t0, t1 = (-B - math.sqrt(D)) / (2 * A), (-B + math.sqrt(D)) / (2 * A)
        for u, v in ((0, min(1, t0)), (max(0, t1), 1)):
            if v - u > 1e-6:
                out.append(((a[0] + d[0] * u, a[1] + d[1] * u), (a[0] + d[0] * v, a[1] + d[1] * v)))
    lines[:] = out


def circle(c, r, n=48, edge=thick):
    poly(circle_pts(c, r, n)[:-1], edge=edge)


def dashed(a, b, pattern=(4.0, 2.5)):
    L = math.dist(a, b)
    if L < 1e-6:
        return
    d = ((b[0] - a[0]) / L, (b[1] - a[1]) / L)
    s, i = 0.0, 0
    while s < L:
        e = min(L, s + pattern[i % len(pattern)])
        if i % 2 == 0:
            line((a[0] + d[0] * s, a[1] + d[1] * s), (a[0] + d[0] * e, a[1] + d[1] * e))
        s, i = e, i + 1


def centre(a, b):
    dashed(a, b, (16, 3, 2.5, 3))


def hatch(ring, angle, spacing=1.8, outline=True):
    regions.append(dict(fill="hatch", angle=angle, spacing_mm=spacing, ring=ring))
    if outline:
        poly(ring)


def solid(ring, gray=40):
    regions.append(dict(fill="solid", gray=gray, ring=ring))
    poly(ring)


def mask(ring):
    regions.append(dict(fill="solid", gray=255, ring=ring))


def text(at, s, align="center"):
    notes.append(dict(kind="text", at=at, text=s, align=align))


# ---------------- section at the shaft plane: page u = model y, page v = model x ----------------
def sym(y, prof, angle=None, x0=0.0, d=1, spacing=1.8, gray=None):
    """profile [(radius, distance along the axis from x0)] drawn on both sides of the axis at y"""
    for s in (1, -1):
        ring = [(y + s * r, x0 + d * u) for r, u in prof]
        if gray is not None:
            solid(ring, gray)
        elif angle is None:
            poly(ring)
        else:
            hatch(ring, angle, spacing)


def shaft(y, segs, ends=(True, True)):
    for i, (x0, x1, r) in enumerate(segs):
        c0 = 1.0 if i == 0 and ends[0] else 0.0
        c1 = 1.0 if i == len(segs) - 1 and ends[1] else 0.0
        poly([(y - r + c0, x0), (y + r - c0, x0), (y + r, x0 + c0), (y + r, x1 - c1), (y + r - c1, x1),
              (y - r + c1, x1), (y - r, x1 - c1), (y - r, x0 + c0)])
    centre((y, segs[0][0] - 9), (y, segs[-1][1] + 9))


def key(y, x0, x1, r, w, t1, h):
    """key and seat turned into the section plane"""
    u0, u1 = y + r - t1, y + r - t1 + h
    pts = [(u0, x0 + 1.5), (u1, x0 + 1.5), (u1, x1 - 1.5), (u0, x1 - 1.5)]
    mask(pts)
    poly(pts)


def teeth(y, z, r, mn, x0, x1, mate=None):
    rf, ra = r - 1.25 * mn, r + mn
    for s in (1, -1):
        line((y + s * rf, x0), (y + s * rf, x1))
        for x in (x0, x1):
            line((y + s * rf, x), (y + s * (ra - 0.3), x))
        tip = ((y + s * ra, x0 + 0.3), (y + s * ra, x1 - 0.3))
        if mate == s:
            dashed(*tip, pattern=(3, 2))
        else:
            line(*tip)
        line((y + s * (ra - 0.3), x0), tip[0])
        line((y + s * (ra - 0.3), x1), tip[1])
        centre((y + s * r, x0 - 4), (y + s * r, x1 + 4))


def wheel(y, z, r, mn, x0, x1, bore, r_hub, angle, mate):
    rf, r_rim = r - 1.25 * mn, r - 1.25 * mn - 2.4 * mn
    xm, tw = (x0 + x1) / 2, (x1 - x0) * 0.3
    sym(y, [(bore, x0), (r_hub, x0), (r_hub, xm - tw / 2), (r_rim, xm - tw / 2), (r_rim, x0), (rf, x0),
            (rf, x1), (r_rim, x1), (r_rim, xm + tw / 2), (r_hub, xm + tw / 2), (r_hub, x1), (bore, x1)],
        angle)
    teeth(y, z, r, mn, x0, x1, mate)


x1a, x1b = -36 - b1 / 2 - 2, -36 + b1 / 2 + 2
x2a, x2b = -36 - b1 / 2, -36 + b1 / 2
x3a, x3b = 24 - b2 / 2 - 3, 24 + b2 / 2 + 2
x4a, x4b = 24 - b2 / 2, 24 + b2 / 2
rf1, rf3 = r1 - 1.25 * mn1, r3 - 1.25 * mn2

# shafts and keys
shaft(Y1, [(-150, -104, 12), (-104, -82.2, 14), (-82.2, -80.4, 13.2), (-80.4, -64, 15), (-64, x1a, 18),
           (x1a, x1b, rf1), (x1b, -10, 18), (-10, 64, 16), (64, 80, 15), (80, 82, 13)])
key(Y1, -150, -104, 12, 8, 4, 7)
shaft(Y2, [(-82.25, -64, 17.5), (-64, x2a, 20), (x2a, x2b, 21), (x2b, x3a - 6, 26), (x3a - 6, x3a, 22),
           (x3a, x3b, rf3), (x3b, 64, 21), (64, 82.25, 17.5)])
key(Y2, x2a, x2b, 21, 12, 5, 8)
shaft(Y3, [(-85.75, -64, 25), (-64, x4a, 27.5), (x4a, x4b, 30), (x4b, 58, 36), (58, 64, 30), (64, 85.75, 25),
           (85.75, 112, 24), (112, 116, 22), (116, 180, 21)])
key(Y3, x4a, x4b, 30, 18, 7, 11)
key(Y3, 116, 180, 21, 12, 5, 8)

# gears
teeth(Y1, z1, r1, mn1, -36 - b1 / 2 - 2, -36 + b1 / 2 + 2)
wheel(Y2, z2, r2, mn1, x2a, x2b, 21, 32, 45, -1)
teeth(Y2, z3, r3, mn2, x3a, x3b)
wheel(Y3, z4, r4, mn2, x4a, x4b, 30, 47, 135, -1)

# spacer sleeves
sym(Y2, [(20.05, -64), (26, -64), (26, x2a), (20.05, x2a)], 135, spacing=1.2)
sym(Y3, [(27.55, -64), (33, -64), (33, x4a), (27.55, x4a)], 45, spacing=1.2)


# rolling bearings
def ball_bearing(x0, y, d, D, B, db):
    rp = (d + D) / 4
    ri_o, ro_i, gr = rp - db * 0.27, rp + db * 0.27, db * 0.52
    half = math.acos((rp - ri_o) / gr)
    um, c = B / 2, 1.0
    arc = [-half + 2 * half * i / 12 for i in range(13)]
    inner = [(d / 2, c), (d / 2 + c, 0), (ri_o - .5, 0), (ri_o, .5)]
    inner += [(rp - gr * math.cos(a), um + gr * math.sin(a)) for a in arc]
    inner += [(ri_o, B - .5), (ri_o - .5, B), (d / 2 + c, B), (d / 2, B - c)]
    outer = [(D / 2, c), (D / 2 - c, 0), (ro_i + .5, 0), (ro_i, .5)]
    outer += [(rp + gr * math.cos(a), um + gr * math.sin(a)) for a in arc]
    outer += [(ro_i, B - .5), (ro_i + .5, B), (D / 2 - c, B), (D / 2, B - c)]
    sym(y, inner, 45, x0, spacing=1.0)
    sym(y, outer, 135, x0, spacing=1.0)
    for s in (1, -1):
        circle((y + s * rp, x0 + um), db / 2, 32)
        centre((y + s * rp, x0 - 3), (y + s * rp, x0 + B + 3))


def taper_bearing(xin, y, d, D, T, d_):
    k = (D - d) / 2 / 18.5

    def ro(u):
        return d / 2 + (15.0 - (u - 3.5) * 2.8 / 11 / k) * k

    def ri(u):
        return d / 2 + (5.0 - (u - 3.5) * 1.2 / 11 / k) * k

    ua, ub = 3.3 * T / 18.25, 14.8 * T / 18.25
    cone = [(d / 2, 1), (d / 2 + 1, 0), (ri(ua) + 3 * k, 0), (ri(ua) + 3 * k, ua - .3), (ri(ua), ua), (ri(ub), ub),
            (ri(ub) + 1.8 * k, ub + .2), (ri(ub) + 1.8 * k, T - 1.4), (ri(ub) + .6 * k, T - 1.2),
            (d / 2 + 1, T - 1.2), (d / 2, T - 2.2)]
    cup = [(ro(ua), ua), (D / 2 - 1.5, ua), (D / 2, ua + 1.5), (D / 2, T - 1.5), (D / 2 - 1.5, T), (ro(T), T)]
    sym(y, cone, 45, xin, d_, 1.0)
    sym(y, cup, 135, xin, d_, 1.0)
    u0, u1 = ua + .25, ub - .25
    q0, q1 = (ro(u0) - ri(u0)) / 2 * .985, (ro(u1) - ri(u1)) / 2 * .985
    c0, c1 = (ro(u0) + ri(u0)) / 2, (ro(u1) + ri(u1)) / 2
    sym(y, [(c0 - q0, u0), (c0 + q0, u0), (c1 + q1, u1), (c1 - q1, u1)], None, xin, d_)
    for s in (1, -1):
        centre((y + s * c0, xin + d_ * (u0 - 3)), (y + s * c1, xin + d_ * (u1 + 3)))


ball_bearing(-80, Y1, 30, 62, 16, 9.5)
ball_bearing(64, Y1, 30, 62, 16, 9.5)
for xin, d_ in ((-64, -1), (64, 1)):
    taper_bearing(xin, Y2, 35, 72, 18.25, d_)
    taper_bearing(xin, Y3, 50, 90, 21.75, d_)

# housing: the cut split flange with its bearing bores
yi0, yi1 = Y1 - 44, Y3 + 108
yo0, yo1 = yi0 - 9, yi1 + 9
fy0, fy1 = yo0 - 24, yo1 + 24
bores = [(Y1, 62, 45, 80), (Y2, 72, 49, 82.25), (Y3, 90, 59, 85.75)]


def arc(cu, cv, r, a0, a1_, n=8):
    return circle_pts((cu, cv), r, n, math.radians(a0), math.radians(a1_))


left = [(Y1 - 31, XO)] + arc(fy0 + 14, XO - 14, 14, 90, 180) + arc(fy0 + 14, -XO + 14, 14, 180, 270) + \
    [(Y1 - 31, -XO), (Y1 - 31, -XW), (yi0, -XW), (yi0, XW), (Y1 - 31, XW)]
right = [(Y3 + 45, -XO)] + arc(fy1 - 14, -XO + 14, 14, 270, 360) + arc(fy1 - 14, XO - 14, 14, 0, 90) + \
    [(Y3 + 45, XO), (Y3 + 45, XW), (yi1, XW), (yi1, -XW), (Y3 + 45, -XW)]
hatch(left, 45, 3.0)
hatch(right, 45, 3.0)
for (ya, Da, _, _), (yb, Db, _, _) in zip(bores, bores[1:]):
    for s in (1, -1):
        u0, u1 = ya + Da / 2, yb - Db / 2
        hatch([(u0, s * XW), (u1, s * XW), (u1, s * XO), (u0, s * XO)], 45, 3.0)

holes = [(y, x, 5.0) for y in (fy0 + 11, fy1 - 11) for x in (-72, -24, 24, 72)]
holes += [((Y2 + 49 + Y3 - 59) / 2, x, 5.0) for x in (-84, 84)]
holes += [(fy0 + 11, 48, 4.0), (fy1 - 11, -48, 4.0)]
for y, x, r in holes:
    mask(circle_pts((y, x), r, 32)[:-1])
    circle((y, x), r, 32)
    centre((y - r - 4, x), (y + r + 4, x))
    centre((y, x - r - 4), (y, x + r + 4))


# bearing covers, shims, seals, cover screws
def cover(s, y, D, rb, xb, shaft_r):
    face = XO + 0.6
    fr, ri_sp, spl = rb - 1, D / 2 - 5, xb - face
    sym(y, [(D / 2 + .2, 0), (rb - 1.5, 0), (rb - 1.5, .6), (D / 2 + .2, .6)], x0=s * XO, d=s, gray=20)
    if shaft_r:
        sro = min(shaft_r + 11, D / 2 - 6.5)
        prof = [(ri_sp, spl), (D / 2 - 1.2, spl), (D / 2 - .05, spl + 1.2), (D / 2 - .05, 0), (fr - 1.5, 0),
                (fr, 1.5), (fr, 8), (fr - 2, 10), (sro + 6, 10), (sro + 4, 13), (sro - 2, 13), (sro - 2, 11),
                (sro, 11), (sro, 2), (ri_sp, 2)]
        sym(y, prof, 135, s * face, s, 1.8)
        sx = face + 2.4
        sym(y, [(sro - 1.4, 0), (sro - .02, 0), (sro - .02, 8), (sro - 1.4, 8)], x0=s * sx, d=s, gray=30)
        sym(y, [(shaft_r + .05, 5.4), (shaft_r + 1.4, 4.2), (shaft_r + 4.8, 1.5), (sro - 1.4, 0),
                (sro - 1.4, 2), (shaft_r + 5.6, 3.2), (shaft_r + 3.4, 6.8), (shaft_r + 1.2, 7.4),
                (shaft_r + .05, 6.4)], x0=s * sx, d=s, gray=30)
    else:
        u = [(0, 4), (ri_sp - 1, 4), (ri_sp, 3), (ri_sp, spl), (D / 2 - 1.2, spl), (D / 2 - .05, spl + 1.2),
             (D / 2 - .05, 0), (fr - 1.5, 0), (fr, 1.5), (fr, 8), (fr - 2, 10), (D / 2 - 8, 10), (D / 2 - 10, 8),
             (0, 8)]
        ring = [(y + r, s * (face + a)) for r, a in u] + [(y - r, s * (face + a)) for r, a in reversed(u[1:-1])]
        hatch(ring, 135, 1.8)
    pcd = (D / 2 + rb) / 2 + 0.3
    for k in (1, -1):
        c = y + k * pcd
        head = s * (face + 11.2)
        shank = [(c - 3.2, s * (XO - 9)), (c + 3.2, s * (XO - 9)), (c + 3.2, s * (face + 10)),
                 (c - 3.2, s * (face + 10))]
        for pts in (shank, [(c - 5.7, s * (face + 10)), (c + 5.7, s * (face + 10)), (c + 5.7, head), (c - 5.7, head)],
                    [(c - 5.1, head), (c + 5.1, head), (c + 5.1, head + s * 6.4), (c - 5.1, head + s * 6.4)]):
            mask(pts)
            poly(pts)
        centre((c, s * (XO - 13)), (c, head + s * 10))


for s in (-1, 1):
    for i, (y, D, rb, xb) in enumerate(bores):
        out = 14 if (s, i) == (-1, 0) else 24 if (s, i) == (1, 2) else None
        cover(s, y, D, rb, xb, out)

# ---------------- end view from the output side: page u = y + DU, v = height above the split ----------------
DU = fy1 - fy0 + 125
ZB, ZF = 12, 22


def E(y, z):
    return (y + DU, z - ZS)


def envelope(R):
    pts = []
    for (cy, r) in zip((Y1, Y2, Y3), R):
        pts += [(cy + r * math.cos(math.pi * k / 90), ZS + r * math.sin(math.pi * k / 90)) for k in range(91)]
    pts.sort()
    h = []
    for p in pts:
        while len(h) >= 2:
            o, a = h[-2], h[-1]
            if (a[0] - o[0]) * (p[1] - o[1]) - (a[1] - o[1]) * (p[0] - o[0]) >= -1e-7:
                h.pop()
            else:
                break
        h.append(p)
    return h


# upper cover, split flange, lower housing
poly([E(*p) for p in envelope([53, 95, 117])] + [E(yo1, ZS + 12), E(yo0, ZS + 12)])
for za, zb in ((ZS, ZS + 12), (ZS - 12, ZS)):
    poly([E(fy0, za), E(fy1, za), E(fy1, zb), E(fy0, zb)])
low = [E(yo0, ZS - 12)]
low += [E(*p) for p in arc(yo0 + 24, ZB + 24, 24, 180, 270, 12)]
low += [E(*p) for p in arc(yo1 - 24, ZB + 24, 24, 270, 360, 12)]
low += [E(yo1, ZS - 12)]
poly(low, close=False)
# feet and gussets
for s, yw in ((-1, yo0), (1, yo1)):
    out = yw + s * 40
    poly([E(yw, 0), E(out, 0), E(out, 18), E(yw, 18)], close=False)
    poly([E(yw, 58), E(yw + s * 24, 18)], close=False)
line(E(yo0 + 6, 0), E(yo1 - 6, 0))
line(E(yo0 - 40, 0), E(yo0 + 6, 0))
line(E(yo1 - 6, 0), E(yo1 + 40, 0))
# flange bolts
for y in (fy0 + 11, fy1 - 11):
    for z0, d_, h in ((ZS + 12, 1, 7), (ZS - 12, -1, 8)):
        poly([E(y - 10.5, z0), E(y + 10.5, z0), E(y + 10.5, z0 + d_ * 1.6), E(y - 10.5, z0 + d_ * 1.6)])
        poly([E(y - 8, z0 + d_ * 1.6), E(y + 8, z0 + d_ * 1.6), E(y + 8, z0 + d_ * (1.6 + h)),
              E(y - 8, z0 + d_ * (1.6 + h))])
        for k in (-4, 4):
            line(E(y + k, z0 + d_ * 1.6), E(y + k, z0 + d_ * (1.6 + h)))
    centre(E(y, ZS - 30), E(y, ZS + 30))
# bearing covers with their screws, shaft end with key, pitch circles
for i, (y, D, rb, xb) in enumerate(bores):
    front = [E(*p) for p in circle_pts((y, ZS), rb - 1, 96)]
    hide_inside(E(y, ZS), rb - 1)
    poly(front[:-1])
    circle(E(y, ZS), D / 2 - 10 if i != 2 else 36, 64)
    pcd = (D / 2 + rb) / 2 + 0.3
    for k in range(6):
        a = math.pi / 6 + k * math.pi / 3
        c = E(y + pcd * math.cos(a), ZS + pcd * math.sin(a))
        circle(c, 5.1, 24)
        circle(c, 2.4, 6)
    centre(E(y - rb - 6, ZS), E(y + rb + 6, ZS))
    centre(E(y, ZS - rb - 6), E(y, ZS + rb + 6))
for y, r in ((Y1, r1), (Y2, r2), (Y2, r3), (Y3, r4)):
    pts = [E(*p) for p in circle_pts((y, ZS), r, 160)]
    for i in range(0, 160, 8):
        for j in (0, 1, 2, 3, 4, 6):
            line(pts[i + j], pts[i + j + 1])
circle(E(Y3, ZS), 24, 64)
circle(E(Y3, ZS), 21, 64)
kk = [E(Y3 - 6, ZS + 19), E(Y3 + 6, ZS + 19), E(Y3 + 6, ZS + 24), E(Y3 - 6, ZS + 24)]
mask(kk)
poly(kk)
# inspection cover, breather and lifting eye on top
slope = (95 - 117) / (Y3 - Y2)
up = math.sqrt(1 - slope * slope)
py = (Y2 + Y3) / 2 + (95 + 117) / 2 * slope
pz = ZS + (95 + 117) / 2 * up + 41 * abs(slope) / up
for w, za, zb in ((82, -6, 4), (82, 4, 10), (60, 10, 11.5), (23, 11.5, 17), (12, 17, 23), (26, 23, 35)):
    poly([E(py - w / 2, pz + za), E(py + w / 2, pz + za), E(py + w / 2, pz + zb), E(py - w / 2, pz + zb)])
ey = Y3 + 16
ez = ZS + math.sqrt(117 ** 2 - 16 ** 2)
circle(E(ey, ez + 19), 14.6, 32)
circle(E(ey, ez + 19), 7.4, 32)
poly([E(ey - 9.5, ez), E(ey + 9.5, ez), E(ey + 9.5, ez + 6), E(ey - 9.5, ez + 6)])
# sight glass and drain plug on the near wall, seen from the side
for z, hh, y0, y1 in ((64, 22, 0, 6), (64, 19, 6, 11), (36, 15, 0, 4), (36, 10.5, 4, 5.6), (36, 8.5, 5.6, 13.6)):
    poly([E(yo0 - y0, z - hh), E(yo0 - y1, z - hh), E(yo0 - y1, z + hh), E(yo0 - y0, z + hh)])

# ---------------- dimensions ----------------
for a, b, at in (((Y1, -185), (Y2, -185), (Y1, -196)), ((Y2, -185), (Y3, -185), (Y2, -196))):
    dims.append((a, b, at))
for y in (Y1, Y2, Y3):
    line((y, -175 if y == Y3 else -(160 if y == Y1 else 100)), (y, -200))
centre(E(yo0 - 62, ZS), E(yo0 - 46, ZS))
dims.append(((fy0, -215), (fy1, -215), (fy0, -225)))
dims.append(((fy0 - 25, -150), (fy0 - 25, 180), (fy0 - 36, -150)))
line((fy0 - 40, -150), (Y1 - 14, -150))
line((fy0 - 40, 180), (Y3 - 24, 180))
dims.append((E(yo0 - 40, -30), E(yo1 + 40, -30), E(yo0 - 40, -45)))
dims.append((E(yo0 - 62, 0), E(yo0 - 62, ZS), E(yo0 - 74, 0)))
line(E(yo0 - 78, 0), E(yo0 - 42, 0))
dims.append((E(Y1, -70), E(Y2, -70), E(Y1, -78)))
for y in (Y1, Y2):
    line(E(y, -62), E(y, -82))

# shaft end diameters
for (a, b, s) in (((Y1, -138), (Y1 - 42, -138), "\u00d824"), ((Y3, 165), (Y3 + 52, 165), "\u00d842")):
    line(a, b)
    text((b[0] + (-13 if b[0] < a[0] else 13), b[1] - 3), s)


# ---------------- balloons and parts list ----------------
def balloon(n, at, to):
    circle(at, 10, 32, edge=line)
    L = math.dist(at, to)
    line((at[0] + (to[0] - at[0]) * 10 / L, at[1] + (to[1] - at[1]) * 10 / L), to)
    solid(circle_pts(to, 1.6, 8)[:-1], 0)
    text((at[0], at[1] + 5.5), str(n))


TOP, BOT = 215, -164
items = [
    (1, "Pinion shaft, z %d, mn %g" % (z1, mn1), 1, (-118, -20), (Y1 - 7, x1b - 6)),
    (2, "Wheel, z %d, mn %g" % (z2, mn1), 1, (106, -125), (Y2 + 45, x2a + 4)),
    (3, "Intermediate pinion shaft, z %d, mn %g" % (z3, mn2), 1, (112, TOP), (Y2 + 14, x3b - 8)),
    (4, "Wheel, z %d, mn %g" % (z4, mn2), 1, (190, TOP), (Y3 - 68, x4b - 4)),
    (5, "Output shaft", 1, (270, TOP), (Y3 + 8, 140)),
    (6, "Deep groove ball bearing 6206", 2, (-40, TOP), (Y1 - 27, 70)),
    (7, "Taper roller bearing 30207", 2, (72, TOP), (Y2 - 33, 67)),
    (8, "Taper roller bearing 30210", 2, (310, TOP), (Y3 + 43, 69)),
    (9, "Spacer sleeve", 2, (170, -135), (Y3 - 30, -55)),
    (10, "Bearing cover, closed", 4, (40, TOP), (Y1 + 6, 99)),
    (11, "Bearing cover with seal seat", 2, (-75, -125), (Y1 - 27, -101)),
    (12, "Radial shaft seal", 2, (350, TOP), (Y3 + 33, 99)),
    (13, "Shim set", 6, (-118, 125), (Y1 - 37, XO + .3)),
    (14, "Cover screw M6", 36, (150, TOP), (Y2 + 42, 108)),
    (15, "Flange bolt M10 with nut and washers", 10, (392, -24), (fy1 - 11, -24)),
    (16, "Dowel pin", 2, (-118, 68), (fy0 + 11, 48)),
    (17, "Parallel key", 4, (-40, -164), (Y1 + 9, -130)),
    (18, "Housing, cast iron, split at the shafts", 2, (392, 40), (fy1 - 22, 46)),
]
for n, _, _, at, to in items:
    balloon(n, at, to)

# parts list under the end view
tx, ty, row = DU + fy0 - 10, -235, 13.5
cols = (0, 26, 250, 282)
half = (len(items) + 1) // 2
TW = cols[-1]
for block, chunk in enumerate((items[:half], items[half:])):
    bx = -90 + block * (TW + 20)
    top = -250
    for k, head in enumerate(("No.", "Part", "Qty")):
        text(((cols[k] + cols[k + 1]) / 2, 0) if k != 1 else (cols[k] + 5, 0), head,
             "center" if k != 1 else "left")
        n_ = notes.pop()
        n_["at"] = (bx + n_["at"][0], top - 1)
        notes.append(n_)
    for j, (n, label, q, _, _) in enumerate(chunk, 1):
        v = top - j * row - 1
        text((bx + 13, v), str(n))
        text((bx + 31, v), label, "left")
        text((bx + 266, v), str(q))
    H = (len(chunk) + 1) * row + 2
    for j in range(len(chunk) + 2):
        line((bx, top + 1 - j * row), (bx + TW, top + 1 - j * row))
    for c in cols:
        line((bx + c, top + 1), (bx + c, top + 1 - H + 2))
text((DU + 111, -232), "END VIEW FROM THE OUTPUT SIDE")
for i, t in enumerate(("Two-stage helical gear reducer", "Ratio 11.72", "Dimensions in mm", "Drawn by script from the model parameters")):
    text((545, -262 - 13.5 * i), t, "left")
text((Y2 + 40, -232), "SECTION AT THE SHAFT PLANE")


# ---------------- output ----------------
def m(p):
    return [round(p[0] / 1000, 6), round(p[1] / 1000, 6)]


def ent(a, b):
    return "0\nLINE\n8\n0\n10\n%.4f\n20\n%.4f\n11\n%.4f\n21\n%.4f\n" % (a[0], a[1], b[0], b[1])


# underlay_detail takes at most 5000 lines a file
kept = [ent(a, b) for a, b in lines if math.dist(a, b) > 0.05]
files = []
for i in range(0, len(kept), 4900):
    files.append("drawing%d.dxf" % (len(files) + 1))
    with open(files[-1], "w") as f:
        f.write("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n")
        f.write("".join(kept[i:i + 4900]))
        f.write("0\nENDSEC\n0\nEOF\n")


def call(tool, title, **a):
    return {"tool": tool, "args": dict(title=title, **a)}


calls = [call("set_view_props", "scale", view="level:1", scale=SCALE),
         call("edit_level", "name", level="level:1", name="Section at the shaft plane")]
for rg in regions:
    a = dict(rg, ring=[m(p) for p in rg["ring"]], boundary=False)
    calls.append(call("add_annotation", "area", kind="region", **a))
for i in range(len(files)):
    calls.append(call("underlay_detail", "lines", id=i + 1))
for n in notes:
    calls.append(call("add_annotation", "note", **dict(n, at=m(n["at"]))))
for a, b, at in dims:
    calls.append(call("add_dims", "dimension", mode="linear", refs=[m(a), m(b)], at=m(at)))
calls.append(call("edit_sheets", "sheet", views=["level:1"], sheet="1", scale=SCALE, paper="A3",
                  name="Two-stage helical gear reducer",
                  fields=[{"name": "title", "value": "Two-stage helical gear reducer"},
                          {"name": "document type", "value": "Assembly drawing"}]))
json.dump(calls, open("drawing.json", "w"), indent=0)
print(files, len(lines), "lines", len(regions), "regions", len(notes), "notes", len(dims), "dims")
