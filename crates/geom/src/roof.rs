// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Roofs. From an outline, a weighted straight skeleton (each edge is a plane with its own
//! slope; an edge without slope is a vertical gable): the wavefront moves edges inward with edge-collapse
//! and split events (a reflex vertex hits an edge). Simultaneous events
//! are processed as a batch with a tolerance; collinear edges of equal slope merge, and for different slopes
//! a vertical step (a zero-speed edge) that grows with the front is inserted between them; a slope that comes onto the
//! line of a gable runs on over it; a "spike" (opposing edges on one line) becomes a ridge.
//! Where the overhang turns an edge over (a slit narrower than two overhangs), the eave zone is traced outward from the walls.
//! Mansard: slopes change at the break height (or a flat deck). Extrusion roof: a profile
//! (u, z) in a vertical plane along a→b, swept to the left by the depth.
//! Quantities are exact: face area from the polygon, volume under the roof Σ plan·z(centre),
//! layer volume = true area × thickness (a sheet, with vertical ends).

use std::collections::HashMap;

use crate::math::{v2, v3, V2, V3};
use crate::mesh::Mesh;
use crate::poly;

#[derive(Debug, Clone, PartialEq)]
pub enum RoofError {
    TooFewPoints,
    BadSlope {
        edge: usize,
    },
    /// Adjacent collinear edges with different slopes.
    CollinearSlopes {
        edge: usize,
    },
    NoSlopedEdge,
    SelfIntersecting,
    /// The skeleton did not converge (degenerate input).
    Stuck,
    /// The same with gable ends: the sloped edges do not reach over the whole plan.
    Uncovered,
    BadProfile,
    /// An edge overhang that is negative or not a number.
    BadOverhang,
}

impl RoofError {
    /// What went wrong and what to change, in words for a person or for the AI.
    pub fn explain(&self) -> String {
        match self {
            RoofError::TooFewPoints => "the outline needs at least 3 different corner points and one slope per edge (the slope list must be as long as the corner list)".into(),
            RoofError::BadSlope { edge } => format!("the slope of edge {edge} must be above 0 and below 89 degrees; leave the slope out (null) for a gable end"),
            RoofError::CollinearSlopes { edge } => format!("edge {edge} continues the previous edge in a straight line with another slope that cannot be joined; give both edges the same slope or move a corner"),
            RoofError::NoSlopedEdge => "every edge is a gable end; give at least one edge a slope".into(),
            RoofError::SelfIntersecting => "the outline crosses or touches itself; list the corners once, in order around the building, without repeated points, and make sure no edge crosses another".into(),
            RoofError::Stuck => "the roof shape could not be solved for this outline; remove edges shorter than 5 cm and corners that lie almost on a straight line, or split the building into two roofs".into(),
            RoofError::Uncovered => "the roof shape could not be solved for this outline: the edges with a slope do not reach over the whole plan; give another edge a slope instead of a gable end, or split the building into two roofs".into(),
            RoofError::BadProfile => "the profile needs at least 2 points with growing distance, a depth above 0 and two different end points".into(),
            RoofError::BadOverhang => "an overhang must be a number, 0 or more".into(),
        }
    }
}

/// Roof from an outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    /// Outline along the bearing lines (walls), either winding direction.
    pub ring: Vec<V2>,
    /// Slope of each edge i (ring[i]→ring[i+1]) in degrees; None is a gable.
    pub slopes: Vec<Option<f64>>,
    /// Elevation of the roof planes above the bearing line.
    pub base_z: f64,
    /// Horizontal overhang (for the edge with the largest run; steeper edges get proportionally less).
    pub overhang: f64,
    /// Mansard: (break height above base_z, upper slope in degrees; None is a flat deck).
    pub mansard: Option<(f64, Option<f64>)>,
}

