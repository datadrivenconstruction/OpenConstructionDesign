// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The road the program takes today: facetted tools and our own mesh boolean (in metres).

use crate::hist::*;
use crate::solid::Tris;
use crate::vec::*;
use ddc_geom::csg::BoolOp;
use ddc_geom::csg2::mesh_boolean;
use ddc_geom::math::{v3, Tol};
use ddc_geom::mesh::Mesh;
use std::f64::consts::TAU;

const N: usize = 96;
/// Share of a round tool's volume its facets cut off (balls twice that).
const LOST: f64 = 7.2e-4;

/// Rings of points, first and last may be a single point.
fn rings(f: &Fr, r: Vec<Vec<P>>) -> Mesh {
    let (mut p, mut t, mut at) = (vec![], vec![], vec![]);
    for ring in &r {
        at.push((p.len() as u32, ring.len() as u32));
        p.extend(ring.iter().map(|q| {
            let w = mul(f.world(*q), 1e-3);
            v3(w[0], w[1], w[2])
        }));
    }
    for w in at.windows(2) {
        let ((a, na), (b, nb)) = (w[0], w[1]);
        let n = na.max(nb);
        for i in 0..n {
            let j = (i + 1) % n;
            if na > 1 {
                t.push([a + i, a + j, b + j % nb]);
            }
            if nb > 1 {
                t.push([a + i % na, b + j, b + i]);
            }
        }
    }
    let ((a, na), (b, nb)) = (at[0], at[at.len() - 1]);
    for i in 1..na.saturating_sub(1) {
        t.push([a, a + i + 1, a + i]);
    }
    for i in 1..nb.saturating_sub(1) {
        t.push([b, b + i, b + i + 1]);
    }
    Mesh { positions: p, face_of: vec![0; t.len()], triangles: t }
}

fn ring(r: f64, z: f64) -> Vec<P> {
    if r == 0.0 {
        return vec![[0.0, 0.0, z]];
    }
    (0..N).map(|i| (i as f64 / N as f64 * TAU).sin_cos()).map(|(s, c)| [r * c, r * s, z]).collect()
}

fn facets(t: &Tool) -> Mesh {
    let r = match t.k {
        Kind::Block(s) => {
            let at = |z: f64| vec![[0.0, 0.0, z], [s[0], 0.0, z], [s[0], s[1], z], [0.0, s[1], z]];
            vec![at(0.0), at(s[2])]
        }
        Kind::Cyl { r, h } => vec![ring(r, 0.0), ring(r, h)],
        Kind::Cone { a, b, h } => vec![ring(a, 0.0), ring(b, h)],
        Kind::Ball(r) => (0..=N / 2)
            .map(|i| {
                let (s, c) = (i as f64 / N as f64 * TAU).sin_cos();
                ring(if i == 0 || i == N / 2 { 0.0 } else { r * s }, -r * c)
            })
            .collect(),
        Kind::Slot { l, r, h } => {
            let at = |z: f64| {
                (0..=N / 2)
                    .map(|i| (i as f64 / N as f64 - 0.25, l))
                    .chain((0..=N / 2).map(|i| (i as f64 / N as f64 + 0.25, 0.0)))
                    .map(|(a, x)| [x + r * (a * TAU).cos(), r * (a * TAU).sin(), z])
                    .collect::<Vec<P>>()
            };
            vec![at(0.0), at(h)]
        }
    };
    rings(&t.f, r)
}

/// How far the facets may put the volume off.
pub fn lost(h: &Hist) -> f64 {
    let of = |t: &Tool| match t.k {
        Kind::Block(_) => 0.0,
        Kind::Ball(_) => 2.0 * LOST * t.volume(),
        _ => LOST * t.volume(),
    };
    1.1 * h.tools().map(of).sum::<f64>() + 1e-7 * h.size().powi(3)
}

pub fn build(h: &Hist) -> Result<Tris, String> {
    let mut m = facets(&h.base);
    let tol = Tol::for_extent(h.size() * 1e-3, Tol::default());
    for (op, t) in &h.steps {
        let op = match op {
            Op::Add => BoolOp::Union,
            Op::Cut => BoolOp::Subtract,
            Op::Keep => BoolOp::Intersect,
        };
        if m.triangles.is_empty() {
            // nothing left: only added material brings something back
            if op == BoolOp::Union {
                m = facets(t);
            }
            continue;
        }
        m = mesh_boolean(&m, &facets(t), op, tol).map_err(|e| e.to_string())?.mesh;
    }
    Ok(Tris { p: m.positions.iter().map(|q| [q.x * 1e3, q.y * 1e3, q.z * 1e3]).collect(), t: m.triangles })
}
