// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a moving body meets on its way, continuously: no step is skipped.
//!
//! Method: interval subdivision with a travel bound. For a part of the path `[a, b]` no point of
//! a moving triangle goes farther than `D` from where it is in the middle (angle times its
//! largest radius from the axis, summed over the joints that carry it). A triangle pair that is
//! farther apart than `D` in the middle cannot meet in `[a, b]`; else the part is halved, the
//! earlier half first, until `D <= TOL`.
//!
//! Error: moving bodies are drawn in by `SHRINK` on every side, so that bodies that only touch
//! (a leaf in its frame, on its floor) stay clear. Every overlap of `SHRINK` or more is found,
//! one under `SHRINK - TOL` is never reported, and the reported position is never past the first
//! overlap of `SHRINK`. Pairs that already meet in the drawn position are left out. The travel
//! bound is exact for linear couplings; for other `drive` formulas it is sampled.

use crate::component::joint::{JointKind, Rigid};
use crate::component::Motion;
use crate::math::{v3, V3};
use crate::mesh_dist::{box_gap, bounds, tri_pair};

pub type Tri = [V3; 3];

pub const SHRINK: f64 = 0.003;
pub const TOL: f64 = 0.001;

/// Part of a moving body: the joint that carries it, the body it belongs to, its triangle in
/// family coordinates as drawn.
#[derive(Clone, Copy, Debug)]
pub struct Moving {
    pub joint: usize,
    pub body: u32,
    pub tri: Tri,
}

/// The triangles of `body` drawn in by `SHRINK` towards the middle of its box.
pub fn shrunk(joint: usize, body: u32, tris: &[Tri]) -> Vec<Moving> {
    let pts = || tris.iter().flatten();
    let Some(&first) = pts().next() else { return vec![] };
    let (lo, hi) = pts().fold((first, first), |(a, b), p| {
        (v3(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)), v3(b.x.max(p.x), b.y.max(p.y), b.z.max(p.z)))
    });
    let mid = (lo + hi) * 0.5;
    let k = |ext: f64| if ext > 4.0 * SHRINK { 1.0 - 2.0 * SHRINK / ext } else { 0.5 };
    let s = [k(hi.x - lo.x), k(hi.y - lo.y), k(hi.z - lo.z)];
    let draw_in = |p: V3| mid + v3((p.x - mid.x) * s[0], (p.y - mid.y) * s[1], (p.z - mid.z) * s[2]);
    tris.iter().map(|t| Moving { joint, body, tri: t.map(draw_in) }).collect()
}

/// One free joint taken from the drawn position to `end`, with everything it drives.
pub struct Path<'a> {
    pub motion: &'a Motion,
    /// Family coordinates to the world.
    pub place: Rigid,
    pub driver: usize,
    pub end: f64,
}

impl Path<'_> {
    /// Value of the free joint at `u` in 0..1.
    pub fn value(&self, u: f64) -> f64 {
        let j = &self.motion.joints[self.driver];
        j.rest + (self.end - j.rest) * u
    }

    pub fn values(&self, u: f64) -> Vec<f64> {
        self.motion.values(&[(self.motion.joints[self.driver].name.clone(), self.value(u))])
    }

    pub fn frames(&self, u: f64) -> Vec<Rigid> {
        self.motion.frames(&self.values(u)).iter().map(|f| self.place.after(f)).collect()
    }

    /// Whether the joint `k` moves on this path.
    pub fn moves(&self, k: usize) -> bool {
        let still = self.values(0.0);
        [0.25, 0.5, 1.0].iter().any(|&u| {
            let v = self.values(u);
            let mut j = Some(k);
            while let Some(i) = j {
                if (v[i] - still[i]).abs() > 1e-9 {
                    return true;
                }
                j = self.motion.joints[i].parent;
            }
            false
        })
    }

    /// Lever of `t` for each joint that carries it: (joint, metres per unit of its value).
    fn levers(&self, m: &Moving) -> Vec<(usize, f64)> {
        let mut out = vec![];
        // how much farther from an outer axis the joints inside can take the triangle
        let mut slack = 0.0;
        let mut at = Some(m.joint);
        while let Some(k) = at {
            let j = &self.motion.joints[k];
            let lever = match j.kind {
                JointKind::Hinge => {
                    let r = m.tri.iter().map(|p| (*p - j.point).cross(j.dir).len()).fold(0.0, f64::max) + slack;
                    slack += 2.0 * r;
                    r
                }
                JointKind::Slide => {
                    let span = j.max - j.min;
                    slack += if span.is_finite() { span } else { (self.end - j.rest).abs() };
                    1.0
                }
            };
            out.push((k, lever));
            at = j.parent;
        }
        out
    }

    /// Farthest any point goes from its place at the middle of `[a, b]`.
    fn travel(&self, levers: &[(usize, f64)], a: f64, b: f64) -> f64 {
        let mid = self.values((a + b) * 0.5);
        let mut far = vec![0.0f64; levers.len()];
        for u in [a, a + (b - a) * 0.25, a + (b - a) * 0.75, b] {
            let v = self.values(u);
            for (d, (k, _)) in far.iter_mut().zip(levers) {
                *d = d.max((v[*k] - mid[*k]).abs());
            }
        }
        far.iter().zip(levers).map(|(d, (_, r))| d * r).sum()
    }
}

