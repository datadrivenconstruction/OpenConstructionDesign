// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plane helpers of the floor planner and the frames its wings are measured in.

use std::collections::{BTreeMap, BTreeSet};

pub type P = (f64, f64);

pub fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
pub fn add(a: P, b: P, k: f64) -> P {
    (a.0 + b.0 * k, a.1 + b.1 * k)
}
pub fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
pub fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
pub fn norm(a: P) -> f64 {
    super::fm::hypot(a.0, a.1)
}
pub fn dist(a: P, b: P) -> f64 {
    norm(sub(a, b))
}
pub fn unit(a: P) -> P {
    let l = norm(a).max(1e-12);
    (a.0 / l, a.1 / l)
}
pub fn mid(a: P, b: P) -> P {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

/// The middle of an outline's box.
pub fn middle(p: &[P]) -> P {
    let (lo, hi) = p.iter().fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(l, h), q| ((l.0.min(q.0), l.1.min(q.1)), (h.0.max(q.0), h.1.max(q.1))));
    mid(lo, hi)
}

pub fn area(p: &[P]) -> f64 {
    let n = p.len();
    (0..n).map(|i| cross(p[i], p[(i + 1) % n])).sum::<f64>() / 2.0
}

pub fn clean(p: Vec<P>, tol: f64) -> Vec<P> {
    let mut out: Vec<P> = Vec::with_capacity(p.len());
    for q in p {
        if out.last().is_none_or(|l| dist(q, *l) > tol) {
            out.push(q);
        }
    }
    while out.len() > 1 && dist(out[0], out[out.len() - 1]) <= tol {
        out.pop();
    }
    out
}

/// The part of the outline with `n·p <= c`.
pub fn clip(poly: &[P], n: P, c: f64) -> Vec<P> {
    let k = poly.len();
    let mut out = Vec::with_capacity(k + 2);
    for i in 0..k {
        let (p, q) = (poly[i], poly[(i + 1) % k]);
        let (dp, dq) = (dot(n, p) - c, dot(n, q) - c);
        if dp <= 0.0 {
            out.push(p);
        }
        if (dp < 0.0 && dq > 0.0) || (dp > 0.0 && dq < 0.0) {
            out.push(add(p, sub(q, p), dp / (dp - dq)));
        }
    }
    clean(out, 1e-7)
}

pub fn band(poly: &[P], a: f64, b: f64) -> Vec<P> {
    clip(&clip(poly, (-1.0, 0.0), -a), (1.0, 0.0), b)
}

/// Without the points that lie on a straight run.
pub fn straighten(p: &[P]) -> Vec<P> {
    let n = p.len();
    let mut out = vec![];
    for i in 0..n {
        let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
        let d = sub(c, a);
        let l = norm(d);
        if l < 1e-9 {
            continue;
        }
        if cross(d, sub(b, a)).abs() / l > 1e-6 || dot(sub(b, a), sub(c, b)) < 0.0 {
            out.push(b);
        }
    }
    out
}

pub fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let l2 = dot(d, d);
    let t = if l2 < 1e-18 { 0.0 } else { (dot(sub(p, a), d) / l2).clamp(0.0, 1.0) };
    dist(p, add(a, d, t))
}
pub fn on_seg(p: P, a: P, b: P, tol: f64) -> bool {
    seg_dist(p, a, b) < tol
}
pub fn on_ring(p: P, r: &[P], tol: f64) -> bool {
    (0..r.len()).any(|i| on_seg(p, r[i], r[(i + 1) % r.len()], tol))
}

