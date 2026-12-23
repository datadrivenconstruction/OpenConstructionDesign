// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Delaunay tetrahedra of a point set, one point at a time. The points are rounded to whole
//! numbers of 21 bits, so every test is exact in 128 bits and no tolerance can fail; the small
//! shift this gives a point is used for the topology only.

use std::collections::HashMap;

use super::v3::*;

/// Corners of the four sides of a tetrahedron, seen from outside.
pub const SIDE: [[usize; 3]; 4] = [[1, 2, 3], [0, 3, 2], [0, 1, 3], [0, 2, 1]];
/// Corner at infinity of the cells that cover the outside.
const FAR: u32 = u32::MAX;

pub fn hash(x: u32) -> u32 {
    let mut x = (x ^ (x >> 16)).wrapping_mul(0x45d9_f3b);
    x = (x ^ (x >> 16)).wrapping_mul(0x45d9_f3b);
    x ^ (x >> 16)
}

type I3 = [i64; 3];

pub struct Delaunay {
    q: Vec<I3>,
    v: Vec<[u32; 4]>,
    n: Vec<[u32; 4]>,
    alive: Vec<bool>,
    free: Vec<u32>,
    last: u32,
}

fn det3(a: [i128; 3], b: [i128; 3], c: [i128; 3]) -> i128 {
    a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0])
}

fn diff(a: I3, b: I3) -> [i128; 3] {
    [0, 1, 2].map(|k| i128::from(a[k] - b[k]))
}

impl Delaunay {
    /// Tetrahedra of the points, or None when all points lie in one plane.
    /// `step` is called now and then with the number of points done; an error of it ends the work.
    pub fn build<E>(
        x: &[P3],
        mut step: impl FnMut(usize) -> Result<(), E>,
    ) -> Result<Option<Vec<[usize; 4]>>, E> {
        if x.len() < 4 {
            return Ok(None);
        }
        let (lo, hi) = bounds(x);
        let w = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
        if w.is_nan() || w <= 0.0 {
            return Ok(None);
        }
        let s = f64::from((1 << 21) - 64) / w;
        let q: Vec<I3> = x
            .iter()
            .enumerate()
            .map(|(i, p)| {
                [0, 1, 2].map(|k| {
                    let shake = hash((3 * i + k) as u32) % 33;
                    ((p[k] - lo[k]) * s).round() as i64 + i64::from(shake)
                })
            })
            .collect();
        let spread = |x: i64| (0..10).fold(0u32, |r, b| r | (((x >> b) & 1) as u32) << (3 * b));
        let code: Vec<u32> = q
            .iter()
            .map(|p| spread(p[0] >> 11) | spread(p[1] >> 11) << 1 | spread(p[2] >> 11) << 2)
            .collect();
        let mut ord: Vec<u32> = (0..x.len() as u32).collect();
        // a few scattered points first, then the rest along a space filling line
        ord.sort_by_key(|&i| (hash(i) & 15 != 0, code[i as usize], i));
        let mut d = Delaunay { q, v: vec![], n: vec![], alive: vec![], free: vec![], last: 0 };
        let Some(first) = d.start(&ord) else { return Ok(None) };
        for (k, &i) in ord.iter().enumerate() {
            if k % 512 == 0 {
                step(k)?;
            }
            if !first.contains(&i) {
                d.insert(i);
            }
        }
        let live = (0..d.v.len()).filter(|&t| d.alive[t]).map(|t| d.v[t]);
        Ok(Some(live.filter(|v| !v.contains(&FAR)).map(|v| v.map(|i| i as usize)).collect()))
    }

    fn orient(&self, a: u32, b: u32, c: u32, p: I3) -> i128 {
        let o = self.q[a as usize];
        det3(diff(self.q[b as usize], o), diff(self.q[c as usize], o), diff(p, o))
    }

