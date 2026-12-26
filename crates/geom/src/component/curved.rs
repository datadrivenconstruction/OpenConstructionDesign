// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every sweep: straight legs, arcs (`arc`/`via` items, `bulge`, `curve(arc)`, `round`), a
//! Catmull-Rom spline or a helix, sampled to a chord tolerance. The section rides a
//! rotation-minimising frame (no flips) or stays plumb (`upright`), may turn (`twist`), grow
//! (`scale`) and blend through outlines of any kind matched point by point (`at`); a closed path
//! joins its ends without caps. The volume is integrated on the exact path (generalised Pappus),
//! independent of the level of detail.

use super::super::edges::Edges;
use super::super::smooth::through;
use super::super::sweep::{self, Vary};
use super::super::{PathCurve, SweepMore};
use super::*;
use std::f64::consts::PI;

/// Largest turn of the path between two rings: under the renderer's 25 deg crease limit, so a
/// curved sweep is shaded smooth along its length.
const MAX_TURN: f64 = 20.0 * PI / 180.0;

/// Steps of the volume integral on one curved piece (Simpson, even).
const VOL_STEPS: usize = 128;

/// Largest gap between a curve and its chords at a level of detail, m.
fn tol(lod: Lod) -> f64 {
    match lod {
        Lod::Coarse => 0.002,
        Lod::Medium => 0.0005,
        Lod::Fine => 0.0001,
    }
}

/// Chords for an arc of `radius` through `angle` (radians) so that no chord leaves the arc by
/// more than `tol`, and none turns more than `MAX_TURN`.
pub(crate) fn chord_segments(radius: f64, angle: f64, tol: f64) -> usize {
    let angle = angle.abs();
    if !(radius > 0.0) || !angle.is_finite() || angle < 1e-12 {
        return 1;
    }
    let step = if tol >= radius {
        PI
    } else {
        2.0 * (1.0 - tol / radius).acos()
    };
    // a long helix gives up the tolerance before the smooth turn
    let least = (angle / MAX_TURN).ceil() as usize;
    ((angle / step.min(MAX_TURN)).ceil() as usize).min(4096).max(least).max(1)
}

/// One piece of the path, parameter t in [0, 1].
#[derive(Clone, Copy, Debug)]
enum Piece {
    Line(V3, V3),
    /// Centre, unit vector to the start, unit vector a quarter turn ahead, radius, angle.
    Arc {
        c: V3,
        x: V3,
        y: V3,
        r: f64,
        th: f64,
    },
    Cubic([V3; 4]),
    /// Base centre on a vertical axis, radius, rise per radian, signed angle (negative: left hand).
    Helix {
        c: V3,
        r: f64,
        k: f64,
        th: f64,
    },
}

impl Piece {
    fn at(&self, t: f64) -> V3 {
        match *self {
            Piece::Line(a, b) => a + (b - a) * t,
            Piece::Arc { c, x, y, r, th } => c + (x * (th * t).cos() + y * (th * t).sin()) * r,
            Piece::Cubic(b) => {
                let s = 1.0 - t;
                b[0] * (s * s * s)
                    + b[1] * (3.0 * s * s * t)
                    + b[2] * (3.0 * s * t * t)
                    + b[3] * (t * t * t)
            }
            Piece::Helix { c, r, k, th } => {
                let a = th * t;
                c + v3(r * a.cos(), r * a.sin(), k * a.abs())
            }
        }
    }
    fn d1(&self, t: f64) -> V3 {
        match *self {
            Piece::Line(a, b) => b - a,
            Piece::Arc { x, y, r, th, .. } => (y * (th * t).cos() - x * (th * t).sin()) * (r * th),
            Piece::Cubic(b) => {
                let s = 1.0 - t;
                (b[1] - b[0]) * (3.0 * s * s)
                    + (b[2] - b[1]) * (6.0 * s * t)
                    + (b[3] - b[2]) * (3.0 * t * t)
            }
            Piece::Helix { r, k, th, .. } => {
                let a = th * t;
                v3(-r * a.sin() * th, r * a.cos() * th, k * th.abs())
            }
        }
    }
    fn d2(&self, t: f64) -> V3 {
        match *self {
            Piece::Line(..) => v3(0.0, 0.0, 0.0),
            Piece::Arc { x, y, r, th, .. } => {
                (x * (th * t).cos() + y * (th * t).sin()) * (-r * th * th)
            }
            Piece::Cubic(b) => {
                let s = 1.0 - t;
                (b[2] - b[1] * 2.0 + b[0]) * (6.0 * s) + (b[3] - b[2] * 2.0 + b[1]) * (6.0 * t)
            }
            Piece::Helix { r, th, .. } => {
                let a = th * t;
                v3(-r * a.cos(), -r * a.sin(), 0.0) * (th * th)
            }
        }
    }
    /// Parameters of the mesh rings on this piece, 0 and 1 included.
    fn params(&self, tol: f64) -> Vec<f64> {
        let even = |n: usize| -> Vec<f64> { (0..=n).map(|k| k as f64 / n as f64).collect() };
        match *self {
            Piece::Line(..) => vec![0.0, 1.0],
            Piece::Arc { r, th, .. } | Piece::Helix { r, th, .. } => {
                even(chord_segments(r, th, tol))
            }
            Piece::Cubic(_) => {
                let mut out = vec![0.0];
                self.split(0.0, 1.0, tol, 0, &mut out);
                out
            }
        }
    }
    /// Halves [t0, t1] until its chord is within `tol` of the curve and turns at most `MAX_TURN`.
    fn split(&self, t0: f64, t1: f64, tol: f64, depth: u32, out: &mut Vec<f64>) {
        let (a, b) = (self.at(t0), self.at(t1));
        let gap = |t: f64| {
            let (p, d) = (self.at(t), b - a);
            let l = d.len();
            if l < 1e-12 {
                (p - a).len()
            } else {
                (p - a).cross(d).len() / l
            }
        };
        let turn = angle(self.d1(t0), self.d1(t1));
        let flat = [0.25, 0.5, 0.75]
            .iter()
            .all(|f| gap(t0 + (t1 - t0) * f) <= tol);
        if depth >= 12 || (flat && turn <= MAX_TURN) {
            out.push(t1);
        } else {
            let tm = (t0 + t1) / 2.0;
            self.split(t0, tm, tol, depth + 1, out);
            self.split(tm, t1, tol, depth + 1, out);
        }
    }
    /// Length (exact for lines, arcs and helices).
    fn len(&self) -> f64 {
        match *self {
            Piece::Line(a, b) => (b - a).len(),
            Piece::Arc { r, th, .. } => r * th.abs(),
            Piece::Helix { r, k, th, .. } => th.abs() * (r * r + k * k).sqrt(),
            Piece::Cubic(_) => simpson(|t| self.d1(t).len(), VOL_STEPS),
        }
    }
}

