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
//! bound holds for `drive` formulas linear in the joints; a way that moves any other formula is
//! not checked (`Path::checkable`).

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
    /// `Motion::rates` of this path.
    rates: Vec<f64>,
    /// How far each joint already is from the drawn position at `u` = 0.
    off: Vec<f64>,
}

impl<'a> Path<'a> {
    pub fn new(motion: &'a Motion, place: Rigid, driver: usize, end: f64) -> Path<'a> {
        let j = &motion.joints[driver];
        let rates = motion.rates(driver, end - j.rest);
        let at = motion.values(&[(j.name.clone(), j.rest)]);
        let off = at.iter().zip(&motion.joints).map(|(v, j)| (v - j.rest).abs()).collect();
        Path { motion, place, driver, end, rates, off }
    }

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

    /// Whether how far everything goes on this path can be bounded.
    pub fn checkable(&self) -> bool {
        self.rates.iter().all(|r| r.is_finite())
    }

    /// Whether the joint `k` moves on this path.
    pub fn moves(&self, k: usize) -> bool {
        let mut j = Some(k);
        while let Some(i) = j {
            if self.rates[i] > 0.0 {
                return true;
            }
            j = self.motion.joints[i].parent;
        }
        false
    }

    /// Farthest any point of `m` goes per unit of `u`.
    fn speed(&self, m: &Moving) -> f64 {
        let mut sum = 0.0;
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
                    slack += self.off[k] + self.rates[k];
                    1.0
                }
            };
            if self.rates[k] != 0.0 {
                sum += lever * self.rates[k];
            }
            at = j.parent;
        }
        sum
    }

    /// `m` in the middle of the path and how far from there it can get.
    pub fn reach(&self, m: &Moving) -> (Tri, f64) {
        let f = self.frames(0.5)[m.joint];
        (m.tri.map(|p| f.point(p)), self.speed(m) * 0.5)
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
    /// `speed` of the triangle and of the other one.
    am: f64,
    other: Other<'a>,
    om: f64,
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
                (m.tri.map(|q| f.point(q)), self.om * (b[1] - b[0]) * 0.5)
            }
        };
        let da = self.am * (a[1] - a[0]) * 0.5;
        let d = da + db;
        if box_gap(&bounds(&x), &bounds(&y)) > d {
            return;
        }
        let c = tri_pair(&x, &y);
        if c.dist > d {
            return;
        }
        let half = if da >= db { a } else { b };
        let cut = (half[0] + half[1]) * 0.5;
        if d <= TOL || !(cut > half[0] && cut < half[1]) {
            self.best = Some(Contact { u: a[0], at: c.a });
            return;
        }
        if da >= db {
            self.walk([a[0], mid], b);
            self.walk([mid, a[1]], b);
        } else {
            self.walk(a, [b[0], cut]);
            self.walk(a, [cut, b[1]]);
        }
    }
}

/// Earliest position of `path` at which `m` meets `other`, if before `until`.
pub fn first_contact(path: &Path, m: &Moving, other: Other, until: f64) -> Option<Contact> {
    let am = path.speed(m);
    let om = match &other {
        Other::Still(_) => 0.0,
        Other::Moving(p, o) => p.speed(o),
    };
    if !(am + om).is_finite() {
        return None;
    }
    // the whole way at once, to skip a pair that is never near
    let f = path.frames(0.5)[m.joint];
    let x = m.tri.map(|p| f.point(p));
    let y = match &other {
        Other::Still(t) => **t,
        Other::Moving(p, o) => {
            let f = p.frames(0.5)[o.joint];
            o.tri.map(|q| f.point(q))
        }
    };
    if box_gap(&bounds(&x), &bounds(&y)) > (am + om) * 0.5 {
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
