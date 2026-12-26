// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls that run through each other. The joint leaves both outlines whole; here every point the
//! two share is given to one layer and cut out of the others, over the height both walls have.
//! Quantities, bodies, drawings and exports all take the cuts from [`cuts`].
//!
//! Layers rank by priority (the lower number stays), then by height, then by the wall drawn first.
//! A layer is cut by the whole prism of every layer above it in rank, so any number of walls may
//! meet at a point, and an opening of the wall that stays is open through the others too.
//!
//! The piece between three or more walls belongs to one of them, and an opening of any of them may
//! reach into it: [`opened`] is what such an opening takes from the others, [`displaced`] what
//! its own wall is then spared.

use crate::arc::ArcAxis;
use crate::grid::{bbox_of, Bbox, BoxGrid};
use crate::layered::{Opening, Strip};
use crate::math::{v2, v3, Tol, V2};
use crate::mesh::Mesh;
use crate::profile::Profile;
use crate::{poly, top};
use std::collections::BTreeSet;

/// Plan overlap below which two finished outlines only touch, m².
const TOUCH: f64 = 1e-6;
/// Plan cell without content, m².
const EMPTY: f64 = 1e-10;
const Z_EPS: f64 = 1e-6;
/// How far a cut reaches past the faces it passes, so no face of it lies on one of theirs.
const PAST: f64 = 0.05;
/// Beyond the height of any wall.
const FAR: f64 = 1e5;

/// Height over the plan: `c + x·X + y·Y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub c: f64,
    pub x: f64,
    pub y: f64,
}

impl Plane {
    pub fn flat(z: f64) -> Self {
        Plane { c: z, x: 0.0, y: 0.0 }
    }

    pub fn at(&self, p: V2) -> f64 {
        self.c + self.x * p.x + self.y * p.y
    }

    pub fn is_flat(&self) -> bool {
        self.x == 0.0 && self.y == 0.0
    }

    fn through(p: [V2; 3], z: [f64; 3]) -> Self {
        let (u, v) = (p[1] - p[0], p[2] - p[0]);
        let (du, dv, det) = (z[1] - z[0], z[2] - z[0], u.cross(v));
        if det.abs() < 1e-14 {
            return Self::flat((z[0] + z[1] + z[2]) / 3.0);
        }
        let (x, y) = ((du * v.y - dv * u.y) / det, (dv * u.x - du * v.x) / det);
        Plane { c: z[0] - x * p[0].x - y * p[0].y, x, y }
    }
}

/// A prism taken out of one layer of a wall by a wall that stays.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// The layer it is taken from.
    pub layer: usize,
    /// The wall that stays.
    pub wall: i64,
    /// Convex, counter-clockwise.
    pub ring: Vec<V2>,
    pub lo: Plane,
    pub hi: Plane,
    /// The wall that stays reaches the bottom / the top of the layer: `lo` / `hi` lie outside it.
    pub through: (bool, bool),
}

impl Cut {
    pub fn is_flat(&self) -> bool {
        self.lo.is_flat() && self.hi.is_flat()
    }

    /// Cut through the whole height of the layer.
    pub fn is_through(&self) -> bool {
        self.through == (true, true)
    }

    /// The prism as a closed body.
    pub fn mesh(&self) -> Mesh {
        let n = self.ring.len() as u32;
        let mut m = Mesh { positions: vec![], triangles: vec![], face_of: vec![] };
        m.positions.extend(self.ring.iter().map(|&p| v3(p.x, p.y, self.lo.at(p))));
        m.positions.extend(self.ring.iter().map(|&p| v3(p.x, p.y, self.hi.at(p))));
        for i in 1..n - 1 {
            m.triangles.extend([[0, i + 1, i], [n, n + i, n + i + 1]]);
            m.face_of.extend([0, 1]);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            m.triangles.extend([[i, j, n + j], [i, n + j, n + i]]);
            m.face_of.extend([2 + i, 2 + i]);
        }
        m
    }
}

/// A wall as its joints left it.
pub struct Wall<'a> {
    pub id: i64,
    pub strip: &'a Strip,
    pub bulge: f64,
    /// Cleanup priority of each layer (lower is more important).
    pub priority: Vec<u8>,
    /// Plan outlines of each layer, the joint fillers it owns included.
    pub rings: Vec<Vec<Vec<V2>>>,
    /// Top of each layer over the wall base, `None` where it is flat at the wall height.
    pub tops: Vec<Option<Vec<(f64, f64)>>>,
    /// Raised bottom over the wall base.
    pub foot: Option<Vec<(f64, f64)>>,
}

/// Where a layer begins and ends: over its axis, straight or curved, between `foot` and `top`
/// above `base`; without them flat at the base and at `height`.
pub struct Shape<'a> {
    pub a: V2,
    pub dir: V2,
    pub arc: Option<&'a ArcAxis>,
    pub base: f64,
    pub height: f64,
    pub top: Option<&'a Vec<(f64, f64)>>,
    /// Followed by straight walls only.
    pub foot: Option<&'a Vec<(f64, f64)>>,
}

/// Convex piece of a layer with one plane below and one above.
struct Part {
    ring: Vec<V2>,
    lo: Plane,
    hi: Plane,
}

/// Signed area, summed about the first point: exact enough far from the origin too.
fn area(r: &[V2]) -> f64 {
    r.windows(2).map(|w| (w[0] - r[0]).cross(w[1] - r[0])).sum::<f64>() * 0.5
}

fn centroid(r: &[V2]) -> V2 {
    let o = r[0];
    o + poly::centroid(&r.iter().map(|&p| p - o).collect::<Vec<_>>())
}

fn ccw(mut r: Vec<V2>) -> Vec<V2> {
    if area(&r) < 0.0 {
        r.reverse();
    }
    r
}

fn convex(r: &[V2]) -> bool {
    let n = r.len();
    n == 3 || (0..n).all(|i| (r[(i + 1) % n] - r[i]).cross(r[(i + 2) % n] - r[(i + 1) % n]) >= -1e-12)
}

fn convex_parts(r: Vec<V2>) -> Vec<Vec<V2>> {
    if r.len() < 3 {
        return vec![];
    }
    let r = ccw(r);
    if convex(&r) {
        return vec![r];
    }
    poly::convex_pieces(&r).into_iter().map(ccw).collect()
}