fn angle(a: V3, b: V3) -> f64 {
    let (la, lb) = (a.len(), b.len());
    if la < 1e-15 || lb < 1e-15 {
        return 0.0;
    }
    (a.dot(b) / (la * lb)).clamp(-1.0, 1.0).acos()
}

fn simpson(f: impl Fn(f64) -> f64, n: usize) -> f64 {
    let h = 1.0 / n as f64;
    (0..=n)
        .map(|j| {
            let w = if j == 0 || j == n {
                1.0
            } else if j % 2 == 1 {
                4.0
            } else {
                2.0
            };
            w * f(j as f64 * h)
        })
        .sum::<f64>()
        * h
        / 3.0
}

/// The arc from `a` to `e` through `m`.
fn arc3(a: V3, m: V3, e: V3) -> Option<Piece> {
    let (u, v) = (m - a, e - a);
    let w = u.cross(v);
    let ww = w.dot(w);
    if ww <= 1e-18 * u.dot(u) * v.dot(v) || ww < 1e-24 {
        return None;
    }
    let c = a + (v.cross(w) * u.dot(u) + w.cross(u) * v.dot(v)) * (1.0 / (2.0 * ww));
    let r = (a - c).len();
    let x = (a - c) * (1.0 / r);
    let y = w.normalized().cross(x);
    let mut th = ((e - c).dot(y)).atan2((e - c).dot(x));
    if th <= 0.0 {
        th += TAU;
    }
    Some(Piece::Arc { c, x, y, r, th })
}

/// The arc from `a` to `e` with DXF bulge `b` = tan(angle / 4), counter-clockwise seen from `up`
/// when positive; None when the leg runs along `up`.
fn bulge_arc(a: V3, e: V3, b: f64, up: V3) -> Option<Piece> {
    let d = e - a;
    let l = d.len();
    let d = d * (1.0 / l);
    let side = up.cross(d);
    if side.len() < 1e-9 {
        return None;
    }
    let side = side.normalized();
    let th = 4.0 * b.atan();
    let r = l / (2.0 * (th.abs() / 2.0).sin());
    let c = (a + e) * 0.5 + side * (th.signum() * r * (th.abs() / 2.0).cos());
    let x = (a - c) * (1.0 / r);
    let y = d.cross(side).cross(x) * th.signum();
    Some(Piece::Arc {
        c,
        x,
        y,
        r,
        th: th.abs(),
    })
}

/// Legs of a polyline with every corner bent on an arc of centre-line radius `rad`. A leg
/// takes at most half of either leg, or with `whole` all of an end leg of an open path; a
/// radius that does not fit is cut to what does, and the largest radius that fits is said.
/// A closed path (no repeated last point) starts behind the arc of its first corner.
fn bend_pieces(pts: &[V3], rad: f64, closed: bool, whole: bool) -> (Vec<Piece>, Option<f64>) {
    let n = pts.len();
    let turn = |i: usize| -> Option<f64> {
        if rad <= 0.0 || (!closed && (i == 0 || i == n - 1)) {
            return None;
        }
        let (a, v, b) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let phi = (v - a).normalized().dot((b - v).normalized()).clamp(-1.0, 1.0).acos();
        (phi >= 1e-6 && phi <= PI - 1e-6).then_some(phi)
    };
    // the length of leg i-j that the corner at i may use
    let room = |i: usize, j: usize| (pts[j] - pts[i]).len() * if whole && turn(j).is_none() { 1.0 } else { 0.5 };
    let avail = |i: usize| room(i, (i + n - 1) % n).min(room(i, (i + 1) % n));
    let largest = (0..n).filter_map(|i| turn(i).map(|phi| avail(i) / (phi / 2.0).tan())).fold(f64::MAX, f64::min);
    let cut = (rad > largest * (1.0 + 1e-9)).then_some(largest);
    let corner = |i: usize| -> Option<(V3, Piece, V3)> {
        let phi = turn(i)?;
        let (a, v, b) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let (din, dout) = ((v - a).normalized(), (b - v).normalized());
        let half = (phi / 2.0).tan();
        let tl = (rad * half).min(avail(i));
        let rr = tl / half;
        let inward = (dout - din * din.dot(dout)).normalized();
        let start = v - din * tl;
        let arc = Piece::Arc { c: start + inward * rr, x: inward * -1.0, y: din, r: rr, th: phi };
        Some((start, arc, v + dout * tl))
    };
    let mut out = vec![];
    let first = corner(0);
    let mut from = first.map_or(pts[0], |c| c.2);
    let mut leg = |to: V3, bend: Option<(Piece, V3)>| {
        // a leg used up by two arcs has no straight part
        if (to - from).len() > 1e-9 {
            out.push(Piece::Line(from, to));
        }
        from = to;
        if let Some((arc, end)) = bend {
            out.push(arc);
            from = end;
        }
    };
    for i in 1..n {
        match corner(i) {
            Some((start, arc, end)) => leg(start, Some((arc, end))),
            None => leg(pts[i], None),
        }
    }
    if closed {
        match first {
            Some((start, arc, end)) => leg(start, Some((arc, end))),
            None => leg(pts[0], None),
        }
    }
    (out, cut)
}

