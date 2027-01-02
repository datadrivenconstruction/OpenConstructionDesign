// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `DDC_WallOutline`: the drawn elevation of a straight wall with niches, taken only while the body in
//! the file shows each of its corners and no other ledge. A body changed since gives the outline itself.

use std::collections::HashMap;

use ddc_geom::sketch::ElevationProfile;

use super::{snap, tess, PWall};

pub(in crate::ifc) const SET: &str = "DDC_WallOutline";
const TOL: f64 = 2e-3;
/// Corners of a face beyond which no outline is looked for.
const MAX_FACE: usize = 2000;

type P2 = (f64, f64);

/// Distance of `p` from the closed line `ring`.
fn off(ring: &[P2], p: P2) -> f64 {
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Lowest and highest line of an outline.
fn span(p: &ElevationProfile) -> (f64, f64) {
    p.outer.iter().fold((f64::MAX, f64::MIN), |s, q| (s.0.min(q.1), s.1.max(q.1)))
}

/// What the body of a wall says of the outline stated with it.
#[derive(Debug, PartialEq)]
pub(super) enum Niches {
    /// The outline: the one stated, or the one of a body changed since.
    Here(String),
    /// A plain body: the niches were filled.
    Filled,
    /// Ledges no outline can be made of.
    Unread,
}

/// Whether the body (`pts` along, across and above the base of the wall) has the niches of `p` right
/// through it and no other ledge.
fn shows(p: &ElevationProfile, pts: &[[f64; 3]], tris: &[[u32; 3]], len: f64) -> bool {
    let inside = |q: &P2| q.0 >= 0.0 && q.0 <= len && q.1.is_finite();
    if !p.holes.is_empty() || !p.outer.iter().all(inside) || p.validate().is_err() || p.voids().is_empty() {
        return false;
    }
    let (low, high) = span(p);
    let n = p.outer.len();
    let corner = |i: usize| {
        let (a, q, b) = (p.outer[(i + n - 1) % n], p.outer[i], p.outer[(i + 1) % n]);
        let (u, v) = ((q.0 - a.0, q.1 - a.1), (b.0 - q.0, b.1 - q.1));
        (u.0 * v.1 - u.1 * v.0).abs() > 1e-6 * u.0.hypot(u.1) * v.0.hypot(v.1)
            && q.0 > TOL
            && q.0 < len - TOL
            && q.1 > low + TOL
            && q.1 < high - TOL
    };
    let (right, left) = pts.iter().fold((f64::MAX, f64::MIN), |s, k| (s.0.min(k[1]), s.1.max(k[1])));
    // on both faces: a recess does not go through
    let shown = |q: P2| {
        let on = |side: f64| {
            pts.iter().any(|k| (k[0] - q.0).abs() <= TOL && (k[2] - q.1).abs() <= TOL && (k[1] - side).abs() <= TOL)
        };
        on(right) && on(left)
    };
    let corners: Vec<P2> = (0..n).filter(|&i| corner(i)).map(|i| p.outer[i]).collect();
    if corners.is_empty() || !corners.into_iter().all(shown) {
        return false;
    }
    !ledges(p, pts, tris, len)
}

/// Whether the body has a ledge that is not on the outline `p`.
fn ledges(p: &ElevationProfile, pts: &[[f64; 3]], tris: &[[u32; 3]], len: f64) -> bool {
    // faces that run across the wall and are not upright: its ends and joints are
    let ledge_off = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| pts[i as usize]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let k = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let size = k.iter().map(|x| x * x).sum::<f64>().sqrt();
        if size < 1e-7 || (k[1] / size).abs() > 1e-3 || (k[2] / size).abs() < 1e-3 {
            return false;
        }
        let over = |q: &[f64; 3]| q[0] > -TOL && q[0] < len + TOL;
        let mid = (0..3).fold([0.0; 3], |s, i| [s[0] + [a, b, c][i][0] / 3.0, 0.0, s[2] + [a, b, c][i][2] / 3.0]);
        let mut at: Vec<[f64; 3]> = [a, b, c].into_iter().filter(|q| over(q)).collect();
        if at.len() == 3 {
            at.push(mid);
        }
        at.iter().any(|q| off(&p.outer, (q[0], q[2])) > TOL)
    };
    tris.iter().any(ledge_off)
}

