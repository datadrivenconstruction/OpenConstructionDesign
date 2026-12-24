// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Feature edges of a mesh by dihedral angle, computed once per shape and shared by every
//! instance and every chunk rebuild. The cache key is the geometry only (not the element or
//! the tag), so the hundred copies of one window frame share one edge list.

use crate::scene::{SceneMesh, Vertex, TAG_EDGE};
use glam::Vec3;
use std::collections::HashMap;
use std::sync::Arc;

/// Faces turning more than this at an edge make it a feature edge (cos 25° = 0.906).
pub const CREASE_COS: f32 = 0.906;

/// One feature edge, in the mesh's own coordinates.
pub type Edge = [[f32; 3]; 2];

/// A boundary edge, or faces turning more than `cos_limit` there. Two faces with opposite
/// normals are the shared side of two touching bodies and cancel out.
pub fn is_crease_at(ns: &[Vec3], cos_limit: f32) -> bool {
    let turn = |v: &[Vec3]| match v {
        [_] => true,
        [n0, rest @ ..] => rest.iter().any(|n| n0.dot(*n).abs() < cos_limit),
        [] => false,
    };
    if ns.len() <= 2 {
        return turn(ns);
    }
    let mut v = ns.to_vec();
    while v.len() > 2 {
        let pair = (0..v.len()).find_map(|i| (i + 1..v.len()).find(|&j| v[i].dot(v[j]) < -0.999).map(|j| (i, j)));
        let Some((i, j)) = pair else { break };
        v.remove(j);
        v.remove(i);
    }
    turn(&v)
}

