# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Planting grown by one rule: every branch carries thinner ones at the golden angle, radii taper
# into fine twigs, and leaf cards (which the renderer draws as leaf clusters) sit on the last orders.
import numpy as np
from sdf import v, unit, tube, spline

GOLDEN = 2.39996
UP = v(0, 0, 1)


def perpendicular(d, angle):
    a = unit(np.cross(d, v(0.13, 0.99, 0.05)))
    b = np.cross(d, a)
    return a * np.cos(angle) + b * np.sin(angle)


def cards(rng, sites, count, size, spread, hang):
    """Leaf cards along twig sites (a, b): quads a b c d, two triangles each."""
    weight = np.array([np.linalg.norm(b - a) for a, b in sites])
    pick = rng.choice(len(sites), count, p=weight / weight.sum())
    V = np.empty((count, 4, 3))
    for k, s in enumerate(pick):
        a, b = sites[s]
        p = a + (b - a) * rng.uniform(0.1, 1.15) + rng.normal(0, spread, 3)
        d = unit(rng.normal(0, 0.8, 3) + v(0, 0, -hang))
        side = unit(np.cross(d, rng.normal(0, 1, 3)))
        ln = size * rng.uniform(0.7, 1.3)
        wd = ln * rng.uniform(0.8, 1.0)
        V[k] = [p - side * wd / 2, p + side * wd / 2, p + side * wd / 2 + d * ln, p - side * wd / 2 + d * ln]
    q = np.arange(count)[:, None] * 4
    F = np.stack([q + np.array([0, 1, 2]), q + np.array([0, 2, 3])], 1).reshape(-1, 3)
    return V.reshape(-1, 3), F


