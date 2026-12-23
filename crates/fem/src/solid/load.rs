// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Held faces and loads as forces on the mesh nodes. Every load is integrated over the real side,
//! so its sum and its moment are exact.

use std::collections::BTreeSet;

use super::quad::{Mesh, Shape};
use super::v3::*;
use super::SolidError;

/// A face that can not move along the marked axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    pub face: usize,
    pub axes: [bool; 3],
}

impl Hold {
    pub fn fixed(face: usize) -> Hold {
        Hold { face, axes: [true; 3] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Load {
    /// Total force, spread evenly over the face.
    Force { face: usize, total: P3 },
    /// Pressure that pushes on the face.
    Pressure { face: usize, value: f64 },
    /// Force and moment about the point `at`, as a stress that varies linearly over the face:
    /// what a slender member brings into the part.
    Wrench { face: usize, at: P3, force: P3, moment: P3 },
    /// Own weight: acceleration vector; needs the density.
    Weight { g: P3 },
}

/// One node held along one axis at a given displacement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fixed {
    pub node: usize,
    pub axis: usize,
    pub value: f64,
}

/// Six points on a triangle, exact for polynomials of degree four: `TRI[i] = (a, b, weight)`
/// stands for the three points with the coordinates (a, a, b) in turn.
const TRI: [(f64, f64, f64); 2] = [
    (0.445_948_490_915_965, 0.108_103_018_168_070, 0.223_381_589_678_011),
    (0.091_576_213_509_771, 0.816_847_572_980_459, 0.109_951_743_655_322),
];

/// Calls `f(point, unit normal, area)` for every integration point of the face and spreads the
/// force per area it returns over the nodes.
pub fn over_face(m: &Mesh, face: usize, mut f: impl FnMut(P3, P3, f64) -> P3) -> Vec<P3> {
    let mut out = vec![[0.0; 3]; m.x.len()];
    for s in m.skin.iter().filter(|s| s.face == face) {
        let x = s.v.map(|v| m.x[v]);
        for (a, b, w) in TRI {
            for [a, b, c] in [[a, a, b], [a, b, a], [b, a, a]] {
                let n = [
                    a * (2.0 * a - 1.0),
                    b * (2.0 * b - 1.0),
                    c * (2.0 * c - 1.0),
                    4.0 * a * b,
                    4.0 * b * c,
                    4.0 * c * a,
                ];
                let along =
                    |d: [f64; 6]| x.iter().zip(d).fold([0.0; 3], |s, (&x, d)| add(s, mul(x, d)));
                let r = along(n);
                let q = 1.0 - 4.0 * a;
                let e1 = along([q, 4.0 * b - 1.0, 0.0, 4.0 * (a - b), 4.0 * c, -4.0 * c]);
                let e2 = along([q, 0.0, 4.0 * c - 1.0, -4.0 * b, 4.0 * b, 4.0 * (a - c)]);
                let area = mul(cross(e1, e2), 0.5 * w);
                let l = len(area);
                let t = mul(f(r, unit(area), l), l);
                for (&v, n) in s.v.iter().zip(n) {
                    out[v] = add(out[v], mul(t, n));
                }
            }
        }
    }
    out
}

/// Area and centre of area of a face of the mesh.
pub fn centre(m: &Mesh, face: usize) -> (f64, P3) {
    let (mut a, mut c) = (0.0, [0.0; 3]);
    over_face(m, face, |r, _, w| {
        a += w;
        c = add(c, mul(r, w));
        [0.0; 3]
    });
    (a, mul(c, 1.0 / a))
}

fn wrench(m: &Mesh, face: usize, at: P3, force: P3, moment: P3) -> Result<Vec<P3>, SolidError> {
    let (a, c) = centre(m, face);
    let mut i = [[0.0; 3]; 3];
    over_face(m, face, |r, _, w| {
        let d = sub(r, c);
        for (k, row) in i.iter_mut().enumerate() {
            for (l, v) in row.iter_mut().enumerate() {
                *v += w * (if k == l { dot(d, d) } else { 0.0 } - d[k] * d[l]);
            }
        }
        [0.0; 3]
    });
    let (inv, det) = adjugate(i);
    let size = i[0][0] + i[1][1] + i[2][2];
    if det.is_nan() || det <= 1e-12 * size.powi(3) {
        return Err(SolidError::Value("loaded face"));
    }
    let rest = sub(moment, cross(sub(c, at), force));
    let turn = inv.map(|r| dot(r, rest) / det);
    Ok(over_face(m, face, |r, _, _| add(mul(force, 1.0 / a), cross(turn, sub(r, c)))))
}

/// Node forces of all loads together.
pub fn node_forces(m: &Mesh, loads: &[Load], density: Option<f64>) -> Result<Vec<P3>, SolidError> {
    let mut out = vec![[0.0; 3]; m.x.len()];
    for l in loads {
        let part = match *l {
            Load::Force { face, total } => {
                let (a, _) = centre(m, face);
                over_face(m, face, |_, _, _| mul(total, 1.0 / a))
            }
            Load::Pressure { face, value } => over_face(m, face, |_, n, _| mul(n, -value)),
            Load::Wrench { face, at, force, moment } => wrench(m, face, at, force, moment)?,
            Load::Weight { g } => {
                let rho = density.ok_or_else(|| SolidError::Missing(vec!["density"]))?;
                let shape = Shape::gauss();
                let mut w = vec![[0.0; 3]; m.x.len()];
                for t in &m.t {
                    let x = m.cell(t);
                    for s in &shape {
                        let q = mul(g, rho * s.det(&x) / 24.0);
                        for (&v, n) in t.iter().zip(s.n) {
                            w[v] = add(w[v], mul(q, n));
                        }
                    }
                }
                w
            }
        };
        if part.iter().flatten().any(|x| !x.is_finite()) {
            return Err(SolidError::Value("load"));
        }
        out.iter_mut().zip(part).for_each(|(o, p)| *o = add(*o, p));
    }
    Ok(out)
}

/// Held nodes of the held faces, each axis once.
pub fn fixed_nodes(m: &Mesh, hold: &[Hold]) -> Vec<Fixed> {
    let mut set = BTreeSet::new();
    for h in hold {
        for s in m.skin.iter().filter(|s| s.face == h.face) {
            for &v in &s.v {
                set.extend((0..3).filter(|&k| h.axes[k]).map(|k| (v, k)));
            }
        }
    }
    set.into_iter().map(|(node, axis)| Fixed { node, axis, value: 0.0 }).collect()
}

/// Sum of node forces and their moment about `at`.
pub fn resultant(x: &[P3], f: &[P3], at: P3) -> (P3, P3) {
    x.iter()
        .zip(f)
        .fold(([0.0; 3], [0.0; 3]), |(s, m), (&x, &f)| (add(s, f), add(m, cross(sub(x, at), f))))
}
