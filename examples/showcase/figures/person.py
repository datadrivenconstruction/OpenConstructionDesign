# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Clothed figures from joints and measured cross-sections. A figure faces -y, z is up.
# Made to be seen from a distance (100 to 250 pixels high): clear silhouette and weight, few folds.
import numpy as np
from sdf import v, unit, sphere, ellipsoid, cone, loft, prism_xz, union, sub, inter, smin, mesh, tube, spline

PIVOT = v(0.0, 0.006, 0.920)  # pelvis of the upright figure the torso is measured on


def rot(axis, a):
    x, y, z = unit(np.array(axis, float))
    K = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    return np.eye(3) + np.sin(a) * K + (1 - np.cos(a)) * K @ K


class Frame:
    """A rigid move: the point at0 goes to at, turned by yaw, leaning and tilting (degrees)."""
    def __init__(self, at0, at, yaw=0.0, lean=0.0, tilt=0.0):
        self.a0, self.a = np.array(at0, float), np.array(at, float)
        self.R = (rot((0, 0, 1), np.radians(yaw)) @ rot((1, 0, 0), np.radians(lean))
                  @ rot((0, 1, 0), np.radians(tilt)))

    def world(self, q):
        return self.a + (np.array(q, float) - self.a0) @ self.R.T

    def local(self, p):
        return self.a0 + (p - self.a) @ self.R

    def box(self, lo, hi):
        C = self.world([(x, y, z) for x in (lo[0], hi[0]) for y in (lo[1], hi[1]) for z in (lo[2], hi[2])])
        return C.min(0), C.max(0)


def grid_box(pts, pad):
    P = np.array(pts)
    return P.min(0) - pad, P.max(0) + pad


def folds(a, b, at, spread, amp, wave, slant=1.6, phase=0.0):
    """Soft cloth folds running diagonally away from the point `at` of the limb a-b."""
    d = b - a
    L = np.linalg.norm(d)
    d = d / L
    s = unit(np.cross(d, v(0, -1, 0.01)))
    t = np.cross(d, s)

    def f(p):
        q = p - a
        u = q @ d / L
        th = np.arctan2(q @ t, q @ s)
        w = np.exp(-((u - at) / spread) ** 2)
        return amp * w * np.sin(2 * np.pi * u * L / wave + slant * np.sin(th + phase) + 0.6 * np.sin(2 * th + u * 9))
    return f


def displaced(f, *ds):
    def g(p):
        d = f(p)
        near = np.abs(d) < 0.03
        if near.any():
            d = d.copy()
            d[near] += sum(x(p[near]) for x in ds)
        return d
    return g


def lumps(p, k, seed=0.0):
    """A cheap smooth noise in -1..1."""
    x, y, z = (p * k + seed).T
    return (np.sin(x + 1.7 * np.sin(y * 0.8)) * np.sin(y * 1.1 + 1.3 * np.sin(z * 0.9))
            * np.sin(z * 0.9 + 1.5 * np.sin(x * 1.2)))


def crease(a, b, amp=0.0042):
    """The pressed fold down the front of a trouser leg a-b."""
    d = unit(b - a)
    s = unit(np.cross(d, v(0, -1, 0.01)))
    t = np.cross(d, s)

    def f(p):
        q = p - a
        th = np.arctan2(q @ t, q @ s)
        off = np.angle(np.exp(1j * (th + np.pi / 2)))
        return -amp * np.exp(-(off / 0.22) ** 2)
    return f


# ---- upper body ----
def torso_rows(hem, w):
    r = np.array([(0.60, 0.000, -0.010, 0.198, 0.130), (0.74, 0.000, -0.004, 0.186, 0.134),
                  (0.90, 0.000, 0.002, 0.180, 0.130), (1.00, 0.002, 0.008, 0.162, 0.113),
                  (1.09, 0.003, 0.008, 0.154, 0.106), (1.22, 0.000, 0.004, 0.168, 0.118),
                  (1.30, -0.002, 0.006, 0.186, 0.122), (1.37, -0.002, 0.014, 0.205, 0.108),
                  (1.415, -0.002, 0.018, 0.196, 0.088), (1.452, -0.004, 0.018, 0.140, 0.072),
                  (1.49, -0.006, 0.018, 0.072, 0.062)])
    cut = [hem] + [np.interp(hem, r[:, 0], r[:, k]) for k in range(1, 5)]
    rows = np.array([cut] + [row for row in r if row[0] > hem + 0.04])
    rows[:, 3:5] *= w
    return rows