/// Feature edges of one mesh, sorted so the line order is the same on every run.
pub fn compute(m: &SceneMesh, cos_limit: f32) -> Vec<Edge> {
    type K = (i64, i64, i64);
    let key = |p: Vec3| {
        let q = (p * 1.0e4).round();
        (q.x as i64, q.y as i64, q.z as i64)
    };
    let mut edges: HashMap<(K, K), (Vec3, Vec3, Vec<Vec3>)> = HashMap::new();
    for t in &m.triangles {
        let p = t.map(|i| Vec3::from(m.positions[i as usize]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        if n == Vec3::ZERO {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            let (ka, kb) = (key(a), key(b));
            let id = if ka < kb { (ka, kb) } else { (kb, ka) };
            edges.entry(id).or_insert((a, b, Vec::new())).2.push(n);
        }
    }
    let mut edges: Vec<_> = edges.into_iter().collect();
    edges.sort_unstable_by_key(|(id, _)| *id);
    edges
        .into_iter()
        .filter(|(_, (_, _, ns))| is_crease_at(ns, cos_limit))
        .filter(|(_, (a, b, _))| {
            let min: f32 = std::env::var("DDC_PROBE_MINLEN").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
            a.distance(*b) >= min
        })
        .map(|(_, (a, b, _))| [a.into(), b.into()])
        .collect()
}

/// Hash of the geometry alone: instances of one shape (other element, other tag) share it.
pub fn shape_key(m: &SceneMesh) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    eat(&(m.positions.len() as u64).to_le_bytes());
    eat(bytemuck::cast_slice(&m.positions));
    eat(bytemuck::cast_slice(&m.triangles));
    h
}

/// Edge lists by shape; the angle is part of the cache (a new angle drops it).
#[derive(Default)]
pub struct EdgeCache {
    cos: f32,
    map: HashMap<u64, Arc<[Edge]>>,
    /// Lists computed (not served from the cache): the tests count them.
    pub builds: usize,
}

impl EdgeCache {
    pub fn new(cos_limit: f32) -> Self {
        Self { cos: cos_limit, ..Self::default() }
    }

    pub fn set_angle(&mut self, cos_limit: f32) {
        if (cos_limit - self.cos).abs() > 1e-6 {
            self.cos = cos_limit;
            self.map.clear();
        }
    }

    pub fn get(&mut self, m: &SceneMesh) -> Arc<[Edge]> {
        let k = shape_key(m);
        if let Some(e) = self.map.get(&k) {
            return e.clone();
        }
        self.builds += 1;
        let e: Arc<[Edge]> = compute(m, self.cos).into();
        self.map.insert(k, e.clone());
        e
    }

    /// Line vertices of `m` (two per edge), tagged with its own element.
    pub fn push_vertices(&mut self, m: &SceneMesh, out: &mut Vec<Vertex>) {
        if crate::scene::is_foliage(m.tag) {
            return;
        }
        for e in self.get(m).iter() {
            for p in e {
                out.push(Vertex { pos: *p, normal: [0.0, 0.0, 1.0], element: m.element, tag: TAG_EDGE });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxm(element: u32, at: f32) -> SceneMesh {
        let p: Vec<[f32; 3]> = (0..8)
            .map(|i| [at + (i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32])
            .collect();
        let q = |a, b, c, d| [[a, b, c], [a, c, d]];
        let triangles: Vec<[u32; 3]> =
            [q(0, 2, 3, 1), q(4, 5, 7, 6), q(0, 1, 5, 4), q(2, 6, 7, 3), q(0, 4, 6, 2), q(1, 3, 7, 5)].concat();
        SceneMesh { element, tag: 0, positions: p, triangles }
    }

    /// A closed prism with `n` sides, radius 1, height 2, caps as fans.
    fn cylinder(n: u32) -> SceneMesh {
        let mut positions = vec![];
        for z in [0.0_f32, 2.0] {
            for k in 0..n {
                let a = std::f32::consts::TAU * k as f32 / n as f32;
                positions.push([a.cos(), a.sin(), z]);
            }
        }
        positions.push([0.0, 0.0, 0.0]);
        positions.push([0.0, 0.0, 2.0]);
        let (c0, c1) = (2 * n, 2 * n + 1);
        let mut triangles = vec![];
        for k in 0..n {
            let j = (k + 1) % n;
            triangles.push([k, j, n + j]);
            triangles.push([k, n + j, n + k]);
            triangles.push([c0, j, k]);
            triangles.push([c1, n + k, n + j]);
        }
        SceneMesh { element: 1, tag: 0, positions, triangles }
    }

    #[test]
    fn a_box_has_twelve_feature_edges() {
        assert_eq!(compute(&boxm(1, 0.0), CREASE_COS).len(), 12);
    }

    #[test]
    fn a_smooth_cylinder_has_only_its_two_cap_rims() {
        let n = 32;
        let e = compute(&cylinder(n), CREASE_COS);
        assert_eq!(e.len(), 2 * n as usize, "rims only: no seams between the side facets, no cap fan spokes");
        assert!(e.iter().all(|[a, b]| a[2] == b[2]), "every edge lies in a cap plane");
    }

    #[test]
    fn a_coarse_cylinder_keeps_its_seams() {
        // 8 sides turn 45 degrees at each seam: those are real creases
        assert_eq!(compute(&cylinder(8), CREASE_COS).len(), 8 * 3);
    }

    #[test]
    fn the_angle_decides() {
        let c = cylinder(32);
        assert!(compute(&c, 0.99).len() > 64, "a 5 degree limit shows the facet seams");
    }

    #[test]
    fn instances_of_one_shape_share_one_list() {
        let mut cache = EdgeCache::new(CREASE_COS);
        let (mut v1, mut v2) = (vec![], vec![]);
        cache.push_vertices(&boxm(1, 0.0), &mut v1);
        cache.push_vertices(&boxm(2, 0.0), &mut v2);
        assert_eq!(cache.builds, 1);
        assert_eq!((v1.len(), v2.len()), (24, 24));
        assert!(v1.iter().all(|v| v.element == 1) && v2.iter().all(|v| v.element == 2));
        cache.push_vertices(&boxm(3, 5.0), &mut v1);
        assert_eq!(cache.builds, 2, "another shape is another list");
        cache.set_angle(0.99);
        cache.push_vertices(&boxm(1, 0.0), &mut v1);
        assert_eq!(cache.builds, 3, "a new angle drops the cache");
    }

    #[test]
    fn the_order_is_the_same_on_every_run() {
        assert_eq!(compute(&cylinder(16), CREASE_COS), compute(&cylinder(16), CREASE_COS));
    }
}