/// The points of an open path with its corners bent (`bend_pieces`), `segs` chords to a turn.
pub(super) fn bent(pts: &[V3], rad: f64, segs: usize) -> Vec<V3> {
    let mut pts = pts.to_vec();
    pts.dedup_by(|a, b| (*a - *b).len() < 1e-9);
    if pts.len() < 3 {
        return pts;
    }
    let mut out = vec![pts[0]];
    for p in bend_pieces(&pts, rad, false, false).0 {
        let k = match p {
            Piece::Arc { th, .. } => ((segs as f64 * th / TAU).ceil() as usize).max(2),
            _ => 1,
        };
        out.extend((1..=k).map(|j| p.at(j as f64 / k as f64)));
    }
    out
}

/// Section along the path at fraction u: the outlines (point-matched) blended through `at`,
/// grown by `scale`, not turned.
struct Sect {
    outer: Vec<Vec<V2>>,
    /// Inner outlines, one per outline; empty for solid ones.
    inner: Vec<Vec<V2>>,
    /// Where the outlines stand, 0 to 1.
    at: Vec<f64>,
    /// Sizes, evenly spread from 0 to 1.
    scale: Vec<f64>,
    /// Exact area over polygon area per outline (round outlines).
    k: Vec<f64>,
    /// One outline: its exact area and centroid.
    exact: Option<(f64, V2)>,
}

impl Sect {
    fn grow(&self, u: f64) -> f64 {
        match self.scale.len() {
            0 => 1.0,
            1 => self.scale[0],
            n => {
                let z: Vec<f64> = (0..n).map(|k| k as f64 / (n - 1) as f64).collect();
                through(&z, |j| self.scale[j], u)
            }
        }
    }
    fn mix(&self, lines: &[Vec<V2>], u: f64) -> Vec<V2> {
        let g = self.grow(u);
        match lines {
            [] => vec![],
            [one] => one.iter().map(|q| *q * g).collect(),
            many => (0..many[0].len())
                .map(|i| v2(through(&self.at, |j| many[j][i].x, u), through(&self.at, |j| many[j][i].y, u)) * g)
                .collect(),
        }
    }
    /// Outline and inner outline at u, scaled, not turned.
    fn pts(&self, u: f64) -> (Vec<V2>, Vec<V2>) {
        (self.mix(&self.outer, u), self.mix(&self.inner, u))
    }
    /// Exact area and centroid at u (centroid scaled, not turned).
    fn area(&self, u: f64) -> (f64, V2) {
        let g = self.grow(u);
        if let Some((a, c)) = self.exact {
            return (a * g * g, c * g);
        }
        let (o, h) = self.pts(u);
        let ao = poly::area(&o);
        let ah = if h.is_empty() { 0.0 } else { poly::area(&h) };
        let mo = poly::centroid(&o) * ao;
        let mh = if h.is_empty() { v2(0.0, 0.0) } else { poly::centroid(&h) * ah };
        let a = ao - ah;
        let k = if self.k.len() == 1 { self.k[0] } else { through(&self.at, |j| self.k[j], u) };
        (a * k, (mo - mh) * (1.0 / a))
    }
}

/// Section axes (u left, v up) at a start tangent: u across `up`, or across +y when the path
/// starts along `up`.
fn start_frame(up: V3, t0: V3) -> (V3, V3) {
    let mut s = up.cross(t0);
    if s.len() < 1e-9 {
        s = v3(0.0, -1.0, 0.0).cross(t0) * -1.0;
    }
    let s = s.normalized();
    (s, t0.cross(s))
}

fn turn2(q: V2, a: f64) -> V2 {
    let (s, c) = a.sin_cos();
    v2(q.x * c - q.y * s, q.x * s + q.y * c)
}

fn poly_k(p: &Prof) -> f64 {
    let a = poly::area(&p.pts)
        - if p.hole.is_empty() {
            0.0
        } else {
            poly::area(&p.hole)
        };
    if a.abs() < 1e-18 {
        1.0
    } else {
        p.area / a
    }
}