def neckline(q, deep):
    """The V an open coat leaves at the front (torso coordinates)."""
    d = prism_xz([(-0.012, deep), (0.052, 1.44), (0.05, 1.56), (-0.066, 1.56), (-0.07, 1.44)])(q)
    return np.maximum(d, q[:, 1] - 0.015)


def upper(o, J, F):
    """Coat or jacket with its sleeves, collar, lapels and shirt."""
    hem, wide, deep = o['hem'], o.get('wide', 1.0), o.get('vee', 1.215)
    rows = torso_rows(hem, wide)
    torso = loft(rows, 2.35)

    def sleeve(side):
        sh, el, wr = J['sh' + side], J['el' + side], J['wr' + side]
        end = wr + 0.022 * unit(el - wr)
        f = union(cone(sh, el, 0.050 * wide, 0.043), cone(el, end, 0.044, 0.035), k=0.02)
        cut = unit(wr - el)
        g = displaced(inter(f, lambda p: (p - end) @ cut),
                      folds(sh, el, 0.98, 0.26, 0.0028, 0.085, 2.2),
                      folds(el, wr, 0.05, 0.26, 0.0024, 0.075, 2.0, 1.0),
                      folds(sh, el, 0.10, 0.22, 0.0020, 0.10, 2.4, 2.0))
        return g, sh, el, wr
    arms = [sleeve('L'), sleeve('R')]
    yoke = F.world(v(-0.006, 0.018, 1.425))

    thighs = [cone(J['hip' + s], J['knee' + s], 0.103, 0.078) for s in 'LR'] if hem < 0.9 else []

    def solid(p):
        q = F.local(p)
        d = torso(q)
        near = d < 0.08
        if near.any():
            # loose drape below the waist, a few long folds pulling towards the fastening
            qn = q[near]
            th = np.arctan2(qn[:, 1], qn[:, 0])
            low = np.clip((1.00 - qn[:, 2]) / 0.30, 0, 1)
            d[near] += (0.0032 * low * np.sin(th * 7 + 2.0 * np.sin(th * 3))
                        + 0.0020 * np.exp(-((qn[:, 2] - 1.07) / 0.09) ** 2) * np.sin(qn[:, 2] * 55 + qn[:, 0] * 60))
        yokes = [cone(yoke, sh, 0.046, 0.044 * wide)(p) for _, sh, _, _ in arms]
        d = smin(d, np.minimum(*yokes), 0.045)
        # sleeves melt into the body at the shoulder only, so the armpit stays a real seam
        k = 0.002 + 0.028 * np.clip((q[:, 2] - 1.31) / 0.07, 0, 1)
        for g, *_ in arms:
            d = smin(d, g(p), k)
        for f in thighs:  # a long coat opens over the stride instead of letting the legs through
            d = smin(d, np.maximum(f(p), hem - q[:, 2]), 0.035)
        return d

    pts = [J[n] for n in ('shL', 'shR', 'elL', 'elR', 'wrL', 'wrR')] + list(F.world(
        [(x, y, z) for x in (-0.24, 0.24) for y in (-0.17, 0.16) for z in (hem - 0.012, 1.50)]))
    lo, hi = grid_box(pts, 0.07)
    body = sub(solid, lambda p: neckline(F.local(p), deep))
    out = [('coat', *mesh(body, lo, hi, 0.0078, 11000))]

    # a rounded hem band keeps the lower edge clean
    a, b, cy = rows[0, 3], rows[0, 4], rows[0, 2]
    ring = []
    for t in np.linspace(0, 2 * np.pi, 73):
        c, s = np.cos(t), np.sin(t)
        k = (abs(c) ** 2.35 + abs(s) ** 2.35) ** (-1 / 2.35)
        th = np.arctan2(b * s, a * c)
        wob = 1 - 0.0032 * np.sin(th * 7 + 2 * np.sin(th * 3)) / a
        ring.append((a * c * k * wob, cy + b * s * k * wob, hem + 0.004))
    out.append(('coat', *tube(F.world(ring), 0.0062, 0.0075, sides=8, side=F.R @ v(0, 0, 1), close=False)))

    for _, sh, el, wr in arms:  # cuffs
        d = unit(el - wr)
        out.append(('trim', *tube([wr + d * t for t in (0.018, 0.022, 0.056, 0.060)], [0.033, 0.0395, 0.0408, 0.036],
                                  sides=20, close=False)))

    def patch(poly, thick):
        pr = prism_xz(poly)

        def f(p):
            q = F.local(p)
            d = solid(p)
            return np.maximum.reduce([d - thick, -(d + 0.004), pr(q), q[:, 1]])
        return f
    patches = [
        patch([(-0.010, deep - 0.01), (0.060, 1.352), (0.100, 1.362), (0.070, 1.392), (0.090, 1.450), (0.050, 1.474), (0.040, 1.435)], 0.0085),
        patch([(-0.014, deep - 0.01), (-0.076, 1.352), (-0.116, 1.364), (-0.086, 1.394), (-0.106, 1.452), (-0.064, 1.476), (-0.058, 1.435)], 0.0085),
        patch([(-0.020, hem + 0.008), (0.006, hem + 0.008), (0.008, deep), (-0.020, deep)], 0.0042)]
    lo, hi = F.box((-0.15, -0.20, hem), (0.14, 0.0, 1.50))
    out.append(('trim', *mesh(union(*patches), lo - 0.02, hi + 0.02, 0.0048, 2400)))

    collar = inter(cone((-0.008, 0.024, 1.440), (-0.008, 0.016, 1.525), 0.080, 0.062),
                   lambda q: -cone((-0.008, 0.022, 1.39), (-0.008, 0.014, 1.58), 0.061, 0.052)(q),
                   lambda q: -(q[:, 1] + 0.030 - 0.3 * np.abs(q[:, 0] + 0.008)),
                   lambda q: q[:, 2] - 1.518 + 0.28 * np.maximum(-q[:, 1], 0))
    lo, hi = F.box((-0.10, -0.07, 1.41), (0.09, 0.11, 1.55))
    out.append(('trim', *mesh(lambda p: collar(F.local(p)), lo, hi, 0.0048, 700)))

    for z in o.get('buttons', (deep - 0.05, deep - 0.15, deep - 0.25)):
        y = np.linspace(-0.30, 0.05, 700)
        Q = np.stack([np.full_like(y, -0.008), y, np.full_like(y, z)], 1)
        hit = y[np.argmax(solid(F.world(Q)) < 0)]
        c = F.world((-0.008, hit - 0.003, z))
        out.append(('button', *mesh(sphere(c, 0.010), c - 0.02, c + 0.02, 0.004, 40)))

    shirt = lambda p: np.maximum(solid(p) + 0.011, neckline(F.local(p), deep) - 0.02)
    lo, hi = F.box((-0.10, -0.15, deep - 0.02), (0.09, 0.05, 1.50))
    out.append(('shirt', *mesh(shirt, lo, hi, 0.006, 700)))
    band = inter(cone((-0.008, 0.016, 1.44), (-0.009, 0.010, 1.515), 0.057, 0.050), lambda q: q[:, 2] - 1.508)
    lo, hi = F.box((-0.08, -0.06, 1.38), (0.07, 0.09, 1.53))
    out.append(('shirt', *mesh(lambda p: band(F.local(p)), lo, hi, 0.005, 500)))
    return out, solid