/// Splits [u0, u1] at the kinks of the lines and into steps of at most `step`.
fn stations(u0: f64, u1: f64, lines: [Option<&Vec<(f64, f64)>>; 2], step: f64) -> Vec<(f64, f64)> {
    let mut us = vec![u0, u1];
    us.extend(lines.into_iter().flatten().flatten().map(|p| p.0).filter(|&u| u > u0 && u < u1));
    us.sort_by(f64::total_cmp);
    let mut out = vec![];
    for w in us.windows(2).filter(|w| w[1] - w[0] > 1e-9) {
        let n = ((w[1] - w[0]) / step).ceil().max(1.0) as usize;
        let at = |k: usize| w[0] + (w[1] - w[0]) * k as f64 / n as f64;
        out.extend((0..n).map(|k| (at(k), at(k + 1))));
    }
    out
}

/// Value of `line` at `u`, taken from its piece over [u0, u1].
fn on_line(line: &[(f64, f64)], u0: f64, u1: f64, u: f64) -> f64 {
    match top::pieces(line, u0, u1).first() {
        Some(&(a, ha, b, hb)) if b > a => ha + (hb - ha) * (u - a) / (b - a),
        _ => top::height_at(line, u),
    }
}

impl Wall<'_> {
    fn height(&self, layer: usize) -> f64 {
        match self.tops.get(layer).and_then(Option::as_ref) {
            Some(t) => t.iter().fold(0.0, |m, p| p.1.max(m)),
            None => self.strip.height,
        }
    }

    /// Where both walls share a point, layer `l` of this wall stays and `m` of `o` gives way.
    fn stays(&self, l: usize, o: &Wall, m: usize) -> bool {
        let p = |w: &Wall, k: usize| w.priority.get(k).copied().unwrap_or(crate::layered::Layer::DEFAULT_PRIORITY);
        p(self, l)
            .cmp(&p(o, m))
            .then_with(|| o.height(m).total_cmp(&self.height(l)))
            .then_with(|| self.id.cmp(&o.id))
            .is_lt()
    }

    fn parts(&self) -> Vec<Vec<Part>> {
        let s = self.strip;
        let ax = (self.bulge != 0.0).then(|| ArcAxis::new(s.a, s.b, self.bulge, Tol::default()).ok()).flatten();
        self.rings
            .iter()
            .enumerate()
            .map(|(l, rings)| {
                let shape = Shape {
                    a: s.a,
                    dir: s.dir(),
                    arc: ax.as_ref(),
                    base: s.base,
                    height: s.height,
                    top: self.tops.get(l).and_then(Option::as_ref),
                    foot: self.foot.as_ref(),
                };
                let mut out = vec![];
                for ring in rings.iter().filter(|r| r.len() >= 3) {
                    shape.parts(ring, &mut out);
                }
                out
            })
            .collect()
    }
}

impl Shape<'_> {
    fn parts(&self, ring: &[V2], out: &mut Vec<Part>) {
        let line = self.top.filter(|t| !t.is_empty());
        match self.arc {
            Some(ax) => self.arc_parts(ax, ring, line, out),
            None => self.straight_parts(ring, line, self.foot.filter(|f| !f.is_empty()), out),
        }
    }

    fn straight_parts(&self, ring: &[V2], line: Option<&Vec<(f64, f64)>>, foot: Option<&Vec<(f64, f64)>>, out: &mut Vec<Part>) {
        let s = self;
        let (a, d) = (s.a, s.dir);
        let whole = convex_parts(ring.to_vec());
        if line.is_none() && foot.is_none() {
            let (lo, hi) = (Plane::flat(s.base), Plane::flat(s.base + s.height));
            out.extend(whole.into_iter().map(|ring| Part { ring, lo, hi }));
            return;
        }
        let us = ring.iter().map(|&p| (p - a).dot(d));
        let (u0, u1) = us.fold((f64::MAX, f64::MIN), |m, u| (m.0.min(u), m.1.max(u)));
        for (p, q) in stations(u0, u1, [line, foot], f64::INFINITY) {
            let plane = |l: Option<&Vec<(f64, f64)>>, z: f64| match l {
                Some(l) => {
                    let (h0, h1) = (on_line(l, p, q, p), on_line(l, p, q, q));
                    let k = (h1 - h0) / (q - p);
                    let g = d * k;
                    Plane { c: s.base + h0 - k * p - g.dot(a), x: g.x, y: g.y }
                }
                None => Plane::flat(s.base + z),
            };
            let (lo, hi) = (plane(foot, 0.0), plane(line, s.height));
            for r in &whole {
                let r = poly::clip_half(r, d, d.dot(a) + q);
                let ring = poly::clip_half(&r, -d, -(d.dot(a) + p));
                if ring.len() >= 3 && area(&ring) > EMPTY {
                    out.push(Part { ring, lo, hi });
                }
            }
        }
    }

    fn arc_parts(&self, ax: &ArcAxis, ring: &[V2], line: Option<&Vec<(f64, f64)>>, out: &mut Vec<Part>) {
        let s = self;
        let us = ring.iter().map(|&p| ax.param_of(p));
        let (u0, u1) = us.fold((f64::MAX, f64::MIN), |m, u| (m.0.min(u), m.1.max(u)));
        for (p, q) in stations(u0, u1, [line, None], ax.radius * 5f64.to_radians()) {
            let (tp, tq, m) = (ax.tangent_at(p), ax.tangent_at(q), ax.point_at((p + q) / 2.0) - ax.center);
            let r = poly::clip_half(ring, -m, -m.dot(ax.center));
            let r = poly::clip_half(&r, tq, tq.dot(ax.center));
            let r = poly::clip_half(&r, -tp, -tp.dot(ax.center));
            if r.len() < 3 || area(&r).abs() <= EMPTY {
                continue;
            }
            let lo = Plane::flat(s.base);
            match line {
                None => {
                    let hi = Plane::flat(s.base + s.height);
                    out.extend(convex_parts(r).into_iter().map(|ring| Part { ring, lo, hi }));
                }
                Some(t) => {
                    let z = |v: V2| s.base + on_line(t, p, q, ax.param_of(v).clamp(p, q));
                    for t in poly::convex_pieces(&ccw(r)) {
                        let hi = Plane::through([t[0], t[1], t[2]], [z(t[0]), z(t[1]), z(t[2])]);
                        out.push(Part { ring: ccw(t), lo, hi });
                    }
                }
            }
        }
    }
}

enum Axis {
    Line(V2, V2),
    Arc(ArcAxis),
}

impl Axis {
    fn new(s: &Strip, bulge: f64, tol: Tol) -> Self {
        match (bulge != 0.0).then(|| ArcAxis::new(s.a, s.b, bulge, tol).ok()).flatten() {
            Some(ax) => Axis::Arc(ax),
            None => Axis::Line(s.a, s.b),
        }
    }

