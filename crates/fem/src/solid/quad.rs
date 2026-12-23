// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ten-node tetrahedra: a node in the middle of every edge, on the round surface where the body
//! is round. Corner order as in the straight cell, then the edges of [`EDGE`].

use std::collections::{HashMap, HashSet};

use super::body::{bow, key, Body};
use super::mesher::{At, Coarse};
use super::v3::*;

/// Corners of the edges that carry the nodes 4 to 9.
pub const EDGE: [(usize, usize); 6] = [(0, 1), (1, 2), (0, 2), (0, 3), (1, 3), (2, 3)];

/// Outer side of a cell: three corners seen from outside, then the nodes between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub v: [usize; 6],
    pub face: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub x: Vec<P3>,
    pub t: Vec<[usize; 10]>,
    pub skin: Vec<Side>,
    pub min_quality: f64,
}

/// Shape functions and their slopes along the last three volume coordinates.
pub struct Shape {
    pub n: [f64; 10],
    pub d: [P3; 10],
}

impl Shape {
    pub fn at(l: [f64; 4]) -> Shape {
        const DL: [P3; 4] = [[-1.0, -1.0, -1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut s = Shape { n: [0.0; 10], d: [[0.0; 3]; 10] };
        for i in 0..4 {
            s.n[i] = l[i] * (2.0 * l[i] - 1.0);
            s.d[i] = mul(DL[i], 4.0 * l[i] - 1.0);
        }
        for (k, (i, j)) in EDGE.into_iter().enumerate() {
            s.n[4 + k] = 4.0 * l[i] * l[j];
            s.d[4 + k] = add(mul(DL[j], 4.0 * l[i]), mul(DL[i], 4.0 * l[j]));
        }
        s
    }

    /// The four points of the second-order rule; each has the weight 1/24 of the unit cell.
    pub fn gauss() -> [Shape; 4] {
        [0, 1, 2, 3].map(|i| Shape::at(gauss_point(i)))
    }

    /// Determinant of the map from the unit cell.
    pub fn det(&self, x: &[P3; 10]) -> f64 {
        let j = self.map(x);
        dot(j[0], cross(j[1], j[2]))
    }

    /// Columns d x / d xi of the map.
    fn map(&self, x: &[P3; 10]) -> [P3; 3] {
        let mut j = [[0.0; 3]; 3];
        for (d, x) in self.d.iter().zip(x) {
            for r in 0..3 {
                j[r] = add(j[r], mul(*x, d[r]));
            }
        }
        j
    }

    /// Determinant and the slopes of the shape functions in space.
    pub fn slopes(&self, x: &[P3; 10]) -> (f64, [P3; 10]) {
        let (inv, det) = adjugate(self.map(x));
        let g = self.d.map(|d| {
            [0, 1, 2].map(|k| (inv[k][0] * d[0] + inv[k][1] * d[1] + inv[k][2] * d[2]) / det)
        });
        (det, g)
    }
}

pub const GAUSS_NEAR: f64 = 0.585_410_196_624_968_5;
pub const GAUSS_FAR: f64 = 0.138_196_601_125_010_5;

fn gauss_point(i: usize) -> [f64; 4] {
    let mut l = [GAUSS_FAR; 4];
    l[i] = GAUSS_NEAR;
    l
}

impl Mesh {
    pub fn cell(&self, t: &[usize; 10]) -> [P3; 10] {
        t.map(|v| self.x[v])
    }

    pub fn volume(&self) -> f64 {
        let g = Shape::gauss();
        self.t.iter().map(|t| g.iter().map(|g| g.det(&self.cell(t)) / 24.0).sum::<f64>()).sum()
    }

    /// Number of parts that do not touch.
    pub fn pieces(&self) -> usize {
        let mut up: Vec<usize> = (0..self.x.len()).collect();
        fn root(up: &mut [usize], mut i: usize) -> usize {
            while up[i] != i {
                up[i] = up[up[i]];
                i = up[i];
            }
            i
        }
        for t in &self.t {
            for k in 1..10 {
                let (a, b) = (root(&mut up, t[0]), root(&mut up, t[k]));
                up[a.max(b)] = a.min(b);
            }
        }
        (0..up.len()).filter(|&i| up[i] == i).count()
    }

    /// Ten-node mesh with straight sides from corners and cells; `face` names the outer sides.
    pub fn straight(x: Vec<P3>, t: &[[usize; 4]], skin: &[([usize; 3], usize)]) -> Mesh {
        let mut m = Mesh { x, ..Mesh::default() };
        let mut mid = HashMap::new();
        m.add_cells(t, &mut mid);
        m.skin = skin.iter().map(|&(f, face)| Side { v: side_nodes(f, &mid), face }).collect();
        m
    }

    fn add_cells(&mut self, t: &[[usize; 4]], mid: &mut HashMap<(usize, usize), usize>) {
        for c in t {
            let mut v = [0; 10];
            v[..4].copy_from_slice(c);
            for (k, (i, j)) in EDGE.into_iter().enumerate() {
                v[4 + k] = *mid.entry(key(c[i], c[j])).or_insert_with(|| {
                    self.x.push(lerp(self.x[c[i]], self.x[c[j]], 0.5));
                    self.x.len() - 1
                });
            }
            self.t.push(v);
        }
    }

    /// Ten-node mesh with the middle nodes of the outer edges on the round surface.
    pub fn curved(b: &Body, c: &Coarse) -> Mesh {
        // points that no cell uses are left out
        let mut id = vec![usize::MAX; c.x.len()];
        let mut m = Mesh { min_quality: c.min_quality, ..Mesh::default() };
        let mut old = vec![];
        for &v in c.t.iter().flatten() {
            if id[v] == usize::MAX {
                id[v] = m.x.len();
                m.x.push(c.x[v]);
                old.push(v);
            }
        }
        let mut mid = HashMap::new();
        let t: Vec<[usize; 4]> = c.t.iter().map(|t| t.map(|v| id[v])).collect();
        m.add_cells(&t, &mut mid);
        let normal = |v: usize, face: usize| match c.at[v] {
            At::Corner(p) => b.vertex_normal(p, face),
            At::Edge(l, u) => b.curve_normal(l, u, face),
            _ => b.project(c.x[v], face).map_or([0.0; 3], |p| p.1),
        };
        let mut done = HashSet::new();
        for l in &c.lines {
            let e = key(id[l.ends[0]], id[l.ends[1]]);
            let Some(&n) = mid.get(&e) else { continue };
            done.insert(n);
            let total = b.curves[l.curve].length();
            let place = |v: usize, end: f64| match c.at[v] {
                At::Edge(_, u) => u,
                _ => end,
            };
            let (mut u, mut w) = (place(l.ends[0], 0.0), place(l.ends[1], total));
            if b.curves[l.curve].closed {
                // the pieces next to the seam run over the start of the curve
                if u > w && l.i == 0 {
                    u -= total;
                } else if u > w {
                    w += total;
                }
                m.x[n] = b.curve_point(l.curve, ((u + w) / 2.0).rem_euclid(total));
            } else {
                m.x[n] = b.curve_point(l.curve, (u + w) / 2.0);
            }
        }
        for &(f, face) in &c.skin {
            for k in 0..3 {
                let (p, q) = (f[k], f[(k + 1) % 3]);
                let Some(&n) = mid.get(&key(id[p], id[q])) else { continue };
                if done.insert(n) {
                    let c2 = bow(c.x[p], c.x[q], normal(p, face), normal(q, face));
                    m.x[n] = sub(m.x[n], mul(c2, 0.25));
                }
            }
        }
        m.skin = c
            .skin
            .iter()
            .map(|&(f, face)| Side { v: side_nodes(f.map(|v| id[v]), &mid), face })
            .collect();
        m.unfold();
        m
    }

    /// Straightens the edges of cells that a curved side would turn inside out.
    fn unfold(&mut self) {
        let mut look: Vec<Shape> = Shape::gauss().into();
        for i in 0..4 {
            look.push(Shape::at([0, 1, 2, 3].map(|k| if k == i { 1.0 } else { 0.0 })));
        }
        for (i, j) in EDGE {
            look.push(Shape::at([0, 1, 2, 3].map(|k| if k == i || k == j { 0.5 } else { 0.0 })));
        }
        for round in 0..10 {
            let mut changed = false;
            for i in 0..self.t.len() {
                let t = self.t[i];
                let x = self.cell(&t);
                let least = look.iter().map(|s| s.det(&x)).fold(f64::INFINITY, f64::min);
                if least >= 0.15 * vol6(x[0], x[1], x[2], x[3]) {
                    continue;
                }
                for (k, (a, b)) in EDGE.into_iter().enumerate() {
                    let s = lerp(x[a], x[b], 0.5);
                    if dist(s, x[4 + k]) > 1e-9 * dist(x[a], x[b]) {
                        self.x[t[4 + k]] = lerp(x[4 + k], s, if round < 3 { 0.5 } else { 1.0 });
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
}

fn side_nodes(f: [usize; 3], mid: &HashMap<(usize, usize), usize>) -> [usize; 6] {
    let m = |a: usize, b: usize| mid.get(&key(a, b)).copied().unwrap_or(a);
    [f[0], f[1], f[2], m(f[0], f[1]), m(f[1], f[2]), m(f[2], f[0])]
}