/// The one sweep: any path (points, `arc`/`via` items, `bulge`, `curve(arc|spline)`, `coil`,
/// `round` bends), one or more outlines blended point by point through `at`, `scale`, `twist`,
/// `up` or `upright`, `closed`, `edges` along it. Writes the body into `m`; returns its volume.
#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    m: &mut Mb,
    plan: &mut Vec<(V2, V2)>,
    profile: &Profile,
    path: &[outline::Item<3>],
    bend: Option<&Expr>,
    vary: &Vary,
    edges: Option<&Edges>,
    more: Option<&SweepMore>,
    r: &Resolved,
    lod: Lod,
    name: &str,
) -> Result<f64, FamilyError> {
    let plain_more = SweepMore::default();
    let more = more.unwrap_or(&plain_more);
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let n_ = |e: &Expr| num(e, r, NUMBER, name);
    let fin = |v: f64, what: &str| {
        if v.is_finite() {
            Ok(v)
        } else {
            Err(gerr(name, format!("{what} is not a number")))
        }
    };
    let closed = more.closed;
    let upright = vary.upright;
    if upright && more.up.is_some() {
        return Err(gerr(name, "upright keeps the outline plumb; up() turns it: give one of them"));
    }
    // the path: exact pieces, or a polyline traced from arc and via items
    let plain = outline::plain(path);
    let traced = |segs: usize| -> Result<Vec<[Expr; 3]>, FamilyError> {
        let t = outline::track(path, r, segs, false, name)?.pts;
        Ok(t.iter().map(|p| [lit(p.x), lit(p.y), lit(p.z)]).collect())
    };
    let pts_now = match &plain {
        Some(p) => p.clone(),
        None => traced(lod.segments())?,
    };
    if plain.is_none() && (more.curve != PathCurve::Line || !more.bulge.is_empty()) {
        return Err(gerr(name, "curve() and bulge() join path points; arc() and via() items already give the curve"));
    }
    let all: Vec<&Profile> = std::iter::once(profile).chain(&vary.more).collect();
    let seg = seg_for(&all, r, lod.segments(), name)?;
    let mut profs = all.iter().map(|p| prof(p, r, seg, name)).collect::<Result<Vec<Prof>, _>>()?;
    let hollow = !profs[0].hole.is_empty();
    if profs.iter().any(|p| p.hole.is_empty() == hollow) {
        return Err(gerr(name, "a sweep joins solid outlines or hollow ones (ring, frame), not both: use outlines of one kind"));
    }
    let up_given = more.up.is_some();
    let up = match &more.up {
        Some(u) => {
            let c = |e: &Expr| n_(e).or_else(|_| l(e));
            let v = v3(c(&u[0])?, c(&u[1])?, c(&u[2])?);
            if !(v.len() > 1e-12) || !v.len().is_finite() {
                return Err(gerr(name, "up(x, y, z) needs a direction, not zero"));
            }
            v.normalized()
        }
        None => v3(0.0, 0.0, 1.0),
    };
    if let Some(e) = edges {
        let ru = rule(e, r, name)?;
        // the edges run the whole path, its curves and closing leg included
        let len: f64 = match e.longer {
            Some(_) => pieces_of(&pts_now, bend, more, up, 0.0, r, name)?.iter().map(Piece::len).sum(),
            None => f64::INFINITY,
        };
        if ru.sides(None, len) {
            for (p, src) in profs.iter_mut().zip(&all) {
                if cornered(src) {
                    side_corners(p, &ru, lod.segments(), name);
                }
            }
        }
    }
    let alike = all.windows(2).all(|w| same_kind(w[0], w[1]))
        && profs.windows(2).all(|w| w[0].pts.len() == w[1].pts.len() && w[0].hole.len() == w[1].hole.len());
    let (mut outer, mut inner): (Vec<Vec<V2>>, Vec<Vec<V2>>) = profs.iter().map(|p| (p.pts.clone(), p.hole.clone())).unzip();
    if !hollow {
        inner.clear();
    }
    if !alike {
        outer = sweep::matched(&outer);
        if hollow {
            inner = sweep::matched(&inner);
        }
    }
    let at = match vary.at.is_empty() {
        true => (0..outer.len()).map(|k| k as f64 / (outer.len() - 1).max(1) as f64).collect(),
        false => vary.at.iter().map(n_).collect::<Result<Vec<f64>, _>>()?,
    };
    if outer.len() > 1 && (at[0].abs() > 1e-9 || (at[at.len() - 1] - 1.0).abs() > 1e-9 || at.windows(2).any(|w| w[1] - w[0] < 1e-4)) {
        return Err(gerr(name, "at() grows from 0 at the start of the path to 1 at its end, one number for each outline"));
    }
    let mut scale = vary.scale.iter().map(|e| n_(e).and_then(|v| fin(v, "scale"))).collect::<Result<Vec<f64>, _>>()?;
    if scale.len() == 1 {
        scale.insert(0, 1.0);
    }
    if let Some(s) = scale.iter().find(|s| !(1e-3..=1e3).contains(*s)) {
        return Err(gerr(name, format!("scale() is the size over the start size and must be above 0, from 0.001 to 1000 (0.5 halves it), got {s}")));
    }
    let twist = match &vary.twist {
        Some(e) => fin(num(e, r, ANGLE, name)?, "twist")?,
        None => 0.0,
    };
    if twist.abs() > 200.0 * TAU {
        return Err(gerr(name, "twist is the turn over the whole path, at most 200 turns"));
    }
    if closed && (outer.len() > 1 || scale.iter().any(|s| (s - 1.0).abs() > 1e-12)) {
        return Err(gerr(name, "a closed sweep has one section all round: leave out scale() and the other outlines"));
    }
    if closed && ((twist / TAU) - (twist / TAU).round()).abs() > 1e-6 {
        return Err(gerr(name, "a closed sweep twists by whole turns only (0, 360deg ...), or its ends would not meet"));
    }
    let k: Vec<f64> = profs.iter().map(poly_k).collect();
    let sect = Sect {
        exact: (profs.len() == 1).then(|| (profs[0].area, profs[0].centroid)),
        outer,
        inner,
        at,
        scale,
        k,
    };
    // the farthest any section point gets from the path
    let reach = {
        let g = sect.scale.iter().copied().fold(1.0, f64::max);
        sect.outer.iter().chain(&sect.inner).flatten().map(|q| q.len()).fold(0.0, f64::max) * g
    };
    let pieces = pieces_of(&pts_now, bend, more, up, reach, r, name)?;

    // `round` bends alone were never refused: saved families must keep building
    let soft = bend.is_some() && more.curve == PathCurve::Line && more.bulge.is_empty() && more.coil.is_empty();

    // rings along the sampled path
    let tl = tol(lod);
    let whole: f64 = pieces.iter().map(Piece::len).sum();
    let changes = sect.outer.len().max(sect.scale.len());
    let spread = if changes > 2 { (changes - 1) * (lod.segments() / 4).max(2) } else { 0 };
    let sample = |by_level: bool| {
        let mut ring_at: Vec<V3> = vec![];
        let mut s0 = 0.0;
        for pc in &pieces {
            let mut ps = match *pc {
                // over its triangle cap a bend takes only the facets its outer side needs
                Piece::Arc { r: bend_r, th, .. } if by_level || r.sag.is_some() => {
                    let out = bend_r + reach;
                    let seg = r.sag.map_or(lod.segments(), |s| lod.segments().min(look::sag_segments(out, s)));
                    let mut k = ((seg as f64 * th.abs() / TAU).ceil() as usize).max(2);
                    if !by_level {
                        k = k.min(pc.params(tl).len() - 1);
                    }
                    (0..=k).map(|j| j as f64 / k as f64).collect()
                }
                _ => pc.params(tl),
            };
            // a twisting or changing section also needs rings along the way
            let need = ((twist.abs() * pc.len() / whole.max(1e-12) / MAX_TURN).ceil() as usize)
                .max((spread as f64 * pc.len() / whole.max(1e-12)).ceil() as usize);
            if need > ps.len() - 1 {
                let k = need.div_ceil(ps.len() - 1).min(4096);
                ps = ps
                    .windows(2)
                    .flat_map(|w| (0..k).map(move |j| w[0] + (w[1] - w[0]) * j as f64 / k as f64))
                    .chain([1.0])
                    .collect();
            }
            // a ring where each outline stands, on pieces of even speed
            if !matches!(pc, Piece::Cubic(_)) && sect.outer.len() > 2 {
                let len = pc.len().max(1e-12);
                ps.extend(sect.at.iter().map(|a| (a * whole - s0) / len).filter(|t| *t > 1e-9 && *t < 1.0 - 1e-9));
                ps.sort_by(f64::total_cmp);
                ps.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
            }
            for (j, t) in ps.into_iter().enumerate() {
                if j == 0 && !ring_at.is_empty() {
                    continue;
                }
                ring_at.push(pc.at(t));
            }
            s0 += pc.len();
        }
        ring_at
    };
    let around = sect.outer[0].len() + sect.inner.first().map_or(0, Vec::len);
    let mut at = sample(false);
    // 2.1.0 cut bends by the level of detail: what it built keeps building
    if at.len() * around > MAX_SWEPT && *more == plain_more && edges.is_none() {
        at = sample(true);
    }
    if closed && at.len() > 1 && (at[0] - at[at.len() - 1]).len() < 1e-9 {
        at.pop();
    }
    let n = at.len();
    if n * around > MAX_SWEPT {
        let m = format!("the sweep has {n} points along the path and {around} in the outline, {MAX_SWEPT} together is the limit; use a simpler outline or fewer turns");
        return Err(gerr(name, m));
    }
    let legs = if closed { n } else { n - 1 };
    let mut dirs = Vec::with_capacity(legs);
    let mut lens = Vec::with_capacity(legs);
    for k in 0..legs {
        let d = at[(k + 1) % n] - at[k];
        if d.len() < 1e-9 {
            return Err(gerr(name, "path has a zero-length segment"));
        }
        lens.push(d.len());
        dirs.push(d.normalized());
    }
    let total: f64 = lens.iter().sum();
    let d0 = dirs[0];
    // the frame starts on the exact tangent, as in `volume`, then turns onto the first chord
    let t0 = pieces[0].d1(0.0);
    let t0 = if t0.len() > 1e-12 { t0.normalized() } else { d0 };
    if up_given && up.cross(t0).len() < 1e-9 {
        return Err(gerr(name, "up(x, y, z) runs along the start of the path: give a direction across it"));
    }
    if upright && v3(-t0.y, t0.x, 0.0).len() < 1e-6 {
        return Err(gerr(name, "upright keeps the outline plumb along a slope; this path is vertical, leave the word out"));
    }
    let (s, w) = start_frame(up, t0);
    let (s_start, w_start) = (s, w);
    let t_end = pieces[pieces.len() - 1].d1(1.0);
    let s = rotate_to(t0, d0, s);
    let mut frames = vec![(s, rotate_to(t0, d0, w))];
    for k in 1..legs {
        if (dirs[k - 1] + dirs[k]).len() < 1e-9 {
            return Err(gerr(name, "path folds back on itself"));
        }
        let (s, w) = frames[k - 1];
        frames.push((rotate_to(dirs[k - 1], dirs[k], s), rotate_to(dirs[k - 1], dirs[k], w)));
    }
    // a closed path: the frame comes back turned by `hol`, taken out evenly along the path
    let hol = if closed {
        if (dirs[legs - 1] + d0).len() < 1e-9 {
            return Err(gerr(name, "path folds back on itself"));
        }
        let back = rotate_to(dirs[legs - 1], d0, frames[legs - 1].0);
        s.cross(back).dot(d0).atan2(s.dot(back))
    } else {
        0.0
    };
    let mut arc_at = vec![0.0; n];
    for i in 1..n {
        arc_at[i] = arc_at[i - 1] + lens[i - 1];
    }
    let left = |d: V3| -> Result<V3, FamilyError> {
        let h = v3(-d.y, d.x, 0.0);
        if h.len() < 1e-6 {
            return Err(gerr(name, "upright keeps the outline plumb along a slope; part of this path is vertical"));
        }
        Ok(h.normalized())
    };
    let mut rings: Vec<Vec<u32>> = vec![];
    let mut holes: Vec<Vec<u32>> = vec![];
    let mut ends: Vec<(Vec<V2>, Vec<V2>)> = vec![];
    for i in 0..n {
        let fi = match i {
            0 if closed => legs - 1,
            0 => 0,
            _ => i - 1,
        };
        let mut din = dirs[fi];
        let dout = if closed { dirs[i % legs] } else { dirs.get(i).copied().unwrap_or(din) };
        // open ends lie square to the exact end tangents, not to the first and last chords
        let t = match i {
            0 if !closed => t0,
            _ if i == n - 1 && !closed && t_end.len() > 1e-12 => t_end.normalized(),
            _ => (din + dout).normalized(),
        };
        let u = if i == 0 && closed { 1.0 } else { arc_at[i] / total };
        let (o, h) = sect.pts(if closed { 0.0 } else { u });
        let a = (twist - hol) * u;
        let (o, h): (Vec<V2>, Vec<V2>) = (o.iter().map(|q| turn2(*q, a)).collect(), h.iter().map(|q| turn2(*q, a)).collect());
        let v = at[i];
        if upright {
            // the outline's second axis stays vertical; corners mitred in plan
            let (a, b) = (left(din)?, left(dout)?);
            let fold = 1.0 + a.dot(b);
            if fold < 1e-6 {
                return Err(gerr(name, "path folds back on itself"));
            }
            let side = (a + b) * (1.0 / fold);
            let z = v3(0.0, 0.0, 1.0);
            rings.push(o.iter().map(|q| m.v(v + side * q.x + z * q.y)).collect());
            holes.push(h.iter().map(|q| m.v(v + side * q.x + z * q.y)).collect());
        } else {
            let (fs, fw) = if i == 0 && !closed {
                din = t0;
                (s_start, w_start)
            } else if i == n - 1 && !closed && t_end.len() > 1e-12 {
                let (fs, fw) = frames[fi];
                let te = t_end.normalized();
                let turned = (rotate_to(din, te, fs), rotate_to(din, te, fw));
                din = te;
                turned
            } else {
                frames[fi]
            };
            let mut on_joint = |q: &V2| {
                let pp = v + fs * q.x + fw * q.y;
                let k = (pp - v).dot(t) / din.dot(t);
                m.v(pp - din * k)
            };
            rings.push(o.iter().map(&mut on_joint).collect());
            holes.push(h.iter().map(&mut on_joint).collect());
        }
        if i == 0 || i == n - 1 {
            ends.push((o, h));
        }
    }
    if !closed {
        let (first, last) = (rings[0].clone(), rings[n - 1].clone());
        if !hollow {
            for (ring, end, flip) in [(&first, &ends[0].0, true), (&last, &ends[1].0, false)] {
                if alike {
                    m.cap(end, ring, flip);
                } else if !m.cap_all(end, ring, flip) {
                    return Err(gerr(name, "an end outline crosses itself"));
                }
            }
        } else {
            let (h0, h1) = (holes[0].clone(), holes[n - 1].clone());
            ring_cap(m, &ends[0].0, &first, &ends[0].1, &h0, true);
            ring_cap(m, &ends[1].0, &last, &ends[1].1, &h1, false);
        }
    }
    let steady = sect.outer.len() == 1 && sect.scale.is_empty() && twist == 0.0;
    for k in 0..legs {
        let (a, b) = (rings[k].clone(), rings[(k + 1) % n].clone());
        let (ha, hb) = (holes[k].clone(), holes[(k + 1) % n].clone());
        if steady {
            sides(m, &a, &b);
            if hollow {
                sides(m, &hb, &ha);
            }
        } else {
            warped(m, &a, &b);
            if hollow {
                warped(m, &hb, &ha);
            }
        }
    }
    coil_clear(m, &rings, &at, &pieces, name)?;
    bbox_rect(m, plan);
    if upright {
        // a plumb section is not square to the path: the volume of one fine mesh
        if lod == Lod::Fine {
            let k = sect.k.iter().sum::<f64>() / sect.k.len() as f64;
            return Ok(m.volume() * k);
        }
        let mut fine = Mb::default();
        return build(&mut fine, &mut vec![], profile, path, bend, vary, edges, Some(more), r, Lod::Fine, name);
    }
    if plain.is_none() && lod != Lod::Fine {
        // a traced path: the volume of the fine trace, the same at every level of detail
        let fine = pieces_of(&traced(Lod::Fine.segments())?, bend, more, up, reach, r, name)?;
        return volume(&fine, closed, &sect, twist, up, reach, soft, name);
    }
    volume(&pieces, closed, &sect, twist, up, reach, soft, name)
}