    fn bbox(&self, tol: Tol) -> Bbox {
        match self {
            Axis::Line(a, b) => bbox_of(&[*a, *b], tol.length),
            Axis::Arc(ax) => ax.bbox(tol.length),
        }
    }

    /// `p` lies on the axis between its ends, not at one of them.
    fn inside(&self, p: V2, tol: Tol) -> bool {
        match self {
            Axis::Line(a, b) => {
                let l = (*b - *a).len();
                let t = (p - *a).dot(*b - *a) / l;
                t > tol.length && t < l - tol.length
            }
            Axis::Arc(ax) => {
                let t = ax.param_of(p);
                t > tol.length && t < ax.length() - tol.length
            }
        }
    }

    fn crosses(&self, o: &Axis, tol: Tol) -> bool {
        let on_circle = |c: V2, r: f64, a: V2, b: V2| {
            let l = (b - a).len();
            let d = (b - a) * (1.0 / l);
            let t = (c - a).dot(d);
            let h2 = r * r - (c - a - d * t).dot(c - a - d * t);
            let h = h2.max(0.0).sqrt();
            // touching is not crossing
            if h2 <= (r * 1e-3).powi(2) { vec![] } else { vec![a + d * (t - h), a + d * (t + h)] }
        };
        let hits = match (self, o) {
            (Axis::Line(a, b), Axis::Line(c, d)) => {
                let (u, v) = (*b - *a, *d - *c);
                let x = u.cross(v);
                // nearly parallel walls lie along each other, they do not cross
                if x.abs() <= 1e-3 * u.len() * v.len() { vec![] } else { vec![*a + u * ((*c - *a).cross(v) / x)] }
            }
            (Axis::Line(a, b), Axis::Arc(x)) | (Axis::Arc(x), Axis::Line(a, b)) => on_circle(x.center, x.radius, *a, *b),
            (Axis::Arc(x), Axis::Arc(y)) => {
                let e = y.center - x.center;
                let l = e.len();
                if l <= tol.length {
                    vec![]
                } else {
                    let m = x.center + e * (((x.radius.powi(2) - y.radius.powi(2)) / (l * l) + 1.0) / 2.0);
                    on_circle(x.center, x.radius, m, m + v2(-e.y, e.x))
                }
            }
        };
        hits.into_iter().any(|p| self.inside(p, tol) && o.inside(p, tol))
    }
}

/// Walls whose axes run through each other, away from their ends, at a height both have; `i < j`.
pub fn pairs(strips: &[Strip], bulges: &[f64], tol: Tol) -> Vec<(usize, usize)> {
    let axes: Vec<Axis> =
        strips.iter().enumerate().map(|(i, s)| Axis::new(s, bulges.get(i).copied().unwrap_or(0.0), tol)).collect();
    let boxes: Vec<Bbox> = axes.iter().map(|a| a.bbox(tol)).collect();
    let grid = BoxGrid::new(&boxes);
    let (mut out, mut near) = (vec![], vec![]);
    for i in 0..strips.len() {
        grid.query(&boxes[i], &mut near);
        for &j in near.iter().filter(|&&j| j > i) {
            let (a, b, x, y) = (&boxes[i], &boxes[j], &strips[i], &strips[j]);
            let apart = a[0] > b[2] || b[0] > a[2] || a[1] > b[3] || b[1] > a[3];
            let level = (x.base + x.height).min(y.base + y.height) - x.base.max(y.base) > tol.length;
            if !apart && level && axes[i].crosses(&axes[j], tol) {
                out.push((i, j));
            }
        }
    }
    out
}

/// The walls to measure anew when `keep` changes, and the walls to join for that. A joint reads
/// the walls whose box touches; a wall that runs through another also reads the joints of that one.
/// `strips` gives the walls of a list with their bulges.
pub fn reach<E>(
    boxes: &[(i64, Bbox)],
    keep: BTreeSet<i64>,
    tol: Tol,
    mut strips: impl FnMut(&[i64]) -> Result<(Vec<Strip>, Vec<f64>), E>,
) -> Result<(BTreeSet<i64>, BTreeSet<i64>), E> {
    let near = |set: &BTreeSet<i64>| -> BTreeSet<i64> {
        let of: Vec<Bbox> = boxes.iter().filter(|b| set.contains(&b.0)).map(|b| b.1).collect();
        let touch = |a: &Bbox, b: &Bbox| a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3];
        let met = boxes.iter().filter(|b| of.iter().any(|o| touch(o, &b.1))).map(|b| b.0);
        met.chain(set.iter().copied()).collect()
    };
    // `set` with the walls that cross one of it
    let mut with_crossed = |set: &BTreeSet<i64>, all: &BTreeSet<i64>| -> Result<BTreeSet<i64>, E> {
        let ids: Vec<i64> = all.iter().copied().collect();
        let (s, bulges) = strips(&ids)?;
        let mut out = set.clone();
        for (i, j) in pairs(&s, &bulges, tol) {
            for (k, o) in [(i, j), (j, i)] {
                if set.contains(&ids[k]) {
                    out.insert(ids[o]);
                }
            }
        }
        Ok(out)
    };
    let all = near(&keep);
    let more = with_crossed(&keep, &all)?;
    if more.len() == keep.len() {
        // a crossing inside `keep` reads no wall beyond its neighbours
        return Ok((keep, all));
    }
    let all = near(&more);
    let read = with_crossed(&more, &all)?;
    let all = near(&read);
    Ok((more, all))
}

/// [`pairs`] of straight walls whose joined footprints do overlap: a wall that runs past a corner
/// or a T is trimmed there and crosses nothing.
pub fn overlapping(strips: &[Strip], footprints: &[Vec<Vec<Profile>>], tol: Tol) -> Vec<(usize, usize)> {
    let mut found = pairs(strips, &[], tol);
    let parts = |i: usize| -> Vec<Vec<V2>> {
        footprints.get(i).into_iter().flatten().flatten().flat_map(|p| convex_parts(p.outer.clone())).collect()
    };
    found.retain(|&(i, j)| {
        let (a, b) = (parts(i), parts(j));
        let both = |p: &Vec<V2>, q: &Vec<V2>| {
            let r = poly::clip_convex(p, q);
            if r.len() < 3 { 0.0 } else { area(&r) }
        };
        a.iter().map(|p| b.iter().map(|q| both(p, q)).sum::<f64>()).sum::<f64>() > TOUCH
    });
    found
}