# ---- legs and feet ----
def lower(o, J, F):
    hips = loft([(0.80, -0.002, 0.008, 0.118, 0.080), (0.90, -0.002, 0.008, 0.148, 0.095),
                 (1.00, 0.000, 0.008, 0.132, 0.090)], 2.2)
    legs = []
    r = o.get('leg', 1.0)
    for s, ph in (('L', 0.0), ('R', 2.0)):
        h, k, a = J['hip' + s], J['knee' + s], J['ank' + s]
        hem = a + unit(k - a) * -0.022  # the leg breaks over the shoe
        calf = k + (a - k) * 0.55
        f = union(cone(h, k, 0.087 * r, 0.063 * r), cone(k, calf, 0.063 * r, 0.059 * r),
                  cone(calf, hem, 0.059 * r, 0.056 * r), k=0.02)
        cut = unit(a - k)
        legs.append(displaced(inter(f, (lambda hem_, cut_: lambda p: (p - hem_) @ cut_)(hem, cut)),
                              folds(k, hem, 0.97, 0.10, 0.0048, 0.075, 1.6, ph),
                              crease(h, k), crease(k, hem),
                              folds(h, k, 0.96, 0.18, 0.0010, 0.10, 2.4, ph + 1),
                              folds(h, k, 0.08, 0.20, 0.0024, 0.11, 2.6, ph + 2)))

    def f(p):
        d = smin(legs[0](p), legs[1](p), 0.006)
        return smin(d, hips(F.local(p)), 0.03)
    lo, hi = grid_box([J[n] for n in ('ankL', 'ankR', 'kneeL', 'kneeR', 'hipL', 'hipR')], 0.15)
    return [('trousers', *mesh(f, lo, hi, 0.0062, 9000))]