    fn in_sphere(&self, t: u32, p: I3) -> bool {
        let r = self.v[t as usize].map(|v| diff(self.q[v as usize], p));
        let s = r.map(|a| a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
        s[0] * det3(r[1], r[2], r[3]) - s[1] * det3(r[0], r[2], r[3])
            + s[2] * det3(r[0], r[1], r[3])
            - s[3] * det3(r[0], r[1], r[2])
            > 0
    }

    fn side(&self, t: u32, i: usize) -> [u32; 3] {
        SIDE[i].map(|k| self.v[t as usize][k])
    }

    fn conflict(&self, t: u32, p: I3) -> bool {
        let Some(i) = self.v[t as usize].iter().position(|&v| v == FAR) else {
            return self.in_sphere(t, p);
        };
        let [a, b, c] = self.side(t, i);
        match self.orient(a, b, c, p) {
            0 => self.in_sphere(self.n[t as usize][i], p),
            o => o < 0,
        }
    }

    fn make(&mut self, v: [u32; 4]) -> u32 {
        if let Some(t) = self.free.pop() {
            self.alive[t as usize] = true;
            self.v[t as usize] = v;
            return t;
        }
        self.v.push(v);
        self.n.push([FAR; 4]);
        self.alive.push(true);
        self.v.len() as u32 - 1
    }

    /// First tetrahedron and the four outer cells; returns its corners.
    fn start(&mut self, ord: &[u32]) -> Option<[u32; 4]> {
        let (mut a, mut b) = (ord[0], ord[1]);
        let p = |i: u32| self.q[i as usize];
        let line = |c: u32| {
            let (u, v) = (diff(p(b), p(a)), diff(p(c), p(a)));
            u[0] * v[1] == u[1] * v[0] && u[1] * v[2] == u[2] * v[1] && u[0] * v[2] == u[2] * v[0]
        };
        let c = ord[2..].iter().copied().find(|&c| !line(c))?;
        let d = ord[2..].iter().copied().find(|&d| self.orient(a, b, c, p(d)) != 0)?;
        if self.orient(a, b, c, p(d)) < 0 {
            std::mem::swap(&mut a, &mut b);
        }
        let v = [a, b, c, d];
        let t0 = self.make(v);
        let outer = SIDE.map(|f| self.make([v[f[0]], v[f[1]], v[f[2]], FAR]));
        self.n[t0 as usize] = outer;
        for g in outer {
            self.n[g as usize][3] = t0;
            for i in 0..3 {
                let e: Vec<u32> = self.side(g, i).into_iter().filter(|&z| z != FAR).collect();
                let other = outer
                    .iter()
                    .find(|&&h| h != g && e.iter().all(|z| self.v[h as usize].contains(z)))?;
                self.n[g as usize][i] = *other;
            }
        }
        self.last = t0;
        Some(v)
    }

    /// Walks to the cell that holds `p`.
    fn locate(&self, p: I3) -> u32 {
        let far = |t: u32| self.v[t as usize].iter().position(|&v| v == FAR);
        let mut t = self.last;
        if let Some(i) = far(t) {
            t = self.n[t as usize][i];
        }
        for step in 0.. {
            let out = (0..4).map(|k| (k + step) & 3).find(|&i| {
                let [a, b, c] = self.side(t, i);
                self.orient(a, b, c, p) > 0
            });
            let Some(i) = out else { break };
            t = self.n[t as usize][i];
            if far(t).is_some() {
                break;
            }
        }
        t
    }

    fn insert(&mut self, i: u32) {
        // a tie is broken by a further small shift of the point; it ends at the first free spot
        for round in 0u32.. {
            if self.try_insert(i) {
                return;
            }
            for k in 0..3 {
                let r = hash(i.wrapping_mul(7).wrapping_add(round * 31 + k)) % 65;
                self.q[i as usize][k as usize] += i64::from(r) - 32;
            }
        }
    }

    fn try_insert(&mut self, i: u32) -> bool {
        let p = self.q[i as usize];
        let t0 = self.locate(p);
        if !self.conflict(t0, p) {
            return false;
        }
        let mut cave = vec![t0];
        let mut rim: Vec<(u32, usize, u32)> = vec![];
        let mut k = 0;
        while k < cave.len() {
            let t = cave[k];
            k += 1;
            for j in 0..4 {
                let o = self.n[t as usize][j];
                if cave.contains(&o) {
                    continue;
                }
                if self.conflict(o, p) {
                    cave.push(o);
                } else {
                    rim.push((t, j, o));
                }
            }
        }
        for &(t, j, _) in &rim {
            let [a, b, c] = self.side(t, j);
            if a != FAR && b != FAR && c != FAR && self.orient(a, c, b, p) <= 0 {
                return false;
            }
        }
        let mut open: HashMap<(u32, u32), (u32, usize)> = HashMap::with_capacity(2 * rim.len());
        for &(t, j, o) in &rim {
            let f = self.side(t, j);
            let g = [f[0], f[2], f[1]];
            let s = self.make([g[0], g[1], g[2], i]);
            self.last = s;
            self.n[s as usize][3] = o;
            // the side of the kept cell that looks at the cave: its fourth corner is not in f
            if let Some(m) = (0..4).find(|&m| !f.contains(&self.v[o as usize][m])) {
                self.n[o as usize][m] = s;
            }
            for k in 0..3 {
                let (x, y) = (g[(k + 1) % 3], g[(k + 2) % 3]);
                let e = (x.min(y), x.max(y));
                match open.remove(&e) {
                    Some((h, m)) => {
                        self.n[s as usize][k] = h;
                        self.n[h as usize][m] = s;
                    }
                    None => {
                        open.insert(e, (s, k));
                    }
                }
            }
        }
        for t in cave {
            self.alive[t as usize] = false;
            self.free.push(t);
        }
        true
    }
}
