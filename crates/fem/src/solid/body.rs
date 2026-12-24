// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Closed triangle body: welded points, faces (smooth patches), sharp edges as curves, vertex
//! normals. A face of a round shape is one patch, so a person holds or loads it as one.

use std::collections::{BTreeMap, HashMap};

use super::bvh::Bvh;
use super::v3::*;

/// Triangles that meet at a smaller angle than this belong to one face.
pub const SMOOTH_DEG: f64 = 35.0;

/// Why a triangle body can not be meshed.
#[derive(Clone, Debug, PartialEq)]
pub enum BodyFault {
    Empty,
    /// A number that is not finite.
    NotFinite,
    /// Edges that do not belong to exactly two triangles; a point on the first one.
    Open {
        edges: usize,
        at: P3,
    },
    /// Closed bodies that share whole edges or sides; a point where they meet.
    Unmerged {
        at: P3,
    },
    /// Neighbouring triangles run in opposite directions.
    Twisted {
        at: P3,
    },
    /// Triangles without area that no neighbour could take up.
    Needles {
        at: P3,
    },
}

/// Sharp edge line between two faces.
#[derive(Clone, Debug)]
pub struct Curve {
    pub v: Vec<usize>,
    /// Length from the start to each point of `v`.
    pub s: Vec<f64>,
    pub faces: [usize; 2],
    pub closed: bool,
    /// The material angle along the line is over 180 degrees: stress has no finite peak there.
    pub hollow: bool,
}

impl Curve {
    pub fn length(&self) -> f64 {
        self.s[self.s.len() - 1]
    }
    /// Segment index and the share of it at length `u`.
    fn seg(&self, u: f64) -> (usize, f64) {
        let j = self.s.partition_point(|&s| s <= u).clamp(1, self.s.len() - 1) - 1;
        (j, ((u - self.s[j]) / (self.s[j + 1] - self.s[j])).clamp(0.0, 1.0))
    }
}

pub struct Body {
    pub p: Vec<P3>,
    pub t: Vec<[usize; 3]>,
    pub n: Vec<P3>,
    pub area: Vec<f64>,
    /// Face number of every triangle.
    pub face: Vec<usize>,
    pub faces: usize,
    pub volume: f64,
    /// Every edge with its two triangles.
    pub edges: BTreeMap<(usize, usize), [usize; 2]>,
    pub curves: Vec<Curve>,
    pub corners: Vec<usize>,
    /// Smooth normal of a point within a face, by (point, face).
    normal: HashMap<(usize, usize), P3>,
    /// Faces that meet at a point.
    pub around: Vec<Vec<usize>>,
    bvh: Bvh,
}

pub fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Offset of the quadratic arc through `p` and `q` with the end normals `n` and `m`:
/// point(t) = p + t (q - p) - c t (1 - t). Zero for a flat or badly bent pair.
pub fn bow(p: P3, q: P3, n: P3, m: P3) -> P3 {
    let c = dot(n, m);
    if !(0.5..1.0 - 1e-9).contains(&c) {
        return [0.0; 3];
    }
    let d = sub(q, p);
    let (a, b) = (dot(n, d), -dot(m, d));
    let k = 1.0 / (1.0 - c * c);
    add(mul(n, (a - c * b) * k), mul(m, (b - c * a) * k))
}