/// The outline of the left face of the body, if that is one closed line.
fn drawn(pts: &[[f64; 3]], tris: &[[u32; 3]], len: f64) -> Option<ElevationProfile> {
    type Key = (i64, i64);
    let key = |q: &[f64; 3]| -> Key { ((q[0] * 1e5).round() as i64, (q[2] * 1e5).round() as i64) };
    let (right, left) = pts.iter().fold((f64::MAX, f64::MIN), |s, k| (s.0.min(k[1]), s.1.max(k[1])));
    let face: Vec<[Key; 3]> = tris
        .iter()
        .map(|t| t.map(|i| pts[i as usize]))
        .filter(|c| c.iter().all(|q| left - q[1] <= TOL))
        .map(|c| [key(&c[0]), key(&c[1]), key(&c[2])])
        .collect();
    let mut at: Vec<Key> = face.iter().flatten().copied().collect();
    at.sort_unstable();
    at.dedup();
    if at.len() > MAX_FACE {
        return None;
    }
    // an edge runs from corner to corner of its neighbours, so that both sides of it meet
    let steps = |a: Key, b: Key| -> Vec<Key> {
        let d = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
        let l2 = d.0 * d.0 + d.1 * d.1;
        let along = |q: &Key| ((q.0 - a.0) as f64 * d.0 + (q.1 - a.1) as f64 * d.1) / l2;
        let on = |q: &Key| {
            let t = along(q);
            let off = ((q.0 - a.0) as f64 * d.1 - (q.1 - a.1) as f64 * d.0).abs() / l2.sqrt();
            *q != a && *q != b && t > 0.0 && t < 1.0 && off <= 2.0
        };
        let mut mid: Vec<Key> = at.iter().copied().filter(on).collect();
        mid.sort_by(|x, y| along(x).total_cmp(&along(y)));
        [vec![a], mid, vec![b]].concat()
    };
    let mut edges: HashMap<(Key, Key), i32> = HashMap::new();
    for t in &face {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            if a == b {
                continue;
            }
            for s in steps(a, b).windows(2) {
                *edges.entry((s[0], s[1])).or_default() += 1;
                *edges.entry((s[1], s[0])).or_default() -= 1;
            }
        }
    }
    let mut next: HashMap<Key, Key> = HashMap::new();
    for ((a, b), n) in edges.into_iter().filter(|e| e.1 > 0) {
        if n > 1 || next.insert(a, b).is_some() {
            return None;
        }
    }
    let first = *next.keys().min_by_key(|k| (k.1, k.0))?;
    let (mut ring, mut k) = (Vec::<P2>::new(), first);
    while let Some(to) = next.remove(&k) {
        ring.push((k.0 as f64 / 1e5, k.1 as f64 / 1e5));
        k = to;
    }
    if k != first || !next.is_empty() {
        return None;
    }
    // a joint moves the ends of a face by no more than the thickness of a wall beside it
    let (from, to) = ring.iter().fold((f64::MAX, f64::MIN), |s, q| (s.0.min(q.0), s.1.max(q.0)));
    if from.abs().max((to - len).abs()) > 2.0 * (left - right) + TOL {
        return None;
    }
    for q in &mut ring {
        q.0 = if q.0 < from + TOL {
            0.0
        } else if q.0 > to - TOL {
            len
        } else {
            q.0
        };
    }
    let n = ring.len();
    let bends = |i: usize| {
        let (a, q, b) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        let (u, v) = ((q.0 - a.0, q.1 - a.1), (b.0 - q.0, b.1 - q.1));
        (u.0 * v.1 - u.1 * v.0).abs() > 1e-4 * u.0.hypot(u.1) * v.0.hypot(v.1)
    };
    let mut outer: Vec<P2> = (0..n).filter(|&i| bends(i)).map(|i| ring[i]).collect();
    let area: f64 = (0..outer.len())
        .map(|i| (outer[i], outer[(i + 1) % outer.len()]))
        .map(|(a, b)| a.0 * b.1 - a.1 * b.0)
        .sum();
    if area < 0.0 {
        outer.reverse();
    }
    let at = (0..outer.len()).min_by(|&i, &j| {
        let (a, b) = (outer[i], outer[j]);
        a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0))
    })?;
    outer.rotate_left(at);
    Some(ElevationProfile { outer, holes: vec![] })
}