pub fn inside(poly: &[P], p: P) -> bool {
    let n = poly.len();
    let mut c = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

/// The stretch of segment `a b` that segment `c e` covers.
pub fn common(a: P, b: P, c: P, e: P) -> Option<(P, P)> {
    let d = sub(b, a);
    let l = norm(d);
    if l < 1e-6 {
        return None;
    }
    let u = (d.0 / l, d.1 / l);
    if cross(u, sub(c, a)).abs() > 1e-4 || cross(u, sub(e, a)).abs() > 1e-4 {
        return None;
    }
    let (x, y) = (dot(u, sub(c, a)), dot(u, sub(e, a)));
    let (lo, hi) = (x.min(y).max(0.0), x.max(y).min(l));
    (hi - lo > 1e-3).then(|| (add(a, u, lo), add(a, u, hi)))
}

/// Common stretches of two outlines.
pub fn shared(p: &[P], q: &[P]) -> Vec<(P, P)> {
    let mut out = vec![];
    for i in 0..p.len() {
        for j in 0..q.len() {
            out.extend(common(p[i], p[(i + 1) % p.len()], q[j], q[(j + 1) % q.len()]));
        }
    }
    out
}

/// Union of outlines that only touch: shared stretches cancel, the rest is chained, largest first.
/// `keep` leaves the points of straight runs in.
pub fn weld(polys: &[Vec<P>], keep: bool) -> Vec<Vec<P>> {
    // corners are told apart by their number: rounded coordinates could part two copies of one corner
    type K = usize;
    let mut pts: Vec<P> = vec![];
    let ids: Vec<Vec<K>> = polys
        .iter()
        .map(|p| {
            p.iter()
                .map(|q| {
                    pts.iter().position(|r| dist(*r, *q) < 1e-4).unwrap_or_else(|| {
                        pts.push(*q);
                        pts.len() - 1
                    })
                })
                .collect()
        })
        .collect();
    let mut cnt: BTreeMap<(K, K), P> = BTreeMap::new();
    for r in &ids {
        for i in 0..r.len() {
            let (x, y) = (r[i], r[(i + 1) % r.len()]);
            if x == y {
                continue;
            }
            let (a, b) = (pts[x], pts[y]);
            let (u, l) = (unit(sub(b, a)), dist(a, b));
            let mut on: Vec<(f64, K)> = vec![(0.0, x), (l, y)];
            for (k, q) in pts.iter().enumerate() {
                let (t, off) = (dot(u, sub(*q, a)), cross(u, sub(*q, a)));
                if k != x && k != y && off.abs() < 1e-4 && t > 0.0 && t < l {
                    on.push((t, k));
                }
            }
            on.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in on.windows(2) {
                cnt.insert((w[0].1, w[1].1), pts[w[0].1]);
            }
        }
    }
    let have: BTreeSet<(K, K)> = cnt.keys().copied().collect();
    let mut next: BTreeMap<K, Vec<(K, P)>> = BTreeMap::new();
    for ((x, y), a) in cnt {
        if !have.contains(&(y, x)) {
            next.entry(x).or_default().push((y, a));
        }
    }
    let mut rings = vec![];
    while let Some(&k0) = next.keys().next() {
        let mut k = k0;
        let mut ring = vec![];
        while let Some(v) = next.get_mut(&k) {
            let Some((to, a)) = v.pop() else { break };
            if v.is_empty() {
                next.remove(&k);
            }
            ring.push(a);
            k = to;
            if k == k0 {
                break;
            }
        }
        let r = if keep { ring } else { straighten(&ring) };
        if r.len() >= 3 {
            rings.push(r);
        }
    }
    rings.sort_by(|a, b| area(b).abs().total_cmp(&area(a).abs()));
    rings
}

/// Corners of a plan closer than this are one corner.
pub const SAME: f64 = 0.05;

/// The corners of all outlines drawn together onto shared points at least [`SAME`] apart. Every
/// outline then runs through every point on its way, so neighbours keep the same points along a
/// common wall: no gap, no overlap, no short edge. `fixed` points stay where they are, points at the
/// sides of `ring` move onto them; the outlines named in `first` choose their points before others.
/// `straight`: without the points of straight runs.
pub fn settle(polys: &mut [Vec<P>], fixed: &[P], ring: &[P], first: &[usize], straight: bool) {
    let mut pts: Vec<P> = vec![];
    let put = |pts: &mut Vec<P>, q: P| {
        if pts.iter().all(|r| dist(*r, q) >= SAME) {
            pts.push(q);
        }
    };
    for q in fixed {
        put(&mut pts, *q);
    }
    let side = |q: P| -> Option<P> {
        let n = ring.len();
        let i = (0..n).min_by(|i, j| seg_dist(q, ring[*i], ring[(i + 1) % n]).total_cmp(&seg_dist(q, ring[*j], ring[(j + 1) % n])))?;
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        (seg_dist(q, a, b) < SAME).then(|| add(a, unit(sub(b, a)), dot(sub(q, a), unit(sub(b, a))).clamp(0.0, dist(a, b))))
    };
    for p in polys.iter_mut() {
        for q in p.iter_mut() {
            if let Some(s) = side(*q) {
                *q = s;
            }
        }
    }
    let of = first.iter().flat_map(|i| &polys[*i]);
    let sides = polys.iter().flatten().filter(|q| side(**q).is_some());
    for q in of.chain(sides).chain(polys.iter().flatten()) {
        put(&mut pts, *q);
    }
    let nearest = |q: &P| (0..pts.len()).min_by(|i, j| dist(pts[*i], *q).total_cmp(&dist(pts[*j], *q))).unwrap_or(0);
    let mut rings: Vec<Vec<usize>> = polys.iter().map(|p| p.iter().map(nearest).collect()).collect();
    let used: BTreeSet<usize> = rings.iter().flatten().copied().collect();
    for r in &mut rings {
        // a point taken in bends the edge a little, which may bring the next one near
        for _ in 0..6 {
            let mut out = vec![];
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                out.push(a);
                if a == b {
                    continue;
                }
                let (p, q) = (pts[a], pts[b]);
                let (u, l) = (unit(sub(q, p)), dist(p, q));
                let mut on: Vec<(f64, usize)> = used
                    .iter()
                    .filter(|k| **k != a && **k != b && cross(u, sub(pts[**k], p)).abs() < SAME)
                    .map(|k| (dot(u, sub(pts[*k], p)), *k))
                    .filter(|x| x.0 > 0.0 && x.0 < l)
                    .collect();
                on.sort_by(|x, y| x.0.total_cmp(&y.0));
                out.extend(on.into_iter().map(|x| x.1));
            }
            let same = out.len() == r.len();
            *r = out;
            if same {
                break;
            }
        }
        *r = simple(std::mem::take(r), &pts);
    }
    for (p, r) in polys.iter_mut().zip(rings) {
        *p = r.into_iter().map(|i| pts[i]).collect();
        if straight {
            while let Some(i) = (0..p.len()).find(|i| {
                let (a, b, c) = (p[(i + p.len() - 1) % p.len()], p[*i], p[(i + 1) % p.len()]);
                p.len() > 3 && cross(unit(sub(c, a)), sub(b, a)).abs() < 1e-9
            }) {
                p.remove(i);
            }
        }
    }
}