def shoe(ank, yaw, pitch):
    """pitch: degrees the heel is raised (positive) or the toe (negative)."""
    pivot = v(0, -0.12 if pitch > 0 else 0.04, 0.0)
    Rz, Rx = rot((0, 0, 1), np.radians(yaw)), rot((1, 0, 0), np.radians(pitch))
    R = Rz @ Rx
    origin = v(ank[0], ank[1], ank[2] - 0.085) + Rz @ (pivot - Rx @ pivot)
    outline = loft([(0.0, 0, -0.053, 0.048, 0.128), (0.028, 0, -0.053, 0.048, 0.128)], 2.4)
    body = union(ellipsoid((0, 0.028, 0.058), (0.044, 0.051, 0.052)),
                 cone((0, 0.010, 0.066), (0, -0.075, 0.042), 0.041, 0.034),
                 ellipsoid((0, -0.112, 0.036), (0.044, 0.064, 0.030)), k=0.022)
    hole = cone((0, 0.012, 0.07), (0, 0.0, 0.18), 0.033, 0.033)

    def top(p):
        q = (p - origin) @ R
        return np.maximum.reduce([body(q), 0.024 - q[:, 2], -hole(q)])
    pts = [origin + R @ v(x, y, z) for x in (-0.06, 0.06) for y in (-0.19, 0.09) for z in (0, 0.12)]
    lo, hi = grid_box(pts, 0.012)
    return [('shoe', *mesh(top, lo, hi, 0.0055, 800)),
            ('sole', *mesh(lambda p: outline((p - origin) @ R) - 0.0015, lo, hi, 0.0055, 300))]


# ---- hands ----
def hand(wrist, elbow, side, grip=0.0, aim=None):
    d = unit(aim) if aim is not None else unit(unit(wrist - elbow) * 0.6 + v(0, 0, -0.4))
    front = v(0, -1, 0)
    front = unit(front - d * (front @ d))      # thumb side
    inward = unit(np.cross(d, front)) * side   # towards the thigh

    def at(a, b, c):
        return wrist + d * a + front * b + inward * c
    f = union(cone(at(-0.02, 0, 0), at(0.035, 0.004, 0.002), 0.025, 0.025),
              ellipsoid(at(0.047, 0.004, 0.003), (0.042, 0.036, 0.018), np.stack([d, front, inward], 1)), k=0.012)
    fingers = []
    for i, (b, ln) in enumerate(zip((0.028, 0.009, -0.010, -0.027), (0.068, 0.076, 0.071, 0.056))):
        curl = 0.20 + 0.10 * i + grip
        p0 = at(0.076, b, 0.004)
        p1 = p0 + (d * np.cos(curl) + inward * np.sin(curl)) * ln * 0.55
        p2 = p1 + (d * np.cos(curl * 2.4) + inward * np.sin(curl * 2.4)) * ln * 0.45
        fingers.append(union(cone(p0, p1, 0.0105, 0.0092), cone(p1, p2, 0.0092, 0.0078), k=0.003))
    t0, t1, t2 = at(0.022, 0.022, 0.006), at(0.058, 0.042, 0.015), at(0.084, 0.040, 0.026)
    fingers.append(union(cone(t0, t1, 0.0155, 0.011), cone(t1, t2, 0.011, 0.0085), k=0.004))
    g = union(f, *fingers, k=0.006)
    lo, hi = grid_box([at(a, b, c) for a in (-0.02, 0.17) for b in (-0.05, 0.06) for c in (-0.02, 0.07)], 0.012)
    return [('skin', *mesh(g, lo, hi, 0.0042, 700))]