/// What the file gives wall `w` with the set `kv` and the body `m`. With an outline the wall takes the
/// base and height it was drawn with.
pub(super) fn stated(w: &mut PWall, elevation: f64, kv: &HashMap<String, String>, m: &tess::Tri) -> Niches {
    let outline = kv.get("Outline").and_then(|t| ddc_model::parse_wall_outline(t).ok());
    let height = kv.get("Height").and_then(|t| t.trim().parse::<f64>().ok()).filter(|h| h.is_finite() && *h > 0.0);
    let (Some(mut p), Some(height)) = (outline, height) else { return Niches::Unread };
    let len = (w.b.0 - w.a.0).hypot(w.b.1 - w.a.1);
    if w.bulge != 0.0 || w.lean.is_some() || len <= 1e-6 {
        return Niches::Unread;
    }
    // the ends of the axis are rounded in the file
    for q in &mut p.outer {
        for end in [0.0, len] {
            if (q.0 - end).abs() <= 1e-6 {
                q.0 = end;
            }
        }
    }
    let (low, high) = span(&p);
    // the lowest point of the body itself: the uncut solid may reach below it
    let base = m.p.iter().map(|q| q[2]).fold(f64::INFINITY, f64::min) - low;
    if !base.is_finite() {
        return Niches::Unread;
    }
    let (dx, dy) = ((w.b.0 - w.a.0) / len, (w.b.1 - w.a.1) / len);
    // along the axis, across it, above the base
    let at = |v: &[f64; 3]| {
        let (x, y) = (v[0] - w.a.0, v[1] - w.a.1);
        [x * dx + y * dy, y * dx - x * dy, v[2] - base]
    };
    let pts: Vec<[f64; 3]> = m.p.iter().map(at).collect();
    if !shows(&p, &pts, &m.t, len) {
        let Some(now) = drawn(&pts, &m.t, len).filter(|p| p.validate().is_ok()) else { return Niches::Unread };
        if now.voids().is_empty() && !ledges(&now, &pts, &m.t, len) {
            return Niches::Filled;
        }
        if !shows(&now, &pts, &m.t, len) {
            return Niches::Unread;
        }
        p = now;
    }
    w.base_offset = snap(base - elevation);
    w.height = snap(height + span(&p).1 - high);
    w.top = None;
    Niches::Here(ddc_model::wall_outline_text(&p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn niche(z: f64) -> ElevationProfile {
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, z), (5.0, z), (5.0, z + 0.8), (6.0, z + 0.8), (6.0, 3.0), (0.0, 3.0)];
        ElevationProfile { outer, holes: vec![] }
    }

    #[test]
    fn a_recess_in_one_face_is_no_niche() {
        let p = niche(1.0);
        let face = |y: f64| p.outer.iter().map(move |q| [q.0, y, q.1]);
        let through: Vec<[f64; 3]> = face(0.0).chain(face(0.2)).collect();
        assert!(shows(&p, &through, &[], 6.0));
        let block = [(0.0, 0.0), (6.0, 0.0), (6.0, 3.0), (0.0, 3.0)].map(|q| [q.0, 0.0, q.1]);
        let recess: Vec<[f64; 3]> = block.into_iter().chain(face(0.1)).chain(face(0.2)).collect();
        assert!(!shows(&p, &recess, &[], 6.0));
    }

    #[test]
    fn the_face_of_a_body_gives_its_outline() {
        let q = [(0.0, 0.0), (5.0, 0.0), (6.0, 0.0), (6.0, 1.4), (5.0, 1.4), (5.0, 2.2), (6.0, 2.2), (6.0, 3.0), (5.0, 3.0), (0.0, 3.0)];
        let mut pts: Vec<[f64; 3]> = q.iter().map(|q| [q.0, 0.2, q.1]).collect();
        pts.push([0.0, 0.0, 0.0]);
        // the strip left of the niche, below and above it
        let mut tris = vec![[0, 1, 4], [0, 4, 5], [0, 5, 9], [5, 8, 9], [1, 2, 3], [1, 3, 4], [5, 6, 7], [5, 7, 8]];
        assert_eq!(drawn(&pts, &tris, 6.0), Some(niche(1.4)));
        // the same with an edge that meets two of its neighbours
        tris.splice(4..6, [[1, 2, 4], [2, 3, 4]]);
        tris.splice(1..4, [[0, 4, 9], [4, 8, 9]]);
        assert_eq!(drawn(&pts, &tris, 6.0), Some(niche(1.4)));
        tris.remove(0);
        assert_eq!(drawn(&pts, &tris[..3], 6.0), None);
    }
}