/// Extruded roof: profile (u, z) over segment a→b, swept to the left by `depth`.
#[derive(Clone, Debug, PartialEq)]
pub struct Extrusion {
    pub a: V2,
    pub b: V2,
    pub profile: Vec<(f64, f64)>,
    pub depth: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoofFace {
    /// Face vertices (roof top), counter-clockwise in plan for sloped faces.
    pub pts: Vec<V3>,
    /// Sloped (roof) or vertical (gable).
    pub sloped: bool,
    pub edge: usize,
    pub phase: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineKind {
    Eave,
    Ridge,
    Hip,
    Valley,
    /// Edge above a gable.
    Rake,
    /// Mansard break.
    Break,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofLine {
    pub a: V3,
    pub b: V3,
    pub kind: LineKind,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct RoofQty {
    pub plan_area: f64,
    /// True roof area (sloped faces).
    pub area: f64,
    /// Volume between the roof and the eaves plane.
    pub volume_under: f64,
    /// Gable area (vertical faces).
    pub gable_area: f64,
    pub ridge: f64,
    pub hip: f64,
    pub valley: f64,
    pub eave: f64,
    pub rake: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Roof {
    pub faces: Vec<RoofFace>,
    pub lines: Vec<RoofLine>,
    /// Eaves elevation (roof bottom).
    pub eave_z: f64,
}

// ---------- skeleton ----------

#[derive(Clone, Copy, Debug)]
struct Edge {
    n: V2,
    c: f64,
    s: f64,
    key: usize,
}

impl Edge {
    fn dir(&self) -> V2 {
        v2(self.n.y, -self.n.x)
    }
    fn dist(&self, p: V2, t: f64) -> f64 {
        self.n.dot(p) - self.c - self.s * t
    }
}

#[derive(Clone, Copy, Debug)]
struct Vx {
    p: V2,
    vel: Option<V2>,
    ein: usize,
    eout: usize,
    start: V3,
}

struct Front {
    edges: Vec<Edge>,
    vs: Vec<Vx>,
    lavs: Vec<Vec<usize>>,
    t: f64,
    z0: f64,
    segs: Vec<(V3, V3, usize)>,
    eps: f64,
    /// Key of the next step edge made while the front runs.
    next_key: usize,
}

/// Same direction, different speed: two edges on one line that must not share a vertex.
fn uneven(a: &Edge, b: &Edge) -> bool {
    a.n.cross(b.n).abs() < 1e-12 && a.n.dot(b.n) > 0.0 && (a.s - b.s).abs() > 1e-9
}

/// Vertical step through `p` between two edges on one line, from the faster front to the slower one.
fn step_edge(p: V2, normal: V2, first_is_faster: bool, key: usize) -> Edge {
    let d = if first_is_faster { -normal } else { normal };
    let n = v2(-d.y, d.x);
    Edge {
        n,
        c: n.dot(p),
        s: 0.0,
        key,
    }
}

/// No two edges of the ring cross or touch, neighbours aside.
fn ring_is_simple(r: &[V2]) -> bool {
    let m = r.len();
    (0..m).all(|i| {
        (i + 1..m).all(|j| {
            j == i + 1
                || (i == 0 && j == m - 1)
                || !crate::predicates::segments_meet(r[i], r[(i + 1) % m], r[j], r[(j + 1) % m])
        })
    })
}

fn velocity(a: &Edge, b: &Edge) -> Option<V2> {
    let det = a.n.cross(b.n);
    if det.abs() < 1e-12 {
        return (a.n.dot(b.n) > 0.0).then_some(a.n * a.s);
    }
    Some(v2(
        (a.s * b.n.y - b.s * a.n.y) / det,
        (a.n.x * b.s - b.n.x * a.s) / det,
    ))
}

fn meet(a: &Edge, b: &Edge, t: f64) -> Option<V2> {
    let det = a.n.cross(b.n);
    if det.abs() < 1e-12 {
        return None;
    }
    let (ca, cb) = (a.c + a.s * t, b.c + b.s * t);
    Some(v2(
        (ca * b.n.y - cb * a.n.y) / det,
        (a.n.x * cb - b.n.x * ca) / det,
    ))
}

impl Front {
    fn at(&self, p: V2) -> V3 {
        v3(p.x, p.y, self.z0 + self.t)
    }

    fn emit(&mut self, a: V3, b: V3, key: usize) {
        if (a - b).len() > self.eps {
            self.segs.push((a, b, key));
        }
    }

    fn new_vx(&mut self, p: V2, ein: usize, eout: usize) -> usize {
        let (a, b) = (self.edges[ein], self.edges[eout]);
        let p = match meet(&a, &b, self.t) {
            Some(q) if (q - p).len() < 1e3 * self.eps.max(1e-9) => q,
            _ => p,
        };
        self.vs.push(Vx {
            p,
            vel: velocity(&a, &b),
            ein,
            eout,
            start: self.at(p),
        });
        self.vs.len() - 1
    }

    /// Length of the front edge that starts at vertex `u` and ends at `w` (negative when turned over).
    fn edge_len(&self, u: usize, w: usize) -> f64 {
        let d = self.edges[self.vs[u].eout].dir();
        d.dot(self.vs[w].p - self.vs[u].p)
    }

    /// The eave zone below the wall line, traced outward from the wall line at time `tt` to time 0:
    /// an edge that shrinks to nothing on the way out has its eave start there, and where the
    /// overhangs of a slit meet, its two sides stop at a valley. Returns the front at `tt`;
    /// None (with no traces left) when the outline at the wall line is not simple.
    fn unfold_eaves(&mut self, tt: f64) -> Option<Vec<usize>> {
        let front = self.trace_eaves(tt);
        if front.is_none() {
            self.segs.clear();
            self.vs.clear();
            self.lavs.clear();
            self.t = 0.0;
        }
        front
    }

    fn trace_eaves(&mut self, tt: f64) -> Option<Vec<usize>> {
        let m = self.edges.len();
        let tol = self.eps * 10.0;
        self.t = tt;
        let walls: Vec<V2> = (0..m)
            .map(|i| meet(&self.edges[(i + m - 1) % m], &self.edges[i], tt))
            .collect::<Option<_>>()?;
        if !ring_is_simple(&walls)
            || (0..m).any(|i| self.edges[i].dir().dot(walls[(i + 1) % m] - walls[i]) <= tol)
        {
            return None;
        }
        let mut lav: Vec<usize> = (0..m)
            .map(|i| self.new_vx(walls[i], (i + m - 1) % m, i))
            .collect();
        loop {
            let n = lav.len();
            if n < 3 {
                return None;
            }
            // the first edge to vanish on the way out
            let mut first: Option<(f64, usize)> = None;
            for i in 0..n {
                let (a, b) = (lav[i], lav[(i + 1) % n]);
                let (va, vb) = (self.vs[a].vel?, self.vs[b].vel?);
                let r = self.edges[self.vs[a].eout].dir().dot(vb - va);
                if r > 1e-12 {
                    let dt = self.edge_len(a, b).max(0.0) / r;
                    if first.is_none_or(|f| dt < f.0) {
                        first = Some((dt, i));
                    }
                }
            }
            let Some((dt, i)) = first.filter(|f| f.0 < self.t) else {
                break;
            };
            self.lavs = vec![lav.clone()];
            self.advance(self.t - dt);
            lav.rotate_left(i);
            let (a, b) = (lav[0], lav[1]);
            self.end_vx(a);
            self.end_vx(b);
            lav.drain(..2);
            let (mut ein, mut eout) = (self.vs[a].ein, self.vs[b].eout);
            let mut p = (self.vs[a].p + self.vs[b].p) * 0.5;
            if velocity(&self.edges[ein], &self.edges[eout]).is_none() {
                // the two sides of a slit meet: a valley up to the nearer mouth corner
                let (&next, &prev) = (lav.first()?, lav.last()?);
                let (pp, pn) = (self.vs[prev].p, self.vs[next].p);
                let (lp, ln) = ((pp - p).len(), (pn - p).len());
                let q = if lp <= ln { pp } else { pn };
                for e in [ein, eout] {
                    let key = self.edges[e].key;
                    self.emit(self.at(p), self.at(q), key);
                }
                if ln <= lp + tol {
                    self.end_vx(next);
                    eout = self.vs[next].eout;
                    lav.remove(0);
                }
                if lp <= ln + tol {
                    self.end_vx(prev);
                    ein = self.vs[prev].ein;
                    lav.pop()?;
                }
                p = q;
            }
            let (e0, e1) = (self.edges[ein], self.edges[eout]);
            if uneven(&e0, &e1) {
                return None;
            }
            velocity(&e0, &e1)?;
            lav.push(self.new_vx(p, ein, eout));
        }
        self.lavs = vec![lav.clone()];
        self.advance(0.0);
        self.lavs.clear();
        let eaves: Vec<V2> = lav.iter().map(|&v| self.vs[v].p).collect();
        let n = lav.len();
        if !ring_is_simple(&eaves) || (0..n).any(|i| self.edge_len(lav[i], lav[(i + 1) % n]) < -tol)
        {
            return None;
        }
        for i in 0..n {
            self.end_vx(lav[i]);
            let key = self.edges[self.vs[lav[i]].eout].key;
            self.emit(self.at(eaves[i]), self.at(eaves[(i + 1) % n]), key);
        }
        self.t = tt;
        Some(
            (0..m)
                .map(|i| self.new_vx(walls[i], (i + m - 1) % m, i))
                .collect(),
        )
    }

    /// Two edges of different speed that came onto one line: a slope runs on over a gable or a step
    /// (which ends there with a level top); between two slopes a vertical step starts to grow.
    fn align_once(&mut self) -> bool {
        for l in 0..self.lavs.len() {
            let n = self.lavs[l].len();
            if n < 3 {
                continue;
            }
            for i in 0..n {
                let v = self.lavs[l][i];
                let x = self.vs[v];
                let (a, b) = (self.edges[x.ein], self.edges[x.eout]);
                if !uneven(&a, &b) {
                    continue;
                }
                self.end_vx(v);
                if a.s == 0.0 || b.s == 0.0 {
                    let j = if a.s == 0.0 {
                        (i + n - 1) % n
                    } else {
                        (i + 1) % n
                    };
                    let far = self.lavs[l][j];
                    let y = self.vs[far];
                    self.end_vx(far);
                    for key in [a.key, b.key] {
                        self.emit(self.at(x.p), self.at(y.p), key);
                    }
                    let w = if a.s == 0.0 {
                        self.new_vx(y.p, y.ein, x.eout)
                    } else {
                        self.new_vx(y.p, x.ein, y.eout)
                    };
                    self.lavs[l][j] = w;
                    self.lavs[l].remove(i);
                } else {
                    let step = step_edge(x.p, a.n, a.s > b.s, self.next_key);
                    self.next_key += 2;
                    self.edges.push(step);
                    let k = self.edges.len() - 1;
                    let start = self.new_vx(x.p, x.ein, k);
                    let end = self.new_vx(x.p, k, x.eout);
                    self.lavs[l][i] = start;
                    self.lavs[l].insert(i + 1, end);
                }
                return true;
            }
        }
        false
    }

    fn end_vx(&mut self, v: usize) {
        let x = self.vs[v];
        let e = self.at(x.p);
        let (ki, ko) = (self.edges[x.ein].key, self.edges[x.eout].key);
        self.emit(x.start, e, ki);
        self.emit(x.start, e, ko);
    }

    fn finalize(&mut self, l: usize) {
        let lav = std::mem::take(&mut self.lavs[l]);
        for &v in &lav {
            self.end_vx(v);
        }
        if lav.len() >= 2 {
            for i in 0..lav.len() {
                let (u, w) = (lav[i], lav[(i + 1) % lav.len()]);
                let (a, b) = (self.at(self.vs[u].p), self.at(self.vs[w].p));
                let k = self.edges[self.vs[u].eout].key;
                self.emit(a, b, k);
            }
        }
    }

    fn lav_area(&self, l: usize) -> f64 {
        let r: Vec<V2> = self.lavs[l].iter().map(|&v| self.vs[v].p).collect();
        poly::area(&r)
    }

    /// Next event after t: (time, whether it is a split).
    fn next_event(&self) -> Option<f64> {
        let mut best: Option<f64> = None;
        let mut take = |t: f64| {
            if t.is_finite() && t >= self.t - self.eps {
                best = Some(best.map_or(t, |b: f64| b.min(t)));
            }
        };
        for lav in &self.lavs {
            let n = lav.len();
            for i in 0..n {
                let (a, b) = (&self.vs[lav[i]], &self.vs[lav[(i + 1) % n]]);
                let (Some(va), Some(vb)) = (a.vel, b.vel) else {
                    take(self.t);
                    continue;
                };
                let d = self.edges[a.eout].dir();
                let f0 = d.dot(b.p - a.p);
                let r = d.dot(vb - va);
                if r < -1e-12 {
                    take(self.t + f0.max(0.0) / -r);
                }
            }
            for i in 0..n {
                let v = &self.vs[lav[i]];
                let Some(vel) = v.vel else { continue };
                let (din, dout) = (self.edges[v.ein].dir(), self.edges[v.eout].dir());
                if din.cross(dout) >= -1e-12 {
                    continue;
                }
                for j in 0..n {
                    let (a, b) = (lav[j], lav[(j + 1) % n]);
                    let e = self.edges[self.vs[a].eout];
                    if a == lav[i] || b == lav[i] {
                        continue;
                    }
                    let g0 = e.dist(v.p, self.t);
                    let g1 = e.n.dot(vel) - e.s;
                    if g1 >= -1e-12 || g0 < -self.eps {
                        continue;
                    }
                    let tau = g0.max(0.0) / -g1;
                    let x = v.p + vel * tau;
                    let (pa, pb) = (self.vs[a], self.vs[b]);
                    let (Some(va), Some(vb)) = (pa.vel, pb.vel) else {
                        continue;
                    };
                    let (qa, qb) = (pa.p + va * tau, pb.p + vb * tau);
                    let d = e.dir();
                    let s = d.dot(x - qa);
                    if s >= -self.eps && s <= d.dot(qb - qa) + self.eps {
                        take(self.t + tau);
                    }
                }
            }
        }
        best
    }

    fn advance(&mut self, t: f64) {
        let dt = t - self.t;
        for lav in &self.lavs {
            for &v in lav {
                if let Some(vel) = self.vs[v].vel {
                    self.vs[v].p = self.vs[v].p + vel * dt;
                }
            }
        }
        self.t = t;
    }

    /// A single split, if the reflex vertex lies on another edge.
    fn split_once(&mut self) -> bool {
        for l in 0..self.lavs.len() {
            let lav = self.lavs[l].clone();
            let n = lav.len();
            if n < 3 {
                continue;
            }
            for i in 0..n {
                let v = self.vs[lav[i]];
                let (din, dout) = (self.edges[v.ein].dir(), self.edges[v.eout].dir());
                if din.cross(dout) >= -1e-12 {
                    continue;
                }
                for j in 0..n {
                    let (a, b) = (lav[j], lav[(j + 1) % n]);
                    if a == lav[i] || b == lav[i] {
                        continue;
                    }
                    let ek = self.vs[a].eout;
                    let e = self.edges[ek];
                    if e.dist(v.p, self.t).abs() > self.eps * 10.0 {
                        continue;
                    }
                    // a diverging vertex (at the start of a growing step) does not split the edge
                    if v.vel.is_some_and(|w| e.n.dot(w) - e.s >= -1e-12) {
                        continue;
                    }
                    let d = e.dir();
                    let s = d.dot(v.p - self.vs[a].p);
                    if s < -self.eps * 10.0
                        || s > d.dot(self.vs[b].p - self.vs[a].p) + self.eps * 10.0
                    {
                        continue;
                    }
                    self.end_vx(lav[i]);
                    let v1 = self.new_vx(v.p, ek, v.eout);
                    let v2_ = self.new_vx(v.p, v.ein, ek);
                    // lav: … a → b … prev → v → next …
                    let rot = |k: usize| (0..n).map(|q| lav[(k + q) % n]).collect::<Vec<_>>();
                    let from_v = rot(i); // v, next, …, a, b, …, prev
                    let ja = from_v.iter().position(|&x| x == a).unwrap();
                    let mut l1 = vec![v1];
                    l1.extend_from_slice(&from_v[1..=ja]); // v1 → next … a
                    let mut l2 = vec![v2_];
                    l2.extend_from_slice(&from_v[ja + 1..]); // v2 → b … prev
                                                             // winding order: l2 starts at v2, its incoming edge is v.ein from prev
                    let l2: Vec<usize> = {
                        let mut r = l2[1..].to_vec();
                        r.push(v2_);
                        r
                    };
                    self.lavs[l] = l1;
                    self.lavs.push(l2);
                    return true;
                }
            }
        }
        false
    }

    /// Collapsed edges, spikes and degenerate outlines.
    fn cleanup(&mut self) -> bool {
        let mut changed = false;
        for l in 0..self.lavs.len() {
            let n = self.lavs[l].len();
            if n == 0 {
                continue;
            }
            if n < 3 || self.lav_area(l).abs() < self.eps * self.eps.sqrt() {
                self.finalize(l);
                changed = true;
                continue;
            }
            for i in 0..n {
                let (a, b) = (self.lavs[l][i], self.lavs[l][(i + 1) % n]);
                if (self.vs[a].p - self.vs[b].p).len() <= self.eps * 10.0 {
                    // a growing zero-length step is not a collapsed edge
                    if let (Some(va), Some(vb)) = (self.vs[a].vel, self.vs[b].vel) {
                        if self.edges[self.vs[a].eout].dir().dot(vb - va) > 1e-12 {
                            continue;
                        }
                    }
                    self.end_vx(a);
                    self.end_vx(b);
                    let m = (self.vs[a].p + self.vs[b].p) * 0.5;
                    let w = self.new_vx(m, self.vs[a].ein, self.vs[b].eout);
                    let lav = &mut self.lavs[l];
                    lav[i] = w;
                    lav.remove((i + 1) % n);
                    return true;
                }
            }
            for i in 0..n {
                let v = self.lavs[l][i];
                if self.vs[v].vel.is_some() {
                    continue;
                }
                // spike: opposing edges on one line; a ridge runs to the nearest neighbour
                let prev = self.lavs[l][(i + n - 1) % n];
                let next = self.lavs[l][(i + 1) % n];
                let (pv, pp, pn) = (self.vs[v].p, self.vs[prev].p, self.vs[next].p);
                let near_prev = (pp - pv).len() <= (pn - pv).len();
                let x = self.vs[v];
                self.end_vx(v);
                let tip = self.at(pv);
                let (ki, ko) = (self.edges[x.ein].key, self.edges[x.eout].key);
                if near_prev {
                    self.emit(tip, self.at(pp), ki);
                    self.emit(tip, self.at(pp), ko);
                    self.end_vx(prev);
                    let w = self.new_vx(pp, self.vs[prev].ein, x.eout);
                    let lav = &mut self.lavs[l];
                    lav[(i + n - 1) % n] = w;
                    lav.remove(i);
                } else {
                    self.emit(tip, self.at(pn), ki);
                    self.emit(tip, self.at(pn), ko);
                    self.end_vx(next);
                    let w = self.new_vx(pn, x.ein, self.vs[next].eout);
                    let lav = &mut self.lavs[l];
                    lav[(i + 1) % n] = w;
                    lav.remove(i);
                }
                return true;
            }
        }
        self.lavs.retain(|l| !l.is_empty());
        changed
    }

    fn settle(&mut self) {
        for _ in 0..100_000 {
            if !(self.align_once() || self.split_once() || self.cleanup()) {
                break;
            }
        }
    }

    fn run_until(&mut self, stop: Option<f64>, guard: usize) -> Result<(), RoofError> {
        self.settle();
        for _ in 0..guard {
            if self.lavs.is_empty() {
                return Ok(());
            }
            let Some(t) = self.next_event() else {
                return Err(RoofError::Stuck);
            };
            if let Some(s) = stop {
                if t >= s - self.eps {
                    self.advance(s);
                    self.settle();
                    return Ok(());
                }
            }
            self.advance(t.max(self.t));
            self.settle();
        }
        Err(RoofError::Stuck)
    }
}

/// Canonical outline form: counter-clockwise, no duplicates; collinear edges of equal slope merged.
type Edges = (Vec<V2>, Vec<Option<f64>>, Vec<Option<f64>>);

fn normalize(ring: &[V2], slopes: &[Option<f64>], eaves: &[Option<f64>]) -> Result<Edges, RoofError> {
    if ring.len() < 3 || slopes.len() != ring.len() {
        return Err(RoofError::TooFewPoints);
    }
    for (i, s) in slopes.iter().enumerate() {
        if let Some(s) = s {
            if !(s.is_finite() && *s > 0.0 && *s < 89.0) {
                return Err(RoofError::BadSlope { edge: i });
            }
        }
    }
    let n = ring.len();
    let eave = |i: usize| eaves.get(i).copied().flatten();
    let (mut r, mut sl, mut oh): Edges = if poly::area(ring) < 0.0 {
        // reversal: new edge j is old edge n−2−j
        (
            (0..n).map(|j| ring[n - 1 - j]).collect(),
            (0..n).map(|j| slopes[(2 * n - 2 - j) % n]).collect(),
            (0..n).map(|j| eave((2 * n - 2 - j) % n)).collect(),
        )
    } else {
        (ring.to_vec(), slopes.to_vec(), (0..n).map(eave).collect())
    };
    let scale = r.iter().map(|p| p.len()).fold(1.0, f64::max);
    loop {
        let m = r.len();
        if m < 3 {
            return Err(RoofError::TooFewPoints);
        }
        let mut hit = None;
        for i in 0..m {
            let (p, q, w) = (r[(i + m - 1) % m], r[i], r[(i + 1) % m]);
            if (q - p).len() < 1e-9 * scale {
                hit = Some((i, true));
                break;
            }
            let (d0, d1) = (q - p, w - q);
            if d0.cross(d1).abs() < 1e-12 * d0.len() * d1.len() && d0.dot(d1) > 0.0 {
                let (a, b) = (sl[(i + m - 1) % m], sl[i]);
                let same = match (a, b) {
                    (None, None) => true,
                    (Some(x), Some(y)) => (x - y).abs() < 1e-9,
                    _ => false,
                };
                let (ea, eb) = (oh[(i + m - 1) % m], oh[i]);
                if !same || ea.map(|x| (x * 1e9).round()) != eb.map(|x| (x * 1e9).round()) {
                    continue;
                }
                hit = Some((i, false));
                break;
            }
        }
        match hit {
            Some((i, zero)) => {
                // a zero-length edge (p to q) goes away with its own slope; the edge after q keeps its slope
                let k = if zero { (i + r.len() - 1) % r.len() } else { i };
                r.remove(k);
                sl.remove(k);
                oh.remove(k);
            }
            None => break,
        }
    }
    // self-intersection
    let m = r.len();
    for i in 0..m {
        for j in i + 1..m {
            if j == i + 1 || (i == 0 && j == m - 1) {
                continue;
            }
            if crate::predicates::segments_meet(r[i], r[(i + 1) % m], r[j], r[(j + 1) % m]) {
                return Err(RoofError::SelfIntersecting);
            }
        }
    }
    Ok((r, sl, oh))
}

fn chain3(segs: &[(V3, V3)], eps: f64) -> Vec<Vec<V3>> {
    let mut used = vec![false; segs.len()];
    let mut out = vec![];
    for s in 0..segs.len() {
        if used[s] {
            continue;
        }
        used[s] = true;
        let start = segs[s].0;
        let mut ring = vec![start];
        let mut cur = segs[s].1;
        for _ in 0..segs.len() {
            if (cur - start).len() <= eps {
                break;
            }
            ring.push(cur);
            let Some(j) = (0..segs.len()).find(|&j| {
                !used[j] && ((segs[j].0 - cur).len() <= eps || (segs[j].1 - cur).len() <= eps)
            }) else {
                break;
            };
            used[j] = true;
            cur = if (segs[j].0 - cur).len() <= eps {
                segs[j].1
            } else {
                segs[j].0
            };
        }
        if ring.len() >= 3 {
            out.push(ring);
        }
    }
    out
}

pub(crate) fn newell(p: &[V3]) -> V3 {
    // relative to the first point: exact enough far from the origin too
    let o = p.first().copied().unwrap_or(v3(0.0, 0.0, 0.0));
    let mut n = v3(0.0, 0.0, 0.0);
    for i in 0..p.len() {
        let (a, b) = (p[i] - o, p[(i + 1) % p.len()] - o);
        n = n + v3(
            (a.y - b.y) * (a.z + b.z),
            (a.z - b.z) * (a.x + b.x),
            (a.x - b.x) * (a.y + b.y),
        );
    }
    n
}

/// Removes vertices lying on the line through their neighbours (after face assembly).
fn simplify(p: Vec<V3>, eps: f64) -> Vec<V3> {
    let mut p = p;
    let mut i = 0;
    while p.len() > 3 && i < p.len() {
        let m = p.len();
        let (a, b, c) = (p[(i + m - 1) % m], p[i], p[(i + 1) % m]);
        if (b - a).cross(c - b).len() <= eps * ((b - a).len() + (c - b).len()) {
            p.remove(i);
        } else {
            i += 1;
        }
    }
    p
}

impl Footprint {
    pub fn build(&self) -> Result<Roof, RoofError> {
        self.build_eaves(&[])
    }

    /// Like `build`, with a horizontal overhang of its own for edge i where `eaves[i]` is set:
    /// the roof planes stay, the edge's eave is cut at its own height.
    pub fn build_eaves(&self, eaves: &[Option<f64>]) -> Result<Roof, RoofError> {
        self.build_framed(eaves).map_err(|e| match e {
            RoofError::Stuck if self.slopes.iter().any(Option::is_none) && self.clean() => RoofError::Uncovered,
            e => e,
        })
    }

    /// No edge under 5 cm and no corner nearly on a straight line: nothing to tidy in the outline.
    fn clean(&self) -> bool {
        let n = self.ring.len();
        (0..n).all(|i| {
            let (a, b, c) = (self.ring[i], self.ring[(i + 1) % n], self.ring[(i + 2) % n]);
            let (d, e) = (b - a, c - b);
            d.len() >= 0.05 && (d.cross(e).abs() > 0.02 * d.len() * e.len() || d.dot(e) < 0.0)
        })
    }

    fn build_framed(&self, eaves: &[Option<f64>]) -> Result<Roof, RoofError> {
        // tolerances follow the size of the shape, not its distance from the origin: build in a
        // frame at a whole metre near the centre and move the result back
        let n = self.ring.len().max(1) as f64;
        let mut c = self.ring.iter().fold(v2(0.0, 0.0), |a, &p| a + p) * (1.0 / n);
        c = v2(c.x.round(), c.y.round());
        if c.x == 0.0 && c.y == 0.0 {
            return self.build_local(eaves);
        }
        let local = Footprint {
            ring: self.ring.iter().map(|&p| p - c).collect(),
            ..self.clone()
        };
        let mut roof = local.build_local(eaves)?;
        let back = |p: V3| v3(p.x + c.x, p.y + c.y, p.z);
        for f in &mut roof.faces {
            f.pts.iter_mut().for_each(|p| *p = back(*p));
        }
        for l in &mut roof.lines {
            l.a = back(l.a);
            l.b = back(l.b);
        }
        Ok(roof)
    }

    fn build_local(&self, eaves: &[Option<f64>]) -> Result<Roof, RoofError> {
        if eaves.iter().flatten().any(|o| !(o.is_finite() && *o >= 0.0)) {
            return Err(RoofError::BadOverhang);
        }
        let (ring, slopes, eaves) = normalize(&self.ring, &self.slopes, eaves)?;
        let n = ring.len();
        let speed = |deg: Option<f64>| deg.map_or(0.0, |d| 1.0 / d.to_radians().tan());
        let s0: Vec<f64> = slopes.iter().map(|s| speed(*s)).collect();
        let smax = s0.iter().cloned().fold(0.0, f64::max);
        if smax <= 0.0 {
            return Err(RoofError::NoSlopedEdge);
        }
        let scale = ring.iter().map(|p| p.len()).fold(1.0, f64::max);
        let eps = 1e-9 * scale;
        // overhang: edge lines are offset outward by time T (gables by `overhang`); an edge with an
        // overhang of its own needs time o/s, and the lowest eave sets T
        let t_def = self.overhang.max(0.0) / smax;
        let t_own: Vec<f64> = (0..n)
            .map(|i| match (eaves[i], s0[i] > 0.0) {
                (Some(o), true) => o / s0[i],
                _ => t_def,
            })
            .collect();
        let tt = (0..n)
            .filter(|&i| s0[i] > 0.0)
            .map(|i| t_own[i])
            .fold(0.0, f64::max);
        // horizontal overhang of gable i (a sloped edge moves out with time instead)
        let gable_out = |i: usize| {
            if s0[i] > 0.0 {
                0.0
            } else {
                eaves[i].unwrap_or(self.overhang).max(0.0)
            }
        };
        let mut edges: Vec<Edge> = vec![];
        let mut next_key = n * 2;
        for i in 0..n {
            let (p, q) = (ring[i], ring[(i + 1) % n]);
            let d = (q - p) * (1.0 / (q - p).len());
            let nrm = v2(-d.y, d.x);
            // collinear edges with different slopes: a vertical step between them, running from the
            // faster front to the slower one (otherwise the vertex has no consistent velocity)
            let pv = (i + n - 1) % n;
            let dp = (p - ring[pv]) * (1.0 / (p - ring[pv]).len());
            // the same step at a nearly straight corner of a gable and a slope, where the overhang of
            // the gable would meet the wall line past the end of one of the two edges
            let runs_past = || {
                if (s0[pv] > 0.0) == (s0[i] > 0.0) || dp.cross(d).abs() >= 0.5 {
                    return false;
                }
                let at_wall = |normal: V2, k: usize| Edge {
                    n: normal,
                    c: normal.dot(p) - gable_out(k),
                    s: 0.0,
                    key: 0,
                };
                let (a, b) = (at_wall(v2(-dp.y, dp.x), pv), at_wall(nrm, i));
                let room = (q - p).len().min((p - ring[pv]).len());
                meet(&a, &b, 0.0).is_some_and(|c| (c - p).len() >= room)
            };
            if dp.dot(d) > 0.0
                && (s0[pv] - s0[i]).abs() > 1e-9
                && (dp.cross(d).abs() < 1e-12 || runs_past())
            {
                edges.push(step_edge(p, nrm, s0[pv] > s0[i], next_key));
                next_key += 2;
            }
            let shift = if s0[i] > 0.0 {
                s0[i] * tt
            } else {
                gable_out(i)
            };
            edges.push(Edge {
                n: nrm,
                c: nrm.dot(p) - shift,
                s: s0[i],
                key: i * 2,
            });
        }
        let m = edges.len();
        let mut base = vec![];
        for i in 0..m {
            let (a, b) = (edges[(i + m - 1) % m], edges[i]);
            base.push(meet(&a, &b, 0.0).ok_or(RoofError::CollinearSlopes { edge: b.key / 2 })?);
        }
        let z0 = self.base_z - tt;
        let mut f = Front {
            edges: edges.clone(),
            vs: vec![],
            lavs: vec![],
            t: 0.0,
            z0,
            segs: vec![],
            eps,
            next_key,
        };
        // an overhang wider than an edge turns that edge over: trace the eave zone from the walls
        let turned =
            tt > 0.0 && (0..m).any(|i| edges[i].dir().dot(base[(i + 1) % m] - base[i]) < -eps);
        let unfolded = if turned { f.unfold_eaves(tt) } else { None };
        let eaves_traced = unfolded.is_some();
        let lav: Vec<usize> = unfolded.unwrap_or_else(|| {
            (0..m)
                .map(|i| f.new_vx(base[i], (i + m - 1) % m, i))
                .collect()
        });
        f.lavs.push(lav);
        let guard = 20 * m * m + 100;
        let mut extra: Vec<RoofFace> = vec![];
        match self.mansard {
            Some((hb, upper)) if hb > 0.0 => {
                let tb = hb + tt;
                f.run_until(Some(tb), guard)?;
                // break: horizontal segments are the top of the lower faces and the bottom of the upper faces
                let lavs = std::mem::take(&mut f.lavs);
                for lav in &lavs {
                    for &v in lav {
                        f.end_vx(v);
                    }
                }
                let mut new_lavs = vec![];
                for lav in &lavs {
                    let pts: Vec<V3> = lav.iter().map(|&v| f.at(f.vs[v].p)).collect();
                    for i in 0..lav.len() {
                        let e = f.vs[lav[i]].eout;
                        let (a, b) = (pts[i], pts[(i + 1) % lav.len()]);
                        f.emit(a, b, f.edges[e].key);
                        if upper.is_some() {
                            f.emit(a, b, f.edges[e].key + 1);
                        }
                    }
                    match upper {
                        None => {
                            if pts.len() >= 3 {
                                extra.push(RoofFace {
                                    pts,
                                    sloped: true,
                                    edge: usize::MAX,
                                    phase: 1,
                                });
                            }
                        }
                        Some(_) => new_lavs.push(lav.clone()),
                    }
                }
                if let Some(deg) = upper {
                    if !(deg.is_finite() && deg > 0.0 && deg < 89.0) {
                        return Err(RoofError::BadSlope { edge: 0 });
                    }
                    let s1 = speed(Some(deg));
                    for e in f.edges.iter_mut() {
                        if e.s > 0.0 {
                            e.c += (e.s - s1) * tb;
                            e.s = s1;
                        }
                        e.key += 1;
                    }
                    f.next_key += 1;
                    for lav in new_lavs {
                        let l: Vec<usize> = lav
                            .iter()
                            .map(|&v| {
                                let x = f.vs[v];
                                f.new_vx(x.p, x.ein, x.eout)
                            })
                            .collect();
                        f.lavs.push(l);
                    }
                    f.run_until(None, guard)?;
                }
            }
            _ => f.run_until(None, guard)?,
        }
        // faces: bases + traces
        let mut by: HashMap<usize, Vec<(V3, V3)>> = HashMap::new();
        // the traced eave zone brings its own bases
        for i in 0..if eaves_traced { 0 } else { m } {
            let (a, b) = (base[i], base[(i + 1) % m]);
            by.entry(edges[i].key)
                .or_default()
                .push((v3(a.x, a.y, z0), v3(b.x, b.y, z0)));
        }
        for &(a, b, k) in &f.segs {
            by.entry(k).or_default().push((a, b));
        }
        let mut faces = vec![];
        let mut keys: Vec<usize> = by.keys().copied().collect();
        keys.sort();
        for k in keys {
            let (edge, phase) = (k / 2, (k % 2) as u8);
            for loop_ in chain3(&by[&k], eps * 100.0) {
                let mut pts = simplify(loop_, eps * 10.0);
                let nn = newell(&pts);
                let sloped = edge < n && s0[edge] > 0.0;
                if sloped && nn.z < 0.0 {
                    pts.reverse();
                }
                if nn.len() > eps * eps {
                    faces.push(RoofFace {
                        pts,
                        sloped,
                        edge,
                        phase,
                    });
                }
            }
        }
        faces.extend(extra);
        // an edge with less overhang than T: its face below its own eave is cut off (a gable
        // starts at the lower eave beside it), and at a convex corner the neighbouring face stops
        // at the edge's own line, so the plan is the outline offset edge by edge
        let cut = |e: usize| -> f64 {
            if s0[e] > 0.0 {
                self.base_z - t_own[e]
            } else {
                let (a, b) = ((e + n - 1) % n, (e + 1) % n);
                let z = |k: usize| {
                    if s0[k] > 0.0 {
                        self.base_z - t_own[k]
                    } else {
                        z0
                    }
                };
                z(a).min(z(b))
            }
        };
        if (0..n).any(|e| s0[e] > 0.0 && cut(e) > z0 + eps) {
            let dir = |e: usize| {
                let (p, q) = (ring[e], ring[(e + 1) % n]);
                (q - p) * (1.0 / (q - p).len())
            };
            // (inward normal, offset) of edge e's own eave line
            let line = |e: usize| {
                let d = dir(e);
                let nrm = v2(-d.y, d.x);
                let own = if s0[e] > 0.0 { s0[e] * t_own[e] } else { eaves[e].unwrap_or(self.overhang).max(0.0) };
                (nrm, nrm.dot(ring[e]) - own)
            };
            faces = faces
                .into_iter()
                .filter_map(|mut f| {
                    if f.edge >= n {
                        return Some(f);
                    }
                    let e = f.edge;
                    let mut pts = f.pts.clone();
                    if cut(e) > z0 + eps {
                        pts = clip_by(&pts, |p| p.z - cut(e));
                    }
                    for k in [(e + n - 1) % n, (e + 1) % n] {
                        let (a, b) = if k == (e + 1) % n { (e, k) } else { (k, e) };
                        if dir(a).cross(dir(b)) > 1e-12 && cut(k) > z0 + eps {
                            let (nrm, c) = line(k);
                            pts = clip_by(&pts, |p| nrm.dot(v2(p.x, p.y)) - c);
                        }
                    }
                    if pts == f.pts {
                        return Some(f);
                    }
                    f.pts = simplify(pts, eps * 10.0);
                    (f.pts.len() >= 3 && newell(&f.pts).len() > eps * eps).then_some(f)
                })
                .collect();
            // at a reflex corner the lower eave runs on to the neighbour's own eave line, else the
            // plan lacks the triangle between the valley and the two lines
            for i in 0..faces.len() {
                let e = faces[i].edge;
                if e >= n || !faces[i].sloped {
                    continue;
                }
                for (k, after) in [((e + n - 1) % n, false), ((e + 1) % n, true)] {
                    let (a, b) = if after { (e, k) } else { (k, e) };
                    if s0[k] <= 0.0 || cut(k) <= cut(e) + eps || dir(a).cross(dir(b)) > -1e-12 {
                        continue;
                    }
                    // where the lines of e and k, moved out for the times te and tk, cross
                    let cross_at = |te: f64, tk: f64| {
                        let (p, q) = (line(e).0, line(k).0);
                        let (cp, cq) = (p.dot(ring[e]) - s0[e] * te, q.dot(ring[k]) - s0[k] * tk);
                        let det = p.cross(q);
                        let x = v2((cp * q.y - cq * p.y) / det, (p.x * cq - q.x * cp) / det);
                        v3(x.x, x.y, self.base_z - te)
                    };
                    let (te, tk) = (t_own[e], t_own[k]);
                    let (low, out) = (cross_at(te, te), cross_at(te, tk));
                    let high = cross_at(tk, tk);
                    let flat = |p: V3| v2(p.x, p.y);
                    let len = (ring[(k + 1) % n] - ring[k]).len();
                    if (flat(out) - ring[b]).dot(dir(k)).abs() > len {
                        continue;
                    }
                    let pts = &faces[i].pts;
                    let m = pts.len();
                    let Some(j) = pts.iter().position(|p| (*p - low).len() <= eps * 100.0) else {
                        continue;
                    };
                    // the valley must reach up to the eave of k
                    let u = pts[if after { (j + 1) % m } else { (j + m - 1) % m }] - low;
                    let s = (high - low).dot(u) / u.dot(u);
                    if !(s > 0.0 && s <= 1.0 + 1e-9 && (high - low - u * s).len() <= eps * 100.0) {
                        continue;
                    }
                    // and no other face lies over the triangle
                    let side = (flat(out) - flat(low)).cross(flat(high) - flat(low)).signum();
                    let taken = faces.iter().filter(|f| f.sloped).any(|f| {
                        let mut part = f.pts.clone();
                        for (p, q) in [(low, out), (out, high), (high, low)] {
                            part = clip_by(&part, |x| side * (flat(q) - flat(p)).cross(flat(x) - flat(p)));
                        }
                        newell(&part).z.abs() > eps
                    });
                    if taken {
                        continue;
                    }
                    let new = if after { [out, high] } else { [high, out] };
                    faces[i].pts.splice(j..=j, new);
                    faces[i].pts = simplify(std::mem::take(&mut faces[i].pts), eps * 10.0);
                }
            }
        }
        share_corners(&mut faces, eps * 100.0);
        let lines = classify(&faces, z0, eps * 100.0);
        Ok(Roof {
            faces,
            lines,
            eave_z: z0,
        })
    }
}

impl Extrusion {
    pub fn build(&self, base_z: f64) -> Result<Roof, RoofError> {
        let l = (self.b - self.a).len();
        if l < 1e-9
            || self.profile.len() < 2
            || !(self.depth > 0.0)
            || self.profile.windows(2).any(|w| w[1].0 <= w[0].0)
        {
            return Err(RoofError::BadProfile);
        }
        let d = (self.b - self.a) * (1.0 / l);
        let nrm = v2(-d.y, d.x);
        let at = |u: f64, w: f64, z: f64| {
            let p = self.a + d * u + nrm * w;
            v3(p.x, p.y, base_z + z)
        };
        let mut faces = vec![];
        for (k, s) in self.profile.windows(2).enumerate() {
            let (p, q) = (s[0], s[1]);
            faces.push(RoofFace {
                pts: vec![
                    at(p.0, 0.0, p.1),
                    at(q.0, 0.0, q.1),
                    at(q.0, self.depth, q.1),
                    at(p.0, self.depth, p.1),
                ],
                sloped: true,
                edge: k,
                phase: 0,
            });
        }
        let zmin = self.profile.iter().map(|p| p.1).fold(f64::MAX, f64::min);
        let lines = classify(&faces, base_z + zmin, 1e-7);
        Ok(Roof {
            faces,
            lines,
            eave_z: base_z + zmin,
        })
    }
}

/// The part of a planar polygon where the linear `f` is not negative (one half-space,
/// Sutherland-Hodgman).
fn clip_by(pts: &[V3], f: impl Fn(V3) -> f64) -> Vec<V3> {
    let mut out = vec![];
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let (fa, fb) = (f(a), f(b));
        if fa >= 0.0 {
            out.push(a);
        }
        if (fa >= 0.0) != (fb >= 0.0) {
            let t = fa / (fa - fb);
            out.push(a + (b - a) * t);
        }
    }
    out
}

pub(crate) fn plane_z(f: &RoofFace, p: V2) -> f64 {
    let n = newell(&f.pts);
    let o = f.pts[0];
    o.z - (n.x * (p.x - o.x) + n.y * (p.y - o.y)) / n.z
}

/// Vertical thickness of a face of thickness `t` along its normal.
fn drop_of(f: &RoofFace, t: f64) -> f64 {
    let n = newell(&f.pts);
    t * n.len() / n.z.abs()
}

/// The offset surface of a roof whose top is the lower (or upper) envelope of its planes.
struct Mitre {
    /// offset planes z = a·x + b·y + c
    planes: Vec<[f64; 3]>,
    /// the top is the lower envelope (ridges and breaks), else the upper one (valleys)
    lower: bool,
}

impl Mitre {
    fn z(&self, k: usize, p: V2) -> f64 {
        let [a, b, c] = self.planes[k];
        a * p.x + b * p.y + c
    }

    fn at(&self, p: V2) -> f64 {
        let all = (0..self.planes.len()).map(|k| self.z(k, p));
        match self.lower {
            true => all.fold(f64::MAX, f64::min),
            false => all.fold(f64::MIN, f64::max),
        }
    }

    /// The part of a convex plan piece where plane `k` is the surface, however small. Each corner
    /// comes with the sides of the piece it lies on, one bit for each.
    fn cell(&self, k: usize, piece: &[(V2, u8)]) -> Vec<(V2, u8)> {
        let sign = if self.lower { 1.0 } else { -1.0 };
        let mut part = piece.to_vec();
        for h in (0..self.planes.len()).filter(|&h| h != k) {
            // two planes tie along a hip, a triangle edge: rounding noise
            // there would invent points on it
            let above = |p: V2| {
                let d = sign * (self.z(h, p) - self.z(k, p));
                if d.abs() < 1e-9 {
                    0.0
                } else {
                    d
                }
            };
            let mut out = Vec::with_capacity(part.len() + 1);
            for i in 0..part.len() {
                let ((a, on_a), (b, on_b)) = (part[i], part[(i + 1) % part.len()]);
                let (fa, fb) = (above(a), above(b));
                if fa >= 0.0 {
                    out.push((a, on_a));
                }
                if (fa >= 0.0) != (fb >= 0.0) {
                    out.push((a + (b - a) * (fa / (fa - fb)), on_a & on_b));
                }
            }
            part = out;
        }
        part
    }

    /// [`Self::cell`] as a lid of its own; none for a needle, which has nothing below it.
    fn part(&self, k: usize, piece: &[V2]) -> Option<Vec<V2>> {
        let piece: Vec<(V2, u8)> = piece.iter().map(|&p| (p, 0)).collect();
        let flat: Vec<V2> = self.cell(k, &piece).into_iter().map(|c| c.0).collect();
        if flat.len() < 3 {
            return None;
        }
        let area = poly::area(&flat).abs();
        let longest = (0..flat.len()).map(|i| (flat[(i + 1) % flat.len()] - flat[i]).len()).fold(0.0, f64::max);
        (area >= 1e-9 || 2.0 * area > 1e-7 * longest).then_some(flat)
    }
}

/// Corners of a body no farther apart than this are one, m.
const WELD: f64 = 1e-6;

/// Corners grouped by distance. The first corner of a group is found in the order of the
/// coordinates: neither the order they come in nor a chain of near corners changes a group.
struct Groups {
    first: Vec<V3>,
    cells: HashMap<(i64, i64, i64), Vec<usize>>,
}

impl Groups {
    fn new(mut all: Vec<V3>) -> Self {
        all.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).then(p.z.total_cmp(&q.z)));
        let mut g = Groups { first: vec![], cells: HashMap::new() };
        for p in all {
            if g.of(p).is_none() {
                g.cells.entry(weld_key(p)).or_default().push(g.first.len());
                g.first.push(p);
            }
        }
        g
    }

    /// The nearest group within [`WELD`].
    fn of(&self, p: V3) -> Option<usize> {
        let (x, y, z) = weld_key(p);
        let near = |d: i64| (d / 9 - 1, d / 3 % 3 - 1, d % 3 - 1);
        (0..27)
            .map(near)
            .filter_map(|(i, j, k)| self.cells.get(&(x + i, y + j, z + k)))
            .flatten()
            .map(|&g| ((self.first[g] - p).len(), g))
            .filter(|n| n.0 <= WELD)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|n| n.1)
    }
}

/// Ears of a ring that turns left. A corner within [`WELD`] of an ear lies in it and a flat
/// corner is none, so that rounding cannot put an ear outside.
fn strict_ears(ring: &[V2]) -> Vec<[usize; 3]> {
    let height = |a: usize, b: usize, p: usize| {
        let d = ring[b] - ring[a];
        d.cross(ring[p] - ring[a]) / d.len().max(1e-30)
    };
    let mut idx: Vec<usize> = (0..ring.len()).collect();
    let mut out = vec![];
    while idx.len() > 2 {
        let m = idx.len();
        let ear = |i: usize| [idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]];
        let cut = (0..m).find(|&i| {
            let [a, b, c] = ear(i);
            let within = |p: usize| height(a, b, p).min(height(b, c, p)).min(height(c, a, p)) >= -WELD;
            height(c, a, b) > WELD && !idx.iter().any(|&p| p != a && p != b && p != c && within(p))
        });
        let Some(i) = cut else {
            let rest: Vec<V2> = idx.iter().map(|&i| ring[i]).collect();
            out.extend(poly::triangulate(&rest).into_iter().map(|t| t.map(|i| idx[i])));
            break;
        };
        out.push(ear(i));
        idx.remove(i);
    }
    out
}