/// A ring without doubled points, without ways there and back, and of its loops the largest.
fn simple(mut r: Vec<usize>, pts: &[P]) -> Vec<usize> {
    loop {
        let n = r.len();
        if n < 3 {
            return vec![];
        }
        if let Some(i) = (0..n).find(|i| r[*i] == r[(i + 1) % n]) {
            r.remove(i);
            continue;
        }
        let twice = (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).find(|(i, j)| r[*i] == r[*j]);
        let Some((i, j)) = twice else { return r };
        let inner: Vec<usize> = r[i..j].to_vec();
        let outer: Vec<usize> = r[j..].iter().chain(&r[..i]).copied().collect();
        let size = |v: &[usize]| area(&v.iter().map(|k| pts[*k]).collect::<Vec<_>>()).abs();
        r = if size(&inner) > size(&outer) { inner } else { outer };
    }
}

/// Where the line at `s` across the outline enters and leaves it.
pub fn span(poly: &[P], s: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a.0 - s) * (b.0 - s) <= 0.0 && (a.0 - b.0).abs() > 1e-12 {
            let t = a.1 + (b.1 - a.1) * (s - a.0) / (b.0 - a.0);
            lo = lo.min(t);
            hi = hi.max(t);
        }
    }
    if lo <= hi {
        (lo, hi)
    } else {
        (0.0, 0.0)
    }
}

/// Plan coordinates of a wing: `s` along its corridor, `t` to the left of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frame {
    Line { o: P, u: P },
    /// `s` along the mid radius counter-clockwise, `t` toward the centre.
    Arc { c: P, r: f64, a0: f64 },
}

impl Frame {
    /// Curvature of the line t = 0, for areas.
    pub fn k(&self) -> f64 {
        match self {
            Frame::Line { .. } => 0.0,
            Frame::Arc { r, .. } => 1.0 / r,
        }
    }
    pub fn dir(&self) -> P {
        match self {
            Frame::Line { u, .. } => *u,
            Frame::Arc { .. } => (0.0, 0.0),
        }
    }
    pub fn xy(&self, q: P) -> P {
        match *self {
            Frame::Line { o, u } => (o.0 + u.0 * q.0 - u.1 * q.1, o.1 + u.1 * q.0 + u.0 * q.1),
            Frame::Arc { c, r, a0 } => {
                let a = a0 + q.0 / r;
                (c.0 + (r - q.1) * super::fm::cos(a), c.1 + (r - q.1) * super::fm::sin(a))
            }
        }
    }
    /// Of a straight wing; a bent one is never asked.
    pub fn st(&self, p: P) -> P {
        match *self {
            Frame::Line { o, u } => {
                let d = sub(p, o);
                (dot(d, u), cross(u, d))
            }
            Frame::Arc { c, r, a0 } => {
                let d = sub(p, c);
                let a = (super::fm::atan2(d.1, d.0) - a0 + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
                ((a - std::f64::consts::FRAC_PI_2) * r, r - norm(d))
            }
        }
    }
    pub fn all(&self, p: &[P]) -> Vec<P> {
        p.iter().map(|q| self.xy(*q)).collect()
    }
}

/// A small deterministic generator: the same brief always gives the same plans.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// 0..n
    pub fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f64) as usize).min(n.saturating_sub(1))
    }
}

/// The circle that fits in the outline, as a width.
pub fn inner_width(p: &[P]) -> f64 {
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for q in p {
        lo = (lo.0.min(q.0), lo.1.min(q.1));
        hi = (hi.0.max(q.0), hi.1.max(q.1));
    }
    let edge = |q: P| (0..p.len()).map(|i| seg_dist(q, p[i], p[(i + 1) % p.len()])).fold(f64::MAX, f64::min);
    let mut step = ((hi.0 - lo.0).max(hi.1 - lo.1) / 24.0).max(0.05);
    let (mut best, mut at) = (0.0, mid(lo, hi));
    let (mut from, mut to) = (lo, hi);
    while step > 0.004 {
        let (nx, ny) = (((to.0 - from.0) / step).ceil() as usize, ((to.1 - from.1) / step).ceil() as usize);
        for i in 0..=nx {
            for j in 0..=ny {
                let q = (from.0 + i as f64 * step, from.1 + j as f64 * step);
                if inside(p, q) {
                    let d = edge(q);
                    if d > best {
                        best = d;
                        at = q;
                    }
                }
            }
        }
        from = (at.0 - step, at.1 - step);
        to = (at.0 + step, at.1 + step);
        step /= 5.0;
    }
    best * 2.0
}