/// Turns of a coil stand one pitch apart: the section, as a plane through the axis cuts it, must
/// not be longer than that along the axis.
fn coil_clear(m: &Mb, rings: &[Vec<u32>], at: &[V3], pieces: &[Piece], name: &str) -> Result<(), FamilyError> {
    let [Piece::Helix { c, k, th, .. }] = pieces else { return Ok(()) };
    let (c, k, th) = (*c, *k, *th);
    if th.abs() <= TAU + 1e-9 {
        return Ok(());
    }
    let (mut lo, mut hi) = (0.0f64, 0.0f64);
    for (ring, p) in rings.iter().zip(at) {
        let a = *p - c;
        for &j in ring {
            let q = m.pos[j as usize] - c;
            // carried round the axis into the plane of the path point
            let turn = (a.x * q.y - a.y * q.x).atan2(a.x * q.x + a.y * q.y);
            let z = q.z - a.z - k * th.signum() * turn;
            (lo, hi) = (lo.min(z), hi.max(z));
        }
    }
    let pitch = k * TAU;
    if hi - lo > pitch * (1.0 + 1e-9) {
        let m = format!(
            "coil pitch {:.1} mm is under the section size along the axis {:.1} mm: the coils would overlap",
            pitch * 1e3,
            (hi - lo) * 1e3
        );
        return Err(gerr(name, m));
    }
    Ok(())
}

