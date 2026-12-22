// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Meshes of site items: the extruded footprint of a building (holes kept), planar faces of any
//! orientation with holes, and the body of an item for 3D and shadows.

use super::{Item, Kind, MeshData};
use ddc_geom::{v2, Profile, Solid, Tol, V2};
use std::collections::HashMap;

/// Plan area of a ring, m² (absolute).
pub fn ring_area(r: &[[f64; 3]]) -> f64 {
    let n = r.len();
    let s: f64 = (0..n)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    (s * 0.5).abs()
}

/// Length of the path through the points; `closed` adds the closing edge.
pub fn ring_perimeter(r: &[[f64; 3]], closed: bool) -> f64 {
    let n = r.len();
    let m = if closed { n } else { n.saturating_sub(1) };
    (0..m)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        })
        .sum()
}

fn to2(p: [f64; 3]) -> V2 {
    v2(p[0], p[1])
}

/// Triangles of a planar polygon with holes in any orientation: indices into the points of
/// `rings` laid one after another (outer ring first), wound counter-clockwise seen against the
/// normal of the outer ring. `None` for a polygon without area or one the kernel refuses.
pub fn triangulate_face(rings: &[Vec<[f64; 3]>]) -> Option<Vec<[usize; 3]>> {
    let outer = rings.first()?;
    if outer.len() < 3 {
        return None;
    }
    // Newell normal picks the plane to project on
    let n = outer.len();
    let mut nrm = [0.0f64; 3];
    for i in 0..n {
        let (a, b) = (outer[i], outer[(i + 1) % n]);
        nrm[0] += (a[1] - b[1]) * (a[2] + b[2]);
        nrm[1] += (a[2] - b[2]) * (a[0] + b[0]);
        nrm[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let axis = (0..3)
        .max_by(|&i, &j| nrm[i].abs().total_cmp(&nrm[j].abs()))
        .unwrap_or(2);
    if nrm[axis].abs() < 1e-12 {
        return None;
    }
    let flip = nrm[axis] < 0.0;
    let proj = |p: [f64; 3]| -> V2 {
        match axis {
            0 => v2(p[1], p[2]),
            1 => v2(p[2], p[0]),
            _ => v2(p[0], p[1]),
        }
    };
    let flat: Vec<[f64; 3]> = rings.iter().flatten().copied().collect();
    let pts: Vec<V2> = flat.iter().map(|&p| proj(p)).collect();
    let mut tris: Vec<[usize; 3]> = if rings.len() == 1 {
        ddc_geom::poly::triangulate(&pts)
    } else {
        let mut at = HashMap::new();
        for (i, p) in pts.iter().enumerate() {
            at.entry((p.x.to_bits(), p.y.to_bits())).or_insert(i);
        }
        let mut off = 0;
        let mut loops: Vec<Vec<V2>> = vec![];
        for r in rings {
            loops.push(pts[off..off + r.len()].to_vec());
            off += r.len();
        }
        let outer2 = loops.remove(0);
        let prof = Profile::new(outer2, loops, Tol::default()).ok()?;
        let solid = Solid::extrude(&prof, 1.0, Tol::default());
        let mesh = solid.triangulate().ok()?;
        let mut out = vec![];
        for (k, t) in mesh.triangles.iter().enumerate() {
            if mesh.face_of.get(k) != Some(&0) {
                continue;
            }
            let idx: Option<Vec<usize>> = t
                .iter()
                .map(|&v| {
                    let q = mesh.positions[v as usize];
                    at.get(&(q.x.to_bits(), q.y.to_bits())).copied()
                })
                .collect();
            let idx = idx?;
            out.push([idx[0], idx[1], idx[2]]);
        }
        out
    };
    // counter-clockwise in the plane, then against the normal
    for t in &mut tris {
        let (a, b, c) = (pts[t[0]], pts[t[1]], pts[t[2]]);
        if (b - a).cross(c - a) < 0.0 {
            t.swap(1, 2);
        }
        if flip {
            t.swap(1, 2);
        }
    }
    (!tris.is_empty()).then_some(tris)
}

/// A prism over the footprint from `z0` up by `h`: caps, walls (also around holes), outward
/// winding. `None` when the footprint has no area or `h` is not above zero.
pub fn extrude(outer: &[[f64; 3]], holes: &[Vec<[f64; 3]>], z0: f64, h: f64) -> Option<MeshData> {
    if h.is_nan() || h <= 1e-6 || !h.is_finite() || outer.len() < 3 {
        return None;
    }
    let mut rings: Vec<Vec<[f64; 3]>> = vec![outer.to_vec()];
    rings.extend(holes.iter().cloned());
    // outer counter-clockwise, holes clockwise (seen from above)
    for (k, r) in rings.iter_mut().enumerate() {
        let s: f64 = (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum();
        if (s > 0.0) != (k == 0) {
            r.reverse();
        }
    }
    let level: Vec<Vec<[f64; 3]>> = rings
        .iter()
        .map(|r| r.iter().map(|p| [p[0], p[1], z0]).collect())
        .collect();
    let caps = triangulate_face(&level)?;
    let flat: Vec<[f64; 3]> = level.iter().flatten().copied().collect();
    let n = flat.len() as u32;
    let mut m = MeshData::default();
    m.p.extend(flat.iter().copied());
    m.p.extend(flat.iter().map(|p| [p[0], p[1], z0 + h]));
    for t in &caps {
        // the face is wound counter-clockwise from above: that is the top; the bottom is reversed
        m.t.push([t[0] as u32 + n, t[1] as u32 + n, t[2] as u32 + n]);
        m.t.push([t[0] as u32, t[2] as u32, t[1] as u32]);
    }
    let mut off = 0u32;
    for r in &rings {
        let k = r.len() as u32;
        for i in 0..k {
            let (a, b) = (off + i, off + (i + 1) % k);
            m.t.push([a, b, b + n]);
            m.t.push([a, b + n, a + n]);
        }
        off += k;
    }
    Some(m)
}

/// The mesh an item is drawn and shadows with: its own body, the extruded footprint of a
/// building that has a height, or the flat polygon of any other closed item.
pub fn body(it: &Item) -> Option<MeshData> {
    if let Some(m) = &it.mesh {
        return (!m.t.is_empty()).then(|| m.clone());
    }
    if !it.closed || it.rings.is_empty() || it.rings[0].len() < 3 {
        return None;
    }
    let outer = &it.rings[0];
    let z0 = outer.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    if it.kind == Kind::Building && it.height > 0.0 {
        return extrude(outer, &it.rings[1..], z0, it.height);
    }
    let tris = triangulate_face(&it.rings)?;
    let p: Vec<[f64; 3]> = it.rings.iter().flatten().copied().collect();
    Some(MeshData { p, t: tris.into_iter().map(|t| [t[0] as u32, t[1] as u32, t[2] as u32]).collect() })
}