# ---- head and hair ----
def head(F, neck_from):
    face = union(ellipsoid((0, 0.010, 0.018), (0.072, 0.090, 0.098)),
                 ellipsoid((0, -0.028, -0.030), (0.058, 0.055, 0.070)),
                 cone((-0.036, -0.022, -0.052), (0, -0.066, -0.088), 0.017, 0.019),
                 cone((0.036, -0.022, -0.052), (0, -0.066, -0.088), 0.017, 0.019),
                 ellipsoid((-0.032, -0.052, -0.018), (0.025, 0.025, 0.024)),
                 ellipsoid((0.032, -0.052, -0.018), (0.025, 0.025, 0.024)), k=0.022)
    brow = union(cone((-0.042, -0.070, 0.022), (-0.008, -0.081, 0.022), 0.008, 0.008),
                 cone((0.042, -0.070, 0.022), (0.008, -0.081, 0.022), 0.008, 0.008), k=0.008)
    face = union(face, brow, k=0.014)
    face = sub(face, union(sphere((-0.028, -0.096, 0.000), 0.016), sphere((0.028, -0.096, 0.000), 0.016)), k=0.012)
    nose = union(cone((0, -0.078, 0.010), (0, -0.096, -0.027), 0.0065, 0.0095), sphere((0, -0.087, -0.032), 0.009), k=0.008)
    face = union(face, nose, k=0.008)
    lips = union(cone((-0.014, -0.076, -0.057), (0, -0.083, -0.057), 0.004, 0.0065),
                 cone((0.014, -0.076, -0.057), (0, -0.083, -0.057), 0.004, 0.0065), k=0.004)
    face = union(face, lips, k=0.008)
    ears = union(ellipsoid((-0.074, 0.012, -0.008), (0.008, 0.018, 0.028)), ellipsoid((0.074, 0.012, -0.008), (0.008, 0.018, 0.028)))
    face = union(face, ears, k=0.004)
    neck = cone(neck_from, F.world((0, 0.004, -0.045)), 0.050, 0.044)

    def f(p):
        return smin(face(F.local(p)), neck(p), 0.018)
    lo, hi = F.box((-0.09, -0.11, -0.11), (0.09, 0.11, 0.12))
    lo, hi = np.minimum(lo, neck_from - 0.07), np.maximum(hi, neck_from + 0.07)
    out = [('head', *mesh(f, lo - 0.008, hi + 0.008, 0.0040, 3600))]

    def front(x, z):
        """The depth of the face surface at (x, z) of the head."""
        y = np.linspace(-0.16, 0.0, 800)
        Q = np.stack([np.full_like(y, x), y, np.full_like(y, z)], 1)
        return y[np.argmax(face(Q) < 0)]

    def line(name, pts, radii, lift):
        P = [(x, front(x, z) - lift, z) for x, z in pts]
        out.append((name, *tube(F.world(P), radii, sides=6, close=False)))
    for side in (-1, 1):
        line('white', [(side * x, z) for x, z in ((0.018, -0.0005), (0.023, 0.0), (0.028, 0.0002), (0.033, 0.0), (0.038, -0.0005))],
             [0.0008, 0.0032, 0.0040, 0.0030, 0.0007], 0.0004)
        c = F.world((side * 0.028, front(side * 0.028, 0.0) - 0.0036, 0.0))
        out.append(('eye', *mesh(sphere(c, 0.0033), c - 0.007, c + 0.007, 0.0016, 40)))
        line('brow', [(side * x, z) for x, z in ((0.016, 0.0045), (0.028, 0.0065), (0.040, 0.0035))], [0.0006, 0.0014, 0.0006], 0.0008)
        line('brow', [(side * x, z) for x, z in ((0.011, 0.016), (0.022, 0.0215), (0.034, 0.022), (0.047, 0.017))],
             [0.0016, 0.0024, 0.0019, 0.0006], 0.0004)
    line('lip', [(x, -0.0575 - 4 * x * x) for x in (-0.019, -0.009, 0.0, 0.009, 0.019)], [0.0006, 0.0022, 0.0026, 0.0022, 0.0006], 0.0004)
    return out


