// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cut outlines with true arcs. A plane section of a tessellated body gives polygons; where a
//! run of section vertices lies on one circle (a cylinder, a bore, a fillet, a revolved body cut
//! across its axis) the run becomes one arc through those vertices. Mesh vertices of such
//! surfaces lie on the exact surface, so the recovered circle is the exact one, and the area of
//! the outline is the exact cut area instead of the inscribed polygon's.

use crate::mesh::Mesh;
use crate::mesh_ops::{self, Plane};
use crate::profile::signed_area;
use crate::{v2, V2};
use std::f64::consts::PI;

/// Largest angle one tessellation step of a recovered arc may span: the coarsest family
/// level of detail has 12 segments per turn. A hexagon or an octagon keeps its corners.
const MAX_STEP: f64 = 2.0 * PI / 12.0 + 1e-6;
/// Fewest polygon edges that make an arc.
const MIN_EDGES: usize = 3;

/// One piece of an outline from `a` to `b`: a line when `bulge` is 0, else an arc whose
/// `bulge` is tan(sweep / 4), counter-clockwise positive (the DXF LWPOLYLINE convention).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub a: V2,
    pub b: V2,
    pub bulge: f64,
}

impl Piece {
    pub fn line(a: V2, b: V2) -> Piece {
        Piece { a, b, bulge: 0.0 }
    }
    /// Signed sweep angle of the arc, rad (0 for a line).
    pub fn sweep(&self) -> f64 {
        4.0 * self.bulge.atan()
    }
    /// Centre and radius of an arc; None for a line.
    pub fn arc(&self) -> Option<(V2, f64)> {
        if self.bulge == 0.0 {
            return None;
        }
        let c = self.b - self.a;
        let l = c.len();
        if l == 0.0 {
            return None;
        }
        let t = self.sweep();
        let left = v2(-c.y, c.x) * (1.0 / l);
        let m = (self.a + self.b) * 0.5;
        Some((m + left * (l / (2.0 * (t / 2.0).tan())), l / (2.0 * (t / 2.0).sin().abs())))
    }
    /// Area between the chord and the arc, signed like the sweep.
    fn segment_area(&self) -> f64 {
        match self.arc() {
            Some((_, r)) => {
                let t = self.sweep();
                0.5 * r * r * (t - t.sin())
            }
            None => 0.0,
        }
    }
    /// Points from `a` (included) towards `b` (excluded), arcs split so that no chord is
    /// farther than `chord` from the arc.
    fn points(&self, chord: f64, out: &mut Vec<V2>) {
        out.push(self.a);
        let Some((c, r)) = self.arc() else { return };
        let t = self.sweep();
        // sagitta r (1 - cos(step / 2)) <= chord
        let step = 2.0 * (1.0 - (chord / r).min(1.0)).acos();
        let n = ((t.abs() / step.max(1e-9)).ceil() as usize).clamp(2, 4096);
        let a0 = (self.a.y - c.y).atan2(self.a.x - c.x);
        for k in 1..n {
            let a = a0 + t * k as f64 / n as f64;
            out.push(v2(c.x + r * a.cos(), c.y + r * a.sin()));
        }
    }
}

/// A closed outline: each piece starts where the one before it ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveLoop {
    pub pieces: Vec<Piece>,
}

impl CurveLoop {
    /// Signed area, counter-clockwise positive, arcs exact.
    pub fn area(&self) -> f64 {
        self.pieces.iter().map(|p| 0.5 * p.a.cross(p.b) + p.segment_area()).sum()
    }
    /// Every piece starts at the end of the one before, the last ends at the first's start.
    pub fn is_closed(&self, eps: f64) -> bool {
        let n = self.pieces.len();
        n >= 2 && (0..n).all(|i| (self.pieces[i].b - self.pieces[(i + 1) % n].a).len() <= eps)
    }
    pub fn arcs(&self) -> impl Iterator<Item = &Piece> {
        self.pieces.iter().filter(|p| p.bulge != 0.0)
    }
    /// The outline as a polygon whose chords stay within `chord` of the arcs.
    pub fn polygon(&self, chord: f64) -> Vec<V2> {
        let mut out = vec![];
        self.pieces.iter().for_each(|p| p.points(chord, &mut out));
        out
    }
    /// Vertices and their bulges, as a DXF LWPOLYLINE stores a closed outline.
    pub fn vertices(&self) -> Vec<(V2, f64)> {
        self.pieces.iter().map(|p| (p.a, p.bulge)).collect()
    }
}