/// Triangles of a face. Where corners lie on one line rounding can put an ear outside; where a
/// hip passes through an inner corner of the plan the outline touches itself and is parted first.
pub(crate) fn ears(ring: &[V2]) -> Vec<[usize; 3]> {
    let plain = poly::triangulate(ring);
    let whole = poly::area(ring).abs();
    let sum: f64 = plain.iter().map(|t| poly::area(&t.map(|i| ring[i])).abs()).sum();
    if (sum - whole).abs() <= 1e-9 * whole.max(1.0) {
        return plain;
    }
    let mut out = vec![];
    let mut todo: Vec<Vec<usize>> = vec![(0..ring.len()).collect()];
    while let Some(o) = todo.pop() {
        let n = o.len();
        // corner j on the side from i to i + 1
        let touches = |i: usize, j: usize| {
            let (a, b, p) = (ring[o[i]], ring[o[(i + 1) % n]], ring[o[j]]);
            let l = (b - a).len();
            if j == i || j == (i + 1) % n || l <= WELD {
                return false;
            }
            let u = (b - a) * (1.0 / l);
            let s = u.dot(p - a);
            s > WELD && s < l - WELD && u.cross(p - a).abs() <= WELD
        };
        match (0..n).flat_map(|j| (0..n).map(move |i| (i, j))).find(|&(i, j)| touches(i, j)) {
            Some((i, j)) => {
                let from = |a: usize, b: usize| (0..=(b + n - a) % n).map(|k| o[(a + k) % n]).collect::<Vec<_>>();
                let (one, two) = (from(j, i), from((i + 1) % n, j));
                todo.extend([one, two]);
            }
            None => {
                let part: Vec<V2> = o.iter().map(|&i| ring[i]).collect();
                out.extend(strict_ears(&part).into_iter().map(|t| t.map(|i| o[i])));
            }
        }
    }
    out
}

