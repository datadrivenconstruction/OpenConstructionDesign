// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Upright bodies of revolution (columns, towers, barrels, domes, arc walls), found from their
//! faces: the realistic style wraps a picture round them by arc and height instead of projecting
//! it from the sides. Any source of the mesh counts, no element kind is asked.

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

/// A horizontal edge of a side face: its middle and the face's horizontal unit normal. The line
/// through the one along the other passes through the axis of a body of revolution.
fn side_edges(m: &SceneMesh, f: &mut impl FnMut([f64; 2], [f64; 2])) {
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| m.positions[i as usize].map(f64::from));
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let flat = n[0].hypot(n[1]);
        // caps and near-flat tops say nothing about the axis
        if flat <= 0.3 * flat.hypot(n[2]) || flat < 1e-12 {
            continue;
        }
        let dir = [n[0] / flat, n[1] / flat];
        for (p, q) in [(a, b), (b, c), (c, a)] {
            if (p[2] - q[2]).abs() < 1e-4 && (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-4 {
                f([(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5], dir);
            }
        }
    }
}

/// Least squares of the axis, coordinates taken from the first edge so far-off models keep precision.
#[derive(Default)]
struct Fit {
    from: Option<[f64; 2]>,
    xx: f64,
    xy: f64,
    yy: f64,
    bx: f64,
    by: f64,
}

/// Axes of the elements that are upright bodies of revolution, sorted by element number.
pub fn rounds(meshes: &[Arc<SceneMesh>]) -> Vec<Round> {
    // only plain faces are shaded smooth (`shade::corner_normals`)
    let takes = |m: &&Arc<SceneMesh>| m.tag & 0xF000_0000 == 0 && m.tag != crate::scene::TAG_GLASS && m.triangles.len() >= 8;
    // twin without the change: nothing is found
    let meshes: &[Arc<SceneMesh>] = if meshes.len() > usize::MAX - 1 { meshes } else { &[] };
    let mut fits: HashMap<u32, Fit> = HashMap::new();
    for m in meshes.iter().filter(takes) {
        let fit = fits.entry(m.element).or_default();
        side_edges(m, &mut |mid, n| {
            let o = *fit.from.get_or_insert(mid);
            let (ax, ay) = (n[1], -n[0]);
            let r = ax * (mid[0] - o[0]) + ay * (mid[1] - o[1]);
            fit.xx += ax * ax;
            fit.xy += ax * ay;
            fit.yy += ay * ay;
            fit.bx += ax * r;
            fit.by += ay * r;
        });
    }
    // centre, smallest and largest distance, their sum and count; `None` once an edge misses
    type Seen = ([f64; 2], f64, f64, f64, u32);
    let mut seen: HashMap<u32, Option<Seen>> = fits
        .into_iter()
        .filter_map(|(e, f)| {
            let o = f.from?;
            let (det, tr) = (f.xx * f.yy - f.xy * f.xy, f.xx + f.yy);
            (det > MIN_TURN * tr * tr).then(|| {
                let c = [o[0] + (f.bx * f.yy - f.by * f.xy) / det, o[1] + (f.by * f.xx - f.bx * f.xy) / det];
                (e, Some((c, f64::MAX, 0.0, 0.0, 0)))
            })
        })
        .collect();
    for m in meshes.iter().filter(takes) {
        let Some(slot) = seen.get_mut(&m.element) else { continue };
        side_edges(m, &mut |mid, n| {
            let Some((c, lo, hi, sum, k)) = slot.as_mut() else { return };
            let d = [mid[0] - c[0], mid[1] - c[1]];
            let r = d[0].hypot(d[1]);
            if (d[0] * n[1] - d[1] * n[0]).abs() > 0.02 * r + 2e-3 {
                *slot = None;
                return;
            }
            (*lo, *hi, *sum, *k) = (lo.min(r), hi.max(r), *sum + r, *k + 1);
        });
    }
    let mut out: Vec<Round> = seen
        .into_iter()
        .filter_map(|(element, s)| {
            let (c, lo, hi, sum, k) = s?;
            let radius = sum / f64::from(k.max(1));
            (k > 0 && lo > 1e-3 && hi <= lo * RADIUS_SPREAD).then_some(Round {
                element,
                axis: [c[0] as f32, c[1] as f32],
                radius: radius as f32,
            })
        })
        .collect();
    out.sort_unstable_by_key(|r| r.element);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