/// What each wall gives up to the walls it crosses: `pairs` index `walls`.
pub fn cuts(walls: &[Wall], pairs: &[(usize, usize)]) -> Vec<Vec<Cut>> {
    let mut out: Vec<Vec<Cut>> = walls.iter().map(|_| vec![]).collect();
    let mut parts: Vec<Option<Vec<Vec<Part>>>> = walls.iter().map(|_| None).collect();
    for &(i, j) in pairs {
        for k in [i, j] {
            if parts[k].is_none() {
                parts[k] = Some(walls[k].parts());
            }
        }
        let (Some(a), Some(b)) = (&parts[i], &parts[j]) else { continue };
        let Some(bb) = shared(a, b) else { continue };
        for (l, pa) in a.iter().enumerate() {
            for (m, pb) in b.iter().enumerate() {
                if walls[i].stays(l, &walls[j], m) {
                    take(pb, m, pa, walls[i].id, &bb, &mut out[j]);
                } else {
                    take(pa, l, pb, walls[j].id, &bb, &mut out[i]);
                }
            }
        }
    }
    for c in &mut out {
        merge(c);
    }
    out
}

/// Box of the plan both walls cover, a little larger; `None` when they only touch.
fn shared(a: &[Vec<Part>], b: &[Vec<Part>]) -> Option<[V2; 4]> {
    let boxes: Vec<Bbox> = b.iter().flatten().map(|p| bbox_of(&p.ring, 0.0)).collect();
    let (mut total, mut pts) = (0.0, vec![]);
    for p in a.iter().flatten() {
        let x = bbox_of(&p.ring, 0.0);
        for (q, y) in b.iter().flatten().zip(&boxes) {
            if x[0] > y[2] || y[0] > x[2] || x[1] > y[3] || y[1] > x[3] {
                continue;
            }
            let r = poly::clip_convex(&p.ring, &q.ring);
            let s = if r.len() < 3 { 0.0 } else { area(&r) };
            if s > EMPTY {
                total += s;
                pts.extend(r);
            }
        }
    }
    if total <= TOUCH {
        return None;
    }
    let b = bbox_of(&pts, PAST);
    Some([v2(b[0], b[1]), v2(b[2], b[1]), v2(b[2], b[3]), v2(b[0], b[3])])
}

/// Cuts layer `layer`, made of `loser`, by the parts of a layer that stays.
fn take(loser: &[Part], layer: usize, winner: &[Part], wall: i64, bb: &[V2; 4], out: &mut Vec<Cut>) {
    for w in winner {
        let ring = poly::clip_convex(&w.ring, bb);
        if ring.len() < 3 || area(&ring) <= EMPTY {
            continue;
        }
        let (mut meets, mut down, mut up) = (false, true, true);
        let (mut z0, mut z1) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in loser {
            let r = poly::clip_convex(&p.ring, &ring);
            if r.len() < 3 || area(&r) <= EMPTY {
                continue;
            }
            for &v in &r {
                let (lo, hi) = (p.lo.at(v), p.hi.at(v));
                meets |= w.hi.at(v).min(hi) - w.lo.at(v).max(lo) > Z_EPS;
                down &= w.lo.at(v) <= lo + Z_EPS;
                up &= w.hi.at(v) >= hi - Z_EPS;
                (z0, z1) = (z0.min(lo), z1.max(hi));
            }
        }
        if meets {
            let lo = if down { Plane::flat(z0 - 1.0) } else { w.lo };
            let hi = if up { Plane::flat(z1 + 1.0) } else { w.hi };
            out.push(Cut { layer, wall, ring, lo, hi, through: (down, up) });
        }
    }
}

/// Neighbouring prisms of one wall that together are one convex prism become it, so the body is
/// cut once and keeps no seam.
fn merge(cuts: &mut Vec<Cut>) {
    let mut i = 0;
    while i < cuts.len() {
        let joined = (i + 1..cuts.len()).find_map(|j| {
            let (a, b) = (&cuts[i], &cuts[j]);
            let same = |p: &Plane, q: &Plane| {
                (p.c - q.c).abs() < 1e-9 && (p.x - q.x).abs() < 1e-12 && (p.y - q.y).abs() < 1e-12
            };
            if a.layer != b.layer || a.wall != b.wall || a.through != b.through || !same(&a.lo, &b.lo) || !same(&a.hi, &b.hi) {
                return None;
            }
            let h = hull(a.ring.iter().chain(&b.ring).copied().collect());
            let gap = area(&h) - area(&a.ring) - area(&b.ring);
            (gap.abs() < 1e-8).then_some((j, h))
        });
        match joined {
            Some((j, h)) => {
                cuts.remove(j);
                cuts[i].ring = h;
            }
            None => i += 1,
        }
    }
}