fn lit(x: f64) -> Expr {
    Expr::Num(super::super::expr::q(x, LENGTH))
}

/// Pieces of the path from its points or a helix.
fn pieces_of(
    pts_in: &[[Expr; 3]],
    bend: Option<&Expr>,
    more: &SweepMore,
    up: V3,
    reach: f64,
    r: &Resolved,
    name: &str,
) -> Result<Vec<Piece>, FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let n_ = |e: &Expr| num(e, r, NUMBER, name);
    let fin = |v: f64, what: &str| {
        if v.is_finite() {
            Ok(v)
        } else {
            Err(gerr(name, format!("{what} is not a number")))
        }
    };
    let closed = more.closed;
    let mut pts = vec![];
    for q in pts_in {
        pts.push(v3(fin(l(&q[0])?, "a path point")?, fin(l(&q[1])?, "a path point")?, fin(l(&q[2])?, "a path point")?));
    }
    if closed && pts.len() > 1 && (pts[0] - pts[pts.len() - 1]).len() < 1e-9 && more.curve != PathCurve::Arc {
        pts.pop();
    }
    let pieces: Vec<Piece> = if !more.coil.is_empty() {
        let h = &more.coil;
        let (rad, pitch, turns) = (
            fin(l(&h[0])?, "coil radius")?,
            fin(l(&h[1])?, "coil pitch")?,
            fin(n_(&h[2])?, "coil turns")?,
        );
        let c = if h.len() == 6 {
            v3(l(&h[3])?, l(&h[4])?, l(&h[5])?)
        } else {
            v3(0.0, 0.0, 0.0)
        };
        if rad <= 0.0 {
            return Err(gerr(
                name,
                format!("coil radius must be above 0, got {rad}"),
            ));
        }
        if pitch <= 0.0 {
            return Err(gerr(
                name,
                format!("coil pitch (rise per turn) must be above 0, got {pitch}"),
            ));
        }
        if turns == 0.0 || turns.abs() > 1000.0 {
            return Err(gerr(name, format!("coil turns must be from -1000 to 1000 and not 0 (negative: left hand), got {turns}")));
        }
        vec![Piece::Helix {
            c,
            r: rad,
            k: pitch / TAU,
            th: TAU * turns,
        }]
    } else {
        let need = if closed { 3 } else { 2 };
        if pts.len() < need {
            return Err(gerr(
                name,
                format!(
                    "a {}path needs at least {need} different points",
                    if closed { "closed " } else { "" }
                ),
            ));
        }
        match more.curve {
            PathCurve::Line => {
                let mut legs: Vec<(V3, V3)> = pts.windows(2).map(|w| (w[0], w[1])).collect();
                if closed {
                    legs.push((pts[pts.len() - 1], pts[0]));
                }
                if let Some((k, _)) = legs
                    .iter()
                    .enumerate()
                    .find(|(_, (a, b))| (*b - *a).len() < 1e-9)
                {
                    return Err(gerr(
                        name,
                        format!("path has a zero-length segment: leg {}", k + 1),
                    ));
                }
                if !more.bulge.is_empty() {
                    if more.bulge.len() != legs.len() {
                        let m = format!(
                            "bulge() takes one value per path leg: {} legs, {} values",
                            legs.len(),
                            more.bulge.len()
                        );
                        return Err(gerr(name, m));
                    }
                    let mut out = vec![];
                    for (k, ((a, e), b)) in legs.iter().zip(&more.bulge).enumerate() {
                        let b = fin(n_(b)?, "bulge")?;
                        if b.abs() < 1e-9 {
                            out.push(Piece::Line(*a, *e));
                        } else if b.abs() > 1e3 {
                            return Err(gerr(name, format!("bulge of leg {} is {b}: keep it within -1000..1000 (1 is a half circle)", k + 1)));
                        } else {
                            let arc = bulge_arc(*a, *e, b, up).ok_or_else(|| {
                                gerr(
                                    name,
                                    format!(
                                        "path leg {} runs along up(); a bulge needs up() across it",
                                        k + 1
                                    ),
                                )
                            })?;
                            out.push(arc);
                        }
                    }
                    out
                } else if let Some(b) = bend {
                    let rad = l(b)?;
                    if rad.is_nan() || rad < 0.0 {
                        return Err(gerr(
                            name,
                            format!("bend radius must be 0 or more, got {rad}"),
                        ));
                    }
                    let (pieces, cut) = bend_pieces(&pts, rad, closed, more.whole);
                    if let Some(max) = cut {
                        // rounded down, so that the radius named is accepted
                        let max = (max * 1e5 + 1e-6).floor() / 100.0;
                        let asked = (rad * 1e5).round() / 100.0;
                        // never silent about the other rule, when it would allow more
                        let other = bend_pieces(&pts, rad, closed, true).1;
                        let longer = if other.is_none_or(|m| m * 1e5 > max * 100.0 + 1.0) && !more.whole {
                            let to = other.map_or(asked, |m| (m * 1e5 + 1e-6).floor() / 100.0);
                            format!("; round({to}mm, whole) bends over the whole end leg")
                        } else {
                            String::new()
                        };
                        super::note(name, format!("bend radius round({asked}mm) {}: the largest possible is {max}mm{longer}", super::super::BEND_UNFIT));
                    }
                    pieces
                } else {
                    legs.iter().map(|(a, b)| Piece::Line(*a, *b)).collect()
                }
            }
            PathCurve::Arc => {
                if pts.len() < 3 || pts.len() % 2 == 0 {
                    let m = format!("curve(arc) takes start, through, end, through, end ... points: 3, 5, 7 ..., got {}", pts.len());
                    return Err(gerr(name, m));
                }
                if closed && (pts[0] - pts[pts.len() - 1]).len() > 1e-9 {
                    return Err(gerr(
                        name,
                        "a closed curve(arc) path ends on its first point",
                    ));
                }
                let mut out = vec![];
                for (k, w) in pts.windows(3).step_by(2).enumerate() {
                    out.push(arc3(w[0], w[1], w[2]).ok_or_else(|| {
                        gerr(
                            name,
                            format!(
                                "arc {} of the path: its three points are on one line or repeat",
                                k + 1
                            ),
                        )
                    })?);
                }
                out
            }
            PathCurve::Spline => {
                let n = pts.len();
                if let Some(k) = (0..n - 1).find(|&k| (pts[k + 1] - pts[k]).len() < 1e-9) {
                    return Err(gerr(
                        name,
                        format!(
                            "path has a zero-length segment: points {} and {} are the same",
                            k + 1,
                            k + 2
                        ),
                    ));
                }
                let get = |i: isize| -> V3 {
                    if closed {
                        pts[i.rem_euclid(n as isize) as usize]
                    } else if i < 0 {
                        pts[0] * 2.0 - pts[1]
                    } else if i as usize >= n {
                        pts[n - 1] * 2.0 - pts[n - 2]
                    } else {
                        pts[i as usize]
                    }
                };
                let legs = if closed { n } else { n - 1 };
                (0..legs as isize)
                    .map(|i| {
                        let (a, b, c, d) = (get(i - 1), get(i), get(i + 1), get(i + 2));
                        Piece::Cubic([b, b + (c - a) * (1.0 / 6.0), c - (d - b) * (1.0 / 6.0), c])
                    })
                    .collect()
            }
        }
    };
    Ok(pieces)
}

