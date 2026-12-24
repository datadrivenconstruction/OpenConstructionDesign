# Clothed adult built from joints and measured cross-sections. The figure faces -y, z is up.
import numpy as np
from sdf import (v, unit, sphere, ellipsoid, cone, loft, prism_xz, union, sub, inter, smin, mesh, tube, spline, snap)

# Standing with the weight on the left leg (+x): hips and shoulders tilt against each other.
J = dict(
    hipL=v(0.088, 0.008, 0.935), hipR=v(-0.092, 0.004, 0.910),
    kneeL=v(0.078, -0.004, 0.500), kneeR=v(-0.108, -0.052, 0.498),
    ankL=v(0.066, 0.008, 0.085), ankR=v(-0.146, -0.040, 0.088),
    shL=v(0.160, 0.022, 1.378), shR=v(-0.170, 0.018, 1.392),
    elL=v(0.222, 0.032, 1.118), elR=v(-0.236, 0.052, 1.136),
    wrL=v(0.232, -0.016, 0.868), wrR=v(-0.243, 0.000, 0.885),
    neck=v(-0.008, 0.016, 1.465), head=v(-0.010, -0.002, 1.622))
YAW = np.radians(14)  # head turned a little


def grid_box(pts, pad):
    P = np.array(pts)
    return P.min(0) - pad, P.max(0) + pad


def along(a, b):
    d = b - a
    L = np.linalg.norm(d)
    d = d / L
    s = unit(np.cross(d, v(0, -1, 0)))
    t = np.cross(d, s)
    def coords(p):
        q = p - a
        return q @ d / L, np.arctan2(q @ t, q @ s), L
    return coords


def creases(a, b, centre, spread, amp, wave, twist=1.2):
    """Cloth folds gathered round a point of a limb a-b (centre and spread are fractions)."""
    c = along(a, b)
    def f(p):
        s, th, L = c(p)
        w = np.exp(-((s - centre) / spread) ** 2)
        return amp * w * np.sin(2 * np.pi * s * L / wave + twist * np.sin(th * 2) + th)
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


# ---- coat ----
TORSO = [(0.60, 0.000, -0.010, 0.197, 0.128), (0.74, 0.000, -0.004, 0.188, 0.134),
         (0.90, 0.000, 0.002, 0.178, 0.130), (1.00, 0.002, 0.008, 0.160, 0.112),
         (1.09, 0.003, 0.008, 0.149, 0.105), (1.22, 0.000, 0.004, 0.156, 0.114),
         (1.30, -0.003, 0.006, 0.168, 0.118), (1.37, -0.005, 0.014, 0.178, 0.105),
         (1.415, -0.007, 0.018, 0.160, 0.086), (1.45, -0.008, 0.018, 0.115, 0.072),
         (1.49, -0.008, 0.018, 0.070, 0.062)]


def coat_solid():
    torso = loft(TORSO, 2.35)
    def sleeve(sh, el, wr):
        cuff = wr + 0.06 * unit(el - wr)
        f = union(cone(sh, el, 0.050, 0.043), cone(el, wr + 0.03 * unit(el - wr), 0.043, 0.036), k=0.018)
        cut = unit(wr - el)
        return displaced(inter(f, lambda p: (p - (wr + 0.012 * unit(el - wr))) @ cut),
                         creases(sh, el, 0.95, 0.20, 0.0035, 0.050),
                         creases(el, wr, 0.05, 0.22, 0.0030, 0.046),
                         creases(sh, el, 0.08, 0.16, 0.0018, 0.070))
    arms = [sleeve(J['shL'], J['elL'], J['wrL']), sleeve(J['shR'], J['elR'], J['wrR'])]
    yokes = [cone(J['neck'] + v(0, 0, -0.04), J[s], 0.048, 0.047) for s in ('shL', 'shR')]
    def f(p):
        d = smin(torso(p), np.minimum(yokes[0](p), yokes[1](p)), 0.035)
        # sleeves melt into the body at the shoulder only, so the armpit stays a real seam
        k = 0.002 + 0.024 * np.clip((p[:, 2] - 1.31) / 0.07, 0, 1)
        for a in arms:
            d = smin(d, a(p), k)
        # soft vertical drape below the waist, a pull towards the buttons above it
        th = np.arctan2(p[:, 1], p[:, 0])
        low = np.clip((1.00 - p[:, 2]) / 0.30, 0, 1)
        d = d + 0.0030 * low * np.sin(th * 11 + 2.0 * np.sin(th * 3)) * (np.abs(p[:, 0]) < 0.215)
        return d
    return f