fn hull(mut p: Vec<V2>) -> Vec<V2> {
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let half = |it: &mut dyn Iterator<Item = V2>| {
        let mut h: Vec<V2> = vec![];
        for q in it {
            while h.len() > 1 && (h[h.len() - 1] - h[h.len() - 2]).cross(q - h[h.len() - 1]) <= 1e-12 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
        h
    };
    let mut h = half(&mut p.iter().copied());
    h.extend(half(&mut p.iter().rev().copied()));
    h
}

/// Convex pieces of `ring` that lie in the same set of `over`; pieces in none are left out.
fn cells(ring: Vec<V2>, over: &[&[V2]]) -> Vec<(Vec<V2>, Vec<usize>)> {
    let some = |r: &[V2]| r.len() >= 3 && area(r) > EMPTY;
    let mut out = vec![(ring, vec![])];
    for (k, o) in over.iter().enumerate() {
        let mut next = vec![];
        for (c, on) in out {
            if !some(&poly::clip_convex(&c, o)) {
                next.push((c, on));
                continue;
            }
            let mut rest = c;
            for e in 0..o.len() {
                let d = o[(e + 1) % o.len()] - o[e];
                let n = v2(d.y, -d.x);
                let out = poly::clip_half(&rest, -n, -n.dot(o[e]));
                if some(&out) {
                    next.push((out, on.clone()));
                }
                rest = poly::clip_half(&rest, n, n.dot(o[e]));
            }
            if some(&rest) {
                let mut on = on;
                on.push(k);
                next.push((rest, on));
            }
        }
        out = next;
    }
    out
}

/// Splits a cell where two of the planes meet, so their order is the same all over each piece.
fn ordered(cell: Vec<V2>, planes: &[Plane]) -> Vec<Vec<V2>> {
    let mut out = vec![cell];
    for (i, p) in planes.iter().enumerate() {
        for q in &planes[i + 1..] {
            let n = v2(p.x - q.x, p.y - q.y);
            if n.len() < 1e-12 {
                continue;
            }
            let c = q.c - p.c;
            out = out
                .into_iter()
                .flat_map(|r| {
                    let side = |r: &[V2], n: V2, c: f64| poly::clip_half(r, n, c);
                    [side(&r, n, c), side(&r, -n, -c)]
                })
                .filter(|r| r.len() >= 3 && area(r) > EMPTY)
                .collect();
        }
    }
    out
}

/// Disjoint ascending intervals covering the same heights.
fn union(mut iv: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    iv.retain(|i| i.1 > i.0);
    iv.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = vec![];
    for i in iv {
        match out.last_mut() {
            Some(l) if i.0 <= l.1 => l.1 = l.1.max(i.1),
            _ => out.push(i),
        }
    }
    out
}

/// A hole of the wall itself: plan ring and heights.
type Hole = (Vec<V2>, f64, f64);

/// Plan area at the foot and volume that `cuts` take from a part, outside its own holes.
fn taken_from(part: Part, cuts: &[&Cut], holes: &[Hole]) -> (f64, f64) {
    let over: Vec<&[V2]> = cuts.iter().map(|c| &c.ring[..]).chain(holes.iter().map(|h| &h.0[..])).collect();
    let (mut foot, mut volume) = (0.0, 0.0);
    for (cell, on) in cells(part.ring, &over) {
        if on.first().is_none_or(|&k| k >= cuts.len()) {
            continue;
        }
        let mut planes = vec![part.lo, part.hi];
        for &k in &on {
            match cuts.get(k) {
                Some(c) => planes.extend([c.lo, c.hi]),
                None => planes.extend([Plane::flat(holes[k - cuts.len()].1), Plane::flat(holes[k - cuts.len()].2)]),
            }
        }
        for piece in ordered(cell, &planes) {
            let (a, p) = (area(&piece), centroid(&piece));
            let (lo, hi) = (part.lo.at(p), part.hi.at(p));
            let within = |z0: f64, z1: f64| (z0.max(lo), z1.min(hi));
            let (mut gone, mut open) = (vec![], vec![]);
            for &k in &on {
                match cuts.get(k) {
                    Some(c) => gone.push(within(c.lo.at(p), c.hi.at(p))),
                    None => open.push(within(holes[k - cuts.len()].1, holes[k - cuts.len()].2)),
                }
            }
            let len = |iv: &[(f64, f64)]| iv.iter().map(|i| i.1 - i.0).sum::<f64>();
            let gone = union(gone);
            if gone.first().is_some_and(|i| i.0 <= lo + Z_EPS) {
                foot += a;
            }
            let open = union(open);
            // both together less the openings: what the cuts take where wall stood
            let all = union(gone.iter().chain(&open).copied().collect());
            volume += a * (len(&all) - len(&open));
        }
    }
    (foot, volume)
}

/// Plan ring of an opening of a straight wall, over the whole thickness.
fn opening_ring(s: &Strip, o: &Opening) -> Vec<V2> {
    let v1 = s.offset0 + s.layers.iter().map(|l| l.thickness).sum::<f64>();
    let at = |u: f64, w: f64| s.a + s.dir() * u + s.normal() * w;
    let (u0, u1) = (o.along, o.along + o.width);
    ccw(vec![at(u0, s.offset0), at(u1, s.offset0), at(u1, v1), at(u0, v1)])
}

/// Joint fillers and the straight walls whose band comes near them: (filler, wall).
pub fn beside_fillers(strips: &[Strip], bulges: &[f64], fillers: &[Vec<V2>], tol: Tol) -> Vec<(usize, usize)> {
    if fillers.is_empty() {
        return vec![];
    }
    let whole = |s: &Strip| Opening { along: 0.0, width: s.length(), sill: 0.0, height: 0.0 };
    let boxes: Vec<Bbox> = strips.iter().map(|s| bbox_of(&opening_ring(s, &whole(s)), tol.length)).collect();
    let grid = BoxGrid::new(&boxes);
    let (mut out, mut near) = (vec![], vec![]);
    for (k, f) in fillers.iter().enumerate() {
        let b = bbox_of(f, tol.length);
        grid.query(&b, &mut near);
        let met = |i: &usize| {
            let a = &boxes[*i];
            a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
        };
        out.extend(near.iter().filter(|&&i| bulges.get(i).is_none_or(|b| *b == 0.0)).filter(|i| met(*i)).map(|&i| (k, i)));
    }
    out
}

/// The opening `o` of the straight wall `s` reaches into the plan `ring`.
pub fn reaches(s: &Strip, o: &Opening, ring: &[V2]) -> bool {
    let hole = opening_ring(s, o);
    let both = |p: Vec<V2>| {
        let r = poly::clip_convex(&p, &hole);
        if r.len() < 3 { 0.0 } else { area(&r) }
    };
    convex_parts(ring.to_vec()).into_iter().map(both).sum::<f64>() > TOUCH
}

/// What the opening `o` of the straight wall `from` takes from each layer of `other`.
pub fn opened(from: &Wall, o: &Opening, other: &Wall) -> Vec<Cut> {
    let ring = opening_ring(from.strip, o);
    let b = bbox_of(&ring, PAST);
    let bb = [v2(b[0], b[1]), v2(b[2], b[1]), v2(b[2], b[3]), v2(b[0], b[3])];
    let z = from.strip.base + o.sill;
    let hole = [Part { ring, lo: Plane::flat(z), hi: Plane::flat(z + o.height) }];
    let mut out = vec![];
    for (l, parts) in other.parts().iter().enumerate() {
        take(parts, l, &hole, from.id, &bb, &mut out);
    }
    out
}

/// By how much the full box of the opening `o`, its area times the thickness, is more than what
/// it takes from each layer of its own straight wall: the rest stands in other walls or in none.
pub fn displaced(wall: &Wall, o: &Opening) -> Vec<f64> {
    let s = wall.strip;
    let ring = opening_ring(s, o);
    let (z0, z1) = (s.base + o.sill, s.base + o.sill + o.height);
    let parts = wall.parts().into_iter().enumerate();
    parts
        .zip(&s.layers)
        .map(|((layer, parts), l)| {
            let face = match wall.tops.get(layer).and_then(Option::as_ref) {
                Some(t) => top::area_under(t, o.along, o.along + o.width, o.sill, o.sill + o.height),
                None => o.width * o.height,
            };
            let (lo, hi) = (Plane::flat(z0), Plane::flat(z1));
            let cut = Cut { layer, wall: wall.id, ring: ring.clone(), lo, hi, through: (false, false) };
            face * l.thickness - parts.into_iter().map(|p| taken_from(p, &[&cut], &[]).1).sum::<f64>()
        })
        .collect()
}

/// What the cuts take from each layer: plan area at the foot of the wall, and volume outside
/// the wall's own openings.
pub fn removed(wall: &Wall, cuts: &[Cut], openings: &[Opening]) -> Vec<(f64, f64)> {
    if cuts.is_empty() {
        return vec![(0.0, 0.0); wall.rings.len()];
    }
    let s = wall.strip;
    let ax = (wall.bulge != 0.0).then(|| ArcAxis::new(s.a, s.b, wall.bulge, Tol::default()).ok()).flatten();
    let wide = s.bounds().iter().fold(1.0f64, |m, o| m.max(o.abs())) * 2.0 + s.length();
    let holes: Vec<Hole> = openings
        .iter()
        .filter(|o| o.width > 0.0 && o.height > 0.0)
        .map(|o| {
            let ring = match &ax {
                Some(ax) => ax.opening_ring(o.along, o.width, 0.0, ax.radius + wide).to_vec(),
                None => opening_ring(s, o),
            };
            (ccw(ring), s.base + o.sill, s.base + o.sill + o.height)
        })
        .collect();
    wall.parts()
        .into_iter()
        .enumerate()
        .map(|(l, parts)| {
            let mine: Vec<&Cut> = cuts.iter().filter(|c| c.layer == l).collect();
            if mine.is_empty() {
                return (0.0, 0.0);
            }
            parts.into_iter().map(|p| taken_from(p, &mine, &holes)).fold((0.0, 0.0), |s, x| (s.0 + x.0, s.1 + x.1))
        })
        .collect()
}

/// Volume the cuts of a layer take from what `pieces` (convex) and the layer `rings` share
/// between `z0` and `z1`, inside `shape` where the layer is not a plain prism.
pub fn taken(
    rings: &[Vec<V2>],
    pieces: &[Vec<V2>],
    (z0, z1): (f64, f64),
    layer: usize,
    cuts: &[Cut],
    shape: Option<&Shape>,
) -> f64 {
    let mine: Vec<&Cut> = cuts.iter().filter(|c| c.layer == layer).collect();
    if mine.is_empty() || z1 <= z0 {
        return 0.0;
    }
    let mut sum = 0.0;
    for ring in rings {
        for part in convex_parts(ring.clone()) {
            for p in pieces {
                let r = poly::clip_convex(&part, p);
                if r.len() < 3 || area(&r) <= EMPTY {
                    continue;
                }
                let Some(s) = shape else {
                    sum += taken_from(Part { ring: r, lo: Plane::flat(z0), hi: Plane::flat(z1) }, &mine, &[]).1;
                    continue;
                };
                // what lies outside the heights is left out as a hole is
                let outside = [(r.clone(), z0 - FAR, z0), (r.clone(), z1, z1 + FAR)];
                let mut parts = vec![];
                s.parts(&r, &mut parts);
                sum += parts.into_iter().map(|p| taken_from(p, &mine, &outside).1).sum::<f64>();
            }
        }
    }
    sum
}

/// Outlines of `ring` less the plan `rings` cover: outer rings and holes, `ring` itself when
/// nothing is taken. Without `holes` a region that has one comes in convex pieces.
fn less(ring: &[V2], rings: &[Vec<V2>], holes: bool) -> Vec<Vec<V2>> {
    if !rings.iter().any(|c| {
        let r = poly::clip_convex(ring, c);
        r.len() >= 3 && area(&r).abs() > EMPTY
    }) {
        return vec![ring.to_vec()];
    }
    match poly::subtract(&[ring.to_vec()], rings) {
        Some(p) if holes || p.iter().all(|x| x.1.is_empty()) => p.into_iter().flat_map(|(outer, holes)| std::iter::once(outer).chain(holes)).collect(),
        // outlines that do not close, too: the same region in convex pieces
        _ => {
            let over: Vec<&[V2]> = rings.iter().map(|r| &r[..]).collect();
            convex_parts(ring.to_vec())
                .into_iter()
                .flat_map(|p| cells(p, &over))
                .filter(|c| c.1.is_empty())
                .map(|c| c.0)
                .collect()
        }
    }
}

/// Outlines of a layer ring at the height `z`, without holes: what the cuts of the layer leave there.
pub fn outline_at(ring: &[V2], layer: usize, cuts: &[Cut], z: f64) -> Vec<Vec<V2>> {
    let there: Vec<Vec<V2>> = cuts
        .iter()
        .filter(|c| c.layer == layer)
        .map(|c| {
            let r = poly::clip_half(&c.ring, v2(-c.hi.x, -c.hi.y), c.hi.c - z);
            poly::clip_half(&r, v2(c.lo.x, c.lo.y), z - c.lo.c)
        })
        .filter(|r| r.len() >= 3 && area(r) > EMPTY)
        .collect();
    less(ring, &there, false)
}

/// Outlines of a layer ring less the cuts through its whole height; the others are left to be
/// taken out of the body.
pub fn outline_through(ring: &[V2], layer: usize, cuts: &[Cut]) -> Vec<Vec<V2>> {
    let there: Vec<Vec<V2>> =
        cuts.iter().filter(|c| c.layer == layer && c.is_through()).map(|c| c.ring.clone()).collect();
    less(ring, &there, false)
}

/// A piece of a layer after its cuts: outlines (outer rings and holes), and the planes that end
/// it, `None` where it keeps the bottom or the top of the layer.
pub struct Rest {
    pub rings: Vec<Vec<V2>>,
    pub lo: Option<Plane>,
    pub hi: Option<Plane>,
}

/// The layer ring as pieces with nothing left to cut.
pub fn rest(ring: &[V2], layer: usize, cuts: &[Cut]) -> Vec<Rest> {
    let mine: Vec<&Cut> = cuts.iter().filter(|c| c.layer == layer).collect();
    let over: Vec<Vec<V2>> = mine.iter().map(|c| c.ring.clone()).collect();
    let mut out = vec![Rest { rings: less(ring, &over, true), lo: None, hi: None }];
    if mine.iter().all(|c| c.is_through()) {
        return out;
    }
    let refs: Vec<&[V2]> = over.iter().map(|r| &r[..]).collect();
    for part in convex_parts(ring.to_vec()) {
        for (cell, on) in cells(part, &refs) {
            if on.is_empty() {
                continue;
            }
            let planes: Vec<Plane> = on.iter().flat_map(|&k| [mine[k].lo, mine[k].hi]).collect();
            for piece in ordered(cell, &planes) {
                let p = centroid(&piece);
                let mut iv: Vec<&Cut> = on.iter().map(|&k| mine[k]).collect();
                iv.sort_by(|a, b| a.lo.at(p).total_cmp(&b.lo.at(p)));
                // the free heights between the cuts, from below
                let mut lo: Option<Option<Plane>> = Some(None);
                for c in iv {
                    let below = match lo {
                        Some(None) => !c.through.0,
                        Some(Some(l)) => c.lo.at(p) > l.at(p) + Z_EPS,
                        None => false,
                    };
                    if below {
                        out.push(Rest { rings: vec![piece.clone()], lo: lo.flatten(), hi: Some(c.lo) });
                    }
                    lo = match lo {
                        None => None,
                        _ if c.through.1 => None,
                        Some(Some(l)) if l.at(p) > c.hi.at(p) => Some(Some(l)),
                        _ => Some(Some(c.hi)),
                    };
                }
                if let Some(Some(l)) = lo {
                    out.push(Rest { rings: vec![piece], lo: Some(l), hi: None });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layered::Layer;

    fn strip(a: (f64, f64), b: (f64, f64), layers: &[f64], base: f64, height: f64) -> Strip {
        let total: f64 = layers.iter().sum();
        Strip {
            a: v2(a.0, a.1),
            b: v2(b.0, b.1),
            layers: layers.iter().map(|&t| Layer::new(t)).collect(),
            offset0: -total / 2.0,
            base,
            height,
        }
    }

    fn wall(id: i64, s: &Strip) -> Wall<'_> {
        let o = s.bounds();
        let at = |p: V2, k: usize| p + s.normal() * o[k];
        Wall {
            id,
            strip: s,
            bulge: 0.0,
            priority: s.layers.iter().map(|l| l.priority).collect(),
            rings: (0..s.layers.len()).map(|k| vec![vec![at(s.a, k), at(s.b, k), at(s.b, k + 1), at(s.a, k + 1)]]).collect(),
            tops: vec![None; s.layers.len()],
            foot: None,
        }
    }

    fn lost(walls: &[Wall], ops: &[Vec<Opening>]) -> Vec<f64> {
        let strips: Vec<Strip> = walls.iter().map(|w| w.strip.clone()).collect();
        let p = pairs(&strips, &[], Tol::default());
        let c = cuts(walls, &p);
        walls
            .iter()
            .zip(&c)
            .enumerate()
            .map(|(i, (w, c))| removed(w, c, ops.get(i).map_or(&[][..], |o| o)).iter().map(|r| r.1).sum())
            .collect()
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} is not {b}");
    }

    #[test]
    fn the_wall_drawn_first_stays_and_the_other_loses_the_square() {
        let (a, b) = (strip((0.0, 0.0), (8.0, 0.0), &[0.2], 0.0, 3.0), strip((4.0, -5.0), (4.0, 5.0), &[0.2], 0.0, 3.0));
        let l = lost(&[wall(1, &a), wall(2, &b)], &[]);
        near(l[0], 0.0);
        near(l[1], 0.04 * 3.0);
    }

    #[test]
    fn layers_share_every_point_once_and_make_one_prism() {
        let (a, b) = (strip((0.0, 0.0), (8.0, 0.0), &[0.1, 0.2], 0.0, 3.0), strip((4.0, -5.0), (4.0, 5.0), &[0.1, 0.2], 0.0, 3.0));
        let (mut x, mut y) = (wall(1, &a), wall(2, &b));
        // the second layer of each wall is the core: core over finish, then the first wall
        x.priority = vec![5, 1];
        y.priority = vec![5, 1];
        let l = lost(&[x, y], &[]);
        near(l[0], 0.1 * 0.2 * 3.0);
        near(l[0] + l[1], 0.09 * 3.0);
        let c = cuts(&[wall(1, &a), wall(2, &b)], &[(0, 1)]);
        assert_eq!(c[1].len(), 2, "one prism for each layer cut: {:?}", c[1]);
    }

    #[test]
    fn only_the_height_both_have_is_cut() {
        let (a, b) = (strip((0.0, 0.0), (8.0, 0.0), &[0.2], 0.5, 1.5), strip((4.0, -5.0), (4.0, 5.0), &[0.2], 0.0, 3.0));
        // the taller one stays although it was drawn later
        let l = lost(&[wall(1, &a), wall(2, &b)], &[]);
        near(l[0], 0.04 * 1.5);
        near(l[1], 0.0);
        // the lower one stays by its priority: the taller keeps what is under and over it
        let (mut x, mut y) = (wall(1, &a), wall(2, &b));
        (x.priority, y.priority) = (vec![1], vec![2]);
        let c = cuts(&[x, y], &[(0, 1)]);
        assert_eq!(c[1][0].through, (false, false));
        let y = wall(2, &b);
        near(removed(&y, &c[1], &[])[0].1, 0.04 * 1.5);
        near(removed(&y, &c[1], &[])[0].0, 0.0);
        let r = rest(&y.rings[0][0], 0, &c[1]);
        assert_eq!((r.len(), r[0].rings.len()), (3, 2), "both sides, under and over");
        assert_eq!(outline_at(&y.rings[0][0], 0, &c[1], 0.2).len(), 1);
        assert_eq!(outline_at(&y.rings[0][0], 0, &c[1], 1.2).len(), 2);
        near(taken(&y.rings[0], &[vec![v2(3.0, -0.1), v2(5.0, -0.1), v2(5.0, 0.0), v2(3.0, 0.0)]], (0.0, 1.0), 0, &c[1], None), 0.02 * 0.5);
    }

    #[test]
    fn three_walls_through_a_point_share_it_once() {
        let s = [
            strip((-4.0, 0.0), (4.0, 0.0), &[0.2], 0.0, 3.0),
            strip((0.0, -4.0), (0.0, 4.0), &[0.3], 0.0, 3.0),
            strip((-3.0, -3.0), (3.0, 3.0), &[0.24], 0.0, 3.0),
        ];
        let w: Vec<Wall> = s.iter().enumerate().map(|(i, s)| wall(i as i64 + 1, s)).collect();
        let l = lost(&w, &[]);
        let r: Vec<&Vec<V2>> = w.iter().map(|w| &w.rings[0][0]).collect();
        let both = |a: &[V2], b: &[V2]| poly::clip_convex(a, b);
        let (ab, ac, bc) = (both(r[0], r[1]), both(r[0], r[2]), both(r[1], r[2]));
        let abc = area(&both(&ab, r[2]));
        let twice = [&ab, &ac, &bc].iter().map(|r| area(r)).sum::<f64>() - abc;
        near(l.iter().sum::<f64>(), twice * 3.0);
    }

    #[test]
    fn an_opening_in_the_cut_is_not_taken_twice() {
        let (a, b) = (strip((0.0, 0.0), (8.0, 0.0), &[0.2], 0.0, 3.0), strip((4.0, -5.0), (4.0, 5.0), &[0.2], 0.0, 3.0));
        let o = Opening { along: 5.0, width: 1.0, sill: 1.0, height: 1.0 };
        let l = lost(&[wall(1, &a), wall(2, &b)], &[vec![], vec![o]]);
        // half of the square lies in the opening, one metre high
        near(l[1], 0.04 * 3.0 - 0.02 * 1.0);
    }

    #[test]
    fn sloping_tops_cut_to_the_lower_of_both() {
        let (a, b) = (strip((0.0, 0.0), (8.0, 0.0), &[0.2], 0.0, 4.0), strip((4.0, -5.0), (4.0, 5.0), &[0.2], 0.0, 3.0));
        let (mut x, mut y) = (wall(1, &a), wall(2, &b));
        x.tops = vec![Some(vec![(0.0, 2.0), (8.0, 4.0)])];
        y.tops = vec![Some(vec![(0.0, 3.5), (5.0, 3.0), (10.0, 3.5)])];
        // over the square: 3 + (x - 4)/4 and 3 + |y|/10
        let n = 400;
        let mut want = 0.0;
        for i in 0..n {
            for k in 0..n {
                let (u, v) = ((i as f64 + 0.5) / n as f64 * 0.2 - 0.1, (k as f64 + 0.5) / n as f64 * 0.2 - 0.1);
                want += (3.0 + u / 4.0).min(3.0 + v.abs() / 10.0) * 0.04 / (n * n) as f64;
            }
        }
        let l = lost(&[x, y], &[]);
        assert!((l[0] + l[1] - want).abs() < 1e-7, "{l:?}, {want}");
    }

    #[test]
    fn a_curved_wall_is_cut_like_a_straight_one() {
        let (a, b) = (strip((0.0, 0.0), (8.0, 0.0), &[0.2], 0.0, 3.0), strip((4.0, -5.0), (4.0, 5.0), &[0.2], 0.0, 3.0));
        let ax = ArcAxis::new(a.a, a.b, 0.3, Tol::default()).unwrap();
        let n = 64;
        let at = |k: usize, o: f64| {
            let p = ax.point_at(ax.length() * k as f64 / n as f64);
            ax.center + (p - ax.center) * (ax.radius_at(o) / ax.radius)
        };
        let ring: Vec<V2> = (0..=n).map(|k| at(k, -0.1)).chain((0..=n).rev().map(|k| at(k, 0.1))).collect();
        assert_eq!(pairs(&[a.clone(), b.clone()], &[0.3, 0.0], Tol::default()), [(0, 1)]);
        let mut x = wall(2, &a);
        (x.bulge, x.rings) = (0.3, vec![vec![ring.clone()]]);
        let y = wall(1, &b);
        let want = area(&poly::clip_convex(&ring, &ccw(y.rings[0][0].clone()))).abs() * 3.0;
        let c = cuts(&[x, y], &[(0, 1)]);
        let mut x = wall(2, &a);
        (x.bulge, x.rings) = (0.3, vec![vec![ring]]);
        near(removed(&x, &c[0], &[])[0].1, want);
        assert!(c[1].is_empty() && want > 0.1);
    }

    #[test]
    fn walls_that_meet_or_pass_over_each_other_are_no_pair() {
        let run = strip((0.0, 0.0), (8.0, 0.0), &[0.2], 0.0, 3.0);
        for o in [
            strip((4.0, 0.0), (4.0, 5.0), &[0.2], 0.0, 3.0),
            strip((8.0, 0.0), (8.0, 5.0), &[0.2], 0.0, 3.0),
            strip((4.0, -5.0), (4.0, 5.0), &[0.2], 3.0, 3.0),
            strip((0.0, 0.001), (8.0, -0.001), &[0.2], 0.0, 3.0),
        ] {
            assert!(pairs(&[run.clone(), o.clone()], &[], Tol::default()).is_empty(), "{o:?}");
        }
        // the axis runs through but the finished outline ends at the face
        let t = strip((4.0, -0.05), (4.0, 5.0), &[0.2], 0.0, 3.0);
        let mut w = wall(2, &t);
        w.rings = vec![vec![vec![v2(3.9, 0.1), v2(4.1, 0.1), v2(4.1, 5.0), v2(3.9, 5.0)]]];
        assert_eq!(pairs(&[run.clone(), t.clone()], &[], Tol::default()), [(0, 1)]);
        assert!(cuts(&[wall(1, &run), w], &[(0, 1)]).iter().all(Vec::is_empty));
    }

    /// A wall that ends at one end of a crossing wall changes the joint of that wall only, and
    /// the wall crossed far away reads it.
    #[test]
    fn a_crossing_reads_the_joints_of_both_walls() {
        let all = [
            strip((0.0, 0.0), (20.0, 0.0), &[0.2], 0.0, 3.0),
            strip((15.0, -5.0), (15.0, 5.0), &[0.2], 0.0, 3.0),
            strip((0.0, 0.0), (0.0, 4.0), &[0.2], 0.0, 3.0),
            strip((15.0, 5.0), (19.0, 5.0), &[0.2], 0.0, 3.0),
            strip((40.0, 0.0), (44.0, 0.0), &[0.2], 0.0, 3.0),
        ];
        let boxes: Vec<(i64, Bbox)> = all.iter().enumerate().map(|(i, s)| (i as i64, bbox_of(&[s.a, s.b], 0.2))).collect();
        let run = |keep: &[i64]| {
            let of = |ids: &[i64]| Ok::<_, ()>((ids.iter().map(|&i| all[i as usize].clone()).collect(), vec![0.0; ids.len()]));
            let (k, a) = reach(&boxes, keep.iter().copied().collect(), Tol::default(), of).unwrap();
            (k.into_iter().collect::<Vec<_>>(), a.into_iter().collect::<Vec<_>>())
        };
        assert_eq!(run(&[0, 2]), (vec![0, 1, 2], vec![0, 1, 2, 3]));
        assert_eq!(run(&[2]), (vec![2], vec![0, 2]));
        assert_eq!(run(&[4]), (vec![4], vec![4]));
    }

    #[test]
    fn a_cut_is_a_closed_body() {
        let c = Cut {
            layer: 0,
            wall: 1,
            ring: vec![v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)],
            lo: Plane::flat(1.0),
            hi: Plane { c: 2.0, x: 1.0, y: 0.0 },
            through: (false, false),
        };
        near(c.mesh().volume(), 1.5);
    }
}
