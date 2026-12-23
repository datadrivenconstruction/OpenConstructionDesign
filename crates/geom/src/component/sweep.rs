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
//! sweep Rod poly(R, 0, D/2, 0.45*P, D/2, 0.55*P, R, P) helix(P) z(0, L) core(R)   # an outline (r, h) on a helix
//! ```
//!
//! What changes is read here; `build::curved` builds every sweep.

use super::{ex, split_top, Axis, Expr, Profile};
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
    /// The outline turns about an axis instead of following a path.
    pub helix: Option<Box<Helix>>,
}

/// Clauses that only a helix has.
pub(super) const HELIX: [&str; 6] = ["helix", "core", "starts", "taper", "runout", "clear"];

/// `helix(P) z(a, b)`: the outline (r, h) kept in the axial plane, r from the axis and h along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Helix {
    /// From one ridge to the next along the axis; one turn advances by it times the starts.
    pub pitch: Expr,
    pub range: [Expr; 2],
    /// Radius of the rod the ridges stand on, one body with them; without it the outline is alone.
    pub core: Option<Expr>,
    pub starts: Option<Expr>,
    pub left: bool,
    /// Loss of diameter per length along the axis; radii are those at 0.
    pub taper: Option<Expr>,
    /// Lengths over which the ridge grows from the core at the start and falls to it at the end.
    pub runout: Vec<Expr>,
    /// Moves the whole surface out by a distance: the void of the mating part.
    pub clear: Option<Expr>,
    pub dir: Axis,
    pub axis: [Expr; 2],
}

impl Helix {
    /// From the clauses of `HELIX` as written.
    pub(super) fn read(clauses: &[(String, String)], left: bool, range: Option<[Expr; 2]>, dir: Axis, axis: [Expr; 2]) -> Result<Helix, String> {
        let one = |k: &str| clauses.iter().rev().find(|c| c.0 == k).map(|c| ex(&c.1)).transpose();
        let runout: Vec<Expr> = match clauses.iter().find(|c| c.0 == "runout") {
            Some(c) => split_top(&c.1).iter().map(|s| ex(s)).collect::<Result<_, _>>()?,
            None => vec![],
        };
        if runout.len() > 2 {
            return Err("use runout(both) or runout(first, last)".into());
        }
        Ok(Helix {
            pitch: one("helix")?.ok_or_else(|| {
                let w = clauses.first().map_or("left".to_string(), |c| format!("{}()", c.0));
                format!("{w} belongs to a helix: add helix(pitch) z(from, to)")
            })?,
            range: range.ok_or("a helix needs its length along the axis: z(from, to); N turns are z(0, N * pitch)")?,
            core: one("core")?,
            starts: one("starts")?,
            left,
            taper: one("taper")?,
            runout,
            clear: one("clear")?,
            dir,
            axis,
        })
    }

    fn exprs(&self) -> impl Iterator<Item = &Expr> {
        let all = std::iter::once(&self.pitch).chain(&self.range).chain(&self.axis).chain(&self.runout);
        all.chain(&self.core).chain(&self.starts).chain(&self.taper).chain(&self.clear)
    }
}

impl Vary {
    pub fn is_empty(&self) -> bool {
        *self == Vary::default()
    }

    pub(super) fn exprs(&self) -> impl Iterator<Item = &Expr> {
        self.at.iter().chain(&self.scale).chain(&self.twist).chain(self.helix.iter().flat_map(|h| h.exprs()))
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