/// A cut region: outer outline counter-clockwise, holes clockwise.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveRegion {
    pub outer: CurveLoop,
    pub holes: Vec<CurveLoop>,
}

impl CurveRegion {
    pub fn area(&self) -> f64 {
        self.outer.area() + self.holes.iter().map(CurveLoop::area).sum::<f64>()
    }
}

fn circle3(a: V2, b: V2, c: V2) -> Option<(V2, f64)> {
    let (ab, ac) = (b - a, c - a);
    let d = 2.0 * ab.cross(ac);
    let scale = ab.len().max(ac.len());
    if d.abs() <= 1e-12 * scale * scale {
        return None;
    }
    let (l1, l2) = (ab.dot(ab), ac.dot(ac));
    let o = v2(ac.y * l1 - ab.y * l2, ab.x * l2 - ac.x * l1) * (1.0 / d);
    Some((a + o, o.len()))
}

fn angle(c: V2, p: V2, q: V2) -> f64 {
    let (u, w) = (p - c, q - c);
    u.cross(w).atan2(u.dot(w))
}

/// Arcs recovered in a closed polygon: a run of at least [`MIN_EDGES`] edges whose vertices
/// lie within `tol` of one circle, turning one way by at most [`MAX_STEP`] each, becomes one
/// arc; every other edge stays a line. A polygon wholly on one circle becomes two half arcs.
pub fn recover_arcs(ring: &[V2], tol: f64) -> CurveLoop {
    let n = ring.len();
    let at = |i: usize| ring[i % n];
    let lines = || CurveLoop {
        pieces: (0..n).map(|i| Piece::line(at(i), at(i + 1))).collect(),
    };
    if n < 3 || n > 0 {
        return lines();
    }
    // circle of each vertex with its neighbours, when both of its edges are arc steps
    let circ: Vec<Option<(V2, f64, f64)>> = (0..n)
        .map(|i| {
            let (p, v, q) = (at(i + n - 1), at(i), at(i + 1));
            let (c, r) = circle3(p, v, q)?;
            let (s1, s2) = (angle(c, p, v), angle(c, v, q));
            (s1.abs() <= MAX_STEP && s2.abs() <= MAX_STEP && s1 * s2 > 0.0).then_some((c, r, s1.signum()))
        })
        .collect();
    let agree = |i: usize, j: usize| match (circ[i % n], circ[j % n]) {
        (Some((c1, r1, s1)), Some((c2, r2, s2))) => {
            let t = tol.max(1e-9 * r1.max(r2));
            s1 == s2 && (c1 - c2).len() <= 2.0 * t && (r1 - r2).abs() <= 2.0 * t
        }
        _ => false,
    };
    // a start that does not continue a run from the vertex before it: a corner, else the break
    // after the longest run. The two ends of a line between arcs share a circle of their own,
    // so a short agreeing pair is no arc; starting inside a true arc would split it.
    let start = (0..n).find(|&i| circ[i].is_none()).or_else(|| {
        let b = (0..n).find(|&i| !agree(i + n - 1, i))?;
        let (mut run, mut best) = (0usize, None::<(usize, usize)>);
        for k in 1..=n {
            let i = (b + k) % n;
            if agree(i + n - 1, i) {
                run += 1;
            } else {
                if best.is_none_or(|(r, _)| run > r) {
                    best = Some((run, i));
                }
                run = 0;
            }
        }
        best.map(|(_, i)| i)
    });
    let Some(s) = start else {
        let c = circ[0].map(|c| c.0);
        let half = n / 2;
        let fits = c.is_some_and(|c| {
            let r = (at(0) - c).len();
            ring.iter().all(|p| ((*p - c).len() - r).abs() <= tol.max(1e-9 * r))
        });
        if !fits {
            return lines();
        }
        let sign = circ[0].map_or(1.0, |c| c.2);
        let (a, b) = (at(0), at(half));
        // two arcs through the polygon's own vertices: half of the turn each way round
        let c = c.unwrap_or(a);
        let t1 = sweep_through(c, &(0..=half).map(at).collect::<Vec<_>>(), sign);
        let t2 = sweep_through(c, &(half..=n).map(at).collect::<Vec<_>>(), sign);
        return CurveLoop {
            pieces: vec![Piece { a, b, bulge: (t1 / 4.0).tan() }, Piece { a: b, b: a, bulge: (t2 / 4.0).tan() }],
        };
    };
    let mut pieces = vec![];
    let mut k = 0; // vertex offset from s where the next piece starts
    while k < n {
        // interior vertices k+1 ..= j share one circle
        let mut j = k;
        while j + 1 < n && circ[(s + j + 1) % n].is_some() && (j == k || agree(s + j, s + j + 1)) {
            j += 1;
        }
        let end = j + 1; // the run covers vertices k ..= end
        if j > k && end - k >= MIN_EDGES {
            let pts: Vec<V2> = (k..=end).map(|i| at(s + i)).collect();
            if let Some(p) = fitted(&pts, tol) {
                pieces.push(p);
                k = end;
                continue;
            }
        }
        pieces.push(Piece::line(at(s + k), at(s + k + 1)));
        k += 1;
    }
    CurveLoop { pieces }
}