def neckline(p):
    """The V the coat leaves open at the front."""
    return np.maximum(prism_xz([(-0.012, 1.215), (0.052, 1.44), (0.05, 1.56), (-0.066, 1.56), (-0.07, 1.44)])(p),
                      p[:, 1] - 0.015)


def patch(base, poly, thick, ymax=0.0):
    """A cut piece of cloth lying on a body, front side only."""
    pr = prism_xz(poly)
    return lambda p: np.maximum.reduce([base(p) - thick, -(base(p) + 0.004), pr(p), p[:, 1] - ymax])


def buttons_on(base, xz, r, rgb_parts):
    out = []
    for x, z in xz:
        y = np.linspace(-0.30, 0.05, 1400)
        P = np.stack([np.full_like(y, x), y, np.full_like(y, z)], 1)
        hit = np.argmax(base(P) < 0)
        c = v(x, y[hit] - 0.0025, z)
        f = ellipsoid(c, (r, 0.0050, r))
        V, F = mesh(f, c - 0.02, c + 0.02, 0.0028, 90)
        out.append((V, F))
    return out


def coat():
    solid = coat_solid()
    body = sub(solid, neckline)
    V, F = mesh(body, (-0.34, -0.19, 0.583), (0.33, 0.17, 1.52), 0.0068, 17000)
    parts = [('coat', snap(V, 0.60, 0.0068), F)]
    for el, wr in ((J['elL'], J['wrL']), (J['elR'], J['wrR'])):
        d = unit(el - wr)
        parts.append(('trim', *tube([wr + d * t for t in (0.010, 0.014, 0.052, 0.056)], [0.034, 0.0412, 0.0425, 0.037], sides=24, close=False)))
    trim = union(
        # lapels
        patch(solid, [(-0.010, 1.205), (0.052, 1.352), (0.092, 1.362), (0.064, 1.392), (0.082, 1.452), (0.048, 1.472), (0.040, 1.435)], 0.0085),
        patch(solid, [(-0.014, 1.205), (-0.068, 1.352), (-0.108, 1.364), (-0.080, 1.394), (-0.098, 1.454), (-0.064, 1.474), (-0.058, 1.435)], 0.0085),
        # front edge of the closing side
        patch(solid, [(-0.022, 0.595), (0.006, 0.595), (0.008, 1.212), (-0.022, 1.212)], 0.0048),
        # pocket flaps
        patch(solid, [(0.060, 0.905), (0.148, 0.928), (0.146, 0.962), (0.058, 0.940)], 0.0080),
        patch(solid, [(-0.070, 0.952), (-0.160, 0.980), (-0.156, 1.014), (-0.068, 0.986)], 0.0080),
    )
    parts.append(('trim', *mesh(trim, (-0.22, -0.19, 0.59), (0.19, 0.0, 1.50), 0.0042, 3600)))
    collar = inter(cone((-0.008, 0.024, 1.440), (-0.008, 0.016, 1.525), 0.080, 0.062),
                   lambda p: -cone((-0.008, 0.022, 1.39), (-0.008, 0.014, 1.58), 0.061, 0.052)(p),
                   lambda p: -(p[:, 1] + 0.030 - 0.3 * np.abs(p[:, 0] + 0.008)),
                   lambda p: p[:, 2] - 1.522 + 0.28 * np.maximum(-p[:, 1], 0))
    parts.append(('trim', *mesh(collar, (-0.10, -0.07, 1.41), (0.09, 0.11, 1.55), 0.0042, 900)))
    for V, F in buttons_on(solid, [(-0.008, 1.172), (-0.008, 1.075), (-0.008, 0.978)], 0.0130, None):
        parts.append(('button', V, F))
    # shirt and its round neck under the V
    shirt = inter(lambda p: solid(p) + 0.011, lambda p: neckline(p) - 0.02)
    parts.append(('shirt', *mesh(shirt, (-0.10, -0.15, 1.19), (0.09, 0.05, 1.50), 0.005, 1300)))
    band = inter(cone((-0.008, 0.016, 1.44), (-0.009, 0.010, 1.515), 0.057, 0.050),
                 lambda p: p[:, 2] - 1.510)
    parts.append(('shirt', *mesh(band, (-0.08, -0.06, 1.38), (0.07, 0.09, 1.53), 0.0042, 800)))
    return parts