def hair(F, style, seed):
    cap = ellipsoid((0.002, 0.014, 0.028), (0.087, 0.107, 0.106))
    face = union(ellipsoid((-0.004, -0.095, -0.035), (0.068, 0.084, 0.098)),
                 ellipsoid((0.030, -0.100, 0.022), (0.042, 0.062, 0.044)), k=0.02)
    if style == 'bob':
        solid = union(cap, loft([(-0.105, 0, 0.036, 0.082, 0.066), (-0.060, 0, 0.032, 0.098, 0.084),
                                 (0.000, 0, 0.024, 0.096, 0.098), (0.050, 0, 0.016, 0.086, 0.102)], 2.2), k=0.03)
        under = ellipsoid((0, -0.012, -0.135), (0.066, 0.090, 0.076))
    elif style == 'bun':
        solid = union(cap, ellipsoid((0.006, 0.105, -0.012), (0.046, 0.042, 0.042)), k=0.014)
        under = union(ellipsoid((0, -0.004, -0.085), (0.100, 0.088, 0.070)), ellipsoid((0, -0.05, -0.02), (0.10, 0.06, 0.06)), k=0.02)
    else:  # short
        solid = union(cap, ellipsoid((0.010, -0.012, 0.082), (0.064, 0.082, 0.046)), k=0.03)
        under = union(ellipsoid((0, -0.012, -0.072), (0.108, 0.094, 0.072)), ellipsoid((0, -0.056, -0.030), (0.11, 0.066, 0.062)), k=0.02)

    def f(p):
        q = F.local(p)
        d = -smin(-solid(q), face(q), 0.010)
        d = -smin(-d, under(q), 0.010)
        th = np.arctan2(q[:, 0], -(q[:, 1] - 0.012))
        flow = th * 14 + 3.0 * q[:, 2] / 0.1 + 1.5 * np.sin(q[:, 2] * 40)
        # locks of uneven size, so the outline is not a helmet
        return d + 0.0065 * lumps(q, 55, seed) + 0.0035 * lumps(q, 110, seed + 2) + 0.0010 * np.sin(flow)
    lo, hi = F.box((-0.115, -0.12, -0.13), (0.115, 0.17, 0.15))
    return [('hair', *mesh(f, lo, hi, 0.0050, 2600))]


# ---- things carried ----
def bag(F, coat):
    top, low = 0.985, 0.715

    def body(q):
        z, y = q[:, 2], q[:, 1] - 0.025
        t = np.clip((z - low) / (top - low), 0, 1)
        half_w = 0.152 - 0.040 * t ** 1.5
        half_d = 0.020 + 0.044 * np.sin(np.pi * np.clip(0.93 - 0.78 * t, 0, 1)) * (1 - 0.5 * np.clip(np.abs(y) / 0.16, 0, 1) ** 3)
        r = 0.022
        qx = np.abs(q[:, 0] - 0.262 + 0.010 * t) - half_d + r
        qy = np.abs(y) - half_w + r
        d = np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - r
        d = d + 0.0030 * lumps(q, 40) * np.exp(-((z - top) / 0.14) ** 2)
        upper_ = top - 0.035 * np.clip(1 - (y / 0.085) ** 2, 0, 1)
        return np.maximum.reduce([d, low - z, z - upper_])
    lo, hi = F.box((0.18, -0.16, 0.70), (0.36, 0.21, 1.0))
    out = [('bag', *mesh(lambda p: body(F.local(p)), lo, hi, 0.0072, 1200))]

    def lie(x, y):
        """The height of the coat's shoulder under (x, y): the strap rests on it."""
        z = np.linspace(1.56, 1.30, 520)
        Q = np.stack([np.full_like(z, x), np.full_like(z, y), z], 1)
        return z[np.argmax(coat(F.world(Q)) < 0)] + 0.004
    over = [(x, y, lie(x, y)) for x, y in ((0.172, -0.035), (0.150, 0.004), (0.146, 0.035), (0.170, 0.066))]
    loop = ([(0.258, -0.064, 0.955), (0.262, -0.062, 1.10), (0.232, -0.058, 1.27), (0.200, -0.052, 1.38)] + over
            + [(0.202, 0.096, 1.37), (0.236, 0.108, 1.24), (0.260, 0.112, 1.08), (0.258, 0.112, 0.955)])
    out.append(('strap', *tube(F.world(spline(loop, 56)), 0.015, 0.0045, sides=8, side=F.R @ v(0, 1, 0.05))))
    return out


def box_part(name, centre, R, half):
    c = np.array([[x, y, z] for x in (-1, 1) for y in (-1, 1) for z in (-1, 1)], float) * half
    T = [(0,1,3),(0,3,2),(4,6,7),(4,7,5),(0,4,5),(0,5,1),(2,3,7),(2,7,6),(0,2,6),(0,6,4),(1,5,7),(1,7,3)]
    return (name, centre + c @ np.array(R).T, np.array(T))