/// The triangles of the top, side to side: rounding can lose a corner on the straight side of
/// one face that the face opposite has.
fn meeting(raw: Vec<([V3; 3], u32)>) -> Vec<([V3; 3], u32)> {
    let groups = Groups::new(raw.iter().flat_map(|t| t.0).collect());
    let mut pos: Vec<V3> = vec![];
    let mut index: HashMap<Option<usize>, u32> = HashMap::new();
    let mut tris: Vec<([u32; 3], u32)> = vec![];
    for (t, face) in &raw {
        let t = t.map(|p| {
            *index.entry(groups.of(p)).or_insert_with(|| {
                pos.push(p);
                (pos.len() - 1) as u32
            })
        });
        tris.push((t, *face));
    }
    let met = meet_sides(&pos, tris.clone());
    if met == tris {
        return raw;
    }
    met.into_iter().map(|(t, face)| (t.map(|i| pos[i as usize]), face)).collect()
}

/// Triangles with their face, meeting side to side: none without area, no two on each other, and
/// an open side is split at the corners on it; a triangle with its own third corner there folds
/// away. Where nothing of this occurs all stays as it is.
fn meet_sides(pos: &[V3], tris: Vec<([u32; 3], u32)>) -> Vec<([u32; 3], u32)> {
    let bare = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| pos[i as usize]);
        let longest = (b - a).len().max((c - b).len()).max((a - c).len());
        (b - a).cross(c - a).len() <= 1e-9 * longest
    };
    let turned = |t: &[u32; 3]| {
        let i = if t[0] < t[1] && t[0] < t[2] { 0 } else if t[1] < t[2] { 1 } else { 2 };
        [t[i], t[(i + 1) % 3], t[(i + 2) % 3]]
    };
    let mut left: HashMap<[u32; 3], usize> = HashMap::new();
    for (t, _) in tris.iter().filter(|t| !bare(&t.0)) {
        let k = turned(t);
        let back = [k[0], k[2], k[1]];
        let against = left.get(&back).copied().unwrap_or(0);
        if against > 0 {
            left.insert(back, against - 1);
        } else {
            *left.entry(k).or_default() += 1;
        }
    }
    let mut kept = Vec::with_capacity(tris.len());
    for (t, f) in tris {
        let n = left.entry(turned(&t)).or_default();
        if *n > 0 {
            *n -= 1;
            kept.push((t, f));
        }
    }
    let mut uses: HashMap<(u32, u32), usize> = HashMap::new();
    for (t, _) in &kept {
        for e in 0..3 {
            *uses.entry((t[e], t[(e + 1) % 3])).or_default() += 1;
        }
    }
    let mut open: std::collections::HashSet<(u32, u32)> =
        uses.iter().filter(|(&(a, b), &n)| uses.get(&(b, a)).copied().unwrap_or(0) != n).map(|(&e, _)| e).collect();
    if open.is_empty() {
        return kept;
    }
    let mut ends: Vec<u32> = open.iter().flat_map(|e| [e.0, e.1]).collect();
    ends.sort_unstable();
    ends.dedup();
    // a bound for corners a hair from several sides; what it leaves open is named by the check
    let mut splits = 20 * kept.len();
    let mut out = Vec::with_capacity(kept.len());
    for (t, f) in kept {
        let mut todo = vec![t];
        while let Some(t) = todo.pop() {
            let cut = (0..3).find_map(|e| {
                let (p, q, x) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
                if splits == 0 || !open.contains(&(p, q)) {
                    return None;
                }
                let a = pos[p as usize];
                let l = (pos[q as usize] - a).len();
                let u = (pos[q as usize] - a) * (1.0 / l);
                ends.iter()
                    .chain([&x])
                    .filter(|&&r| r != p && r != q)
                    .filter_map(|&r| {
                        let w = pos[r as usize] - a;
                        let s = w.dot(u);
                        // both parts shorter than the side: the splitting comes to an end
                        let shorter = w.len() < l && (pos[r as usize] - pos[q as usize]).len() < l;
                        (s > 0.0 && s < l && shorter && (w - u * s).len() <= WELD).then_some((s, r))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, r)| (p, q, x, r))
            });
            match cut {
                Some((p, q, x, r)) => {
                    splits -= 1;
                    if r != x {
                        open.insert((r, q));
                        todo.extend([[r, q, x], [p, r, x]]);
                    }
                }
                None => out.push((t, f)),
            }
        }
    }
    out
}

pub(crate) fn plan(f: &RoofFace) -> Vec<V2> {
    f.pts.iter().map(|p| v2(p.x, p.y)).collect()
}

/// Rise of the face plane per metre of plan, as a vector.
fn gradient(f: &RoofFace) -> V2 {
    let n = newell(&f.pts);
    v2(-n.x / n.z, -n.y / n.z)
}

/// Gives faces that meet along a part of an edge the same corners there, so the two sides of a
/// ridge or valley are one line and the body gets no wall inside.
fn share_corners(faces: &mut [RoofFace], eps: f64) {
    let all: Vec<V3> = faces.iter().flat_map(|f| f.pts.iter().copied()).collect();
    for f in faces.iter_mut() {
        let n = f.pts.len();
        // a corner of its own on another edge of it would make the face touch itself
        let new: Vec<V3> = all.iter().copied().filter(|p| f.pts.iter().all(|q| (*p - *q).len() > eps)).collect();
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let (a, b) = (f.pts[i], f.pts[(i + 1) % n]);
            out.push(a);
            let l = (b - a).len();
            if l <= eps {
                continue;
            }
            let d = (b - a) * (1.0 / l);
            let mut on: Vec<(f64, V3)> = new
                .iter()
                .map(|&p| ((p - a).dot(d), p))
                .filter(|&(s, p)| s > eps && s < l - eps && (p - a - d * s).len() <= eps)
                .collect();
            on.sort_by(|x, y| x.0.total_cmp(&y.0));
            on.dedup_by(|x, y| (x.0 - y.0).abs() <= eps);
            out.extend(on.into_iter().map(|x| x.1));
        }
        f.pts = out;
    }
}