# ---- trousers and shoes ----
def trousers():
    hips = loft([(0.80, -0.002, 0.008, 0.120, 0.080), (0.90, -0.002, 0.008, 0.148, 0.095),
                 (1.00, 0.000, 0.008, 0.130, 0.090)], 2.2)
    legs = []
    for s in 'LR':
        h, k, a = J['hip' + s], J['knee' + s], J['ank' + s]
        hem = a + v(0, 0, -0.012)
        calf = k + (a - k) * 0.55
        f = union(cone(h + v(0, 0, -0.01), k, 0.080, 0.062), cone(k, calf, 0.062, 0.059), cone(calf, hem, 0.059, 0.057), k=0.015)
        ridge = (lambda a_, b_: lambda p: front_crease(p, a_, b_))(h, k)
        ridge2 = (lambda a_, b_: lambda p: front_crease(p, a_, b_))(k, hem)
        legs.append(displaced(f, ridge, ridge2,
                              creases(k, hem, 0.93, 0.13, 0.0050, 0.052, 0.8),
                              creases(h, k, 1.0, 0.13, 0.0024, 0.046),
                              creases(h, k, 0.10, 0.18, 0.0022, 0.060, 2.0)))
    def f(p):
        d = smin(legs[0](p), legs[1](p), 0.006)
        d = smin(d, hips(p), 0.03)
        return np.maximum.reduce([d, 0.078 - p[:, 2], p[:, 2] - 0.98])
    lo, hi = grid_box([J['ankL'], J['ankR'], J['hipL'], J['hipR']], 0.14)
    lo[2], hi[2] = 0.06, 1.0
    V, F = mesh(f, lo, hi, 0.0075, 8000)
    return [('trousers', snap(V, 0.078, 0.0075), F)]


def front_crease(p, a, b):
    d = b - a
    t = np.clip((p - a) @ d / (d @ d), 0, 1)
    q = p - a - t[:, None] * d
    lat = q[:, 0] + 0.12 * q[:, 1]
    return -0.0032 * np.exp(-(lat / 0.008) ** 2) * (q[:, 1] < 0)


def foot_frame(ank, yaw):
    c, s = np.cos(yaw), np.sin(yaw)
    R = np.array([[c, s, 0], [-s, c, 0], [0, 0, 1]])  # local x side, y back
    o = v(ank[0], ank[1], 0)
    return lambda p: (p - o) @ R.T, lambda q: o + np.array(q) @ R


def shoes():
    out = []
    for s, yaw in (('L', np.radians(7)), ('R', np.radians(-24))):
        loc, world = foot_frame(J['ank' + s], yaw)
        outline = loft([(0.0, 0, -0.053, 0.047, 0.128), (0.03, 0, -0.053, 0.047, 0.128)], 2.4)
        def sole(p, loc=loc, outline=outline):
            return outline(loc(p)) - 0.0015
        upper = union(
            ellipsoid((0, 0.028, 0.058), (0.043, 0.050, 0.052)),
            cone((0, 0.010, 0.066), (0, -0.075, 0.042), 0.040, 0.033),
            ellipsoid((0, -0.112, 0.036), (0.043, 0.064, 0.030)), k=0.022)
        def top(p, loc=loc, upper=upper):
            q = loc(p)
            d = np.maximum(upper(q), 0.026 - q[:, 2])
            opening = cone((0, 0.012, 0.07), (0, 0.0, 0.18), 0.033, 0.033)(q)
            d = np.maximum(d, -opening)
            welt = np.exp(-((q[:, 1] + 0.095) / 0.004) ** 2) * (q[:, 2] > 0.045)
            return d + 0.0016 * welt
        pts = [world((0.06, 0.09, 0)), world((-0.06, 0.09, 0)), world((0.06, -0.19, 0)), world((-0.06, -0.19, 0))]
        lo, hi = grid_box(pts, 0.012)
        lo[2], hi[2] = -0.006, 0.13
        out.append(('shoe', *mesh(top, lo, hi, 0.0045, 1500)))
        out.append(('sole', *mesh(sole, lo, (hi[0], hi[1], 0.045), 0.0045, 500)))
    return out