def book(centre, pitch):
    """Held open, the pages towards the reader."""
    out = []
    for side in (-1, 1):
        R = rot((1, 0, 0), np.radians(pitch)) @ rot((0, 1, 0), np.radians(-14 * side))
        c = centre + R @ v(0.074 * side, 0, 0)
        out.append(box_part('cover', c, R, v(0.076, 0.110, 0.004)))
        out.append(box_part('page', c + R @ v(-0.003 * side, 0, 0.009), R, v(0.069, 0.102, 0.005)))
    return out


# ---- the poses ----
def standing():
    """Weight on the left leg, the right foot forward and turned out; hips and shoulders tilt against each other."""
    J = dict(hipL=v(0.112, 0.008, 0.940), hipR=v(-0.068, 0.000, 0.905),
             kneeL=v(0.092, -0.004, 0.505), kneeR=v(-0.104, -0.092, 0.495),
             ankL=v(0.062, 0.012, 0.085), ankR=v(-0.178, -0.110, 0.088),
             shL=v(0.180, 0.022, 1.385), shR=v(-0.196, 0.016, 1.418),
             elL=v(0.262, 0.045, 1.125), elR=v(-0.272, 0.058, 1.170),
             wrL=v(0.268, -0.020, 0.880), wrR=v(-0.215, -0.085, 0.985))
    return dict(J=J, torso=Frame(PIVOT, (0.022, 0.004, 0.920), yaw=-4, tilt=3.5),
                head=Frame((0, 0, 0), (-0.004, -0.008, 1.622), yaw=-28, lean=4, tilt=-5),
                feet=((6, 0), (-30, 0)), grip=(0.05, 0.35))


def walking():
    """Mid stride: left heel lands ahead, right foot pushes off behind, arms swing against the legs."""
    J = dict(hipL=v(0.085, -0.012, 0.925), hipR=v(-0.090, 0.030, 0.915),
             kneeL=v(0.078, -0.200, 0.530), kneeR=v(-0.084, 0.125, 0.505),
             ankL=v(0.070, -0.370, 0.135), ankR=v(-0.078, 0.395, 0.185),
             shL=v(0.182, 0.010, 1.390), shR=v(-0.188, -0.040, 1.390),
             elL=v(0.238, 0.120, 1.135), elR=v(-0.244, -0.110, 1.135),
             wrL=v(0.228, 0.180, 0.895), wrR=v(-0.205, -0.290, 0.985))
    return dict(J=J, torso=Frame(PIVOT, (0.0, 0.008, 0.920), yaw=8, lean=5),
                head=Frame((0, 0, 0), (-0.004, -0.070, 1.612), yaw=-8, lean=3),
                feet=((3, -16), (-4, 42)), grip=(0.25, 0.25))


def gesture():
    """Talking: weight on the right leg, one forearm raised, head towards the other person."""
    J = dict(hipL=v(0.082, 0.006, 0.912), hipR=v(-0.100, 0.008, 0.938),
             kneeL=v(0.118, -0.058, 0.500), kneeR=v(-0.096, 0.002, 0.505),
             ankL=v(0.172, -0.062, 0.088), ankR=v(-0.084, 0.022, 0.085),
             shL=v(0.194, 0.018, 1.412), shR=v(-0.180, 0.020, 1.382),
             elL=v(0.268, 0.020, 1.150), elR=v(-0.262, 0.030, 1.115),
             wrL=v(0.175, -0.220, 1.140), wrR=v(-0.236, 0.000, 0.872))
    return dict(J=J, torso=Frame(PIVOT, (-0.016, 0.006, 0.920), yaw=6, tilt=-3),
                head=Frame((0, 0, 0), (-0.008, -0.010, 1.622), yaw=20, lean=2, tilt=6),
                feet=((28, 0), (-6, 0)), grip=(-0.05, 0.2), aim=(v(-0.25, -0.9, 0.2), None))


def sitting():
    """On a seat 0.46 m high, a book in both hands, head bowed over it."""
    J = dict(hipL=v(0.095, 0.010, 0.545), hipR=v(-0.095, 0.010, 0.545),
             kneeL=v(0.120, -0.400, 0.555), kneeR=v(-0.100, -0.385, 0.550),
             ankL=v(0.130, -0.470, 0.100), ankR=v(-0.075, -0.385, 0.110),
             shL=v(0.185, -0.020, 1.005), shR=v(-0.185, -0.020, 1.005),
             elL=v(0.235, -0.030, 0.745), elR=v(-0.235, -0.030, 0.745),
             wrL=v(0.135, -0.235, 0.775), wrR=v(-0.135, -0.235, 0.775))
    return dict(J=J, torso=Frame(PIVOT, (0.0, 0.016, 0.545), lean=6),
                head=Frame((0, 0, 0), (0.0, -0.095, 1.205), yaw=6, lean=24),
                feet=((10, 0), (-8, 16)), grip=(0.5, 0.5), aim=(v(-0.3, -0.9, 0.25), v(0.3, -0.9, 0.25)))


