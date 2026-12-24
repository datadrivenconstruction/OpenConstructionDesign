# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Multi-stem trees grown by one rule: every branch carries smaller ones at the golden angle,
# radii follow the pipe model, and leaves sit on the last two orders.
import numpy as np
from sdf import v, unit, tube, spline

GOLDEN = 2.39996
UP = v(0, 0, 1)


def perpendicular(d, angle):
    a = unit(np.cross(d, v(0.13, 0.99, 0.05)))
    b = np.cross(d, a)
    return a * np.cos(angle) + b * np.sin(angle)


class Tree:
    def __init__(self, seed, height=6.5, width=4.8, stems=3, leaves=13000, droop=0.55):
        self.rng = np.random.default_rng(seed)
        self.h, self.w, self.droop = height, width, droop
        self.wood, self.marks, self.sites = [], [], []
        base = self.rng.uniform(0, 6.3)
        for i in range(stems):
            a = base + i * 2 * np.pi / stems + self.rng.uniform(-0.3, 0.3)
            lean = self.rng.uniform(0.10, 0.20) if stems > 1 else 0.02
            start = v(np.cos(a) * 0.07, np.sin(a) * 0.07, 0.0) * (stems > 1)
            d = unit(v(np.cos(a) * lean, np.sin(a) * lean, 1))
            r = height * (0.0125 if stems > 1 else 0.022) * self.rng.uniform(0.85, 1.15)
            self.stem(start, d, height * self.rng.uniform(0.82, 1.0), r)
        self.n_leaves = leaves

    def path(self, start, d, length, n, up, wander):
        pts = [start]
        for k in range(n):
            d = unit(d + UP * up / n + self.rng.normal(0, wander, 3))
            pts.append(pts[-1] + d * length / n)
        return np.array(pts)

    def limit(self, p):
        """How much room is left to the crown's envelope at p (1 inside, 0 outside)."""
        c = v(0, 0, self.h * 0.64)
        q = (p - c) / v(self.w / 2, self.w / 2, self.h * 0.40)
        return np.clip(1.25 - np.linalg.norm(q), 0.0, 1.0)

    def stem(self, start, d, length, r):
        pts = spline(self.path(start, d, length, 7, 0.55, 0.045), 26)
        s = np.linspace(0, 1, len(pts))
        rad = r * (1 - 0.90 * s) + 0.004
        rad[:3] *= (1.35, 1.14, 1.03)  # root flare
        self.wood.append(tube(pts, rad, sides=10))
        for k in range(int(length * 7)):
            i = self.rng.integers(1, len(pts) * 2 // 3)
            a0 = self.rng.uniform(0, 6.3)
            u = unit(pts[i + 1] - pts[i])
            ring = [pts[i] + perpendicular(u, a0 + t) * (rad[i] * 1.004) + u * self.rng.normal(0, 0.002)
                    for t in np.linspace(0, self.rng.uniform(0.7, 2.6), 7)]
            wide = self.rng.uniform(0.004, 0.011)
            self.marks.append(tube(ring, [0.0005, wide * 0.6, wide, wide, wide * 0.7, wide * 0.4, 0.0005],
                                   [0.0015] * 7, sides=4, side=u))
        count = 17
        for k in range(count):
            t = 0.28 + 0.70 * (k + self.rng.uniform(0, 0.7)) / count
            i = int(t * (len(pts) - 1))
            u = unit(pts[i + 1 if i + 1 < len(pts) else i] - pts[i - 1])
            out = perpendicular(u, k * GOLDEN + self.rng.uniform(-0.4, 0.4))
            angle = np.radians(self.rng.uniform(38, 62))
            bd = unit(u * np.cos(angle) + out * np.sin(angle))
            ln = self.w * 0.48 * (1.05 - 0.55 * t) * self.rng.uniform(0.8, 1.2) * (0.35 + 0.65 * self.limit(pts[i]))
            self.branch(pts[i], bd, ln, min(rad[i] * 0.62, 0.035), 1)
        self.sites.append((pts[-4], pts[-1]))

    def branch(self, start, d, length, r, order):
        n = (6, 3, 2)[order - 1]
        up = 0.55 if order == 1 else -self.droop
        pts = self.path(start, d, length, n, up, 0.10)
        rad = np.linspace(r, max(r * 0.18, 0.0022), len(pts))
        self.wood.append(tube(pts, rad, sides=5 if order == 1 else 3, close=False))
        if order == 3:
            self.sites.append((pts[1], pts[-1]))
            return
        count = 8 if order == 1 else 3
        for k in range(count):
            t = 0.16 + 0.80 * (k + self.rng.uniform(0, 0.8)) / count
            x = t * n
            i = min(int(x), n - 1)
            p = pts[i] + (pts[i + 1] - pts[i]) * (x - i)
            u = unit(pts[i + 1] - pts[i])
            out = perpendicular(u, k * GOLDEN + self.rng.uniform(-0.5, 0.5))
            angle = np.radians(self.rng.uniform(35, 70))
            bd = unit(u * np.cos(angle) + out * np.sin(angle))
            ln = length * (0.46 if order == 1 else 0.55) * self.rng.uniform(0.7, 1.2) * (1 - 0.35 * t)
            self.branch(p, bd, ln, rad[i] * 0.55, order + 1)
        self.sites.append((pts[-2], pts[-1]))

    def leaf_quads(self, length, width, cards):
        """Leaves (pointed diamonds) or renderer leaf cards along the twigs: quads a b c d."""
        rng = self.rng
        sites = self.sites
        weight = np.array([np.linalg.norm(b - a) for a, b in sites])
        pick = rng.choice(len(sites), self.n_leaves, p=weight / weight.sum())
        V = np.empty((self.n_leaves, 4, 3))
        for k, s in enumerate(pick):
            a, b = sites[s]
            p = a + (b - a) * rng.uniform(0, 1.1) + rng.normal(0, 0.035, 3)
            d = unit(rng.normal(0, 1, 3) + v(0, 0, -1.3))          # leaves hang
            side = unit(np.cross(d, rng.normal(0, 1, 3)))
            ln, wd = length * rng.uniform(0.75, 1.25), width * rng.uniform(0.75, 1.25)
            if cards:
                V[k] = [p - side * wd / 2, p + side * wd / 2, p + side * wd / 2 + d * ln, p - side * wd / 2 + d * ln]
            else:
                V[k] = [p, p + d * ln * 0.42 + side * wd / 2, p + d * ln, p + d * ln * 0.42 - side * wd / 2]
        q = np.arange(self.n_leaves)[:, None] * 4
        F = np.stack([q + np.array([0, 1, 2]), q + np.array([0, 2, 3])], 1).reshape(-1, 3)
        return V.reshape(-1, 3), F

    def parts(self, cards=True):
        out = [('bark', *m) for m in self.wood] + [('marks', *m) for m in self.marks]
        if cards:
            self.n_leaves //= 4  # one card carries a cluster
            V, F = self.leaf_quads(0.21, 0.19, True)
        else:
            V, F = self.leaf_quads(0.090, 0.068, False)
        # two tones so the crown has depth
        n = len(F) // 2
        light = self.rng.uniform(0, 1, n) < 0.35
        for name, sel in (('Foliage' if cards else 'leaf', ~light), ('Foliage light' if cards else 'leaf light', light)):
            tri = F[np.repeat(sel, 2)]
            used, inv = np.unique(tri, return_inverse=True)
            out.append((name, V[used], inv.reshape(-1, 3)))
        return out


COLOUR = {'bark': 'd6d1c6', 'marks': '4a4540', 'Foliage': '5f7a3a', 'Foliage light': '84994a', 'leaf': '5f7a3a', 'leaf light': '8a9d4e'}