fn weld(p: &[P3], t: &[[usize; 3]]) -> (Vec<P3>, Vec<[usize; 3]>, f64) {
    let (lo, hi) = bounds(p);
    let tol = 1e-8 * dist(lo, hi);
    let cell = 4.0 * tol.max(f64::MIN_POSITIVE);
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut out: Vec<P3> = vec![];
    let id: Vec<usize> = p
        .iter()
        .map(|&x| {
            let c = [0, 1, 2].map(|k| ((x[k] - lo[k]) / cell).floor() as i64);
            for i in 0..27i64 {
                let q = [c[0] + i % 3 - 1, c[1] + i / 3 % 3 - 1, c[2] + i / 9 - 1];
                if let Some(l) = grid.get(&q) {
                    if let Some(&j) = l.iter().find(|&&j| dist(out[j], x) <= tol) {
                        return j;
                    }
                }
            }
            out.push(x);
            grid.entry(c).or_default().push(out.len() - 1);
            out.len() - 1
        })
        .collect();
    let t = t
        .iter()
        .map(|t| t.map(|v| id[v]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
        .collect();
    (out, t, tol)
}

fn edge_map(t: &[[usize; 3]]) -> BTreeMap<(usize, usize), Vec<usize>> {
    let mut e: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, t) in t.iter().enumerate() {
        for k in 0..3 {
            e.entry(key(t[k], t[(k + 1) % 3])).or_default().push(i);
        }
    }
    e
}

/// Triangles without height hand their long edge to the neighbour behind it.
fn drop_needles(p: &[P3], t: &mut [[usize; 3]], tol: f64) -> Result<(), BodyFault> {
    for _ in 0..50 {
        let mut e = edge_map(t);
        let mut again = false;
        let mut left = None;
        for i in 0..t.len() {
            let c = t[i];
            let l: Vec<f64> = (0..3).map(|k| dist(p[c[k]], p[c[(k + 1) % 3]])).collect();
            let k = (0..3).max_by(|&x, &y| l[x].total_cmp(&l[y])).unwrap_or(0);
            let h = len(cross(sub(p[c[1]], p[c[0]]), sub(p[c[2]], p[c[0]]))) / l[k];
            if h > 2.0 * tol {
                continue;
            }
            let (a, b, x) = (c[k], c[(k + 1) % 3], c[(k + 2) % 3]);
            left = Some(p[x]);
            let pair = e.get(&key(a, b)).filter(|v| v.len() == 2);
            let Some(o) = pair.and_then(|v| v.iter().copied().find(|&o| o != i)) else {
                continue;
            };
            let Some(&d) = t[o].iter().find(|&&v| v != a && v != b) else { continue };
            if d == x || e.contains_key(&key(x, d)) {
                continue;
            }
            t[i] = [a, d, x];
            t[o] = [d, b, x];
            again = true;
            e = edge_map(t);
        }
        match (left, again) {
            (None, _) => return Ok(()),
            (Some(at), false) => return Err(BodyFault::Needles { at }),
            _ => {}
        }
    }
    Err(BodyFault::Needles { at: p[0] })
}

impl Body {
    pub fn new(points: &[P3], tris: &[[usize; 3]]) -> Result<Body, BodyFault> {
        if tris.is_empty() || tris.iter().flatten().any(|&v| v >= points.len()) {
            return Err(BodyFault::Empty);
        }
        if points.iter().flatten().any(|x| !x.is_finite()) {
            return Err(BodyFault::NotFinite);
        }
        let (p, mut t, tol) = weld(points, tris);
        if t.is_empty() {
            return Err(BodyFault::Empty);
        }
        let first = edge_map(&t);
        let open: Vec<_> = first.iter().filter(|(_, v)| v.len() != 2).collect();
        if let Some((&(a, b), _)) = open.first() {
            if open.iter().all(|(_, v)| v.len() % 2 == 0) {
                return Err(BodyFault::Unmerged { at: lerp(p[a], p[b], 0.5) });
            }
            return Err(BodyFault::Open { edges: open.len(), at: lerp(p[a], p[b], 0.5) });
        }
        drop_needles(&p, &mut t, tol)?;
        let vol: f64 = t.iter().map(|t| dot(p[t[0]], cross(p[t[1]], p[t[2]]))).sum();
        if vol < 0.0 {
            t.iter_mut().for_each(|t| t.swap(1, 2));
        }
        let mut edges = BTreeMap::new();
        for ((a, b), v) in edge_map(&t) {
            let &[x, y] = v.as_slice() else {
                return Err(BodyFault::Open { edges: 1, at: lerp(p[a], p[b], 0.5) });
            };
            let runs = |i: usize| (0..3).any(|k| t[i][k] == a && t[i][(k + 1) % 3] == b);
            if runs(x) == runs(y) {
                return Err(BodyFault::Twisted { at: lerp(p[a], p[b], 0.5) });
            }
            edges.insert((a, b), [x, y]);
        }
        let raw: Vec<P3> =
            t.iter().map(|t| cross(sub(p[t[1]], p[t[0]]), sub(p[t[2]], p[t[0]]))).collect();
        let n: Vec<P3> = raw.iter().map(|&c| unit(c)).collect();
        let bvh = Bvh::new(&p, &t);
        let mut b = Body {
            area: raw.iter().map(|&c| len(c) / 2.0).collect(),
            n,
            face: vec![usize::MAX; t.len()],
            faces: 0,
            volume: vol.abs() / 6.0,
            edges,
            curves: vec![],
            corners: vec![],
            normal: HashMap::new(),
            around: vec![vec![]; p.len()],
            bvh,
            p,
            t,
        };
        let sharp = b.find_faces();
        b.vertex_normals();
        b.trace(&sharp);
        Ok(b)
    }

    /// Solids that hang together by more than a point. A closed surface around a hollow inside
    /// turns inwards and does not count.
    pub fn pieces(&self) -> usize {
        fn root(up: &mut [usize], mut i: usize) -> usize {
            while up[i] != i {
                up[i] = up[up[i]];
                i = up[i];
            }
            i
        }
        let mut up: Vec<usize> = (0..self.t.len()).collect();
        for &[x, y] in self.edges.values() {
            let (a, b) = (root(&mut up, x), root(&mut up, y));
            up[a.max(b)] = a.min(b);
        }
        let c = self.p[self.t[0][0]];
        let mut volume: BTreeMap<usize, f64> = BTreeMap::new();
        for (i, t) in self.t.iter().enumerate() {
            let p = t.map(|v| sub(self.p[v], c));
            *volume.entry(root(&mut up, i)).or_default() += dot(p[0], cross(p[1], p[2]));
        }
        volume.values().filter(|&&v| v > 0.0).count()
    }

    /// Fills `face`; returns the sharp edges.
    fn find_faces(&mut self) -> Vec<(usize, usize)> {
        let lim = SMOOTH_DEG.to_radians().cos();
        let sharp: Vec<(usize, usize)> = self
            .edges
            .iter()
            .filter(|(_, &[a, b])| dot(self.n[a], self.n[b]) < lim)
            .map(|(&k, _)| k)
            .collect();
        for i in 0..self.t.len() {
            if self.face[i] != usize::MAX {
                continue;
            }
            self.face[i] = self.faces;
            let mut st = vec![i];
            while let Some(c) = st.pop() {
                for k in 0..3 {
                    let e = key(self.t[c][k], self.t[c][(k + 1) % 3]);
                    if sharp.binary_search(&e).is_ok() {
                        continue;
                    }
                    for o in self.edges[&e] {
                        if self.face[o] == usize::MAX {
                            self.face[o] = self.faces;
                            st.push(o);
                        }
                    }
                }
            }
            self.faces += 1;
        }
        sharp
    }

    fn vertex_normals(&mut self) {
        for (i, t) in self.t.iter().enumerate() {
            for k in 0..3 {
                let a = unit(sub(self.p[t[(k + 1) % 3]], self.p[t[k]]));
                let b = unit(sub(self.p[t[(k + 2) % 3]], self.p[t[k]]));
                let w = dot(a, b).clamp(-1.0, 1.0).acos();
                let n = self.normal.entry((t[k], self.face[i])).or_insert([0.0; 3]);
                *n = add(*n, mul(self.n[i], w));
                if !self.around[t[k]].contains(&self.face[i]) {
                    self.around[t[k]].push(self.face[i]);
                }
            }
        }
        self.normal.values_mut().for_each(|n| *n = unit(*n));
        self.around.iter_mut().for_each(|l| l.sort_unstable());
    }

    fn pair(&self, a: usize, b: usize) -> [usize; 2] {
        let [x, y] = self.edges[&key(a, b)].map(|t| self.face[t]);
        [x.min(y), x.max(y)]
    }

    /// The material angle at a sharp edge is over 180 degrees.
    fn hollow(&self, a: usize, b: usize) -> bool {
        let [x, y] = self.edges[&key(a, b)];
        let Some(&far) = self.t[y].iter().find(|&&v| v != a && v != b) else { return false };
        dot(self.n[x], sub(self.p[far], self.p[a])) > 0.0
    }

    /// Joins the sharp edges to curves that end in corners.
    fn trace(&mut self, sharp: &[(usize, usize)]) {
        let lim = SMOOTH_DEG.to_radians().cos();
        let mut adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &(a, b) in sharp {
            adj.entry(a).or_default().push(b);
            adj.entry(b).or_default().push(a);
        }
        adj.values_mut().for_each(|l| l.sort_unstable());
        for (&v, l) in &adj {
            let through = l.len() == 2 && {
                let (a, b) = (sub(self.p[l[0]], self.p[v]), sub(self.p[v], self.p[l[1]]));
                dot(unit(a), unit(b)) >= lim
                    && self.pair(v, l[0]) == self.pair(v, l[1])
                    && self.hollow(v, l[0]) == self.hollow(v, l[1])
            };
            if !through {
                self.corners.push(v);
            }
        }
        let mut seen = std::collections::HashSet::new();
        let ends: Vec<usize> = self.corners.iter().copied().chain(adj.keys().copied()).collect();
        for v in ends {
            for &w in &adj[&v] {
                if !seen.insert(key(v, w)) {
                    continue;
                }
                let mut c = vec![v, w];
                loop {
                    let (x, before) = (c[c.len() - 1], c[c.len() - 2]);
                    if x == v || self.corners.binary_search(&x).is_ok() {
                        break;
                    }
                    let l = &adj[&x];
                    let y = if l[0] == before { l[1] } else { l[0] };
                    seen.insert(key(x, y));
                    c.push(y);
                }
                let mut s = vec![0.0];
                for i in 1..c.len() {
                    s.push(s[i - 1] + dist(self.p[c[i]], self.p[c[i - 1]]));
                }
                self.curves.push(Curve {
                    closed: c[0] == c[c.len() - 1],
                    faces: self.pair(v, w),
                    hollow: self.hollow(v, w),
                    v: c,
                    s,
                });
            }
        }
    }

    pub fn vertex_normal(&self, v: usize, face: usize) -> P3 {
        self.normal.get(&(v, face)).copied().unwrap_or([0.0; 3])
    }

    /// Point of a curve at length `u`; round lines follow the arc, not the chords.
    pub fn curve_point(&self, c: usize, u: f64) -> P3 {
        let c = &self.curves[c];
        let (j, t) = c.seg(u);
        let (a, b) = (c.v[j], c.v[j + 1]);
        let (p, q) = (self.p[a], self.p[b]);
        let d = sub(q, p);
        if c.faces[0] == c.faces[1] {
            return add(p, mul(d, t));
        }
        let l = len(d);
        let [m0, m1] = [a, b].map(|v| {
            let x = cross(self.vertex_normal(v, c.faces[0]), self.vertex_normal(v, c.faces[1]));
            let k = len(x);
            if k < 0.2 {
                return d;
            }
            let x = mul(x, if dot(x, d) < 0.0 { -1.0 / k } else { 1.0 / k });
            if dot(x, d) > 0.8 * l {
                mul(x, l)
            } else {
                d
            }
        });
        let (t2, t3) = (t * t, t * t * t);
        add(
            add(mul(p, 2.0 * t3 - 3.0 * t2 + 1.0), mul(m0, t3 - 2.0 * t2 + t)),
            add(mul(q, 3.0 * t2 - 2.0 * t3), mul(m1, t3 - t2)),
        )
    }

    pub fn curve_normal(&self, c: usize, u: f64, face: usize) -> P3 {
        let c = &self.curves[c];
        let (j, t) = c.seg(u);
        unit(lerp(self.vertex_normal(c.v[j], face), self.vertex_normal(c.v[j + 1], face), t))
    }

    /// Point of a triangle moved from the flat facet onto the round surface it stands for.
    pub fn lift(&self, tri: usize, bc: P3) -> P3 {
        let v = self.t[tri];
        let p = v.map(|v| self.p[v]);
        let n = v.map(|v| self.vertex_normal(v, self.face[tri]));
        let mut x = mix(p, bc);
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            x = sub(x, mul(bow(p[a], p[b], n[a], n[b]), bc[a] * bc[b]));
        }
        x
    }

    /// Nearest point of a face with its normal.
    pub fn project(&self, x: P3, face: usize) -> Option<(P3, P3)> {
        let h = self.bvh.closest(&self.p, &self.t, x, |i| self.face[i] == face)?;
        let n = self.t[h.tri].map(|v| self.vertex_normal(v, face));
        Some((self.lift(h.tri, h.bc), unit(mix(n, h.bc))))
    }

    /// Nearest triangle of a face with its distance.
    pub fn nearest_on(&self, x: P3, face: usize) -> Option<(usize, f64)> {
        let h = self.bvh.closest(&self.p, &self.t, x, |i| self.face[i] == face)?;
        Some((h.tri, h.d2.sqrt()))
    }

    /// Face nearest to a point and the distance to it.
    pub fn face_at(&self, x: P3) -> (usize, f64) {
        match self.bvh.closest(&self.p, &self.t, x, |_| true) {
            Some(h) => (self.face[h.tri], h.d2.sqrt()),
            None => (0, f64::INFINITY),
        }
    }

    pub fn inside(&self, x: P3) -> bool {
        self.bvh.inside(&self.p, &self.t, x)
    }

    /// Wall thickness seen from a surface point along the inward normal `d`.
    pub fn depth(&self, x: P3, d: P3) -> Option<f64> {
        self.bvh.first_hit(&self.p, &self.t, x, d)
    }

    pub fn face_area(&self, face: usize) -> f64 {
        (0..self.t.len()).filter(|&i| self.face[i] == face).map(|i| self.area[i]).sum()
    }
}