pub(crate) fn classify(faces: &[RoofFace], eave_z: f64, eps: f64) -> Vec<RoofLine> {
    let q = |p: V3| {
        let k = |v: f64| (v / eps).round() as i64;
        (k(p.x), k(p.y), k(p.z))
    };
    let mut map: HashMap<((i64, i64, i64), (i64, i64, i64)), (V3, V3, Vec<(usize, V3, V3)>)> =
        HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for i in 0..f.pts.len() {
            let (a, b) = (f.pts[i], f.pts[(i + 1) % f.pts.len()]);
            let (ka, kb) = (q(a), q(b));
            let key = if ka <= kb { (ka, kb) } else { (kb, ka) };
            map.entry(key).or_insert((a, b, vec![])).2.push((fi, a, b));
        }
    }
    let mut out = vec![];
    let mut vals: Vec<_> = map.into_values().collect();
    vals.sort_by(|x, y| {
        (x.0.x, x.0.y, x.0.z, x.1.x, x.1.y)
            .partial_cmp(&(y.0.x, y.0.y, y.0.z, y.1.x, y.1.y))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (a, b, fs) in vals {
        let horizontal = (a.z - b.z).abs() <= eps;
        let sl: Vec<(usize, V3, V3)> = fs.iter().copied().filter(|e| faces[e.0].sloped).collect();
        let kind = match sl.len() {
            0 => continue,
            1 => {
                if fs.len() > 1 {
                    LineKind::Rake
                } else if horizontal && (a.z - eave_z).abs() <= eps {
                    LineKind::Eave
                } else if horizontal {
                    // edge of the mansard deck / top of the extrusion
                    LineKind::Eave
                } else {
                    LineKind::Rake
                }
            }
            _ => {
                let (fa, fb) = (&faces[sl[0].0], &faces[sl[1].0]);
                if fa.edge == fb.edge && fa.phase != fb.phase
                    || fa.edge == usize::MAX
                    || fb.edge == usize::MAX
                {
                    LineKind::Break
                } else {
                    // face b lies left of its own edge (right when it runs clockwise): how much
                    // faster face a rises to that side, whatever the size of the roof
                    let (p, r) = (sl[1].1, sl[1].2);
                    let d = v2(r.x - p.x, r.y - p.y);
                    let side = v2(-d.y, d.x) * (newell(&fb.pts).z.signum() / d.len().max(1e-300));
                    let gain = (gradient(fa) - gradient(fb)).dot(side);
                    if gain.abs() <= 1e-9 {
                        LineKind::Break
                    } else if horizontal && gain > 0.0 {
                        LineKind::Ridge
                    } else if horizontal {
                        LineKind::Valley
                    } else if gain > 0.0 {
                        LineKind::Hip
                    } else {
                        LineKind::Valley
                    }
                }
            }
        };
        out.push(RoofLine { a, b, kind });
    }
    out
}

impl Roof {
    pub fn quantities(&self) -> RoofQty {
        let mut q = RoofQty::default();
        for f in &self.faces {
            let n = newell(&f.pts);
            if f.sloped {
                let o = v2(f.pts[0].x, f.pts[0].y);
                let local: Vec<V2> = plan(f).into_iter().map(|p| p - o).collect();
                let pa = poly::area(&local).abs();
                q.plan_area += pa;
                q.area += n.len() / 2.0;
                let c = o + poly::centroid(&local);
                q.volume_under += pa * (plane_z(f, c) - self.eave_z);
            } else {
                q.gable_area += n.len() / 2.0;
            }
        }
        for l in &self.lines {
            let len = (l.b - l.a).len();
            match l.kind {
                LineKind::Ridge => q.ridge += len,
                LineKind::Hip => q.hip += len,
                LineKind::Valley => q.valley += len,
                LineKind::Eave => q.eave += len,
                LineKind::Rake => q.rake += len,
                LineKind::Break => {}
            }
        }
        q
    }

    /// Volume of each layer, top to bottom: area × thickness, or for a mitred roof the difference
    /// of the bodies built down to each layer face.
    pub fn layer_volumes(&self, thickness: &[f64]) -> Vec<f64> {
        let area = self.quantities().area;
        let (mut down, mut above) = (0.0, 0.0);
        thickness
            .iter()
            .map(|&t| {
                down += t;
                if self.mitre(down).is_none() {
                    above = area * down;
                    return area * t;
                }
                let v = self.mesh(down).volume();
                let layer = v - above;
                above = v;
                layer
            })
            .collect()
    }

    /// Elevation of the roof's top surface over `p`; None outside its sloped faces.
    pub fn surface_at(&self, p: V2) -> Option<f64> {
        self.face_at(p).map(|f| plane_z(f, p))
    }

    /// Where an element standing at plan point `p` meets the top surface: elevation, unit normal
    /// (upward) and whether `p` is over the roof. Past the eaves the nearest face goes on as a plane.
    pub fn seat_at(&self, p: V2) -> Option<(f64, V3, bool)> {
        let flat = |f: &&RoofFace| f.sloped && f.pts.len() >= 3 && newell(&f.pts).z.abs() > 1e-9;
        let over = self.face_at(p).filter(flat);
        let off = |f: &RoofFace| {
            let r = plan(f);
            let gap = |i: usize| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let d = b - a;
                let t = ((p - a).dot(d) / d.dot(d).max(1e-30)).clamp(0.0, 1.0);
                (a + d * t - p).len()
            };
            (0..r.len()).map(gap).fold(f64::MAX, f64::min)
        };
        let near = || self.faces.iter().filter(flat).min_by(|a, b| off(a).total_cmp(&off(b)));
        let f = over.or_else(near)?;
        let n = newell(&f.pts);
        let k = n.z.signum() / n.len();
        Some((plane_z(f, p), v3(n.x * k, n.y * k, n.z * k), over.is_some()))
    }

    /// Sloped face above a plan point.
    fn face_at(&self, p: V2) -> Option<&RoofFace> {
        let sloped = || self.faces.iter().filter(|f| f.sloped);
        sloped()
            .find(|f| crate::predicates::point_in_ring(p, &plan(f)) >= 0)
            // seam of two faces after rounding: the point falls in the gap between rings
            .or_else(|| {
                sloped().find(|f| {
                    let r = plan(f);
                    (0..r.len()).any(|i| {
                        let (a, b) = (r[i], r[(i + 1) % r.len()]);
                        let d = b - a;
                        let t = ((p - a).dot(d) / d.dot(d).max(1e-30)).clamp(0.0, 1.0);
                        (a + d * t - p).len() < 1e-9
                    })
                })
            })
    }

    /// The sloped faces as lids over a room: plan outline, top plane, underside plane (thickness
    /// `t` along the normal, as `underside_at`). Under a mitred roof a face is cut where the
    /// underside passes from one offset plane to the next, which is not below the fold of the top.
    pub fn lids(&self, t: f64) -> Vec<crate::under_roof::Lid> {
        let mitre = self.mitre(t);
        self.faces
            .iter()
            .filter(|f| f.sloped && f.pts.len() >= 3)
            .flat_map(|f| {
                let (n, o) = (newell(&f.pts), f.pts[0]);
                let (a, b) = (-n.x / n.z, -n.y / n.z);
                let c = o.z - a * o.x - b * o.y;
                let lid = |ring: Vec<V2>, under: [f64; 3]| crate::under_roof::Lid { ring, top: [a, b, c], under };
                let Some(m) = &mitre else {
                    return vec![lid(plan(f), [a, b, c - t * n.len() / n.z.abs()])];
                };
                let pieces = crate::under_roof::pieces(&plan(f));
                let parts = pieces.iter().flat_map(|p| (0..m.planes.len()).filter_map(move |k| Some((m.part(k, p)?, m.planes[k]))));
                parts.map(|(ring, under)| lid(ring, under)).collect()
            })
            .collect()
    }

    pub fn top_at(&self, p: V2) -> Option<f64> {
        self.face_at(p).map(|f| plane_z(f, p))
    }

    /// Where faces of unequal slope meet, the underside is mitred: the offset planes run on to
    /// their intersection. None (each face dropped on its own) when all drops are equal, which
    /// gives the same surface, or when the top is neither all ridges nor all valleys.
    fn mitre(&self, t: f64) -> Option<Mitre> {
        let sloped: Vec<&RoofFace> = self.faces.iter().filter(|f| f.sloped).collect();
        let first = drop_of(sloped.first()?, t);
        if sloped
            .iter()
            .all(|f| (drop_of(f, t) - first).abs() < 1e-9 * t.max(1.0))
        {
            return None;
        }
        let fits = |sign: f64| {
            sloped.iter().all(|f| {
                f.pts.iter().all(|v| {
                    sloped
                        .iter()
                        .all(|g| sign * (plane_z(g, v2(v.x, v.y)) - v.z) >= -1e-6)
                })
            })
        };
        let lower = fits(1.0);
        if !lower && !fits(-1.0) {
            return None;
        }
        let mut planes: Vec<[f64; 3]> = vec![];
        for f in sloped {
            let n = newell(&f.pts);
            let (o, a, b) = (f.pts[0], -n.x / n.z, -n.y / n.z);
            let p = [a, b, o.z - a * o.x - b * o.y - drop_of(f, t)];
            if !planes
                .iter()
                .any(|q| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-7))
            {
                planes.push(p);
            }
        }
        Some(Mitre { planes, lower })
    }

    /// Roof underside (thickness `t` along the normal): the bottom of [`Roof::mesh`].
    pub fn underside_at(&self, p: V2, t: f64) -> Option<f64> {
        let f = self.face_at(p)?;
        Some(match self.mitre(t) {
            Some(m) => m.at(p),
            None => plane_z(f, p) - drop_of(f, t),
        })
    }

    /// Roof underside polyline along a→b: (u from a, z); no points outside the roof (intervals without a roof
    /// are skipped, steps are a pair of points with the same u). Gaps are not marked: for continuous
    /// stretches see `underside_runs`.
    pub fn underside_along(&self, a: V2, b: V2, t: f64) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = vec![];
        for pt in self.underside_runs(a, b, t).into_iter().flatten() {
            match out.last() {
                Some(last) if (last.0 - pt.0).abs() < 1e-9 && (last.1 - pt.1).abs() < 1e-9 => {}
                _ => out.push(pt),
            }
        }
        // collinear points
        let mut i = 1;
        while i + 1 < out.len() {
            let (p, c, q) = (out[i - 1], out[i], out[i + 1]);
            let col = ((c.0 - p.0) * (q.1 - p.1) - (c.1 - p.1) * (q.0 - p.0)).abs() < 1e-12;
            if col && c.0 > p.0 && q.0 > c.0 {
                out.remove(i);
            } else {
                i += 1;
            }
        }
        out
    }

    /// Roof underside along a→b as continuous runs: there is no roof between runs (cut-out, L-shaped
    /// outline), so they must not be joined. At a ridge or valley with different slopes the path along the seam takes the
    /// intersection of the offset planes of both faces.
    pub fn underside_runs(&self, a: V2, b: V2, t: f64) -> Vec<Vec<(f64, f64)>> {
        if let Some(m) = self.mitre(t) {
            return self.mitred_runs(&m, a, b);
        }
        let rings: Vec<Vec<V2>> = self.faces.iter().filter(|f| f.sloped).map(plan).collect();
        let mut ts = vec![0.0, 1.0];
        for r in &rings {
            ts.extend(poly::crossings(a, b, std::slice::from_ref(r)));
        }
        // a path along a ring edge has no crossings: split it at the ring vertices it passes
        let d = b - a;
        let d2 = d.dot(d);
        if d2 > 1e-18 {
            for r in &rings {
                for &v in r {
                    let s = (v - a).dot(d) / d2;
                    if s > 1e-9 && s < 1.0 - 1e-9 && (a + d * s - v).len() < 1e-9 {
                        ts.push(s);
                    }
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
        let l = (b - a).len();
        let dir = if l > 1e-12 {
            d * (1.0 / l)
        } else {
            v2(1.0, 0.0)
        };
        let side = v2(-dir.y, dir.x) * 1e-6;
        let off = |f: &RoofFace| {
            let n = newell(&f.pts);
            t * n.len() / n.z.abs()
        };
        let mut runs: Vec<Vec<(f64, f64)>> = vec![];
        let mut open = false;
        // face of the previous interval of the open run (for the joint between two faces)
        let mut prev: Option<&RoofFace> = None;
        let mut prev_s0 = 0.0;
        let mut mitre: Option<(f64, f64)> = None;
        for w in ts.windows(2) {
            let m = a + d * ((w[0] + w[1]) / 2.0);
            let Some(f) = self.face_at(m) else {
                open = false;
                prev = None;
                continue;
            };
            if !open {
                runs.push(vec![]);
                open = true;
            }
            let run = runs.last_mut().unwrap();
            // the path lies on a seam of two different faces
            let seam = match (self.face_at(m + side), self.face_at(m - side)) {
                (Some(fl), Some(fr)) if !std::ptr::eq(fl, fr) => Some((fl, fr)),
                _ => None,
            };
            for s in [w[0], w[1]] {
                let p = a + d * s;
                // two faces meet across the path: the offset surface is continuous there, the
                // lower plane on a ridge and the higher one in a valley, not a step
                let joint = match (prev, seam, s == w[0]) {
                    // (at a vertical step the tops differ: the underside steps too)
                    (Some(fp), None, true)
                        if !std::ptr::eq(fp, f)
                            && (plane_z(fp, p) - plane_z(f, p)).abs() <= 1e-6 =>
                    {
                        let q = p + dir * 1e-4;
                        let (zp, zn) = (plane_z(fp, p) - off(fp), plane_z(f, p) - off(f));
                        let zj = if plane_z(fp, q) >= plane_z(f, q) {
                            zp.min(zn)
                        } else {
                            zp.max(zn)
                        };
                        // the offset planes meet at `delta` from the seam, not on it: the kink of
                        // the underside is there (the lower plane runs on past the seam)
                        let gd = ((plane_z(fp, q) - plane_z(f, q))
                            - (plane_z(fp, p) - plane_z(f, p)))
                            / 1e-4;
                        let delta = if gd.abs() > 1e-9 {
                            -(zp - zn) / gd
                        } else {
                            0.0
                        };
                        let next_len = (w[1] - w[0]) * l;
                        let prev_len = (w[0] - prev_s0) * l;
                        if delta > 1e-9 && delta < next_len - 1e-9 {
                            let x = p + dir * delta;
                            mitre = Some((s * l + delta, plane_z(fp, x) - off(fp)));
                            Some(zp)
                        } else if delta < -1e-9 && -delta < prev_len - 1e-9 && run.len() >= 2 {
                            let x = p + dir * delta;
                            let at = run.len() - 1;
                            run.insert(at, (s * l + delta, plane_z(f, x) - off(f)));
                            if let Some(last) = run.last_mut() {
                                last.1 = zn;
                            }
                            Some(zn)
                        } else {
                            if let Some(last) = run.last_mut() {
                                if (last.0 - s * l).abs() < 1e-9 {
                                    last.1 = zj;
                                }
                            }
                            Some(zj)
                        }
                    }
                    _ => None,
                };
                let z = match seam {
                    Some((fl, fr)) => {
                        let (zl, zr) = (plane_z(fl, p) - off(fl), plane_z(fr, p) - off(fr));
                        let (tl, tr) = (plane_z(fl, p), plane_z(fr, p));
                        let valley = plane_z(fl, m + side) > tl && plane_z(fr, m - side) > tr;
                        if valley {
                            zl.max(zr)
                        } else {
                            zl.min(zr)
                        }
                    }
                    None => joint.unwrap_or_else(|| plane_z(f, p) - off(f)),
                };
                let pt = (s * l, z);
                match run.last() {
                    Some(last) if (last.0 - pt.0).abs() < 1e-9 && (last.1 - pt.1).abs() < 1e-9 => {}
                    _ => run.push(pt),
                }
                if let Some(m) = mitre.take() {
                    run.push(m);
                }
            }
            prev_s0 = w[0];
            prev = if seam.is_none() { Some(f) } else { None };
        }
        runs
    }

    /// `underside_runs` of a mitred underside: linear between outline crossings and the lines
    /// where two offset planes meet.
    fn mitred_runs(&self, m: &Mitre, a: V2, b: V2) -> Vec<Vec<(f64, f64)>> {
        let rings: Vec<Vec<V2>> = self.faces.iter().filter(|f| f.sloped).map(plan).collect();
        let (d, l) = (b - a, (b - a).len());
        let mut ts = vec![0.0, 1.0];
        for r in &rings {
            ts.extend(poly::crossings(a, b, std::slice::from_ref(r)));
            for &v in r {
                let s = (v - a).dot(d) / d.dot(d).max(1e-30);
                if s > 1e-9 && s < 1.0 - 1e-9 && (a + d * s - v).len() < 1e-9 {
                    ts.push(s);
                }
            }
        }
        for i in 0..m.planes.len() {
            for k in i + 1..m.planes.len() {
                let (u, v) = (m.z(i, a) - m.z(k, a), m.z(i, b) - m.z(k, b));
                if u * v < 0.0 {
                    ts.push(u / (u - v));
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
        let mut runs: Vec<Vec<(f64, f64)>> = vec![];
        let mut open = false;
        for w in ts.windows(2) {
            if self.face_at(a + d * ((w[0] + w[1]) / 2.0)).is_none() {
                open = false;
                continue;
            }
            if !open {
                runs.push(vec![(w[0] * l, m.at(a + d * w[0]))]);
                open = true;
            }
            if let Some(run) = runs.last_mut() {
                run.push((w[1] * l, m.at(a + d * w[1])));
            }
        }
        runs
    }

    /// The closed body under an envelope roof: the top faces, the bottom cut into the cells of
    /// the offset planes, and walls hung from the outline. What meets what follows from the top
    /// triangles: every cell counts, and a wall takes the corners its own side was cut at.
    fn mitred_mesh(&self, cells: &Mitre) -> Mesh {
        struct Piece {
            top: [V3; 3],
            face: u32,
            /// corners of each cell with the sides of the triangle they lie on
            under: Vec<Vec<(V3, u8)>>,
        }
        let mut raw: Vec<([V3; 3], u32)> = vec![];
        for (fi, f) in self.faces.iter().enumerate().filter(|f| f.1.sloped) {
            raw.extend(ears(&plan(f)).into_iter().map(|t| (t.map(|i| f.pts[i]), fi as u32)));
        }
        let mut pieces: Vec<Piece> = vec![];
        for (top, face) in meeting(raw) {
            let [a, b, c] = top.map(|p| v2(p.x, p.y));
            let ring = [(a, 0b101), (b, 0b011), (c, 0b110)];
            let under = (0..cells.planes.len())
                .map(|k| cells.cell(k, &ring).into_iter().map(|(p, on)| (v3(p.x, p.y, cells.z(k, p)), on)).collect())
                .filter(|c: &Vec<(V3, u8)>| c.len() >= 3)
                .collect();
            pieces.push(Piece { top, face, under });
        }
        let groups = Groups::new(pieces.iter().flat_map(|p| p.top.iter().copied().chain(p.under.iter().flatten().map(|c| c.0))).collect());
        let mut m = Mesh::default();
        let mut index: HashMap<Option<usize>, u32> = HashMap::new();
        let mut id = |m: &mut Mesh, p: V3| {
            *index.entry(groups.of(p)).or_insert_with(|| {
                m.positions.push(p);
                (m.positions.len() - 1) as u32
            })
        };
        let whole = |t: &[u32; 3]| t[0] != t[1] && t[1] != t[2] && t[2] != t[0];
        let mut tris: Vec<([u32; 3], u32)> = vec![];
        let mut top: Vec<[u32; 3]> = vec![];
        for piece in &pieces {
            let t = piece.top.map(|p| id(&mut m, p));
            top.push(t);
            tris.push((t, piece.face));
            for cell in &piece.under {
                let mut of: Vec<_> = cell.iter().map(|c| groups.of(c.0)).collect();
                of.sort_unstable();
                of.dedup();
                if of.len() < 3 {
                    continue;
                }
                let mut ring: Vec<u32> = vec![];
                for (p, _) in cell {
                    let v = id(&mut m, *p);
                    if ring.last() != Some(&v) && ring.first() != Some(&v) {
                        ring.push(v);
                    }
                }
                for i in 1..ring.len() - 1 {
                    tris.push(([ring[0], ring[i + 1], ring[i]], piece.face));
                }
            }
        }
        let directed: std::collections::HashSet<(u32, u32)> =
            top.iter().flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).collect();
        for (piece, t) in pieces.iter().zip(&top) {
            for e in 0..3 {
                let (i, k) = (t[e], t[(e + 1) % 3]);
                if i == k || directed.contains(&(k, i)) {
                    continue;
                }
                let (a, b) = (m.positions[i as usize], m.positions[k as usize]);
                let d = v2(b.x - a.x, b.y - a.y);
                let l = d.len();
                // in the order before welding, which may swap corners a hair apart
                let (from, to) = (piece.top[e], piece.top[(e + 1) % 3]);
                let along = v2(to.x - from.x, to.y - from.y);
                let mut cuts: Vec<(f64, V3)> = piece
                    .under
                    .iter()
                    .flatten()
                    .filter(|c| c.1 & (1 << e) != 0)
                    .map(|c| (v2(c.0.x - from.x, c.0.y - from.y).dot(along), c.0))
                    .collect();
                cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
                // side view of the wall strip: top start, the bottom chain, top end
                let mut ring = vec![(0.0, i)];
                for (_, q) in cuts {
                    let v = id(&mut m, q);
                    if ring[1..].iter().all(|r| r.1 != v) {
                        let p = m.positions[v as usize];
                        let s = v2(p.x - a.x, p.y - a.y).dot(d) / (l * l).max(1e-30);
                        ring.push((s * l, v));
                    }
                }
                ring.push((l, k));
                let side: Vec<V2> = ring
                    .iter()
                    .map(|&(s, v)| v2(s, m.positions[v as usize].z))
                    .collect();
                for tr in poly::triangulate(&side) {
                    tris.push((tr.map(|j| ring[j].1), piece.face));
                }
            }
        }
        tris.retain(|t| whole(&t.0));
        for (t, f) in meet_sides(&m.positions, tris) {
            m.triangles.push(t);
            m.face_of.push(f);
        }
        m
    }

    /// Roof body of thickness `t` along the normal: top, bottom and walls. The bottom is each
    /// face dropped by t/cos θ; folds of unequal slope are mitred (`mitre`). Where they cannot be
    /// (ridges and valleys mixed), vertical walls close the steps, so the body is always closed.
    pub fn mesh(&self, t: f64) -> Mesh {
        if let Some(cells) = self.mitre(t) {
            return self.mitred_mesh(&cells);
        }
        self.mesh_by(|_| t)
    }

    /// Whether the body built `t` deep has a mitre, which a thickness per face cannot carry.
    pub fn mitres(&self, t: f64) -> bool {
        self.mitre(t).is_some()
    }

    /// The body with a thickness of its own under each face (by its index), without a mitre.
    pub fn mesh_by(&self, depth: impl Fn(usize) -> f64) -> Mesh {
        if let Some(m) = self.stepped_mesh(&depth) {
            return m;
        }
        let mut m = Mesh::default();
        let key = weld_key;
        // shared vertices by coordinates: the mesh is welded
        let mut ids: HashMap<(i64, i64, i64), u32> = HashMap::new();
        let mut push = |m: &mut Mesh, tri: [V3; 3], face: u32| {
            let t = tri.map(|p| {
                *ids.entry(key(p)).or_insert_with(|| {
                    m.positions.push(p);
                    (m.positions.len() - 1) as u32
                })
            });
            // corners welded into one: a wall without width, a spike to who reads the body
            if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
                return;
            }
            m.triangles.push(t);
            m.face_of.push(face);
        };
        let sloped: Vec<(usize, &RoofFace)> = self
            .faces
            .iter()
            .enumerate()
            .filter(|f| f.1.sloped)
            .collect();
        let deepest = (0..self.faces.len()).map(&depth).fold(1.0, f64::max);
        let dz = |i: usize, f: &RoofFace| {
            let n = newell(&f.pts);
            depth(i) * n.len() / n.z.abs()
        };
        // faces of one slope share the identical drop (no sliver walls from rounding)
        let mut drops: Vec<f64> = vec![];
        for f in &sloped {
            let d = dz(f.0, f.1);
            let same = drops
                .iter()
                .find(|&&e: &&f64| (e - d).abs() < 1e-9 * deepest);
            drops.push(same.copied().unwrap_or(d));
        }
        for (&(fi, f), &d) in sloped.iter().zip(&drops) {
            let pl = plan(f);
            let d = v3(0.0, 0.0, -d);
            for tr in ears(&pl) {
                let p = tr.map(|i| f.pts[i]);
                push(&mut m, p, fi as u32);
                push(&mut m, [p[0] + d, p[2] + d, p[1] + d], fi as u32);
            }
        }
        // per undirected edge: drop of the face on its left (a→b counter-clockwise) and on its right;
        // per vertex: every drop met there (0 is the top itself, for the outside)
        type K = (i64, i64, i64);
        let mut sides: HashMap<(K, K), (V3, V3, [Option<(usize, f64)>; 2])> = HashMap::new();
        let mut column: HashMap<K, Vec<f64>> = HashMap::new();
        for (&(fi, f), &d) in sloped.iter().zip(&drops) {
            for i in 0..f.pts.len() {
                let (a, b) = (f.pts[i], f.pts[(i + 1) % f.pts.len()]);
                let (ka, kb) = (key(a), key(b));
                let (e, side) = if ka <= kb {
                    ((ka, kb), 0)
                } else {
                    ((kb, ka), 1)
                };
                let (p, q) = if side == 0 { (a, b) } else { (b, a) };
                sides.entry(e).or_insert((p, q, [None, None])).2[side] = Some((fi, d));
                column.entry(ka).or_insert_with(|| vec![0.0]).push(d);
            }
        }
        for c in column.values_mut() {
            c.sort_by(|a, b| a.total_cmp(b));
            c.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        }
        let mut es: Vec<_> = sides.into_iter().collect();
        es.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, (a, b, s)) in es {
            let dl = s[0].map_or(0.0, |x| x.1);
            let dr = s[1].map_or(0.0, |x| x.1);
            if (dl - dr).abs() < 1e-12 {
                continue;
            }
            // the thicker side lies to the left of p→q; the wall faces the thinner side
            let (p, q, lo, hi, fi) = if dl > dr {
                (a, b, dr, dl, s[0].unwrap().0)
            } else {
                (b, a, dl, dr, s[1].unwrap().0)
            };
            let chain = |v: V3| -> Vec<V3> {
                column[&key(v)]
                    .iter()
                    .filter(|&&d| d >= lo - 1e-12 && d <= hi + 1e-12)
                    .map(|&d| v - v3(0.0, 0.0, d))
                    .collect()
            };
            let (ca, cb) = (chain(p), chain(q));
            let (mut i, mut j) = (0, 0);
            while i + 1 < ca.len() || j + 1 < cb.len() {
                let adv_b = i + 1 >= ca.len()
                    || (j + 1 < cb.len() && p.z - ca[i + 1].z > q.z - cb[j + 1].z);
                if adv_b {
                    push(&mut m, [ca[i], cb[j + 1], cb[j]], fi as u32);
                    j += 1;
                } else {
                    push(&mut m, [ca[i], ca[i + 1], cb[j]], fi as u32);
                    i += 1;
                }
            }
        }
        m
    }

    /// `mesh_by` of a roof with a step inside: two faces meet in plan along a line at different
    /// heights, and only what one of the two bodies shows beside the other gets an upright side.
    /// None for a roof without one.
    fn stepped_mesh(&self, depth: &impl Fn(usize) -> f64) -> Option<Mesh> {
        const EPS: f64 = 1e-7;
        let flat = |p: V3| v2(p.x, p.y);
        let key = |p: V2| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
        let faces: Vec<(usize, &RoofFace, f64)> = self
            .faces
            .iter()
            .enumerate()
            .filter(|f| f.1.sloped)
            .map(|(i, f)| {
                let n = newell(&f.pts);
                (i, f, depth(i) * n.len() / n.z.abs())
            })
            .collect();
        let edges: Vec<(usize, V3, V3)> = faces
            .iter()
            .enumerate()
            .flat_map(|(k, f)| (0..f.1.pts.len()).map(move |i| (k, f.1.pts[i], f.1.pts[(i + 1) % f.1.pts.len()])))
            .collect();
        // points each face needs on its edges so that both sides of a step are cut alike
        let mut more: Vec<Vec<V3>> = vec![vec![]; faces.len()];
        let mut stepped = false;
        for (x, &(ka, a, b)) in edges.iter().enumerate() {
            let d = flat(b) - flat(a);
            let len = d.len();
            if len < EPS {
                continue;
            }
            let u = d * (1.0 / len);
            let at = |q: V3| (flat(q) - flat(a)).dot(u);
            for &(kb, p, q) in &edges[x + 1..] {
                let off = |v: V3| (flat(v) - flat(a)).cross(u).abs();
                if ka == kb || off(p) > EPS || off(q) > EPS || at(q) >= at(p) {
                    continue;
                }
                let (lo, hi) = (at(q).max(0.0), at(p).min(len));
                if hi - lo < EPS {
                    continue;
                }
                let za = |s: f64| a.z + (b.z - a.z) * s / len;
                let zb = |s: f64| p.z + (q.z - p.z) * (s - at(p)) / (at(q) - at(p));
                let (d0, d1) = (za(lo) - zb(lo), za(hi) - zb(hi));
                if d0.abs() < 1e-6 && d1.abs() < 1e-6 {
                    continue;
                }
                stepped = true;
                let (da, db) = (faces[ka].2, faces[kb].2);
                let mut cuts = vec![lo, hi];
                for level in [0.0, -db, da, da - db] {
                    let (e0, e1) = (d0 - level, d1 - level);
                    if e0 * e1 < 0.0 {
                        cuts.push(lo + (hi - lo) * e0 / (e0 - e1));
                    }
                }
                for s in cuts {
                    let c = flat(a) + u * s;
                    more[ka].push(v3(c.x, c.y, za(s)));
                    more[kb].push(v3(c.x, c.y, zb(s)));
                }
            }
        }
        if !stepped {
            return None;
        }
        let rings: Vec<Vec<V3>> = faces
            .iter()
            .zip(&more)
            .map(|(f, more)| {
                let pts = &f.1.pts;
                let mut out = vec![];
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    out.push(a);
                    let d = flat(b) - flat(a);
                    let len = d.len();
                    if len < EPS {
                        continue;
                    }
                    let u = d * (1.0 / len);
                    let mut on: Vec<(f64, V3)> = more
                        .iter()
                        .map(|&q| ((flat(q) - flat(a)).dot(u), q))
                        .filter(|&(s, q)| s > EPS && s < len - EPS && (flat(q) - flat(a)).cross(u).abs() <= EPS)
                        .collect();
                    on.sort_by(|x, y| x.0.total_cmp(&y.0));
                    on.dedup_by(|x, y| x.0 - y.0 <= EPS);
                    out.extend(on.into_iter().map(|x| x.1));
                }
                out
            })
            .collect();
        let mut m = Mesh::default();
        let mut ids: HashMap<(i64, i64, i64), u32> = HashMap::new();
        let mut push = |m: &mut Mesh, tri: [V3; 3], face: usize| {
            let t = tri.map(|p| {
                *ids.entry(weld_key(p)).or_insert_with(|| {
                    m.positions.push(p);
                    (m.positions.len() - 1) as u32
                })
            });
            if t[0] != t[1] && t[1] != t[2] && t[2] != t[0] {
                m.triangles.push(t);
                m.face_of.push(face as u32);
            }
        };
        // every height met above a point of the plan, and the faces left and right of a plan edge:
        // (face, top at both ends, drop)
        type Side = Option<(usize, f64, f64, f64)>;
        type Plan = (i64, i64);
        let mut column: HashMap<Plan, Vec<f64>> = HashMap::new();
        let mut sides: std::collections::BTreeMap<(Plan, Plan), (V2, V2, [Side; 2])> = Default::default();
        for (&(fi, _, d), ring) in faces.iter().zip(&rings) {
            let pl: Vec<V2> = ring.iter().map(|p| flat(*p)).collect();
            let down = v3(0.0, 0.0, -d);
            for tr in ears(&pl) {
                let p = tr.map(|i| ring[i]);
                push(&mut m, p, fi);
                push(&mut m, [p[0] + down, p[2] + down, p[1] + down], fi);
            }
            for i in 0..ring.len() {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                let (ka, kb) = (key(flat(a)), key(flat(b)));
                column.entry(ka).or_default().extend([a.z, a.z - d]);
                if ka == kb {
                    continue;
                }
                let side = usize::from(ka > kb);
                let (p, q) = if side == 0 { (a, b) } else { (b, a) };
                let e = sides.entry(if side == 0 { (ka, kb) } else { (kb, ka) }).or_insert((flat(p), flat(q), [None, None]));
                e.2[side] = Some((fi, p.z, q.z, d));
            }
        }
        for c in column.values_mut() {
            c.sort_by(|a, b| b.total_cmp(a));
            c.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        }
        for (p, q, side) in sides.into_values() {
            let mut levels: Vec<(f64, f64)> = side.iter().flatten().flat_map(|s| [(s.1, s.2), (s.1 - s.3, s.2 - s.3)]).collect();
            levels.sort_by(|a, b| (b.0 + b.1).total_cmp(&(a.0 + a.1)));
            for w in levels.windows(2) {
                let (hi, lo) = (w[0], w[1]);
                let mid = (hi.0 + hi.1 + lo.0 + lo.1) / 4.0;
                let inside = side.map(|s| s.filter(|s| mid < (s.1 + s.2) / 2.0 - 1e-9 && mid > (s.1 + s.2) / 2.0 - s.3 + 1e-9));
                // the body lies to the left of p→q (`side[0]`), the wall faces the other side
                let (from, to, zf, zt, fi) = match inside {
                    [Some(s), None] => (p, q, (hi.0, lo.0), (hi.1, lo.1), s.0),
                    [None, Some(s)] => (q, p, (hi.1, lo.1), (hi.0, lo.0), s.0),
                    _ => continue,
                };
                let chain = |c: V2, (top, bottom): (f64, f64)| -> Vec<V3> {
                    column[&key(c)]
                        .iter()
                        .filter(|&&z| z <= top + 1e-6 && z >= bottom - 1e-6)
                        .map(|&z| v3(c.x, c.y, z))
                        .collect()
                };
                let (ca, cb) = (chain(from, zf), chain(to, zt));
                let (mut i, mut j) = (0, 0);
                while i + 1 < ca.len() || j + 1 < cb.len() {
                    let adv_b = i + 1 >= ca.len() || (j + 1 < cb.len() && zf.0 - ca[i + 1].z > zt.0 - cb[j + 1].z);
                    if adv_b {
                        push(&mut m, [ca[i], cb[j + 1], cb[j]], fi);
                        j += 1;
                    } else {
                        push(&mut m, [ca[i], ca[i + 1], cb[j]], fi);
                        i += 1;
                    }
                }
            }
        }
        Some(m)
    }

    /// Edges for views (roof lines).
    pub fn edges(&self) -> Vec<(V3, V3, LineKind)> {
        self.lines.iter().map(|l| (l.a, l.b, l.kind)).collect()
    }
}

/// Corners of a roof body this close are one, in every way of building it.
fn weld_key(p: V3) -> (i64, i64, i64) {
    let k = |v: f64| (v * 1e6).round() as i64;
    (k(p.x), k(p.y), k(p.z))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<V2> {
        vec![v2(0.0, 0.0), v2(w, 0.0), v2(w, h), v2(0.0, h)]
    }

    fn near(a: f64, b: f64, what: &str) {
        assert!((a - b).abs() < 1e-9, "{what}: {a} vs {b}");
    }

    #[test]
    fn corners_a_hair_apart_leave_no_slit_in_the_body() {
        let pts = [(0.0, 0.0), (3e-7, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)].map(|p| v3(p.0, p.1, 0.0)).to_vec();
        let r = Roof { faces: vec![RoofFace { pts, sloped: true, edge: 0, phase: 0 }], lines: vec![], eave_z: 0.0 };
        let m = r.mesh(0.2);
        let short = m.triangles.iter().filter(|t| {
            let p = t.map(|i| m.positions[i as usize]);
            (0..3).any(|i| (p[(i + 1) % 3] - p[i]).len() < 1e-6)
        });
        assert_eq!(short.count(), 0);
        assert!(m.is_watertight());
    }

    /// The body of a hipped roof on walls 3 m high, closed; its volume.
    fn hipped_body(w: f64, d: f64, degs: [f64; 4], t: f64) -> f64 {
        let slopes = degs.map(Some).to_vec();
        let f = Footprint { ring: rect(w, d), slopes, overhang: 0.0, base_z: 3.0, mansard: None };
        let m = f.build().unwrap().mesh(t);
        if let Err(e) = crate::csg::Body::from_mesh(&m, 0).check_closed(crate::Tol::default()) {
            panic!("{w} x {d}, {degs:?}, {t}: {e}");
        }
        m.volume()
    }

    /// The end faces meet at x = 3.45 where the ridge between 29 and 28 degrees starts: the top
    /// ridge ends at y = 2.6458000, the one of the underside runs at y = 2.6457925. The underside
    /// has a cell of 19 x 7.5 micrometres between them.
    #[test]
    fn a_hipped_roof_whose_ridge_almost_vanishes_is_closed() {
        let v = hipped_body(6.9, 5.4, [29.0, 23.0, 28.0, 23.0], 0.2);
        assert!((v - 8.2886302).abs() < 1e-6, "{v}");
        // a cell under a micrometre wide
        hipped_body(5.2999986495802895, 5.3, [14.0, 14.0, 45.0, 45.0], 0.1);
    }

    #[test]
    fn hipped_roofs_near_a_vanishing_ridge_are_closed() {
        let step = [-1.0, 0.0, 1.0];
        for (dw, dd) in step.iter().flat_map(|a| step.map(|b| (*a, b))) {
            for k in 0..81 {
                let s = |p: usize| step[k / 3usize.pow(p as u32) % 3];
                let degs = [29.0 + s(0), 23.0 + s(1), 28.0 + s(2), 23.0 + s(3)];
                hipped_body((69.0 + dw) / 10.0, (54.0 + dd) / 10.0, degs, 0.2);
            }
        }
    }

    /// 18.43 degrees typed beside 18.4349 from a rise of 1 to 3: the hips of the underside run
    /// micrometres beside those of the top.
    #[test]
    fn a_typed_slope_beside_one_from_a_ratio_gives_a_closed_roof() {
        for t in [0.02, 0.05, 0.1] {
            // the plan over the cosine times the thickness
            let hand = 48.0 * t / 18.43f64.to_radians().cos();
            for k in 1..15 {
                let degs = [0, 1, 2, 3].map(|i| if (k >> i) & 1 == 1 { 18.4349 } else { 18.43 });
                let v = hipped_body(8.0, 6.0, degs, t);
                assert!((v / hand - 1.0).abs() < 5e-5, "{degs:?}, {t}: {v} vs {hand}");
            }
        }
    }

    #[test]
    fn roofs_of_nearly_equal_slopes_are_closed() {
        for more in [1e-4, 3e-4, 1e-3, 3e-3, 1e-2, 3e-2, 0.1] {
            for k in 1..15 {
                let degs = [0, 1, 2, 3].map(|i| if (k >> i) & 1 == 1 { 30.0 + more } else { 30.0 });
                hipped_body(7.0, 5.0, degs, 0.05);
                hipped_body(7.0, 5.0, degs, 0.2);
            }
        }
    }

    /// The wing is as long as it is wide, 4.3 m: the hip from its corner runs through the inner
    /// corner of the plan, and the face between them touches itself there.
    #[test]
    fn a_wing_as_long_as_it_is_wide_gives_a_closed_roof_without_a_face_over_the_yard() {
        let ell = [(0.0, 0.0), (10.3, 0.0), (10.3, 4.6), (4.3, 4.6), (4.3, 8.9), (0.0, 8.9)];
        // 10.3 x 4.6 + 4.3 x 4.3 in plan, over the cosine, times the thickness
        for (degs, off) in [([30.0_f64; 4], 1e-9), ([27.054, 26.946, 27.0, 27.0], 1e-3)] {
            let slopes = vec![Some(degs[0]), Some(degs[1]), None, None, Some(degs[2]), Some(degs[3])];
            let hand = 65.87 * 0.08 / degs[3].to_radians().cos();
            for turn in 0..24 {
                let (sin, cos) = (turn as f64 * 0.26).sin_cos();
                let ring = ell.iter().map(|p| v2(cos * p.0 - sin * p.1, sin * p.0 + cos * p.1)).collect();
                let r = Footprint { ring, slopes: slopes.clone(), overhang: 0.0, base_z: 3.0, mansard: None }.build().unwrap();
                let m = r.mesh(0.08);
                crate::csg::Body::from_mesh(&m, 0).check_closed(crate::Tol::default()).unwrap();
                assert!((m.volume() / hand - 1.0).abs() < off, "turn {turn}, {degs:?}: {} vs {hand}", m.volume());
                let up: f64 = m
                    .triangles
                    .iter()
                    .map(|t| t.map(|i| m.positions[i as usize]))
                    .map(|p| (p[1] - p[0]).cross(p[2] - p[0]).z * 0.5)
                    .filter(|a| *a > 0.0)
                    .sum();
                assert!((up - 65.87).abs() < 1e-6, "turn {turn}, {degs:?}: {up} m2 seen from above");
                // a window of 0.8 x 0.6 m in plan in the face that touches itself
                let hole = [(1.8, 7.7), (2.6, 7.7), (2.6, 8.3), (1.8, 8.3)].map(|p| v2(cos * p.0 - sin * p.1, sin * p.0 + cos * p.1));
                let m = crate::shape_edit::cut_roof(&r, &hole, false).mesh(0.08);
                crate::csg::Body::from_mesh(&m, 0).check_closed(crate::Tol::default()).unwrap();
                assert!((m.volume() / hand / (1.0 - 0.48 / 65.87) - 1.0).abs() < off, "turn {turn}, {degs:?}, with a window: {}", m.volume());
            }
        }
    }

    /// The two inner corners of a T plan and the ends of the main roof's gables lie on one line.
    #[test]
    fn a_turned_t_roof_has_no_face_over_the_yard() {
        let tee = [(0.0, 0.0), (14.4, 0.0), (14.4, 4.8), (11.3, 4.8), (11.3, 11.3), (4.8, 11.3), (4.8, 4.8), (0.0, 4.8)];
        let s = Some(30.0);
        let slopes = vec![s, s, None, None, s, None, None, s];
        // 14.4 x 4.8 + 6.5 x 6.5 in plan
        let hand = 111.37 * 0.1 / 30f64.to_radians().cos();
        for turn in 0..48 {
            let (sin, cos) = (turn as f64 * 0.13).sin_cos();
            let ring = tee.iter().map(|p| v2(cos * p.0 - sin * p.1, sin * p.0 + cos * p.1)).collect();
            let r = Footprint { ring, slopes: slopes.clone(), overhang: 0.0, base_z: 3.0, mansard: None }.build().unwrap();
            let m = r.mesh(0.1);
            crate::csg::Body::from_mesh(&m, 0).check_closed(crate::Tol::default()).unwrap();
            assert!((m.volume() - hand).abs() < 1e-6, "turn {turn}: {} vs {hand}", m.volume());
        }
    }

    /// Under the inner corner of this T roof three corners lie 0.8 to 1.5 micrometres apart, each
    /// beside the sides of the others.
    #[test]
    fn corners_a_micrometre_apart_do_not_split_a_roof_for_ever() {
        let ring = [(-11.710447107126605, -11.99306395781634), (-29.423292042005247, -8.269473712778083), (-31.027933142076982, -15.90263340847164), (-25.4498549029163, -17.075255750831754), (-26.70476653245958, -23.044778076951076), (-22.203159532435176, -23.991104879557483), (-20.948247902891897, -18.02158255343816), (-13.31508820719834, -19.626223653509896)];
        let slopes = vec![Some(43.0), Some(43.0), None, None, Some(42.99959288780192), None, None, Some(43.00040711219808)];
        let r = Footprint { ring: ring.map(|p| v2(p.0, p.1)).to_vec(), slopes, overhang: 0.0, base_z: 3.0, mansard: None }.build().unwrap();
        let m = r.mesh(0.1);
        crate::csg::Body::from_mesh(&m, 0).check_closed(crate::Tol::default()).unwrap();
        assert!(m.is_watertight());
        assert!(m.triangles.len() < 100, "{} triangles", m.triangles.len());
    }

    /// Holes of 0.8 x 0.6 m in plan: in one face, over the end of the ridge, over a hip.
    #[test]
    fn a_hole_in_a_roof_of_unequal_slopes_leaves_a_closed_body() {
        let slopes = [29.0, 23.0, 28.0, 23.0].map(Some).to_vec();
        let whole = Footprint { ring: rect(6.9, 5.4), slopes, overhang: 0.0, base_z: 3.0, mansard: None }.build().unwrap();
        for (x, y) in [(3.45, 1.2), (3.45, 2.65), (1.2, 2.7), (5.0, 3.3)] {
            let hole = [(-0.4, -0.3), (0.4, -0.3), (0.4, 0.3), (-0.4, 0.3)].map(|p| v2(x + p.0, y + p.1));
            let m = crate::shape_edit::cut_roof(&whole, &hole, false).mesh(0.2);
            crate::csg::Body::from_mesh(&m, 0).check_closed(crate::Tol::default()).unwrap();
            assert!(m.is_watertight(), "hole at {x}, {y}");
            // by height: the cell of 19 x 7.5 micrometres between the two ridges is a real one
            let bare = m.triangles.iter().map(|t| t.map(|i| m.positions[i as usize])).filter(|p| {
                let longest = (0..3).map(|i| (p[(i + 1) % 3] - p[i]).len()).fold(0.0, f64::max);
                (p[1] - p[0]).cross(p[2] - p[0]).len() < WELD * longest
            });
            assert_eq!(bare.count(), 0, "triangles without area, hole at {x}, {y}");
            if y == 1.2 {
                let gone = 0.8 * 0.6 * 0.2 / 29f64.to_radians().cos();
                near(whole.mesh(0.2).volume() - m.volume(), gone, "the hole");
            }
        }
    }

    /// Two faces that cross in height along one line of the plan: of their upright sides only what
    /// one body shows beside the other is left.
    #[test]
    fn a_step_inside_a_roof_has_no_two_sides_on_each_other() {
        let face = |x0: f64, z: fn(f64) -> f64| RoofFace {
            pts: [(x0, 0.0), (x0 + 2.0, 0.0), (x0 + 2.0, 2.0), (x0, 2.0)].iter().map(|p| v3(p.0, p.1, z(p.1))).collect(),
            sloped: true,
            edge: 0,
            phase: 0,
        };
        let r = Roof { faces: vec![face(0.0, |y| y), face(2.0, |y| 0.5 + 0.5 * y)], lines: vec![], eave_z: 0.0 };
        let t = 0.2;
        let (a, b) = (t * 2f64.sqrt(), t * 1.25f64.sqrt());
        let m = r.mesh(t);
        assert!(m.is_watertight());
        near(m.volume(), 4.0 * (a + b), "volume");
        let wall: f64 = m
            .triangles
            .iter()
            .map(|t| t.map(|i| m.positions[i as usize]))
            .filter(|p| p.iter().all(|p| (p.x - 2.0).abs() < 1e-9))
            .map(|p| (p[1] - p[0]).cross(p[2] - p[0]).len() / 2.0)
            .sum();
        near(wall, 2.0 * (a + b - 2.0 * a * b), "the side of the step");
    }

    /// An L whose only slope faces away from one arm: the advice is another slope, not tidying edges.
    #[test]
    fn an_l_plan_that_one_slope_cannot_cover_asks_for_another_slope() {
        let ring = [(0.0, 0.0), (8.0, 0.0), (8.0, 4.0), (4.0, 4.0), (4.0, 8.0), (0.0, 8.0)].map(|p| v2(p.0, p.1)).to_vec();
        let slopes = vec![None, None, Some(30.0), None, None, None];
        let e = Footprint { ring, slopes, base_z: 3.0, overhang: 0.0, mansard: None }.build().unwrap_err();
        assert_eq!(e, RoofError::Uncovered);
        assert!(e.explain().contains("give another edge a slope"), "{}", e.explain());
    }

    /// A plan found by the generated tests: unequal eaves side by side leave a step inside.
    #[test]
    fn upright_triangles_of_a_stepped_roof_do_not_lie_on_each_other() {
        let ring = [(0.0, 0.0), (9.8, 0.0), (9.8, 6.0), (6.0, 6.0), (6.0, 3.0), (3.0, 3.0), (3.0, 6.0), (0.0, 6.0)].map(|p| v2(p.0, p.1)).to_vec();
        let slopes = [29.0, 21.0, 10.0, 16.0, 50.0, 10.0, 10.0, 10.0].map(Some).to_vec();
        let m = Footprint { ring, slopes, base_z: 3.0, overhang: 0.0, mansard: None }.build().unwrap().mesh(0.2);
        assert!(m.is_watertight());
        let up: Vec<([V3; 3], V3)> = m
            .triangles
            .iter()
            .map(|t| t.map(|i| m.positions[i as usize]))
            .map(|p| (p, (p[1] - p[0]).cross(p[2] - p[0])))
            .filter(|t| t.1.len() > 1e-9 && t.1.z.abs() < 1e-9 * t.1.len())
            .map(|t| (t.0, t.1.normalized()))
            .collect();
        for (i, (a, n)) in up.iter().enumerate() {
            let mid = (a[0] + a[1] + a[2]) * (1.0 / 3.0);
            for (j, (b, k)) in up.iter().enumerate() {
                let same_plane = n.cross(*k).len() < 1e-9 && k.dot(mid - b[0]).abs() < 1e-6;
                let inside = (0..3).all(|e| k.cross(b[(e + 1) % 3] - b[e]).normalized().dot(mid - b[e]) > 1e-6);
                assert!(i == j || !(same_plane && inside), "two uprights at {mid:?}");
            }
        }
    }

    #[test]
    fn a_seat_gives_the_surface_its_normal_and_whether_the_point_is_over_the_roof() {
        let slopes = vec![Some(30.0), None, None, None];
        let r = Footprint { ring: rect(10.0, 8.0), slopes, base_z: 3.0, overhang: 0.0, mansard: None }.build().unwrap();
        let (z0, n, over) = r.seat_at(v2(5.0, 2.0)).unwrap();
        let (z1, ..) = r.seat_at(v2(5.0, 4.0)).unwrap();
        assert!(over && (z1 - z0 - 2.0 * 30f64.to_radians().tan()).abs() < 1e-9);
        assert!(n.x.abs() < 1e-12 && (n.y + 0.5).abs() < 1e-9 && (n.z - 0.75f64.sqrt()).abs() < 1e-9);
        // past the edge the plane goes on
        let (z2, m, over) = r.seat_at(v2(12.0, 4.0)).unwrap();
        assert!(!over && (z2 - z1).abs() < 1e-9 && (m - n).len() < 1e-9);
    }

    #[test]
    fn hip_10x6_30deg() {
        let r = Footprint {
            ring: rect(10.0, 6.0),
            slopes: vec![Some(30.0); 4],
            base_z: 3.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        let q = r.quantities();
        let t30 = 30f64.to_radians().tan();
        assert_eq!(r.faces.len(), 4);
        near(q.plan_area, 60.0, "plan");
        near(q.area, 60.0 / 30f64.to_radians().cos(), "area");
        near(q.ridge, 4.0, "ridge");
        near(q.hip, 4.0 * (18.0 + 9.0 * t30 * t30).sqrt(), "hip");
        near(q.eave, 32.0, "eave");
        // tan θ · W²(3L − W)/12
        near(q.volume_under, t30 * 36.0 * 24.0 / 12.0, "volume");
        near(r.top_at(v2(5.0, 3.0)).unwrap(), 3.0 + 3.0 * t30, "ridge z");
        let m = r.mesh(0.2);
        assert!(m.is_watertight());
        near(m.volume(), q.area * 0.2, "sheet volume");
    }

    #[test]
    fn gable_10x6_30deg() {
        let r = Footprint {
            ring: rect(10.0, 6.0),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            base_z: 0.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        let q = r.quantities();
        let t30 = 30f64.to_radians().tan();
        near(q.ridge, 10.0, "ridge");
        near(q.area, 60.0 / 30f64.to_radians().cos(), "area");
        near(q.gable_area, 6.0 * 3.0 * t30, "gables");
        near(q.volume_under, 0.5 * 6.0 * 3.0 * t30 * 10.0, "volume");
        near(q.hip, 0.0, "hip");
        near(q.rake, 4.0 * 3.0 / 30f64.to_radians().cos(), "rake");
    }

    #[test]
    fn shed_and_overhang() {
        let r = Footprint {
            ring: rect(10.0, 6.0),
            slopes: vec![Some(45.0), None, None, None],
            base_z: 0.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        let q = r.quantities();
        near(q.area, 60.0 * 2f64.sqrt(), "shed area");
        near(q.volume_under, 0.5 * 6.0 * 6.0 * 10.0, "shed volume");
        // overhang 0.5 on a 45° hip roof: plan 11×7, eaves 0.5 lower
        let h = Footprint {
            ring: rect(10.0, 6.0),
            slopes: vec![Some(45.0); 4],
            base_z: 3.0,
            overhang: 0.5,
            mansard: None,
        }
        .build()
        .unwrap();
        let q = h.quantities();
        near(q.plan_area, 77.0, "plan with overhang");
        near(h.eave_z, 2.5, "eave z");
        near(q.ridge, 4.0, "ridge");
        near(h.top_at(v2(5.0, 3.0)).unwrap(), 6.0, "ridge z");
    }

    /// The two slopes north of the main ridge meet in one point of it: the ridge is a ridge on its
    /// whole length and the body has no wall below it.
    #[test]
    fn the_ridge_over_a_wing_is_whole() {
        let ring = [(0.0, 0.0), (9.0, 0.0), (9.0, 4.6), (6.0, 4.6), (6.0, 7.6), (3.0, 7.6), (3.0, 4.6), (0.0, 4.6)]
            .map(|p| v2(p.0, p.1))
            .to_vec();
        let r = Footprint { ring: ring.clone(), slopes: vec![Some(10.0); 8], base_z: 0.0, overhang: 0.0, mansard: None }
            .build()
            .unwrap();
        let q = r.quantities();
        near(q.ridge, (9.0 - 4.6) + 3.0, "ridge");
        near(q.eave, 2.0 * (9.0 + 7.6), "eaves");
        let m = r.mesh(0.2);
        assert!(m.is_watertight());
        for t in &m.triangles {
            let p = t.map(|i| m.positions[i as usize]);
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            if n.z.abs() < 1e-9 * n.len() {
                let c = (p[0] + p[1] + p[2]) * (1.0 / 3.0);
                let on = (0..ring.len()).any(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    ((b - a).cross(v2(c.x, c.y) - a) / (b - a).len()).abs() < 1e-6
                });
                assert!(on, "a wall inside the roof at {c:?}");
            }
        }
    }

    #[test]
    fn l_shaped_hip() {
        let ring = vec![
            v2(0.0, 0.0),
            v2(10.0, 0.0),
            v2(10.0, 6.0),
            v2(6.0, 6.0),
            v2(6.0, 12.0),
            v2(0.0, 12.0),
        ];
        let r = Footprint {
            ring,
            slopes: vec![Some(30.0); 6],
            base_z: 0.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        let q = r.quantities();
        let (t30, c30) = (30f64.to_radians().tan(), 30f64.to_radians().cos());
        assert_eq!(r.faces.len(), 6);
        near(q.plan_area, 96.0, "plan");
        near(q.area, 96.0 / c30, "area");
        near(q.ridge, 10.0, "ridge");
        near(q.valley, (18.0 + 9.0 * t30 * t30).sqrt(), "valley");
        near(q.hip, 5.0 * (18.0 + 9.0 * t30 * t30).sqrt(), "hips");
        assert!(r.mesh(0.2).is_watertight());
    }

    #[test]
    fn mansard_two_slopes_and_flat_deck() {
        let r = Footprint {
            ring: rect(10.0, 6.0),
            slopes: vec![Some(60.0); 4],
            base_z: 0.0,
            overhang: 0.0,
            mansard: Some((1.0, Some(20.0))),
        }
        .build()
        .unwrap();
        let q = r.quantities();
        let s = 1.0 / 60f64.to_radians().tan();
        // lower band: outline 10×6 → (10−2s)×(6−2s) at height 1
        let (l1, w1) = (10.0 - 2.0 * s, 6.0 - 2.0 * s);
        near(q.ridge, l1 - w1, "upper ridge");
        let lower_plan = 60.0 - l1 * w1;
        let c = |d: f64| d.to_radians().cos();
        near(q.area, lower_plan / c(60.0) + l1 * w1 / c(20.0), "area");
        let deck = Footprint {
            mansard: Some((1.0, None)),
            ..Footprint {
                ring: rect(10.0, 6.0),
                slopes: vec![Some(60.0); 4],
                base_z: 0.0,
                overhang: 0.0,
                mansard: None,
            }
        }
        .build()
        .unwrap();
        let q = deck.quantities();
        near(q.plan_area, 60.0, "deck plan");
        near(q.area, lower_plan / c(60.0) + l1 * w1, "deck area");
    }

    #[test]
    fn collinear_edges_with_different_slopes_make_a_closed_stepped_roof() {
        for overhang in [0.0, 0.5] {
            let ring = vec![
                v2(0.0, 0.0),
                v2(5.0, 0.0),
                v2(10.0, 0.0),
                v2(10.0, 6.0),
                v2(0.0, 6.0),
            ];
            let slopes = vec![Some(30.0), Some(45.0), Some(40.0), Some(40.0), Some(40.0)];
            let r = Footprint {
                ring,
                slopes,
                base_z: 0.0,
                overhang,
                mansard: None,
            }
            .build()
            .unwrap();
            // side face: slope from the normal, each face is planar
            for (edge, deg) in [(0usize, 30.0f64), (1, 45.0)] {
                let f = r.faces.iter().find(|f| f.edge == edge && f.sloped).unwrap();
                let nn = newell(&f.pts);
                let tilt = (nn.x * nn.x + nn.y * nn.y).sqrt().atan2(nn.z).to_degrees();
                near(tilt, deg, "slope");
                let n = nn * (1.0 / nn.len());
                for p in &f.pts {
                    near(n.dot(*p - f.pts[0]), 0.0, "planar");
                }
            }
            assert!(r.faces.iter().any(|f| !f.sloped && f.edge >= 5));
            // closedness: every face edge is shared by two faces, except the eaves edge
            let q = |p: V3| {
                let k = |v: f64| (v * 1e6).round() as i64;
                (k(p.x), k(p.y), k(p.z))
            };
            let mut cnt: HashMap<_, (usize, V3, V3)> = HashMap::new();
            for f in &r.faces {
                for i in 0..f.pts.len() {
                    let (a, b) = (f.pts[i], f.pts[(i + 1) % f.pts.len()]);
                    let (ka, kb) = (q(a), q(b));
                    let k = if ka <= kb { (ka, kb) } else { (kb, ka) };
                    cnt.entry(k).or_insert((0, a, b)).0 += 1;
                }
            }
            for (c, a, b) in cnt.values() {
                let eave = (a.z - r.eave_z).abs() < 1e-9 && (b.z - r.eave_z).abs() < 1e-9;
                assert!(*c == 2 || (*c == 1 && eave), "open edge {a:?} {b:?} x{c}");
            }
            // the projection of the sloped faces covers the outline with overhang exactly once
            let plan: f64 = r
                .faces
                .iter()
                .filter(|f| f.sloped)
                .map(|f| poly::area(&f.pts.iter().map(|p| v2(p.x, p.y)).collect::<Vec<_>>()).abs())
                .sum();
            if overhang == 0.0 {
                near(plan, 60.0, "plan");
            } else {
                assert!(plan > 60.0);
            }
        }
    }

    #[test]
    fn overhangs_that_meet_in_a_slit_make_a_valley_and_keep_the_planes() {
        let ring = vec![
            v2(0.0, 0.0),
            v2(12.0, 0.0),
            v2(12.0, 10.0),
            v2(6.4, 10.0),
            v2(6.4, 3.0),
            v2(5.6, 3.0),
            v2(5.6, 10.0),
            v2(0.0, 10.0),
        ];
        let r = Footprint {
            ring,
            slopes: vec![Some(30.0); 8],
            base_z: 3.0,
            overhang: 0.5,
            mansard: None,
        }
        .build()
        .unwrap();
        let k = 30f64.to_radians().tan();
        // the roof starts at the wall line on both sides of the slit
        near(
            r.top_at(v2(7.4, 7.0)).unwrap(),
            3.0 + k,
            "right of the slit",
        );
        near(r.top_at(v2(4.6, 7.0)).unwrap(), 3.0 + k, "left of the slit");
        near(r.top_at(v2(6.0, 7.0)).unwrap(), 3.0 - 0.4 * k, "valley");
        let valley: f64 = r
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Valley && l.a.z == l.b.z)
            .map(|l| (l.b - l.a).len())
            .sum();
        near(valley, 7.0, "valley length");
    }

    #[test]
    fn a_slope_runs_on_over_a_gable_that_it_comes_level_with() {
        // edge 2 (a gable) lies 2 m further in than edge 0; the slope of edge 0 reaches its line
        let ring = vec![
            v2(0.0, 0.0),
            v2(6.0, 0.0),
            v2(6.0, 2.0),
            v2(10.0, 2.0),
            v2(10.0, 8.0),
            v2(0.0, 8.0),
        ];
        let r = Footprint {
            ring,
            slopes: vec![Some(30.0), None, None, None, None, None],
            base_z: 0.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        let k = 30f64.to_radians().tan();
        for p in [v2(3.0, 5.0), v2(8.0, 5.0), v2(9.9, 7.9)] {
            near(r.top_at(p).unwrap(), p.y * k, "one plane");
        }
        near(r.quantities().plan_area, 72.0, "plan");
        let gable = r.faces.iter().find(|f| f.edge == 2).unwrap();
        near(
            gable.pts.iter().map(|p| p.z).fold(f64::MIN, f64::max),
            2.0 * k,
            "level top",
        );
    }

    #[test]
    fn collinear_and_reflex_inputs() {
        // extra vertex on an edge, clockwise winding
        let ring = vec![
            v2(0.0, 0.0),
            v2(0.0, 6.0),
            v2(10.0, 6.0),
            v2(10.0, 0.0),
            v2(5.0, 0.0),
        ];
        let r = Footprint {
            ring,
            slopes: vec![Some(30.0); 5],
            base_z: 0.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        near(r.quantities().ridge, 4.0, "ridge");
        // cross shape (4 reflex vertices)
        let c = vec![
            v2(4.0, 0.0),
            v2(8.0, 0.0),
            v2(8.0, 4.0),
            v2(12.0, 4.0),
            v2(12.0, 8.0),
            v2(8.0, 8.0),
            v2(8.0, 12.0),
            v2(4.0, 12.0),
            v2(4.0, 8.0),
            v2(0.0, 8.0),
            v2(0.0, 4.0),
            v2(4.0, 4.0),
        ];
        let r = Footprint {
            ring: c,
            slopes: vec![Some(45.0); 12],
            base_z: 0.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        let q = r.quantities();
        near(q.plan_area, 80.0, "cross plan");
        near(q.area, 80.0 * 2f64.sqrt(), "cross area");
        near(q.ridge, 16.0, "cross ridges");
        assert!(r.mesh(0.1).is_watertight());
        assert!(matches!(
            Footprint {
                ring: rect(10.0, 6.0),
                slopes: vec![None; 4],
                base_z: 0.0,
                overhang: 0.0,
                mansard: None
            }
            .build(),
            Err(RoofError::NoSlopedEdge)
        ));
    }

    #[test]
    fn extrusion_and_underside_profile() {
        let e = Extrusion {
            a: v2(0.0, 0.0),
            b: v2(8.0, 0.0),
            profile: vec![(0.0, 0.0), (4.0, 2.0), (8.0, 0.0)],
            depth: 10.0,
        };
        let r = e.build(3.0).unwrap();
        let q = r.quantities();
        near(q.area, 2.0 * 20f64.sqrt() * 10.0, "area");
        near(q.volume_under, 8.0 * 2.0 / 2.0 * 10.0, "volume");
        near(q.ridge, 10.0, "ridge");
        // wall along y=5 under the ridge: roof underside = top − t/cos
        let h = Footprint {
            ring: rect(10.0, 6.0),
            slopes: vec![Some(45.0), None, Some(45.0), None],
            base_z: 3.0,
            overhang: 0.0,
            mansard: None,
        }
        .build()
        .unwrap();
        let p = h.underside_along(v2(0.0, 0.0), v2(0.0, 6.0), 0.0);
        assert_eq!(p.len(), 3, "{p:?}");
        near(p[1].0, 3.0, "u ridge");
        near(p[1].1, 6.0, "z ridge");
        let p = h.underside_along(v2(0.0, 0.0), v2(0.0, 6.0), 0.1);
        near(p[0].1, 3.0 - 0.1 * 2f64.sqrt(), "underside at eave");
    }
}

#[cfg(test)]
#[path = "roof_plan_tests.rs"]
mod plan_tests;

#[cfg(test)]
#[path = "roof_corpus_tests.rs"]
mod corpus_tests;

#[cfg(test)]
mod eave_tests {
    use super::*;

    fn house(slopes: Vec<Option<f64>>) -> Footprint {
        Footprint {
            ring: vec![v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 6.0), v2(0.0, 6.0)],
            slopes,
            base_z: 3.0,
            overhang: 0.5,
            mansard: None,
        }
    }

    fn extent(r: &Roof) -> [f64; 4] {
        let mut e = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in r.faces.iter().flat_map(|f| f.pts.iter()) {
            e = [e[0].min(p.x), e[1].min(p.y), e[2].max(p.x), e[3].max(p.y)];
        }
        e
    }

    fn near(a: [f64; 4], b: [f64; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
    }

    #[test]
    fn no_edge_overhang_builds_the_roof_as_before() {
        let f = house(vec![Some(30.0); 4]);
        assert_eq!(f.build_eaves(&[None; 4]).unwrap(), f.build().unwrap());
    }

    #[test]
    fn one_edge_overhangs_more_the_planes_stay_and_the_plan_is_offset_edge_by_edge() {
        let f = house(vec![Some(30.0); 4]);
        let r = f.build_eaves(&[Some(1.2), None, None, None]).unwrap();
        assert!(near(extent(&r), [-0.5, -1.2, 10.5, 6.5]), "{:?}", extent(&r));
        let tan = 30f64.to_radians().tan();
        let eave = |y: f64| {
            r.lines
                .iter()
                .find(|l| {
                    l.kind == LineKind::Eave && (l.a.y - y).abs() < 1e-9 && (l.b.y - y).abs() < 1e-9
                })
                .map(|l| l.a.z)
        };
        assert!((eave(-1.2).unwrap() - (3.0 - 1.2 * tan)).abs() < 1e-9);
        assert!((eave(6.5).unwrap() - (3.0 - 0.5 * tan)).abs() < 1e-9);
        // the ridge is where it was
        let top = |r: &Roof| {
            r.faces
                .iter()
                .flat_map(|f| f.pts.iter())
                .map(|p| p.z)
                .fold(f64::MIN, f64::max)
        };
        assert!((top(&r) - top(&f.build().unwrap())).abs() < 1e-9);
        // every face lies on its own plane through the wall line at base_z
        for face in r.faces.iter().filter(|f| f.sloped) {
            for p in &face.pts {
                let d = [p.y, 10.0 - p.x, 6.0 - p.y, p.x][face.edge];
                assert!((p.z - (3.0 + d * tan)).abs() < 1e-9, "edge {}: {p:?}", face.edge);
            }
        }
    }

    /// An L of 10 x 12 with the inner corner at (6, 6): the eave over (10, 6)-(6, 6) hangs out
    /// 1.2, the others 0.3. The offset outline is 6.6 x 12.6 + 4.0 x 7.5 = 113.16 m².
    #[test]
    fn at_an_inner_corner_the_wider_overhang_runs_to_the_eave_line_of_its_neighbour() {
        let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (6.0, 6.0), (6.0, 12.0), (0.0, 12.0)];
        let eaves: Vec<_> = (0..6).map(|i| Some(if i == 2 { 1.2 } else { 0.3 })).collect();
        // the neighbour across the inner corner as steep as the wide eave, then flatter
        for deg in [45.0, 30.0] {
            let mut f = house(vec![Some(45.0); 6]);
            f.ring = ring.iter().map(|p| v2(p.0, p.1)).collect();
            f.slopes[3] = Some(deg);
            let r = f.build_eaves(&eaves).unwrap();
            let q = r.quantities();
            assert!((q.plan_area - 113.16).abs() < 1e-6, "{deg}: plan {}", q.plan_area);
            let wide: f64 = r
                .lines
                .iter()
                .filter(|l| l.kind == LineKind::Eave && (l.a.y - 7.2).abs() < 1e-9 && (l.b.y - 7.2).abs() < 1e-9)
                .map(|l| (l.b - l.a).len())
                .sum();
            assert!((wide - 4.0).abs() < 1e-6, "{deg}: eave {wide}");
            // the added corner lies on the plane of its face
            let z = r.top_at(v2(6.4, 7.0)).unwrap();
            assert!((z - 2.0).abs() < 1e-9, "{deg}: {z}");
            if deg == 45.0 {
                assert!((q.eave - 46.4).abs() < 1e-6, "eaves {}", q.eave);
                let v = r.mesh(0.2).volume();
                assert!((v - 113.16 * 0.2 * 2f64.sqrt()).abs() < 1e-6, "volume {v}");
            }
        }
    }

    /// Gable roof 10 x 6 with 30 and 45 degrees: the ridge is at y = 9 - 3√3, 3√3 - 3 above the walls.
    #[test]
    fn a_gable_roof_of_two_slopes_has_its_ridge_off_the_middle() {
        let mut f = house(vec![Some(30.0), None, Some(45.0), None]);
        f.overhang = 0.0;
        let r = f.build().unwrap();
        let (y, h) = (9.0 - 27f64.sqrt(), 27f64.sqrt() - 3.0);
        let ridge = r.lines.iter().find(|l| l.kind == LineKind::Ridge).unwrap();
        for p in [ridge.a, ridge.b] {
            assert!((p.y - y).abs() < 1e-9 && (p.z - 3.0 - h).abs() < 1e-9, "{p:?}");
        }
        let q = r.quantities();
        let area = 10.0 * (2.0 * h + 2f64.sqrt() * h);
        assert!((q.area - area).abs() < 1e-6, "{} {area}", q.area);
        assert!((q.gable_area - 6.0 * h).abs() < 1e-6, "{}", q.gable_area);
        assert!((q.volume_under - 30.0 * h).abs() < 1e-6, "{}", q.volume_under);
    }

    #[test]
    fn a_gable_edge_takes_its_own_overhang_and_a_negative_one_is_refused() {
        let f = house(vec![Some(30.0), None, Some(30.0), None]);
        let r = f.build_eaves(&[None, Some(1.0), None, None]).unwrap();
        assert!(near(extent(&r), [-0.5, -0.5, 11.0, 6.5]), "{:?}", extent(&r));
        assert_eq!(f.build_eaves(&[Some(-0.1), None, None, None]), Err(RoofError::BadOverhang));
    }
}

#[cfg(test)]
mod mitre_tests {
    use super::*;

    fn vault(segments: usize, rise: f64) -> Roof {
        let profile = (0..=segments)
            .map(|i| {
                let a = std::f64::consts::PI * i as f64 / segments as f64;
                (4.0 - 4.0 * a.cos(), rise * a.sin())
            })
            .collect();
        Extrusion {
            a: v2(0.0, 0.0),
            b: v2(8.0, 0.0),
            profile,
            depth: 6.0,
        }
        .build(3.0)
        .unwrap()
    }

    /// z of the lowest triangle of the mesh above a plan point.
    fn ray(m: &Mesh, p: V2) -> f64 {
        let mut low = f64::MAX;
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            let (u, v) = (v2(b.x - a.x, b.y - a.y), v2(c.x - a.x, c.y - a.y));
            let det = u.cross(v);
            if det.abs() < 1e-12 {
                continue;
            }
            let w = p - v2(a.x, a.y);
            let (s, q) = (w.cross(v) / det, u.cross(w) / det);
            if s >= -1e-9 && q >= -1e-9 && s + q <= 1.0 + 1e-9 {
                low = low.min(a.z + s * (b.z - a.z) + q * (c.z - a.z));
            }
        }
        low
    }

    /// Distance from the underside point to the top surface of a convex roof.
    fn thickness_at(r: &Roof, p: V2, z: f64) -> f64 {
        r.faces
            .iter()
            .map(|f| {
                let n = newell(&f.pts);
                (plane_z(f, p) - z) * n.z.abs() / n.len()
            })
            .fold(f64::MAX, f64::min)
    }

    #[test]
    fn a_vault_has_one_thickness_across_its_folds() {
        let t = 0.25;
        for segments in [4, 8, 24] {
            let r = vault(segments, 4.0);
            let m = r.mesh(t);
            assert!(m.is_watertight(), "{segments} segments");
            for i in 0..=400 {
                let p = v2(0.001 + 7.998 * i as f64 / 400.0, 3.0);
                let z = r.underside_at(p, t).unwrap();
                assert!(
                    (thickness_at(&r, p, z) - t).abs() < 1e-9,
                    "{segments} {p:?}"
                );
                assert!(
                    (ray(&m, p) - z).abs() < 1e-3,
                    "{segments} {p:?} {} {z}",
                    ray(&m, p)
                );
            }
            // the line query of the wall trim reads the same surface
            for (u, z) in r.underside_along(v2(0.001, 3.0), v2(7.999, 3.0), t) {
                let p = v2(0.001 + u, 3.0);
                assert!(
                    (r.underside_at(p, t).unwrap() - z).abs() < 1e-6,
                    "{segments} {u}"
                );
            }
        }
    }

    #[test]
    fn the_volume_of_a_mitred_body_is_top_minus_underside() {
        let (r, t) = (vault(8, 4.0), 0.25);
        // independent of the mesh: integral of top − underside across the profile × depth
        let n = 40_000;
        let area: f64 = (0..n)
            .map(|i| {
                let p = v2(8.0 * (i as f64 + 0.5) / n as f64, 3.0);
                (r.top_at(p).unwrap() - r.underside_at(p, t).unwrap()) * 8.0 / n as f64
            })
            .sum();
        assert!((r.mesh(t).volume() - area * 6.0).abs() < 1e-4);
        let layers = r.layer_volumes(&[0.05, 0.2]);
        assert!((layers.iter().sum::<f64>() - r.mesh(t).volume()).abs() < 1e-9);
        assert!(layers.iter().all(|v| *v > 0.0));
    }

    #[test]
    fn facets_shorter_than_their_offset_leave_a_clean_body() {
        // steep springing, many facets, very thick roof
        for (segments, t) in [(64, 0.25), (24, 1.5), (8, 2.5)] {
            let r = vault(segments, 7.0);
            let m = r.mesh(t);
            assert!(m.is_watertight(), "{segments} {t}");
            assert!(m.volume() > 0.0);
            for i in 1..80 {
                let p = v2(8.0 * i as f64 / 80.0, 3.0);
                assert!(
                    r.underside_at(p, t).unwrap() < r.top_at(p).unwrap(),
                    "{segments} {t} {p:?}"
                );
            }
        }
    }

    #[test]
    fn mansard_and_gambrel_roofs_are_mitred_and_hip_roofs_left_alone() {
        use crate::roof_shape::{preset, Preset};
        let ring = [v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 8.0), v2(0.0, 8.0)];
        let t = 0.25;
        let build = |p: Preset| {
            let (slopes, mansard) = preset(&ring, p, 70.0, Some(25.0), 1.5);
            Footprint {
                ring: ring.to_vec(),
                slopes,
                base_z: 3.0,
                overhang: 0.3,
                mansard,
            }
            .build()
            .unwrap()
        };
        for p in [Preset::Mansard, Preset::Gambrel] {
            let r = build(p);
            assert!(r.mitre(t).is_some(), "{}", p.name());
            let m = r.mesh(t);
            assert!(m.is_watertight(), "{}", p.name());
            for i in 0..=30 {
                for k in 0..=24 {
                    let q = v2(10.0 * i as f64 / 30.0, 8.0 * k as f64 / 24.0);
                    let z = r.underside_at(q, t).unwrap();
                    assert!((thickness_at(&r, q, z) - t).abs() < 1e-9);
                    assert!((ray(&m, q) - z).abs() < 1e-3, "{} {q:?}", p.name());
                }
            }
        }
        for p in [Preset::Gable, Preset::Hip, Preset::Shed] {
            assert!(build(p).mitre(t).is_none(), "{}", p.name());
        }
    }

    #[test]
    fn equal_drops_are_not_mitred() {
        let r = Extrusion {
            a: v2(0.0, 0.0),
            b: v2(8.0, 0.0),
            profile: vec![(0.0, 0.0), (4.0, 3.0), (8.0, 0.0)],
            depth: 6.0,
        }
        .build(3.0)
        .unwrap();
        assert!(r.mitre(0.25).is_none());
        assert_eq!(r.layer_volumes(&[0.25]), vec![r.quantities().area * 0.25]);
    }
}
