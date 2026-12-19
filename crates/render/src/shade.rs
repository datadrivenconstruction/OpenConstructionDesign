// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Smooth shading of round bodies: a corner takes the mean normal of the faces that meet there
//! at a shallow angle, so a cylinder or sphere shades round without more triangles.

use crate::scene::{is_rgb_face, SceneMesh, TAG_RGB_SMOOTH, TAG_SMOOTH};
use glam::Vec3;
use std::collections::HashMap;

/// Faces meeting at more than this angle keep a hard edge; the same as `ddc_geom::tess::CREASE_DEG`,
/// above every facet turn of a tessellated round.
pub const CREASE_DEG: f32 = 30.0;

/// Cosine of [`CREASE_DEG`].
pub fn crease_cos() -> f32 {
    CREASE_DEG.to_radians().cos()
}
/// Larger meshes keep flat shading: the hashing is not worth it for them.
const MAX_TRIS: usize = 40_000;

type K = (i64, i64, i64);

fn key(p: Vec3) -> K {
    let q = (p * 1.0e4).round();
    (q.x as i64, q.y as i64, q.z as i64)
}

/// Per corner normals when at least one corner differs from its face normal, else `None`.
/// Plain and opaque colour (service) face tags are smoothed, not glass, foliage, line or section tags.
pub fn corner_normals(m: &SceneMesh) -> Option<Vec<[Vec3; 3]>> {
    if (m.tag & 0xF000_0000 != 0 && !is_rgb_face(m.tag)) || crate::scene::is_translucent(m.tag) || m.tag == crate::scene::TAG_GLASS || m.triangles.len() > MAX_TRIS || m.triangles.len() < 8 {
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
    // faces at a corner form smooth groups (seed normal, area-weighted sum): a face joins the
    // first group whose seed is within the crease, so a corner has one normal per group and
    // packed vertices stay shared
    let smooth_cos = crease_cos();
    let group = |gs: &[(Vec3, Vec3)], f: Vec3| gs.iter().position(|g| g.0.dot(f) >= smooth_cos);
    let mut at: HashMap<K, Vec<(Vec3, Vec3)>> = HashMap::new();
    for (p, c) in &tris {
        let f = c.normalize_or_zero();
        if f == Vec3::ZERO {
            continue;
        }
        for q in p {
            let gs = at.entry(key(*q)).or_default();
            match group(gs, f) {
                Some(i) => gs[i].1 += *c,
                None => gs.push((f, *c)),
            }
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
                let gs = &at[&key(q)];
                let n = group(gs, f).map_or(f, |i| gs[i].1.normalize_or(f));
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
    if is_rgb_face(tag) {
        tag | TAG_RGB_SMOOTH
    } else {
        tag | TAG_SMOOTH
    }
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

    #[test]
    fn a_box_keeps_flat_faces() {
        let mut m = tube(4);
        m.triangles.extend(m.triangles.clone());
        assert!(corner_normals(&m).is_none());
    }

    #[test]
    fn coarse_facets_are_smooth_and_real_edges_stay_sharp() {
        // the coarse level gives 24 facets (15 degrees); a 36 degree turn is a real edge
        assert!(corner_normals(&tube(24)).is_some());
        assert!(corner_normals(&tube(10)).is_none());
        assert!((crease_cos() - 30f32.to_radians().cos()).abs() < 1e-6);
    }

    #[test]
    fn realistic_style_shades_round_bodies_with_corner_normals() {
        let src = include_str!("realistic.wgsl");
        assert!(src.contains("if (smooth_face(i.tag)) { n = normalize(i.snrm); }"));
        assert!(include_str!("mesh.wgsl").contains("smooth_face(i.tag)"));
        assert!(include_str!("common.wgsl").contains("fn smooth_face("));
        // a finish or look colour keeps the smooth mark and finds its texture with it set
        assert!(src.contains("let smooth = smooth_face(tag);"));
        assert!(src.contains("(tag & 0xFFFFF8u) + 1u"));
    }

    #[test]
    fn foliage_tags_stay_flat() {
        let mut m = tube(24);
        m.tag = crate::scene::tag_foliage([200, 10, 10]);
        assert!(corner_normals(&m).is_none());
    }

    #[test]
    fn service_colour_meshes_get_smooth_normals_and_their_boxes_stay_flat() {
        let mut m = tube(48);
        m.tag = crate::scene::tag_rgb([200, 10, 13], false);
        assert!(corner_normals(&m).is_some(), "pipes and ducts shade round");
        assert!(crate::scene::is_smooth(smooth_tag(m.tag)));
        assert!(!crate::scene::is_smooth(crate::scene::flat_tag(m.tag)), "a blue with the smooth bit set is not smooth when flat");
        let mut v = vec![];
        crate::chunks::tri_vertices(&m, &mut v);
        assert!(v.iter().all(|x| crate::scene::is_smooth(x.tag)));
        let mut b = tube(4);
        b.tag = m.tag;
        b.triangles.extend(b.triangles.clone());
        let mut v = vec![];
        crate::chunks::tri_vertices(&b, &mut v);
        assert!(v.iter().all(|x| !crate::scene::is_smooth(x.tag)), "a rectangular duct keeps flat faces");
        let mut t = tube(48);
        t.tag = crate::scene::tag_rgb([90, 90, 91], true);
        assert!(corner_normals(&t).is_none(), "translucent shells stay flat, as glass");
        assert!(!crate::scene::is_smooth(crate::scene::tag_foliage([60, 120, 51])));
    }
}
