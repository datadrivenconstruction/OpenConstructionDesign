// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stress at the nodes and the error estimate: the smoothed stress field against the raw one of
//! every cell, in the energy norm.

use super::quad::{Mesh, Shape, EDGE, GAUSS_FAR, GAUSS_NEAR};
use super::v3::P3;
use super::{par, Elastic};

/// Stress xx, yy, zz, xy, yz, xz.
pub type S6 = [f64; 6];

pub struct Field {
    /// Smoothed stress at every node.
    pub s: Vec<S6>,
    /// Equivalent stress (von Mises) at every node.
    pub vm: Vec<f64>,
    /// How far the cells around a node lie from the smoothed stress there: root mean square of
    /// the equivalent stress of the difference.
    pub jump: Vec<f64>,
    /// Estimated share of the error in the energy norm, 0 to 1.
    pub error: f64,
    /// Strain energy.
    pub energy: f64,
}

pub fn equivalent(s: &S6) -> f64 {
    let d = (s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2);
    (0.5 * d + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt()
}

/// Largest principal stress in size, with its sign.
pub fn principal(s: &S6) -> f64 {
    // eigenvalues of a symmetric 3x3 matrix by the trigonometric formula
    let m = (s[0] + s[1] + s[2]) / 3.0;
    let q = equivalent(s) / 3.0;
    if q == 0.0 {
        return m;
    }
    let (a, b, c) = ((s[0] - m) / q, (s[1] - m) / q, (s[2] - m) / q);
    let (d, e, f) = (s[3] / q, s[4] / q, s[5] / q);
    let det = a * (b * c - e * e) - d * (d * c - e * f) + f * (d * e - b * f);
    let t = (det / 2.0).clamp(-1.0, 1.0).acos() / 3.0;
    let hi = m + 2.0 * q * t.cos();
    let lo = m + 2.0 * q * (t + 2.0 * std::f64::consts::FRAC_PI_3).cos();
    if hi.abs() >= lo.abs() {
        hi
    } else {
        lo
    }
}

struct Local {
    s: [S6; 4],
    w: [f64; 4],
}

pub fn field(m: &Mesh, mat: Elastic, u: &[P3], threads: usize) -> Field {
    let la = mat.e * mat.nu / ((1.0 + mat.nu) * (1.0 - 2.0 * mat.nu));
    let mu = mat.e / (2.0 * (1.0 + mat.nu));
    let shape = Shape::gauss();
    let raw = |t: &[usize; 10]| {
        let x = m.cell(t);
        let mut o = Local { s: [[0.0; 6]; 4], w: [0.0; 4] };
        for (k, s) in shape.iter().enumerate() {
            let (det, g) = s.slopes(&x);
            let mut h = [[0.0; 3]; 3];
            for (g, &v) in g.iter().zip(t) {
                for r in 0..3 {
                    for c in 0..3 {
                        h[r][c] += u[v][r] * g[c];
                    }
                }
            }
            let p = la * (h[0][0] + h[1][1] + h[2][2]);
            o.w[k] = det / 24.0;
            o.s[k] = [
                p + 2.0 * mu * h[0][0],
                p + 2.0 * mu * h[1][1],
                p + 2.0 * mu * h[2][2],
                mu * (h[0][1] + h[1][0]),
                mu * (h[1][2] + h[2][1]),
                mu * (h[0][2] + h[2][0]),
            ];
        }
        o
    };
    const PIECE: usize = 512;
    let pieces = m.t.len().div_ceil(PIECE);
    let cells = |p: usize| &m.t[p * PIECE..((p + 1) * PIECE).min(m.t.len())];
    let raw: Vec<Local> =
        par::map(threads, pieces, |p| cells(p).iter().map(&raw).collect::<Vec<_>>())
            .into_iter()
            .flatten()
            .collect();
    // linear through the four points of the rule, read at the corners and between them
    let near = (1.0 - GAUSS_FAR) / (GAUSS_NEAR - GAUSS_FAR);
    let far = -GAUSS_FAR / (GAUSS_NEAR - GAUSS_FAR);
    let mut s = vec![[0.0; 6]; m.x.len()];
    let mut weight = vec![0.0; m.x.len()];
    let nodal = |l: &Local| {
        let mut at = [[0.0; 6]; 10];
        for i in 0..4 {
            for c in 0..6 {
                at[i][c] = (0..4).map(|j| if i == j { near } else { far } * l.s[j][c]).sum();
            }
        }
        for (k, (i, j)) in EDGE.into_iter().enumerate() {
            at[4 + k] = [0, 1, 2, 3, 4, 5].map(|c| (at[i][c] + at[j][c]) / 2.0);
        }
        at
    };
    for (t, l) in m.t.iter().zip(&raw) {
        let v: f64 = l.w.iter().sum();
        for (&n, a) in t.iter().zip(nodal(l)) {
            weight[n] += v;
            (0..6).for_each(|c| s[n][c] += v * a[c]);
        }
    }
    s.iter_mut().zip(&weight).for_each(|(s, w)| s.iter_mut().for_each(|x| *x /= w));
    let mut jump = vec![0.0; m.x.len()];
    for (t, l) in m.t.iter().zip(&raw) {
        let v: f64 = l.w.iter().sum();
        for (&n, a) in t.iter().zip(nodal(l)) {
            let d = [0, 1, 2, 3, 4, 5].map(|c| a[c] - s[n][c]);
            jump[n] += v * equivalent(&d).powi(2);
        }
    }
    jump.iter_mut().zip(&weight).for_each(|(j, w)| *j = (*j / w).sqrt());
    let energy = |s: &S6| {
        let tr = s[0] + s[1] + s[2];
        let sq = s[0] * s[0] + s[1] * s[1] + s[2] * s[2];
        let sh = 2.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5]);
        ((1.0 + mat.nu) * (sq + sh) - mat.nu * tr * tr) / mat.e
    };
    let (mut off, mut all) = (0.0, 0.0);
    for (t, l) in m.t.iter().zip(&raw) {
        for (k, g) in shape.iter().enumerate() {
            let mut d = l.s[k].map(|x| -x);
            for (&n, w) in t.iter().zip(g.n) {
                (0..6).for_each(|c| d[c] += w * s[n][c]);
            }
            off += l.w[k] * energy(&d);
            all += l.w[k] * energy(&l.s[k]);
        }
    }
    let error = if all > 0.0 { (off / (off + all)).sqrt() } else { 0.0 };
    Field { vm: s.iter().map(equivalent).collect(), s, jump, error, energy: all / 2.0 }
}
