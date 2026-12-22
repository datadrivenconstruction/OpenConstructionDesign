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

use super::smooth::through;
use super::{ex, split_top, Axis, Expr, Profile};
use crate::math::{v2, v3, V2, V3};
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

/// Rings of a changing sweep, first to last: the outline there and its points in space.
pub(super) struct Run<'a> {
    pub path: &'a [V3],
    /// Outlines of one point count.
    pub sections: &'a [Vec<V2>],
    pub at: &'a [f64],
    pub scale: &'a [f64],
    pub twist: f64,
    pub upright: bool,
    /// Segments per turn of the level of detail.
    pub steps: usize,
}

impl Run<'_> {
    pub fn rings(&self) -> Result<Vec<(Vec<V2>, Vec<V3>)>, String> {
        let p = self.path;
        let mut dirs = vec![];
        let mut run = vec![0.0];
        for w in p.windows(2) {
            let d = w[1] - w[0];
            if d.len() < 1e-9 {
                return Err("path has a zero-length segment".into());
            }
            run.push(run[run.len() - 1] + d.len());
            dirs.push(d.normalized());
        }
        let total = run[run.len() - 1];
        // path points first, so that a mark close to one gives way
        let mut marks: Vec<(f64, Option<usize>)> = run.iter().enumerate().map(|(k, l)| (l / total, Some(k))).collect();
        let evenly = |n: usize| (1..n).map(move |k| (k as f64 / n as f64, None));
        marks.extend(evenly((self.twist.abs() / TAU * self.steps as f64).ceil() as usize));
        marks.extend(self.at.iter().map(|t| (*t, None)));
        if self.sections.len() > 2 {
            marks.extend(evenly((self.sections.len() - 1) * (self.steps / 4).max(2)));
        }
        if self.scale.len() > 2 {
            marks.extend(evenly((self.scale.len() - 1) * (self.steps / 4).max(2)));
        }
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut stops: Vec<(f64, Option<usize>)> = vec![];
        for m in marks {
            match stops.last_mut().filter(|s| m.0 - s.0 < 1e-5 && (s.1.is_none() || m.1.is_none())) {
                Some(s) => {
                    if m.1.is_some() {
                        *s = m;
                    }
                }
                None => stops.push(m),
            }
        }
        let up = v3(0.0, 0.0, 1.0);
        let mut s = up.cross(dirs[0]);
        if s.len() < 1e-9 {
            if self.upright {
                return Err("upright keeps the outline plumb along a slope; this path is vertical, leave the word out".into());
            }
            s = v3(0.0, -1.0, 0.0).cross(dirs[0]) * -1.0;
        }
        let mut s = s.normalized();
        let mut w = dirs[0].cross(s);
        let evenly_at: Vec<f64> = (0..self.scale.len()).map(|k| k as f64 / (self.scale.len() - 1).max(1) as f64).collect();
        let mut seg = 0;
        let mut out = vec![];
        for (t, joint) in stops {
            let size = if self.scale.len() > 1 { through(&evenly_at, |j| self.scale[j], t) } else { 1.0 };
            let (sn, cs) = (self.twist * t).sin_cos();
            let outline: Vec<V2> = (0..self.sections[0].len())
                .map(|i| {
                    let q = match self.sections {
                        [one] => one[i],
                        many => v2(through(self.at, |j| many[j][i].x, t), through(self.at, |j| many[j][i].y, t)),
                    } * size;
                    v2(q.x * cs - q.y * sn, q.x * sn + q.y * cs)
                })
                .collect();
            let (v, din, dout) = match joint {
                Some(k) => (p[k], dirs[k.saturating_sub(1)], dirs[k.min(dirs.len() - 1)]),
                None => (p[seg] + dirs[seg] * (t * total - run[seg]), dirs[seg], dirs[seg]),
            };
            let ring = if self.upright {
                let left = |d: V3| -> Result<V3, String> {
                    let h = v3(-d.y, d.x, 0.0);
                    if h.len() < 1e-6 {
                        return Err("upright keeps the outline plumb along a slope; part of this path is vertical".into());
                    }
                    Ok(h.normalized())
                };
                let (a, b) = (left(din)?, left(dout)?);
                let fold = 1.0 + a.dot(b);
                if fold < 1e-6 {
                    return Err("path folds back on itself".into());
                }
                let side = (a + b) * (1.0 / fold);
                outline.iter().map(|q| v + side * q.x + up * q.y).collect()
            } else {
                let n = din + dout;
                if n.len() < 1e-9 {
                    return Err("path folds back on itself".into());
                }
                let n = n.normalized();
                outline
                    .iter()
                    .map(|q| {
                        let o = s * q.x + w * q.y;
                        v + o - din * (o.dot(n) / din.dot(n))
                    })
                    .collect()
            };
            out.push((outline, ring));
            if let Some(k) = joint.filter(|k| *k > 0 && *k < dirs.len()) {
                s = super::build::rotate_to(dirs[k - 1], dirs[k], s);
                w = super::build::rotate_to(dirs[k - 1], dirs[k], w);
                seg = k;
            }
        }
        Ok(out)
    }
}
