// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A sweep whose outline changes on the way: other outlines along the path, scale, twist, and
//! outlines of different kinds joined point by point.
//!
//! ```text
//! sweep Arm circle(0, 0, 40mm) circle(0, 0, 18mm) path(...)              # tapers
//! sweep Duct frame(...) ring(...) path(0, 0, 0, 0, 0, L)                 # square to round, open ends
//! sweep Post rect(...) path(...) twist(360deg) scale(1, 0.6, 1)
//! sweep String rect(...) path(...) upright                               # stays plumb on a slope
//! ```
//!
//! What changes is read here; `build::curved` builds every sweep.

use super::{Expr, Profile};
use crate::math::{v2, V2};
use std::f64::consts::TAU;

/// What changes along a path; nothing by default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vary {
    /// Outlines after the first.
    pub more: Vec<Profile>,
    /// Where the outlines stand, 0 to 1 along the path; evenly spread when empty.
    pub at: Vec<Expr>,
    /// Scale about the path, evenly spread; one value runs from 1 to it.
    pub scale: Vec<Expr>,
    /// Turn of the outline over the whole path, counter-clockwise looking against it.
    pub twist: Option<Expr>,
    /// The outline stays plumb: its second axis is vertical on any slope.
    pub upright: bool,
}

impl Vary {
    pub fn is_empty(&self) -> bool {
        *self == Vary::default()
    }

    pub(super) fn exprs(&self) -> impl Iterator<Item = &Expr> {
        self.at.iter().chain(&self.scale).chain(&self.twist)
    }
}

fn centre(p: &[V2]) -> V2 {
    crate::poly::centroid(p)
}

/// Directions of the points seen from the centroid, growing from just under 0; `None` when the
/// outline is not seen whole from there.
fn bearings(p: &[V2]) -> Option<Vec<(f64, V2)>> {
    let c = centre(p);
    let mut a: Vec<(f64, V2)> = p
        .iter()
        .map(|q| {
            let t = (q.y - c.y).atan2(q.x - c.x).rem_euclid(TAU);
            (if t > TAU - 1e-6 { t - TAU } else { t }, *q)
        })
        .collect();
    let n = a.len();
    let first = (0..n).min_by(|i, j| a[*i].0.total_cmp(&a[*j].0))?;
    a.rotate_left(first);
    a.windows(2).all(|w| w[1].0 - w[0].0 > 1e-9).then_some(a)
}

/// Distances along the outline as parts of a turn, from the point nearest the +x side.
fn lengths(p: &[V2]) -> Vec<(f64, V2)> {
    let (c, n) = (centre(p), p.len());
    let off = |q: V2| (q.y - c.y).atan2(q.x - c.x).abs();
    let first = (0..n).min_by(|i, j| off(p[*i]).total_cmp(&off(p[*j]))).unwrap_or(0);
    let total: f64 = (0..n).map(|k| (p[(k + 1) % n] - p[k]).len()).sum();
    let mut at = 0.0;
    (0..n)
        .map(|k| {
            let (q, next) = (p[(first + k) % n], p[(first + k + 1) % n]);
            let t = at / total * TAU;
            at += (next - q).len();
            (t, q)
        })
        .collect()
}

/// The outlines with one count of points, point k of each standing across from point k of the
/// others; every corner is kept.
pub(super) fn matched(outlines: &[Vec<V2>]) -> Vec<Vec<V2>> {
    let seen: Option<Vec<_>> = outlines.iter().map(|p| bearings(p)).collect();
    let star = seen.is_some();
    let marks = seen.unwrap_or_else(|| outlines.iter().map(|p| lengths(p)).collect());
    let mut all: Vec<(f64, usize, V2)> =
        marks.iter().enumerate().flat_map(|(k, m)| m.iter().map(move |(t, q)| (*t, k, *q))).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    // marks that nearly coincide are one, unless two of them belong to one outline
    let mut steps: Vec<(f64, Vec<Option<V2>>)> = vec![];
    for (t, k, q) in all {
        match steps.last_mut().filter(|s| t - s.0 < 1e-3 && s.1[k].is_none()) {
            Some(s) => s.1[k] = Some(q),
            None => {
                let mut own = vec![None; outlines.len()];
                own[k] = Some(q);
                steps.push((t, own));
            }
        }
    }
    (0..outlines.len())
        .map(|k| {
            let (m, c) = (&marks[k], centre(&outlines[k]));
            steps
                .iter()
                .map(|(t, own)| {
                    own[k].unwrap_or_else(|| {
                        let j = m.iter().position(|x| x.0 > *t).unwrap_or(0);
                        let (b, a) = (m[j], m[(j + m.len() - 1) % m.len()]);
                        let e = b.1 - a.1;
                        if star {
                            let d = v2(t.cos(), t.sin());
                            let x = d.cross(e);
                            if x.abs() > 1e-12 {
                                return c + d * ((a.1 - c).cross(e) / x);
                            }
                        }
                        let span = (b.0 - a.0).rem_euclid(TAU).max(1e-12);
                        a.1 + e * ((t - a.0).rem_euclid(TAU) / span).clamp(0.0, 1.0)
                    })
                })
                .collect()
        })
        .collect()
}
