// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Direction of the wood grain in component bodies: along every member. The vertices of a wooden
//! part carry it in the two low bits of their colour, flipped by the axis number (1, 2, 3 for the
//! body's own x, y, z); `grain_of` in realistic.wgsl reads it against the look's own colour. The
//! other styles show the colour, off by at most 3 of 255 in blue.

use std::sync::RwLock;

use crate::scene::{SceneMesh, TAG_RGB};

static WOODEN: RwLock<Vec<u32>> = RwLock::new(Vec::new());

/// Bodies of this colour (sRGB) are wooden. Called before they are meshed.
pub fn mark(rgb: [u8; 3]) {
    let c = u32::from(rgb[0]) << 16 | u32::from(rgb[1]) << 8 | u32::from(rgb[2]);
    if WOODEN.read().is_ok_and(|w| w.contains(&c)) {
        return;
    }
    if let Ok(mut w) = WOODEN.write() {
        w.push(c);
    }
}

/// Longest side of a box: 1, 2, 3 for x, y, z; 0 when it is not `over` times the next one.
fn longest(lo: [f32; 3], hi: [f32; 3], over: f32) -> u32 {
    let d: [f32; 3] = std::array::from_fn(|k| hi[k] - lo[k]);
    let a = (0..3).max_by(|a, b| d[*a].total_cmp(&d[*b])).unwrap_or(0);
    let next = (0..3).filter(|b| *b != a).map(|b| d[b]).fold(0.0, f32::max);
    if d[a] > next * over {
        a as u32 + 1
    } else {
        0
    }
}

/// Grain axis of every triangle of a wooden body: its own if it is slender, else that of its
/// connected part; `None` for other bodies.
pub(crate) fn axes(m: &SceneMesh) -> Option<Vec<u32>> {
    if m.tag & 0xF000_0000 != TAG_RGB
        || !WOODEN
            .read()
            .is_ok_and(|w| w.contains(&(m.tag & 0x00FF_FFFF)))
    {
        return None;
    }
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    let mut up: Vec<u32> = (0..m.positions.len() as u32).collect();
    for t in &m.triangles {
        let a = root(&mut up, t[0]);
        for v in &t[1..] {
            let b = root(&mut up, *v);
            up[b as usize] = a;
        }
    }
    let mut boxes = vec![([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]); m.positions.len()];
    for t in &m.triangles {
        let r = root(&mut up, t[0]) as usize;
        for v in t {
            for (k, x) in m.positions[*v as usize].into_iter().enumerate() {
                boxes[r].0[k] = boxes[r].0[k].min(x);
                boxes[r].1[k] = boxes[r].1[k].max(x);
            }
        }
    }
    let axis = |t: &[u32; 3]| {
        let p = t.map(|v| m.positions[v as usize]);
        let lo = std::array::from_fn(|k| p[0][k].min(p[1][k]).min(p[2][k]));
        let hi = std::array::from_fn(|k| p[0][k].max(p[1][k]).max(p[2][k]));
        // members joined into one mesh: a slender triangle lies along its own member
        longest(lo, hi, 3.0)
    };
    let own: Vec<u32> = m.triangles.iter().map(axis).collect();
    let part = |t: &[u32; 3], up: &mut [u32]| {
        let b = boxes[root(up, t[0]) as usize];
        longest(b.0, b.1, 1.15)
    };
    Some(m.triangles.iter().zip(own).map(|(t, a)| if a > 0 { a } else { part(t, &mut up) }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_member_of_a_wooden_body_has_its_own_axis() {
        // a leg standing up and a rail along y, in one mesh
        let tri = |p: [[f32; 3]; 3]| p.to_vec();
        let mut positions = tri([[0., 0., 0.], [0.05, 0., 0.], [0., 0.05, 0.7]]);
        positions.extend(tri([[0., 0., 0.7], [0.05, 1.2, 0.7], [0., 1.2, 0.75]]));
        let m = SceneMesh {
            element: 1,
            tag: crate::scene::tag_rgb([0xB1, 0x7A, 0x44], false),
            positions,
            triangles: vec![[0, 1, 2], [3, 4, 5]],
        };
        assert_eq!(axes(&m), None, "not marked as wood");
        mark([0xB1, 0x7A, 0x44]);
        assert_eq!(axes(&m), Some(vec![3, 2]));
        // a top along x joined to a leg at one vertex: the leg keeps its own direction
        let joined = SceneMesh {
            positions: vec![[0., 0., 0.7], [1.6, 0., 0.7], [0., 0.8, 0.7], [0.06, 0., 0.7], [0., 0., 0.]],
            triangles: vec![[0, 1, 2], [0, 3, 4]],
            ..m.clone()
        };
        assert_eq!(axes(&joined), Some(vec![1, 3]));
        let mut out = vec![];
        crate::chunks::tri_vertices(&m, &mut out);
        assert!(
            out[..3].iter().all(|v| v.tag == m.tag ^ 3)
                && out[3..].iter().all(|v| v.tag == m.tag ^ 2)
        );
    }
}