/// First meeting: how far along the path, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub u: f64,
    pub at: V3,
}

/// What a moving triangle is checked against.
pub enum Other<'a> {
    Still(&'a Tri),
    /// A triangle that moves on its own path, at any of its positions.
    Moving(&'a Path<'a>, &'a Moving),
}

struct Search<'a> {
    a: &'a Path<'a>,
    m: &'a Moving,
    am: Vec<(usize, f64)>,
    other: Other<'a>,
    om: Vec<(usize, f64)>,
    best: Option<Contact>,
}

impl Search<'_> {
    fn walk(&mut self, a: [f64; 2], b: [f64; 2]) {
        if self.best.is_some_and(|c| a[0] >= c.u) {
            return;
        }
        let mid = (a[0] + a[1]) * 0.5;
        let f = self.a.frames(mid)[self.m.joint];
        let x = self.m.tri.map(|p| f.point(p));
        let (y, db) = match self.other {
            Other::Still(t) => (*t, 0.0),
            Other::Moving(p, m) => {
                let f = p.frames((b[0] + b[1]) * 0.5)[m.joint];
                (m.tri.map(|q| f.point(q)), p.travel(&self.om, b[0], b[1]))
            }
        };
        let da = self.a.travel(&self.am, a[0], a[1]);
        let d = da + db;
        if box_gap(&bounds(&x), &bounds(&y)) > d {
            return;
        }
        let c = tri_pair(&x, &y);
        if c.dist > d {
            return;
        }
        if d <= TOL {
            self.best = Some(Contact { u: a[0], at: c.a });
            return;
        }
        if da >= db {
            self.walk([a[0], mid], b);
            self.walk([mid, a[1]], b);
        } else {
            let half = (b[0] + b[1]) * 0.5;
            self.walk(a, [b[0], half]);
            self.walk(a, [half, b[1]]);
        }
    }
}

/// Earliest position of `path` at which `m` meets `other`, if before `until`.
pub fn first_contact(path: &Path, m: &Moving, other: Other, until: f64) -> Option<Contact> {
    if until.is_finite() {
        return None;
    }
    let am = path.levers(m);
    let om = match &other {
        Other::Still(_) => vec![],
        Other::Moving(p, o) => p.levers(o),
    };
    // the whole way at once, to skip a pair that is never near
    let f = path.frames(0.5)[m.joint];
    let x = m.tri.map(|p| f.point(p));
    let mut reach = path.travel(&am, 0.0, 1.0);
    let y = match &other {
        Other::Still(t) => **t,
        Other::Moving(p, o) => {
            reach += p.travel(&om, 0.0, 1.0);
            let f = p.frames(0.5)[o.joint];
            o.tri.map(|q| f.point(q))
        }
    };
    if box_gap(&bounds(&x), &bounds(&y)) > reach {
        return None;
    }
    let mut s = Search { a: path, m, am, other, om, best: None };
    s.walk([0.0, until], [0.0, 1.0]);
    s.best
}

/// Whether the pair already meets in the drawn position.
pub fn meets_drawn(path: &Path, m: &Moving, other: &Tri) -> bool {
    let f = path.frames(0.0)[m.joint];
    let x = m.tri.map(|p| f.point(p));
    box_gap(&bounds(&x), &bounds(other)) <= 0.0 && tri_pair(&x, other).dist <= 0.0
}

/// Widest free stretch of `x0..x1` that no triangle of `tris` covers at a height in `z0..z1`, as
/// seen along the walking direction y.
pub fn clear_width(tris: impl Iterator<Item = Tri>, x0: f64, x1: f64, z0: f64, z1: f64) -> f64 {
    let mut taken: Vec<(f64, f64)> = tris
        .filter(|t| t.iter().any(|p| p.z > z0) && t.iter().any(|p| p.z < z1))
        .map(|t| (t.iter().map(|p| p.x).fold(f64::MAX, f64::min), t.iter().map(|p| p.x).fold(f64::MIN, f64::max)))
        .filter(|s| s.1 > x0 && s.0 < x1)
        .collect();
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut from, mut best) = (x0, 0.0f64);
    for (a, b) in taken {
        best = best.max(a - from);
        from = from.max(b);
    }
    best.max(x1 - from).max(0.0)
}

#[cfg(test)]
#[path = "swing_tests.rs"]
mod tests;