/// Total signed angle at `c` along the points.
fn sweep_through(c: V2, pts: &[V2], sign: f64) -> f64 {
    let t: f64 = pts.windows(2).map(|w| angle(c, w[0], w[1])).sum();
    if t.abs() < 1e-12 {
        sign * PI
    } else {
        t
    }
}

/// One arc from the first to the last point when every point lies within `tol` of the circle
/// through the first, middle and last, and the arc turns less than a full circle.
fn fitted(pts: &[V2], tol: f64) -> Option<Piece> {
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    let (c, r) = circle3(a, pts[pts.len() / 2], b)?;
    let t = tol.max(1e-9 * r);
    if pts.iter().any(|p| ((*p - c).len() - r).abs() > t) {
        return None;
    }
    let sweep: f64 = pts.windows(2).map(|w| angle(c, w[0], w[1])).sum();
    if sweep.abs() >= 2.0 * PI - 1e-9 || pts.windows(2).any(|w| angle(c, w[0], w[1]) * sweep <= 0.0) {
        return None;
    }
    Some(Piece { a, b, bulge: (sweep / 4.0).tan() })
}

/// Section of a closed mesh by a plane, in the plane basis ([`Plane::frame`]): closed regions
/// with holes, collinear points merged, tessellated circles recovered as arcs. `tol` is the
/// welding tolerance of the section and the largest distance of a vertex from a recovered arc.
pub fn section(m: &Mesh, pl: &Plane, tol: f64) -> Vec<CurveRegion> {
    mesh_ops::section(m, pl, tol)
        .regions
        .iter()
        .map(|r| CurveRegion {
            outer: recover_arcs(&r.outer, tol),
            holes: r.holes.iter().map(|h| recover_arcs(h, tol)).collect(),
        })
        .collect()
}

/// Polygon area of a ring, for comparison with the arc outline.
pub fn polygon_area(ring: &[V2]) -> f64 {
    signed_area(ring)
}

#[cfg(test)]
#[path = "cut_curve_tests.rs"]
mod tests;
