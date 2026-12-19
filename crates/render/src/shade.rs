// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Smooth shading of round bodies: a corner takes the mean normal of the faces that meet there
//! at a shallow angle, so a cylinder or sphere shades round without more triangles.

use crate::scene::{SceneMesh, TAG_SMOOTH};
use glam::Vec3;
use std::collections::HashMap;

/// Faces meeting at more than this angle keep a hard edge (the same limit as the drawn creases).
const SMOOTH_COS: f32 = 0.906; // 25 degrees
/// Larger meshes keep flat shading: the hashing is not worth it for them.
const MAX_TRIS: usize = 40_000;

type K = (i64, i64, i64);

fn key(p: Vec3) -> K {
    let q = (p * 1.0e4).round();
    (q.x as i64, q.y as i64, q.z as i64)
}

/// Per corner normals when at least one corner differs from its face normal, else `None`.
/// Only plain face tags are smoothed (not colour, foliage, line or section tags).
pub fn corner_normals(m: &SceneMesh) -> Option<Vec<[Vec3; 3]>> {
    if m.tag & 0xF000_0000 != 0 || m.tag == crate::scene::TAG_GLASS || m.triangles.len() > MAX_TRIS || m.triangles.len() < 8 {
        return None;
    }
    let tris: Vec<([Vec3; 3], Vec3)> = m
        .triangles
        .iter()
        .map(|t| {
            let p = t.map(|i| Vec3::from(m.positions[i as usize]));
            (p, (p[1] - p[0]).cross(p[2] - p[0]))
        })
        .collect();
    let mut at: HashMap<K, Vec<Vec3>> = HashMap::new();
    for (p, c) in &tris {
        if c.length_squared() == 0.0 {
            continue;
        }
        for q in p {
            at.entry(key(*q)).or_default().push(*c);
        }
    }
    let mut changed = false;
    let out = tris
        .iter()
        .map(|(p, c)| {
            let f = c.normalize_or_zero();
            p.map(|q| {
                if f == Vec3::ZERO {
                    return f;
                }
                let mut s = Vec3::ZERO;
                for o in &at[&key(q)] {
                    if o.normalize_or_zero().dot(f) >= SMOOTH_COS {
                        s += *o;
                    }
                }
                let n = s.normalize_or(f);
                if n.dot(f) < 0.99999 {
                    changed = true;
                }
                n
            })
        })
        .collect();
    changed.then_some(out)
}

/// The tag of a smooth shaded face (the shader reads the interpolated normal).
pub fn smooth_tag(tag: u32) -> u32 {
    tag | TAG_SMOOTH
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed ring of `n` quads around the z axis, radius 1, height 1.
    fn tube(n: usize) -> SceneMesh {
        let mut positions = vec![];
        for k in 0..n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            positions.push([a.cos(), a.sin(), 0.0]);
            positions.push([a.cos(), a.sin(), 1.0]);
        }
        let mut triangles = vec![];
        for k in 0..n {
            let (a, b) = (2 * k as u32, 2 * ((k + 1) % n) as u32);
            triangles.push([a, b, a + 1]);
            triangles.push([b, b + 1, a + 1]);
        }
        SceneMesh { element: 1, tag: 3, positions, triangles }
    }

    #[test]
    fn a_round_tube_gets_corner_normals_pointing_outwards() {
        let m = tube(24);
        let ns = corner_normals(&m).expect("round body is smoothed");
        for (t, n) in m.triangles.iter().zip(&ns) {
            for k in 0..3 {
                let p = Vec3::from(m.positions[t[k] as usize]);
                let radial = Vec3::new(p.x, p.y, 0.0);
                assert!(n[k].dot(radial) > 0.999, "corner normal follows the surface");
            }
        }
    }

    /// A tube of 64 facets around and 400 rows up: 51 200 triangles, over the old flat-only
    /// limit of 40 000, each facet turn 5.6 degrees.
    fn big_tube() -> SceneMesh {
        let (n, rows) = (64u32, 400u32);
        let mut positions = vec![];
        for j in 0..=rows {
            for k in 0..n {
                let a = std::f32::consts::TAU * k as f32 / n as f32;
                positions.push([a.cos(), a.sin(), j as f32 * 0.01]);
            }
        }
        let mut triangles = vec![];
        for j in 0..rows {
            for k in 0..n {
                let (a, b) = (j * n + k, j * n + (k + 1) % n);
                triangles.push([a, b, a + n]);
                triangles.push([b, b + n, a + n]);
            }
        }
        SceneMesh { element: 1, tag: 3, positions, triangles }
    }

    #[test]
    fn a_big_round_mesh_is_smooth_too() {
        let m = big_tube();
        assert!(m.triangles.len() > 40_000);
        let ns = corner_normals(&m).expect("a big round body is smoothed");
        for (t, n) in m.triangles.iter().zip(&ns).step_by(997) {
            for k in 0..3 {
                let p = Vec3::from(m.positions[t[k] as usize]);
                assert!(n[k].dot(Vec3::new(p.x, p.y, 0.0).normalize()) > 0.999);
            }
        }
    }

    #[test]
    fn a_crease_splits_the_normals_of_a_big_mesh() {
        // a big tube with a box beside it: the box corners keep their face normals
        let mut m = big_tube();
        let b = tube(4);
        let off = m.positions.len() as u32;
        m.positions.extend(b.positions.iter().map(|p| [p[0] + 5.0, p[1], p[2]]));
        m.triangles.extend(b.triangles.iter().map(|t| t.map(|i| i + off)));
        let ns = corner_normals(&m).expect("smoothed");
        for (t, n) in m.triangles.iter().zip(&ns).skip(51_200) {
            let p = t.map(|i| Vec3::from(m.positions[i as usize]));
            let f = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
            for c in n {
                assert!(c.dot(f) > 0.99999, "a 90 degree edge stays hard");
            }
        }
    }

    #[test]
    fn a_box_keeps_flat_faces() {
        let mut m = tube(4);
        m.triangles.extend(m.triangles.clone());
        assert!(corner_normals(&m).is_none());
    }

    #[test]
    fn colour_and_foliage_tags_stay_flat() {
        let mut m = tube(24);
        m.tag = crate::scene::tag_rgb([200, 10, 10], false);
        assert!(corner_normals(&m).is_none());
    }
}