# ---- hands ----
def hand(wrist, elbow, side):
    d = unit(wrist - elbow) * 0.6 + v(0, 0, -0.4)
    d = unit(d)
    front = v(0, -1, 0)
    front = unit(front - d * (front @ d))      # thumb side
    inward = unit(np.cross(d, front)) * side   # towards the thigh
    def at(a, b, c):
        return wrist + d * a + front * b + inward * c
    shapes = [cone(at(-0.02, 0, 0), at(0.035, 0.004, 0.002), 0.024, 0.024),
              ellipsoid(at(0.047, 0.004, 0.003), (0.040, 0.034, 0.016), np.stack([d, front, inward], 1))]
    f = union(*shapes, k=0.012)
    fingers = []
    for i, (b, ln) in enumerate(zip((0.028, 0.009, -0.010, -0.028), (0.070, 0.078, 0.073, 0.058))):
        curl = 0.20 + 0.10 * i
        p0 = at(0.078, b, 0.004)
        p1 = p0 + (d * np.cos(curl) + inward * np.sin(curl)) * ln * 0.55
        p2 = p1 + (d * np.cos(curl * 2.6) + inward * np.sin(curl * 2.6)) * ln * 0.45
        fingers.append(union(cone(p0, p1, 0.0098, 0.0086), cone(p1, p2, 0.0086, 0.0072), k=0.003))
    t0, t1, t2 = at(0.022, 0.022, 0.006), at(0.060, 0.044, 0.014), at(0.088, 0.043, 0.022)
    fingers.append(union(cone(t0, t1, 0.015, 0.0105), cone(t1, t2, 0.0105, 0.0080), k=0.004))
    g = union(f, *fingers, k=0.006)
    lo, hi = grid_box([at(-0.02, 0, 0), at(0.17, 0, 0), at(0.09, 0.06, 0.05), at(0.05, -0.05, -0.02)], 0.03)
    return ('skin', *mesh(g, lo, hi, 0.0032, 1700))


# ---- head and hair ----
def head_frame():
    c, s = np.cos(YAW), np.sin(YAW)
    R = np.array([[c, -s, 0], [s, c, 0], [0, 0, 1]])
    o = J['head']
    return lambda p: (p - o) @ R, lambda q: o + np.array(q) @ R.T


def head():
    loc, world = head_frame()
    skull = ellipsoid((0, 0.010, 0.018), (0.072, 0.090, 0.098))
    face = union(skull,
                 ellipsoid((0, -0.028, -0.030), (0.058, 0.055, 0.070)),
                 cone((-0.036, -0.022, -0.052), (0, -0.068, -0.092), 0.016, 0.017),
                 cone((0.036, -0.022, -0.052), (0, -0.068, -0.092), 0.016, 0.017),
                 ellipsoid((-0.032, -0.052, -0.018), (0.024, 0.024, 0.022)),
                 ellipsoid((0.032, -0.052, -0.018), (0.024, 0.024, 0.022)), k=0.020)
    brow = union(cone((-0.044, -0.070, 0.020), (-0.010, -0.082, 0.022), 0.008, 0.008),
                 cone((0.044, -0.070, 0.020), (0.010, -0.082, 0.022), 0.008, 0.008), k=0.006)
    face = union(face, brow, k=0.012)
    face = sub(face, union(sphere((-0.029, -0.094, 0.000), 0.0165), sphere((0.029, -0.094, 0.000), 0.0165)), k=0.010)
    lids = union(ellipsoid((-0.029, -0.073, 0.000), (0.0125, 0.0095, 0.0075)),
                 ellipsoid((0.029, -0.073, 0.000), (0.0125, 0.0095, 0.0075)))
    face = union(face, lids, k=0.004)
    nose = union(cone((0, -0.078, 0.008), (0, -0.098, -0.028), 0.0065, 0.0095),
                 sphere((-0.0085, -0.086, -0.032), 0.0068), sphere((0.0085, -0.086, -0.032), 0.0068), k=0.007)
    face = union(face, nose, k=0.008)
    lips = union(cone((-0.017, -0.074, -0.054), (0, -0.083, -0.053), 0.0030, 0.0052),
                 cone((0.017, -0.074, -0.054), (0, -0.083, -0.053), 0.0030, 0.0052),
                 cone((-0.014, -0.073, -0.064), (0, -0.080, -0.0645), 0.0035, 0.0058),
                 cone((0.014, -0.073, -0.064), (0, -0.080, -0.0645), 0.0035, 0.0058), k=0.0022)
    face = union(face, lips, k=0.005)
    neck = cone((0.0, 0.020, -0.175), (0, 0.006, -0.050), 0.047, 0.043)
    face = union(face, neck, k=0.018)
    lo, hi = grid_box([world((x, y, z)) for x in (-0.09, 0.09) for y in (-0.11, 0.11) for z in (-0.19, 0.12)], 0.005)
    return [('skin', *mesh(lambda p: face(loc(p)), lo, hi, 0.0033, 6500))]