def two_tones(rng, V, F, share=0.3):
    light = rng.uniform(0, 1, len(F) // 2) < share
    out = []
    for name, sel in (('Foliage', ~light), ('Foliage light', light)):
        used, inv = np.unique(F[np.repeat(sel, 2)], return_inverse=True)
        out.append((name, V[used], inv.reshape(-1, 3)))
    return out


class Tree:
    """height, crown width; stems; base of the crown as a share of the height."""
    def __init__(self, seed, height, width, stems, base=0.26, leaf=0.15, leaves=5200,
                 limbs=15, droop=0.5, rise=0.35, marks=True, thick=1.0):
        self.rng = rng = np.random.default_rng(seed)
        self.h, self.w, self.base, self.droop, self.rise = height, width, base, droop, rise
        self.leaf, self.leaves, self.limbs, self.bark_marks, self.thick = leaf, leaves, limbs, marks, thick
        self.wood, self.marks, self.sites = [], [], []
        a0 = rng.uniform(0, 6.3)
        for i in range(stems):
            a = a0 + i * 2 * np.pi / stems + rng.uniform(-0.4, 0.4)
            lean = rng.uniform(0.11, 0.24) if stems > 1 else 0.03
            start = v(np.cos(a), np.sin(a), 0.0) * (0.09 if stems > 1 else 0.0)
            d = unit(v(np.cos(a) * lean, np.sin(a) * lean, 1))
            share = 1.0 if i == 0 else rng.uniform(0.72, 0.92)
            r = height * (0.0128 if stems > 1 else 0.021) * share * thick
            self.stem(start, d, height * share * 0.96, r)

    def path(self, start, d, length, n, up, wander):
        pts = [start]
        for _ in range(n):
            d = unit(d + UP * up / n + self.rng.normal(0, wander, 3))
            pts.append(pts[-1] + d * length / n)
        return np.array(pts)

    def stem(self, start, d, length, r):
        rng = self.rng
        pts = spline(self.path(start, d, length, 8, 0.45, 0.06), 30)
        s = np.linspace(0, 1, len(pts))
        rad = r * (1 - s) ** 0.85 + 0.003
        rad[:4] *= (1.5, 1.22, 1.09, 1.03)
        self.wood.append(tube(pts, rad, sides=28))
        if self.bark_marks:
            self.bark(pts, rad)
        first = self.base * self.h
        height = np.interp
        total = pts[-1][2]
        for k in range(self.limbs):
            z = first + (total * 0.93 - first) * (k + rng.uniform(0, 0.9)) / self.limbs
            i = int(np.clip(np.searchsorted(pts[:, 2], z), 1, len(pts) - 2))
            t = (z - first) / max(total - first, 0.1)
            u = unit(pts[i + 1] - pts[i - 1])
            out = perpendicular(u, k * GOLDEN + rng.uniform(-0.5, 0.5))
            angle = np.radians(rng.uniform(48, 80) - 30 * t)
            bd = unit(u * np.cos(angle) + out * np.sin(angle))
            # a rounded crown with uneven reach, so it has lobes and hollows
            reach = self.w * 0.56 * (0.35 + 0.65 * np.sin(np.pi * np.clip(0.18 + 0.74 * t, 0, 1))) * rng.uniform(0.6, 1.2)
            self.branch(pts[i], bd, reach, min(rad[i] * 0.55, 0.032 * self.thick), 1)
        self.sites.append((pts[-5], pts[-1]))

    def bark(self, pts, rad):
        """Birch marks: broken dashes of many lengths, and a few dark saddles."""
        rng = self.rng
        length = np.linalg.norm(np.diff(pts, axis=0), axis=1).sum()
        for _ in range(int(length * 30)):
            x = rng.uniform(0, 1) ** 1.3 * (len(pts) * 0.75)
            i = min(int(x), len(pts) - 2)
            p = pts[i] + (pts[i + 1] - pts[i]) * (x - i)
            r = rad[i] + (rad[i + 1] - rad[i]) * (x - i)
            u = unit(pts[i + 1] - pts[i])
            a0, arc = rng.uniform(0, 6.3), rng.uniform(0.18, 1.1) ** 1.5
            slope = rng.normal(0, 0.012)
            ring = [p + perpendicular(u, a0 + arc * f) * (r * 1.006) + u * (slope * (f - 0.5) + rng.normal(0, 0.0018))
                    for f in np.linspace(0, 1, 5)]
            wide = rng.uniform(0.0015, 0.0055) * (2.6 if rng.uniform() < 0.07 else 1.0)
            self.marks.append(tube(ring, [0.0004, wide * rng.uniform(0.4, 1), wide, wide * rng.uniform(0.3, 1), 0.0004],
                                   0.0013, sides=3, side=u, close=False))

    def branch(self, start, d, length, r, order):
        rng = self.rng
        n = (5, 3, 2)[order - 1]
        up = self.rise if order == 1 else -self.droop * (order - 1)
        pts = self.path(start, d, length, n, up, 0.12)
        rad = r * (1 - np.linspace(0, 1, len(pts))) ** 0.8 + 0.0015
        self.wood.append(tube(pts, rad, sides=(5, 3, 3)[order - 1], close=False))
        if order == 3:
            self.sites.append((pts[0], pts[-1]))
            return
        count = 6 if order == 1 else 3
        for k in range(count):
            x = (0.22 + 0.74 * (k + rng.uniform(0, 0.8)) / count) * n
            i = min(int(x), n - 1)
            p = pts[i] + (pts[i + 1] - pts[i]) * (x - i)
            u = unit(pts[i + 1] - pts[i])
            out = perpendicular(u, k * GOLDEN + rng.uniform(-0.6, 0.6))
            angle = np.radians(rng.uniform(35, 75))
            bd = unit(u * np.cos(angle) + out * np.sin(angle))
            ln = length * (0.45 if order == 1 else 0.55) * rng.uniform(0.7, 1.25) * (1 - 0.35 * x / n)
            self.branch(p, bd, ln, max(rad[i] * 0.6, 0.0028), order + 1)
        self.sites.append((pts[-2], pts[-1]))

    def parts(self, single=False):
        """single: every leaf by itself (crisp, for the foreground) instead of leaf cards."""
        out = [('bark', *m) for m in self.wood] + [('marks', *m) for m in self.marks]
        if single:
            V, F = cards(self.rng, self.sites, self.leaves * 2, self.leaf * 0.6, 0.05, 1.1)
            Q = V.reshape(-1, 4, 3)
            base, tip = (Q[:, 0] + Q[:, 1]) / 2, (Q[:, 2] + Q[:, 3]) / 2
            side = (Q[:, 1] - Q[:, 0]) * 0.48
            mid = base + (tip - base) * 0.42
            V = np.stack([base, mid + side, tip, mid - side], 1).reshape(-1, 3)
            return out + [(n.replace('Foliage', 'leaf'), a, b) for n, a, b in two_tones(self.rng, V, F)]
        return out + two_tones(self.rng, *cards(self.rng, self.sites, self.leaves, self.leaf, 0.06, 1.1))


def birch_a(single=False):   # three stems
    return Tree(3, 9.0, 6.6, 3, base=0.34, leaves=8200, limbs=14).parts(single)

def birch_b(single=False):   # one trunk, broad crown
    return Tree(11, 10.5, 7.2, 1, base=0.32, leaf=0.18, leaves=9000, limbs=28).parts(single)

def maple_c(single=False):   # low spreading multi-stem
    return Tree(27, 6.2, 6.6, 4, base=0.36, leaf=0.17, leaves=7600, limbs=9, droop=0.2, rise=0.45,
                marks=False, thick=1.1).parts(single)


def hedge(seed=5, length=1.6, depth=0.55, height=0.9):
    """One module of a clipped hedge along x; set modules side by side."""
    rng = np.random.default_rng(seed)
    wood, sites = [], []
    for k in range(int(length * 14)):
        x = rng.uniform(-length / 2 + 0.08, length / 2 - 0.08)
        start = v(x, rng.normal(0, 0.05), 0)
        end = v(x + rng.normal(0, 0.12), rng.uniform(-depth, depth) * 0.3, height * rng.uniform(0.65, 0.9))
        wood.append(('bark', *tube([start, (start + end) / 2 + rng.normal(0, 0.05, 3), end], [0.009, 0.006, 0.002], sides=3, close=False)))
    half = v(length / 2 - 0.05, depth / 2 - 0.06, height / 2 - 0.08)
    centre = v(0, 0, height / 2 + 0.03)
    for _ in range(420):
        q = rng.uniform(-1, 1, 3)
        k = rng.integers(3)
        if rng.uniform() < 0.75:  # most on the clipped faces
            q[k] = np.sign(q[k]) * rng.uniform(0.82, 1.0)
        p = centre + q * half
        p[2] = max(p[2], 0.06)
        sites.append((p, p + rng.normal(0, 0.04, 3)))
    return wood + two_tones(rng, *cards(rng, sites, 2600, 0.10, 0.015, 0.2), share=0.25)


def grass(seed=9, blades=360, height=0.85, radius=0.22):
    """A clump of arching blades with a few seed heads."""
    rng = np.random.default_rng(seed)
    out = []
    for k in range(blades + 26):
        seed_head = k >= blades
        a = rng.uniform(0, 6.3)
        r = radius * np.sqrt(rng.uniform()) * 0.7
        p0 = v(np.cos(a) * r, np.sin(a) * r, 0)
        out_dir = unit(v(np.cos(a + rng.normal(0, 0.6)), np.sin(a + rng.normal(0, 0.6)), 0))
        h = height * (rng.uniform(1.05, 1.35) if seed_head else rng.uniform(0.45, 1.0))
        lean = rng.uniform(0.05, 0.22) if seed_head else rng.uniform(0.15, 0.75)
        s = np.linspace(0, 1, 6)
        pts = [p0 + out_dir * h * lean * t ** 2 + UP * h * (t - 0.45 * lean * t ** 3) for t in s]
        side = np.cross(out_dir, UP)
        if seed_head:
            out.append(('straw', *tube(pts, 0.0016, sides=3, close=False)))
            top, d = pts[-1], unit(pts[-1] - pts[-2])
            out.append(('straw', *tube([top, top + d * 0.05, top + d * 0.10, top + d * 0.14], [0.002, 0.008, 0.006, 0.001], sides=4)))
            continue
        wide = rng.uniform(0.0028, 0.0048) * (1 - s ** 2) + 0.0003
        V = np.array([pts[i] + side * wide[i] * j for i in range(6) for j in (-1, 1)])
        F = np.array([t for i in range(5) for t in ([2*i, 2*i+1, 2*i+3], [2*i, 2*i+3, 2*i+2])])
        out.append(('blade' if rng.uniform() < 0.7 else 'blade light', V, F))
    return out


def tuft(seed=21, blades=420, height=0.42, radius=0.2):
    """A low mound of fine leaves to fill between the tall grasses."""
    rng = np.random.default_rng(seed)
    out = []
    for k in range(blades):
        a = rng.uniform(0, 6.3)
        r = radius * np.sqrt(rng.uniform()) * 0.8
        d = unit(v(np.cos(a + rng.normal(0, 0.5)), np.sin(a + rng.normal(0, 0.5)), 0))
        p0 = v(np.cos(a) * r, np.sin(a) * r, 0)
        h, lean = height * rng.uniform(0.5, 1.0), rng.uniform(0.35, 1.0)
        s = np.linspace(0, 1, 6)
        pts = [p0 + d * h * lean * t ** 1.6 + UP * h * (1.25 * t - 0.75 * lean * t ** 2.4) for t in s]
        side = np.cross(d, UP)
        wide = rng.uniform(0.0025, 0.0042) * (1 - s ** 2) + 0.0003
        V = np.array([pts[i] + side * wide[i] * j for i in range(6) for j in (-1, 1)])
        F = np.array([t for i in range(5) for t in ([2*i, 2*i+1, 2*i+3], [2*i, 2*i+3, 2*i+2])])
        out.append(('blade' if rng.uniform() < 0.6 else 'blade light', V, F))
    return out


PLANTS = dict(birch_a=birch_a, birch_b=birch_b, maple_c=maple_c, hedge=hedge, grass=grass,
              birch_a_front=lambda: birch_a(True), maple_c_front=lambda: maple_c(True),
              grass_low=lambda: grass(31, 420, 0.6, 0.2), tuft=tuft)
COLOUR = {'bark': 'd9d4c9', 'marks': '4b443d', 'Foliage': '647f3c', 'Foliage light': '8c9f4e',
          'leaf': '5e7a36', 'leaf light': '8aa04a', 'straw': 'b3a47a', 'blade': '747f48', 'blade light': '9c9a62'}
PALETTE = dict(birch_a=COLOUR, birch_b=dict(COLOUR, Foliage='5b7838'),
               maple_c=dict(COLOUR, bark='7a6e62', Foliage='5a6e34', leaf='55692f', **{'Foliage light': '83913f', 'leaf light': '7f8f3c'}),
               hedge=dict(COLOUR, bark='5e5348', Foliage='49622f', **{'Foliage light': '667c3a'}), grass=COLOUR)
PALETTE.update(birch_a_front=PALETTE['birch_a'], maple_c_front=PALETTE['maple_c'],
               grass_low=dict(COLOUR, blade='687a44', **{'blade light': '8a9458'}),
               tuft=dict(COLOUR, blade='5d6e3e', **{'blade light': '788a4c'}))
