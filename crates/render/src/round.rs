// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Upright bodies of revolution (columns, towers, barrels, domes, arc walls), found from their
//! faces: the realistic style wraps a picture round them by arc and height instead of projecting
//! it from the sides. Any source of the mesh counts, no element kind is asked.

use crate::chunks::Instanced;
use crate::scene::SceneMesh;
use std::collections::HashMap;
use std::sync::Arc;

/// Vertical axis and mean radius of one element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub element: u32,
    pub axis: [f32; 2],
    pub radius: f32,
}

/// Outer and inner radius further apart than this would stretch the picture visibly.
const RADIUS_SPREAD: f64 = 2.0;
/// Narrower arcs leave the axis badly defined (about 9 degrees).
const MIN_TURN: f64 = 0.002;

/// Horizontal edges of the rounded side faces: their middles and the face's horizontal unit
/// normal. The line through the one along the other passes through the axis of a body of
/// revolution. Flat faces (end caps, the shared sides of the prisms of an arc wall) say nothing.
fn side_edges(m: &SceneMesh, out: &mut Vec<([f64; 2], [f64; 2])>) {
    let Some(ns) = crate::shade::corner_normals(m) else { return };
    for (t, cn) in m.triangles.iter().zip(&ns) {
        if !crate::shade::is_smoothed(&m.positions, t, cn) {
            continue;
        }
        let [a, b, c] = t.map(|i| m.positions[i as usize].map(f64::from));
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let flat = n[0].hypot(n[1]);
        // near-flat tops say nothing about the axis
        if flat <= 0.3 * flat.hypot(n[2]) || flat < 1e-12 {
            continue;
        }
        let dir = [n[0] / flat, n[1] / flat];
        for (p, q) in [(a, b), (b, c), (c, a)] {
            if (p[2] - q[2]).abs() < 1e-4 && (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-4 {
                out.push(([(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5], dir));
            }
        }
    }
}

/// Axis and radius of the body made of these meshes, by least squares; `None` when the rounded
/// faces do not turn about one upright axis.
fn fit(element: u32, meshes: &[Arc<SceneMesh>]) -> Option<Round> {
    let mut edges = vec![];
    for m in meshes {
        side_edges(m, &mut edges);
    }
    // coordinates from the first edge, so far-off models keep precision
    let o = edges.first()?.0;
    let (mut xx, mut xy, mut yy, mut bx, mut by) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (mid, n) in &edges {
        let (ax, ay) = (n[1], -n[0]);
        let r = ax * (mid[0] - o[0]) + ay * (mid[1] - o[1]);
        (xx, xy, yy, bx, by) = (xx + ax * ax, xy + ax * ay, yy + ay * ay, bx + ax * r, by + ay * r);
    }
    let (det, tr) = (xx * yy - xy * xy, xx + yy);
    if det <= MIN_TURN * tr * tr {
        return None;
    }
    let c = [o[0] + (bx * yy - by * xy) / det, o[1] + (by * xx - bx * xy) / det];
    let (mut lo, mut hi, mut sum) = (f64::MAX, 0.0f64, 0.0);
    for (mid, n) in &edges {
        let d = [mid[0] - c[0], mid[1] - c[1]];
        let r = d[0].hypot(d[1]);
        if (d[0] * n[1] - d[1] * n[0]).abs() > 0.02 * r + 2e-3 {
            return None;
        }
        (lo, hi, sum) = (lo.min(r), hi.max(r), sum + r);
    }
    (lo > 1e-3 && hi <= lo * RADIUS_SPREAD).then_some(Round {
        element,
        axis: [c[0] as f32, c[1] as f32],
        radius: (sum / edges.len() as f64) as f32,
    })
}

/// The axis of a placed body; `None` when the placement tips it over or stretches it unevenly.
fn place(r: Round, m: &glam::Mat4, element: u32) -> Option<Round> {
    let (x, y, z) = (m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate());
    let k = x.length();
    let upright = z.truncate().length() <= 1e-4 * z.length();
    (upright && k > 0.0 && (y.length() - k).abs() <= 1e-3 * k).then(|| {
        let c = m.transform_point3(glam::Vec3::new(r.axis[0], r.axis[1], 0.0));
        Round { element, axis: [c.x, c.y], radius: r.radius * k }
    })
}

/// What was fitted before: an edit walks the triangles of the changed elements only.
#[derive(Default)]
pub struct RoundCache {
    /// By element: the meshes it was fitted from (held, so an address is not reused) and the result.
    elements: HashMap<u32, (Vec<Arc<SceneMesh>>, Option<Round>)>,
    /// The same for the prototypes of repeated bodies, by address.
    protos: HashMap<usize, (Arc<SceneMesh>, Option<Round>)>,
    /// Bodies whose triangles were walked so far.
    pub fitted: u64,
}

impl RoundCache {
    /// Axes of the elements that are upright bodies of revolution, sorted by element number.
    pub fn find(&mut self, meshes: &[Arc<SceneMesh>], instanced: &[Instanced]) -> Vec<Round> {
        // only plain faces are shaded smooth (`shade::corner_normals`)
        let takes = |m: &SceneMesh| m.tag & 0xF000_0000 == 0 && m.tag != crate::scene::TAG_GLASS && m.triangles.len() >= 8;
        let mut parts: HashMap<u32, Vec<Arc<SceneMesh>>> = HashMap::new();
        for m in meshes.iter().filter(|m| takes(m)) {
            parts.entry(m.element).or_default().push(m.clone());
        }
        let mut out = vec![];
        let mut next = HashMap::with_capacity(parts.len());
        for (element, list) in parts {
            let found = match self.elements.get(&element) {
                Some((old, r)) if old.len() == list.len() && old.iter().zip(&list).all(|(a, b)| Arc::ptr_eq(a, b)) => *r,
                _ => {
                    self.fitted += 1;
                    fit(element, &list)
                }
            };
            out.extend(found);
            next.insert(element, (list, found));
        }
        self.elements = next;
        let mut protos = HashMap::new();
        for g in instanced.iter().filter(|g| takes(&g.proto)) {
            let k = Arc::as_ptr(&g.proto) as usize;
            let found = match self.protos.get(&k).or_else(|| protos.get(&k)) {
                Some((_, r)) => *r,
                None => {
                    self.fitted += 1;
                    fit(0, std::slice::from_ref(&g.proto))
                }
            };
            protos.insert(k, (g.proto.clone(), found));
            if let Some(r) = found {
                out.extend(g.inst.iter().filter_map(|i| place(r, &i.m, i.element)));
            }
        }
        self.protos = protos;
        out.sort_unstable_by_key(|r| r.element);
        out.dedup_by_key(|r| r.element);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rounds(meshes: &[Arc<SceneMesh>]) -> Vec<Round> {
        RoundCache::default().find(meshes, &[])
    }

    /// A tube of `n` facets turned through `sweep` radians about (`cx`, `cy`), radius from `r0` to `r1`.
    fn tube(element: u32, (cx, cy): (f32, f32), (r0, r1): (f32, f32), sweep: f32, n: usize) -> Arc<SceneMesh> {
        let mut m = SceneMesh { element, tag: 10, ..Default::default() };
        for k in 0..=n {
            let a = sweep * k as f32 / n as f32 + 0.3;
            m.positions.push([cx + r0 * a.cos(), cy + r0 * a.sin(), 0.0]);
            m.positions.push([cx + r1 * a.cos(), cy + r1 * a.sin(), 2.0]);
        }
        for k in 0..n as u32 {
            let (a, b) = (2 * k, 2 * k + 2);
            m.triangles.extend([[a, b, b + 1], [a, b + 1, a + 1]]);
        }
        Arc::new(m)
    }

    #[test]
    fn whole_and_partial_bodies_of_revolution_give_their_axis() {
        let got = rounds(&[
            tube(7, (100.0, -40.0), (2.0, 2.0), std::f32::consts::TAU, 24),
            tube(3, (-5.0, 8.0), (1.0, 1.3), 1.0, 6),
        ]);
        assert_eq!(got.iter().map(|r| r.element).collect::<Vec<_>>(), [3, 7]);
        let (a, b) = (got[0], got[1]);
        assert!((b.axis[0] - 100.0).abs() < 0.01 && (b.axis[1] + 40.0).abs() < 0.01, "{b:?}");
        assert!((b.radius - 2.0).abs() < 0.03, "{b:?}");
        assert!((a.axis[0] + 5.0).abs() < 0.01 && (a.axis[1] - 8.0).abs() < 0.01, "{a:?}");
    }

    #[test]
    fn flat_and_lying_bodies_are_left_alone() {
        let wall = Arc::new(SceneMesh {
            element: 1,
            tag: 1,
            positions: (0..10).flat_map(|i| [[i as f32, 0.0, 0.0], [i as f32, 0.0, 3.0]]).collect(),
            triangles: (0..9u32).flat_map(|i| { let a = 2 * i; [[a, a + 2, a + 3], [a, a + 3, a + 1]] }).collect(),
        });
        // a tube lying along x: its faces turn about a level axis
        let mut lying = (*tube(2, (0.0, 0.0), (1.0, 1.0), std::f32::consts::TAU, 16)).clone();
        for p in &mut lying.positions {
            *p = [p[2], p[0], p[1]];
        }
        // a cone from 3 m to 0.5 m would squeeze the picture
        let cone = tube(4, (0.0, 0.0), (3.0, 0.5), std::f32::consts::TAU, 16);
        assert!(rounds(&[wall, Arc::new(lying), cone]).is_empty());
    }

    /// An arc wall as the scene builds it: closed prisms side by side, then its two ends.
    #[test]
    fn an_arc_wall_of_prisms_is_round() {
        let mut m = SceneMesh { element: 9, tag: 1, ..Default::default() };
        let at = |r: f32, k: usize, z: f32| {
            let a = 0.1 * k as f32;
            [3.0 + r * a.cos(), -2.0 + r * a.sin(), z]
        };
        for k in 0..8 {
            let o = m.positions.len() as u32;
            for (r, j) in [(4.0, k), (4.3, k), (4.3, k + 1), (4.0, k + 1)] {
                m.positions.extend([at(r, j, 0.0), at(r, j, 3.0)]);
            }
            // outer, inner, the two joints, top and bottom
            for [a, b, c, d] in [[2, 4, 5, 3], [6, 0, 1, 7], [0, 2, 3, 1], [4, 6, 7, 5], [1, 3, 5, 7], [0, 6, 4, 2]] {
                m.triangles.extend([[o + a, o + b, o + c], [o + a, o + c, o + d]]);
            }
        }
        let got = rounds(&[Arc::new(m)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!((got[0].axis[0] - 3.0).abs() < 0.02 && (got[0].axis[1] + 2.0).abs() < 0.02, "{got:?}");
        assert!(got[0].radius > 3.9 && got[0].radius < 4.4, "{got:?}");
    }

    #[test]
    fn only_changed_bodies_are_walked_again() {
        let tau = std::f32::consts::TAU;
        let (a, b) = (tube(1, (0.0, 0.0), (1.0, 1.0), tau, 24), tube(2, (5.0, 0.0), (1.0, 1.0), tau, 24));
        let mut cache = RoundCache::default();
        assert_eq!(cache.find(&[a.clone(), b.clone()], &[]).len(), 2);
        assert_eq!(cache.fitted, 2);
        cache.find(&[a.clone(), b], &[]);
        assert_eq!(cache.fitted, 2, "nothing changed");
        let moved = tube(2, (6.0, 0.0), (1.0, 1.0), tau, 24);
        let got = cache.find(&[a, moved], &[]);
        assert_eq!(cache.fitted, 3, "one body changed");
        assert!((got[1].axis[0] - 6.0).abs() < 0.01, "{got:?}");
    }

    #[test]
    fn repeated_columns_are_round_where_they_stand() {
        let proto = tube(0, (0.0, 0.0), (0.5, 0.5), std::f32::consts::TAU, 24);
        let inst = vec![
            crate::chunks::Inst { m: glam::Mat4::from_translation(glam::Vec3::new(10.0, 3.0, 0.0)), element: 4 },
            crate::chunks::Inst { m: glam::Mat4::from_rotation_x(1.0), element: 5 },
        ];
        let g = Instanced::new(1, proto, inst);
        let got = RoundCache::default().find(&[], &[g]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].element, 4);
        assert!((got[0].axis[0] - 10.0).abs() < 0.01 && (got[0].radius - 0.5).abs() < 0.02, "{got:?}");
    }
}