def hair():
    loc, world = head_frame()
    cap = ellipsoid((0, 0.014, 0.026), (0.089, 0.108, 0.108))
    fall = loft([(-0.108, 0, 0.040, 0.082, 0.064), (-0.060, 0, 0.034, 0.096, 0.082),
                 (0.000, 0, 0.024, 0.093, 0.096), (0.050, 0, 0.016, 0.088, 0.104)], 2.2)
    solid = union(cap, fall, k=0.03)
    # the face: a soft window under a side-parted fringe
    window = union(ellipsoid((-0.004, -0.095, -0.035), (0.068, 0.082, 0.098)),
                   ellipsoid((0.030, -0.100, 0.020), (0.040, 0.060, 0.042)), k=0.02)
    under = ellipsoid((0, -0.010, -0.135), (0.068, 0.090, 0.078))
    def f(q):
        d = -smin(-solid(q), window(q), 0.012)
        d = -smin(-d, under(q), 0.012)
        th = np.arctan2(q[:, 0], -(q[:, 1] - 0.012))
        flow = th * 26 + 5.0 * q[:, 2] / 0.1 + 1.5 * np.sin(q[:, 2] * 40)
        part = np.exp(-((q[:, 0] - 0.030) / 0.004) ** 2) * (q[:, 2] > 0.085)
        return d + 0.0010 * np.sin(flow * 0.55) + 0.0005 * np.sin(flow * 1.3 + 1.0) + 0.004 * part
    lo, hi = grid_box([world((x, y, z)) for x in (-0.11, 0.11) for y in (-0.12, 0.14) for z in (-0.13, 0.15)], 0.005)
    return [('hair', *mesh(lambda p: f(loc(p)), lo, hi, 0.0038, 6500))]


# ---- bag on the left shoulder ----
def bag():
    top, low = 0.985, 0.700
    def body(p):
        z = p[:, 2]
        t = np.clip((z - low) / (top - low), 0, 1)
        y = p[:, 1] - 0.025
        half_w = 0.158 - 0.040 * t ** 1.5
        half_d = 0.020 + 0.045 * np.sin(np.pi * np.clip(0.93 - 0.78 * t, 0, 1)) * (1 - 0.5 * np.clip(np.abs(y) / 0.16, 0, 1) ** 3)
        cx = 0.268 - 0.010 * t
        r = 0.018
        qx = np.abs(p[:, 0] - cx) - half_d + r
        qy = np.abs(y) - half_w + r
        d = np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - r
        d = d + 0.0026 * np.sin(y * 80 + z * 40 + 2 * np.sin(z * 25)) * np.exp(-((z - top) / 0.11) ** 2)
        upper = top - 0.035 * np.clip(1 - (y / 0.085) ** 2, 0, 1)
        return np.maximum.reduce([d, low - z, z - upper])
    V, F = mesh(body, (0.18, -0.16, 0.692), (0.36, 0.21, 1.0), 0.006, 2600)
    out = [('bag', V, F)]
    loop = spline([(0.262, -0.066, 0.952), (0.268, -0.052, 1.14), (0.232, -0.030, 1.33), (0.190, -0.006, 1.425),
                   (0.158, 0.018, 1.447), (0.180, 0.048, 1.420), (0.232, 0.076, 1.30), (0.266, 0.100, 1.12), (0.262, 0.112, 0.952)], 60)
    out.append(('strap', *tube(loop, 0.0125, 0.0032, sides=8, side=(0, 1, 0.05))))
    for y in (-0.066, 0.112):
        out.append(('strap', *tube([(0.263, y, 0.925), (0.263, y, 0.985)], 0.016, 0.007, sides=10, side=(0, 1, 0))))
    return out


def person():
    parts = coat() + trousers() + shoes() + head() + hair() + bag()
    parts.append(hand(J['wrL'], J['elL'], 1))
    parts.append(hand(J['wrR'], J['elR'], -1))
    return parts


COLOUR = dict(coat='a8845f', trim='a07c58', button='3f342c', shirt='e4ded3', trousers='3a3f49', shoe='3b302b',
              sole='26221f', skin='c59a80', hair='45342a', bag='5e4133', strap='4a3328')
MODEL = {k: 'd4cec3' for k in COLOUR}
MODEL.update(button='bfb8ac', sole='bdb6aa', hair='c4beb3', bag='c9c2b6', strap='bab3a7')
