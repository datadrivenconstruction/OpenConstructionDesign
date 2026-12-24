// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Bodies for the tests: prisms over outlines with one hole, and boxes divided by hand.

use std::f64::consts::TAU;

use super::body::Body;
use super::quad::Mesh;
use super::v3::{len, mul, P3};

pub type Outline = Vec<[f64; 2]>;

pub fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Outline {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

pub fn circle(r: f64, n: usize) -> Outline {
    (0..n).map(|i| TAU * i as f64 / n as f64).map(|a| [r * a.cos(), r * a.sin()]).collect()
}

type Tris = (Vec<P3>, Vec<[usize; 3]>);

fn turn(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Triangles of an outline by cutting off ears; the hole is joined by a bridge.
fn cut(outer: &Outline, hole: Option<&Outline>) -> (Outline, Vec<[usize; 3]>) {
    let mut p = outer.clone();
    if let Some(h) = hole {
        let h: Outline = h.iter().rev().copied().collect();
        let mut best = (f64::INFINITY, 0, 0);
        for (i, a) in p.iter().enumerate() {
            for (j, b) in h.iter().enumerate() {
                let d = (a[0] - b[0]).hypot(a[1] - b[1]);
                if d < best.0 {
                    best = (d, i, j);
                }
            }
        }
        let (_, i, j) = best;
        let ring: Outline = h[j..].iter().chain(&h[..=j]).copied().chain([p[i]]).collect();
        let tail = p.split_off(i + 1);
        p.extend(ring);
        p.extend(tail);
    }
    let mut id: Vec<usize> = (0..p.len()).collect();
    let mut out = vec![];
    while id.len() > 3 {
        let n = id.len();
        let mut best: Option<(f64, usize)> = None;
        for k in 0..n {
            let (a, b, c) = (p[id[(k + n - 1) % n]], p[id[k]], p[id[(k + 1) % n]]);
            if turn(a, b, c) <= 1e-12 {
                continue;
            }
            let blocked =
                id.iter().map(|&i| p[i]).filter(|&q| q != a && q != b && q != c).any(|q| {
                    turn(a, b, q) >= -1e-12 && turn(b, c, q) >= -1e-12 && turn(c, a, q) >= -1e-12
                });
            let l = (a[0] - c[0]).hypot(a[1] - c[1]);
            if !blocked && best.is_none_or(|b| l < b.0) {
                best = Some((l, k));
            }
        }
        let k = best.expect("an ear").1;
        out.push([id[(k + n - 1) % n], id[k], id[(k + 1) % n]]);
        id.remove(k);
    }
    out.push([id[0], id[1], id[2]]);
    (p, out)
}

/// Prism from z = 0 to `h`.
pub fn prism_tris(outer: &Outline, hole: Option<&Outline>, h: f64) -> Tris {
    let (p, t) = cut(outer, hole);
    let n = p.len();
    let mut x: Vec<P3> = p.iter().map(|q| [q[0], q[1], h]).collect();
    x.extend(p.iter().map(|q| [q[0], q[1], 0.0]));
    let mut f = t.clone();
    f.extend(t.iter().map(|t| [t[0] + n, t[2] + n, t[1] + n]));
    let inner: Option<Outline> = hole.map(|h| h.iter().rev().copied().collect());
    for ring in [Some(outer.clone()), inner].into_iter().flatten() {
        let s = x.len();
        let m = ring.len();
        x.extend(ring.iter().map(|q| [q[0], q[1], 0.0]));
        x.extend(ring.iter().map(|q| [q[0], q[1], h]));
        for i in 0..m {
            let j = (i + 1) % m;
            f.push([s + i, s + j, s + m + j]);
            f.push([s + i, s + m + j, s + m + i]);
        }
    }
    (x, f)
}

pub fn prism(outer: &Outline, hole: Option<&Outline>, h: f64) -> Body {
    let (x, t) = prism_tris(outer, hole, h);
    Body::new(&x, &t).expect("a closed prism")
}

/// Eighth of a hollow ball between the three planes through its middle; every round side has
/// `n` * `n` facets.
pub fn ball_eighth(a: f64, b: f64, n: usize) -> Body {
    let at = |i: usize, j: usize, r: f64| {
        let v = [n - i - j, i, j].map(|k| k as f64);
        mul(v, r / len(v))
    };
    let mut p: Vec<[P3; 3]> = vec![];
    for i in 0..n {
        for j in 0..n - i {
            let mut both = |q: [[usize; 2]; 3]| {
                p.push(q.map(|[i, j]| at(i, j, b)));
                p.push([q[0], q[2], q[1]].map(|[i, j]| at(i, j, a)));
            };
            both([[i, j], [i + 1, j], [i, j + 1]]);
            if i + j + 1 < n {
                both([[i + 1, j], [i + 1, j + 1], [i, j + 1]]);
            }
        }
    }
    for k in 0..n {
        let rims =
            [[[k, 0], [k + 1, 0]], [[n - k, k], [n - k - 1, k + 1]], [[0, n - k], [0, n - k - 1]]];
        for [s, e] in rims {
            let q = |[i, j]: [usize; 2], r: f64| at(i, j, r);
            p.push([q(s, a), q(e, a), q(e, b)]);
            p.push([q(s, a), q(e, b), q(s, b)]);
        }
    }
    let x: Vec<P3> = p.iter().flatten().copied().collect();
    let t: Vec<[usize; 3]> = (0..p.len()).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
    Body::new(&x, &t).expect("a closed eighth")
}

/// Faces of [`blocks`]: x low, x high, y low, y high, z low, z high.
pub const X0: usize = 0;
pub const X1: usize = 1;

/// Box divided into nx * ny * nz bricks of six tetrahedra each, every point moved by `bend`.
pub fn blocks(size: P3, n: [usize; 3], bend: impl Fn(P3) -> P3) -> Mesh {
    let id = |i: usize, j: usize, k: usize| (i * (n[1] + 1) + j) * (n[2] + 1) + k;
    let mut x = vec![];
    for i in 0..=n[0] {
        for j in 0..=n[1] {
            for k in 0..=n[2] {
                let at = |a: usize, c: usize| size[a] * c as f64 / n[a] as f64;
                x.push([at(0, i), at(1, j), at(2, k)]);
            }
        }
    }
    let mut t: Vec<[usize; 4]> = vec![];
    for i in 0..n[0] {
        for j in 0..n[1] {
            for k in 0..n[2] {
                // the six ways from one corner of the brick to the opposite one
                for w in [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 2, 1], [2, 1, 0], [1, 0, 2]] {
                    let mut c = [i, j, k];
                    let mut v = [id(i, j, k); 4];
                    for (s, a) in w.into_iter().enumerate() {
                        c[a] += 1;
                        v[s + 1] = id(c[0], c[1], c[2]);
                    }
                    // the last three ways run the other way round
                    if (w[0] + 1) % 3 != w[1] {
                        v.swap(2, 3);
                    }
                    t.push(v);
                }
            }
        }
    }
    let mut skin = vec![];
    for c in &t {
        for s in super::delaunay::SIDE {
            let f = s.map(|k| c[k]);
            for a in 0..3 {
                for (side, at) in [0.0, size[a]].into_iter().enumerate() {
                    if f.iter().all(|&v| (x[v][a] - at).abs() < 1e-9 * size[a]) {
                        skin.push((f, 2 * a + side));
                    }
                }
            }
        }
    }
    Mesh::straight(x.into_iter().map(bend).collect(), &t, &skin)
}