def holding(side):
    """Walking, one hand reaching down and out for the other person's hand."""
    p = walking()
    J = p['J']
    if side > 0:
        J.update(elL=v(0.262, 0.030, 1.125), wrL=v(0.335, -0.010, 0.862))
        p['grip'] = (0.6, 0.25)
    else:
        J.update(elR=v(-0.335, 0.000, 1.150), wrR=v(-0.395, -0.020, 1.270))
        p['grip'] = (0.25, 0.6)
    return p


def figure(pose, outfit, carried=()):
    J, F = pose['J'], pose['torso']
    parts, coat = upper(outfit, J, F)
    parts += lower(outfit, J, F)
    for (yaw, pitch), s in zip(pose['feet'], 'LR'):
        parts += shoe(J['ank' + s], yaw, pitch)
    H = pose['head']
    parts += head(H, F.world((-0.006, 0.020, 1.445)))
    parts += hair(H, outfit.get('hair', 'short'), outfit.get('seed', 1.0))
    aims = pose.get('aim', (None, None))
    for s, side, grip, aim in zip('LR', (1, -1), pose['grip'], aims):
        parts += hand(J['wr' + s], J['el' + s], side, grip, aim)
    if 'bag' in carried:
        parts += bag(F, coat)
    if 'book' in carried:
        parts += book((J['wrL'] + J['wrR']) / 2 + v(0, -0.050, 0.075), 52)
    return parts


CAMEL = dict(hem=0.62, hair='bob', seed=1.0)
SLATE = dict(hem=0.84, hair='short', seed=4.0, vee=1.17, wide=1.06, leg=1.05, buttons=(1.10, 1.01))
SAGE = dict(hem=0.84, hair='bun', seed=2.0, wide=0.96)
RUST = dict(hem=0.80, hair='short', seed=7.0, vee=1.30, leg=1.08)

BASE = dict(skin='c59a80', sole='2a2522', shoe='3b302b', shirt='e4ded3', button='332c28', page='e9e4d8', cover='56606b', eye='35261f', white='d9d2c8', lip='a86a5c')


def palette(coat, trim, trousers, hair, bag='5e4133'):
    return dict(BASE, brow=hair, coat=coat, trim=trim, trousers=trousers, hair=hair, bag=bag, strap=bag)


# name -> (pose, outfit, carried, palette, size)
CAST = {
    'walker': (walking, CAMEL, ('bag',), palette('a8845f', '9c7a57', '3a3f49', '45342a'), 1.0),
    'talker_a': (standing, SAGE, ('bag',), palette('7d8578', '737b6f', '4a443d', '2e2622', '8a6a48'), 1.0),
    'talker_b': (gesture, SLATE, (), palette('46515f', '404a57', '8a8272', '6a5440'), 1.04),
    'reader': (sitting, RUST, ('book',), palette('9a5a40', '8d5139', '41454c', '2b221d'), 1.0),
    'parent': (lambda: holding(1), SLATE, (), palette('59606a', '50565f', '33363c', '3a2c22'), 1.02),
    'child': (lambda: holding(-1), dict(RUST, seed=9.0, hair='bob', hem=0.76), (),
              palette('b98a3e', 'a97c35', '3f4b5c', '7a5a38'), 0.66),
}


def person(who):
    pose, outfit, carried, pal, size = CAST[who]
    parts = figure(pose(), outfit, carried)
    low = min(V[:, 2].min() for name, V, T in parts if name == 'sole')
    out = []
    for name, V, T in parts:
        if low > 0.015:  # a stride lifts both ankles: set the lower sole on the ground
            V = V - v(0, 0, low)
        if size < 0.8 and name in ('head', 'hair', 'eye', 'white', 'brow', 'lip'):  # a child's head is larger against its body
            V = v(0, -0.05, 1.46) + (V - v(0, -0.05, 1.46)) * 1.22
        out.append(('skin' if name == 'head' else name, V * size, T))
    return out, pal