/// Volume on the exact path: the integral of A (1 - kappa N . c) ds over the pieces (Pappus's
/// theorem along a curve), plus the mitre wedges at corners between pieces.
fn volume(
    pieces: &[Piece],
    closed: bool,
    sect: &Sect,
    twist: f64,
    up: V3,
    reach: f64,
    soft: bool,
    name: &str,
) -> Result<f64, FamilyError> {
    struct Node {
        t: V3,
        kn: V3,
        /// Simpson weight times speed (ds per unit of the piece's parameter).
        w: f64,
        s: f64,
        /// First node of a piece after the first: a corner when the tangent jumps.
        joint: bool,
    }
    let total: f64 = pieces.iter().map(Piece::len).sum();
    if !(total > 1e-9) {
        return Err(gerr(name, "path has no length"));
    }
    let mut nodes: Vec<Node> = vec![];
    let mut s0 = 0.0;
    for (pi, pc) in pieces.iter().enumerate() {
        let steps = if matches!(pc, Piece::Line(..)) {
            8
        } else {
            VOL_STEPS
        };
        let h = 1.0 / steps as f64;
        let mut s = s0;
        let mut prev_speed = pc.d1(0.0).len();
        for j in 0..=steps {
            let t = j as f64 * h;
            let (d1, d2) = (pc.d1(t), pc.d2(t));
            let sp = d1.len();
            if j > 0 {
                s += (sp + prev_speed) * 0.5 * h;
            }
            prev_speed = sp;
            let tt = if sp > 1e-15 {
                d1 * (1.0 / sp)
            } else {
                nodes.last().map_or(v3(1.0, 0.0, 0.0), |n| n.t)
            };
            let kn = if sp > 1e-15 {
                (d2 - tt * tt.dot(d2)) * (1.0 / (sp * sp))
            } else {
                v3(0.0, 0.0, 0.0)
            };
            let w = if j == 0 || j == steps {
                1.0
            } else if j % 2 == 1 {
                4.0
            } else {
                2.0
            };
            nodes.push(Node {
                t: tt,
                kn,
                w: w * h / 3.0 * sp,
                s,
                joint: j == 0 && pi > 0,
            });
        }
        s0 += pc.len();
    }
    // closing joint of a loop
    let close = closed.then(|| (nodes[nodes.len() - 1].t, nodes[0].t));
    let start = |t0: V3| start_frame(up, t0);
    // pass 1: the turn a loop's frame comes back with
    let hol = match close {
        Some((a, b)) => {
            let (s, _) = start(nodes[0].t);
            let mut f = s;
            for k in 1..nodes.len() {
                f = rotate_to(nodes[k - 1].t, nodes[k].t, f);
            }
            let back = rotate_to(a, b, f);
            s.cross(back).dot(nodes[0].t).atan2(s.dot(back))
        }
        None => 0.0,
    };
    let (mut fs, mut fw) = start(nodes[0].t);
    let mut vol = 0.0;
    // the section's centroid in space at a node, and its area
    let at = |fs: V3, fw: V3, s: f64| {
        let u = (s / total).clamp(0.0, 1.0);
        let (a, c) = sect.area(if closed { 0.0 } else { u });
        let c = turn2(c, (twist - hol) * u);
        (a, fs * c.x + fw * c.y)
    };
    let wedge = |din: V3, dout: V3, a: f64, c: V3| -> f64 {
        let phi = angle(din, dout);
        if phi < 1e-9 {
            return 0.0;
        }
        let inward = (dout - din * din.dot(dout)).normalized();
        -2.0 * a * c.dot(inward) * (phi / 2.0).tan()
    };
    let mut tightest = f64::INFINITY;
    for k in 0..nodes.len() {
        let nd = &nodes[k];
        if k > 0 {
            let pt = nodes[k - 1].t;
            if nd.joint {
                let (a, c) = at(fs, fw, nd.s);
                vol += wedge(pt, nd.t, a, c);
            }
            fs = rotate_to(pt, nd.t, fs);
            fw = rotate_to(pt, nd.t, fw);
        }
        let (a, c) = at(fs, fw, nd.s);
        vol += a * (1.0 - nd.kn.dot(c)) * nd.w;
        let kl = nd.kn.len();
        if kl > 1e-12 {
            tightest = tightest.min(1.0 / kl);
        }
    }
    if let Some((a, b)) = close {
        let (ar, c) = at(fs, fw, total);
        vol += wedge(a, b, ar, c);
    }
    if tightest <= reach && soft {
        let m = format!(
            "bend radius {:.1} mm is under the reach of the section ({:.1} mm): the inside of the bend folds; bend wider or make the section smaller",
            tightest * 1e3,
            reach * 1e3
        );
        super::note(name, m);
    } else if tightest <= reach {
        let m = format!(
            "the path bends tighter (radius {:.1} mm) than the section reaches from it ({:.1} mm): the body would fold; bend wider or make the section smaller",
            tightest * 1e3,
            reach * 1e3
        );
        return Err(gerr(name, m));
    }
    Ok(vol)
}
