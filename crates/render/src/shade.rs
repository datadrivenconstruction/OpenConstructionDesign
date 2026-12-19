// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Smooth shading of round bodies: a corner takes the mean normal of the faces that meet there
//! at a shallow angle, so a cylinder or sphere shades round without more triangles.

use crate::scene::{is_rgb_face, SceneMesh, TAG_RGB_SMOOTH, TAG_SMOOTH};
use glam::Vec3;

/// Faces meeting at more than this angle keep a hard edge; the same as `ddc_geom::tess::CREASE_DEG`,
/// above every facet turn of a tessellated round.
pub const CREASE_DEG: f32 = 30.0;

/// Cosine of [`CREASE_DEG`].
pub fn crease_cos() -> f32 {
    CREASE_DEG.to_radians().cos()
}

/// Weld key of a position: a tenth of a millimetre.
fn key(p: [f32; 3]) -> [i32; 3] {
    p.map(|c| (c * 1.0e4).round() as i32)
}

/// Per corner normals when at least one corner differs from its face normal, else `None`.
/// Plain and opaque colour (service) face tags are smoothed, not glass, foliage, line or section tags.
///
/// Crease-angle normals of any size: a corner takes the area-weighted mean of the smooth group
/// of faces at its welded position (seeded by the first face, within `CREASE_DEG` of it). Positions are welded by a
/// sort and corners grouped per position (O(n log n), no map per vertex), so a mesh of a million
/// triangles is shaded round as well; it runs once when the chunk is built, not per frame.
pub fn corner_normals(m: &SceneMesh) -> Option<Vec<[Vec3; 3]>> {
    if (m.tag & 0xF000_0000 != 0 && !is_rgb_face(m.tag)) || crate::scene::is_translucent(m.tag) || m.tag == crate::scene::TAG_GLASS || m.triangles.len() < 8 {
        return None;
    }
    crease_normals(&m.positions, &m.triangles, crease_cos())
}

/// [`corner_normals`] on raw arrays with the crease limit `cos` (cosine of the largest angle
/// between two faces that still shade as one surface).
pub fn crease_normals(positions: &[[f32; 3]], triangles: &[[u32; 3]], cos: f32) -> Option<Vec<[Vec3; 3]>> {
    // welded vertex of every position
    let mut order: Vec<u32> = (0..positions.len() as u32).collect();
    let keys: Vec<[i32; 3]> = positions.iter().map(|p| key(*p)).collect();
    order.sort_unstable_by_key(|i| keys[*i as usize]);
    let mut weld = vec![0u32; positions.len()];
    let mut nv = 0u32;
    for (k, i) in order.iter().enumerate() {
        if k > 0 && keys[*i as usize] != keys[order[k - 1] as usize] {
            nv += 1;
        }
        weld[*i as usize] = nv;
    }
    drop(keys);
    drop(order);
    let nv = nv as usize + 1;
    // face normals (area-weighted) and their units
    let area: Vec<Vec3> = triangles
        .iter()
        .map(|t| {
            let p = t.map(|i| Vec3::from(positions[i as usize]));
            (p[1] - p[0]).cross(p[2] - p[0])
        })
        .collect();
    let unit: Vec<Vec3> = area.iter().map(|c| c.normalize_or_zero()).collect();
    // corners grouped by welded vertex (counting sort)
    let mut start = vec![0u32; nv + 1];
    for t in triangles {
        for i in t {
            start[weld[*i as usize] as usize + 1] += 1;
        }
    }
    for k in 0..nv {
        start[k + 1] += start[k];
    }
    let mut fill = start.clone();
    let mut faces = vec![0u32; triangles.len() * 3];
    for (f, t) in triangles.iter().enumerate() {
        for i in t {
            let v = weld[*i as usize] as usize;
            faces[fill[v] as usize] = f as u32;
            fill[v] += 1;
        }
    }
    drop(fill);
    // faces at a vertex form smooth groups (seed normal, area-weighted sum): a face joins the
    // first group whose seed is within the crease, so a corner has one normal per group and
    // packed vertices stay shared
    let mut gs: Vec<(Vec3, Vec3)> = Vec::new();
    let mut gstart = vec![0u32; nv + 1];
    for v in 0..nv {
        let base = gs.len();
        for o in &faces[start[v] as usize..start[v + 1] as usize] {
            let u = unit[*o as usize];
            if u == Vec3::ZERO {
                continue;
            }
            match gs[base..].iter().position(|g| g.0.dot(u) >= cos) {
                Some(i) => gs[base + i].1 += area[*o as usize],
                None => gs.push((u, area[*o as usize])),
            }
        }
        gstart[v + 1] = gs.len() as u32;
    }
    drop(faces);
    drop(start);
    let mut changed = false;
    let out = triangles
        .iter()
        .enumerate()
        .map(|(f, t)| {
            let n = unit[f];
            t.map(|i| {
                if n == Vec3::ZERO {
                    return n;
                }
                let v = weld[i as usize] as usize;
                let g = &gs[gstart[v] as usize..gstart[v + 1] as usize];
                let c = g.iter().find(|g| g.0.dot(n) >= cos).map_or(n, |g| g.1.normalize_or(n));
                if c.dot(n) < 0.99999 {
                    changed = true;
                }
                c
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
        m.tag = crate::scene::tag_rgb([200, 10, 11], false);
        assert!(corner_normals(&m).is_some(), "pipes and ducts shade round");
        assert!(crate::scene::is_smooth(smooth_tag(m.tag)));
        assert!(!crate::scene::is_smooth(crate::scene::flat_tag(m.tag)), "an odd blue is not smooth");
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
