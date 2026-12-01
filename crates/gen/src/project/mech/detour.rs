// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A way round obstacles between two fixed points: the cheapest rectilinear path on a lattice
//! inside a box, length plus a charge per bend, tested with the same boxes the clash check uses.

use super::geo::{dist, dot, overlap, seg_box, unit, Bx, P3};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Costs are whole tenths of a millimetre, so equal paths compare equal on every machine.
const UNIT: f64 = 1e4;
/// A bend costs as much as this much pipe, m.
const BEND: f64 = 0.3;
/// Lattice nodes at most.
const NODES: usize = 800_000;

/// The box a path stays in, its half section and the lattice steps in plan and height.
pub struct Room {
    pub lo: P3,
    pub hi: P3,
    pub half: f64,
    pub step: (f64, f64),
}

/// A pipe joined to this one: its box, the joint, and the reach round the joint where they touch.
pub type Joined = (Bx, P3, f64);

/// What a path may not do besides touching a box: run level outside the heights `flat`, and,
/// with `clip`, touch a joined pipe with any part of a piece beyond the reach of the joint.
pub struct Keep {
    pub flat: (f64, f64),
    pub clip: bool,
}

/// No band and the joined pipes free near the joint.
pub const FREE: Keep = Keep { flat: (f64::NEG_INFINITY, f64::INFINITY), clip: false };

/// Whether the straight piece from `p` to `q` of half section `half` is barred.
pub fn blocked(p: P3, q: P3, half: f64, keep: &Keep, solid: &[Bx], joined: &[Joined]) -> bool {
    if (p.2 - q.2).abs() < 1e-9 && (p.2 < keep.flat.0 - 1e-9 || p.2 > keep.flat.1 + 1e-9) {
        return true;
    }
    let bx = seg_box(p, q, half, half);
    if solid.iter().any(|s| overlap(&bx, s, 0.0)) {
        return true;
    }
    joined.iter().any(|(s, j, r)| {
        if !keep.clip {
            return dist(p, *j) > *r && dist(q, *j) > *r && overlap(&bx, s, 0.0);
        }
        // the stretches of the piece farther than `r` from the joint
        let (l, d) = (dist(p, q), unit(p, q));
        let w = (p.0 - j.0, p.1 - j.1, p.2 - j.2);
        let (b, c) = (dot(w, d), dot(w, w) - r * r);
        let disc = b * b - c;
        let parts = if disc <= 0.0 {
            vec![(0.0, l)]
        } else {
            let (t1, t2) = (-b - disc.sqrt(), -b + disc.sqrt());
            vec![(0.0, t1.min(l)), (t2.max(0.0), l)]
        };
        let at = |t: f64| (p.0 + d.0 * t, p.1 + d.1 * t, p.2 + d.2 * t);
        parts.iter().any(|&(t0, t1)| t1 - t0 > 1e-9 && overlap(&seg_box(at(t0), at(t1), half, half), s, 0.0))
    })
}

/// Whether the path is clear piece by piece.
pub fn clear(path: &[P3], half: f64, keep: &Keep, solid: &[Bx], joined: &[Joined]) -> bool {
    path.windows(2).all(|w| !blocked(w[0], w[1], half, keep, solid, joined))
}

fn lines(a: f64, b: f64, lo: f64, hi: f64, step: f64) -> Vec<f64> {
    let mut v = vec![a];
    if (a - b).abs() > 1e-9 {
        v.push(b);
    }
    let n = ((hi - lo) / step).floor().max(0.0) as usize;
    for i in 0..=n {
        let x = lo + step * i as f64;
        if (x - a).abs() > 1e-3 && (x - b).abs() > 1e-3 {
            v.push(x);
        }
    }
    v.sort_by(f64::total_cmp);
    v
}

fn find(v: &[f64], x: f64) -> usize {
    (0..v.len()).min_by(|&i, &j| (v[i] - x).abs().total_cmp(&(v[j] - x).abs())).unwrap_or(0)
}

/// The path from `a` to `b` clear of `solid` and, away from their joints, of `joined`.
pub fn detour(a: P3, b: P3, room: &Room, solid: &[Bx], joined: &[Joined]) -> Option<Vec<P3>> {
    detour_keep(a, b, room, &FREE, solid, joined)
}

/// [`detour`] under the further limits of `keep`.
pub fn detour_keep(a: P3, b: P3, room: &Room, keep: &Keep, solid: &[Bx], joined: &[Joined]) -> Option<Vec<P3>> {
    if dist(a, b) < 1e-6 {
        return None;
    }
    let xs = lines(a.0, b.0, room.lo.0, room.hi.0, room.step.0);
    let ys = lines(a.1, b.1, room.lo.1, room.hi.1, room.step.0);
    let zs = lines(a.2, b.2, room.lo.2, room.hi.2, room.step.1);
    let (nx, ny, nz) = (xs.len(), ys.len(), zs.len());
    let count = nx * ny * nz;
    if count > NODES {
        return None;
    }
    let id = |i: usize, j: usize, k: usize| (k * ny + j) * nx + i;
    let at = |n: usize| (xs[n % nx], ys[n / nx % ny], zs[n / (nx * ny)]);
    let cost = |p: P3, q: P3| (((p.0 - q.0).abs() + (p.1 - q.1).abs() + (p.2 - q.2).abs()) * UNIT).round() as u64;
    let start = id(find(&xs, a.0), find(&ys, a.1), find(&zs, a.2));
    let goal = id(find(&xs, b.0), find(&ys, b.1), find(&zs, b.2));
    // per node the edge to its next node along each axis: 0 not tested, 1 free, 2 blocked
    let mut edge = vec![0u8; count * 3];
    // a state is a node and the direction it was reached in, 6 at the start
    let mut best = vec![u64::MAX; count * 7];
    let mut from = vec![u32::MAX; count * 7];
    let mut open = BinaryHeap::new();
    let s0 = start * 7 + 6;
    best[s0] = 0;
    open.push(Reverse((cost(a, b), 0u64, s0)));
    while let Some(Reverse((_, g, s))) = open.pop() {
        if g > best[s] {
            continue;
        }
        let (n, d) = (s / 7, s % 7);
        if n == goal {
            let mut out = vec![b];
            let mut c = s;
            while from[c] != u32::MAX {
                c = from[c] as usize;
                out.push(at(c / 7));
            }
            out.reverse();
            out[0] = a;
            return Some(out);
        }
        let (i, j, k) = (n % nx, n / nx % ny, n / (nx * ny));
        for nd in 0..6 {
            if d != 6 && d != nd && d / 2 == nd / 2 {
                continue;
            }
            let m = match nd {
                0 if i + 1 < nx => id(i + 1, j, k),
                1 if i > 0 => id(i - 1, j, k),
                2 if j + 1 < ny => id(i, j + 1, k),
                3 if j > 0 => id(i, j - 1, k),
                4 if k + 1 < nz => id(i, j, k + 1),
                5 if k > 0 => id(i, j, k - 1),
                _ => continue,
            };
            let e = n.min(m) * 3 + nd / 2;
            if edge[e] == 0 {
                edge[e] = if blocked(at(n), at(m), room.half, keep, solid, joined) { 2 } else { 1 };
            }
            if edge[e] == 2 {
                continue;
            }
            let bend = if d != 6 && d != nd { (BEND * UNIT) as u64 } else { 0 };
            let ng = g + cost(at(n), at(m)) + bend;
            let t = m * 7 + nd;
            if ng < best[t] {
                best[t] = ng;
                from[t] = s as u32;
                open.push(Reverse((ng + cost(at(m), b), ng, t)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> Room {
        Room { lo: (-1.0, -1.0, 0.0), hi: (3.0, 3.0, 1.0), half: 0.05, step: (0.1, 0.05) }
    }

    #[test]
    fn a_path_goes_round_a_box_and_keeps_its_ends() {
        let wall = [[1.0, -1.5, -0.5, 1.2, 2.0, 1.5]];
        let (a, b) = ((0.03, 0.01, 0.5), (2.02, 0.01, 0.5));
        let p = detour(a, b, &room(), &wall, &[]).expect("round the end of the box");
        assert_eq!((p[0], p[p.len() - 1]), (a, b));
        for w in p.windows(2) {
            assert!(!overlap(&seg_box(w[0], w[1], 0.05, 0.05), &wall[0], 0.0), "{w:?}");
            let d = [w[0].0 - w[1].0, w[0].1 - w[1].1, w[0].2 - w[1].2];
            assert_eq!(d.iter().filter(|x| x.abs() > 1e-9).count(), 1, "{w:?}");
        }
        assert!(p.iter().any(|q| q.1 > 2.0), "{p:?}");
    }

    #[test]
    fn a_closed_room_has_no_way_out() {
        let wall = [[1.0, -2.0, -1.0, 1.2, 4.0, 2.0]];
        assert!(detour((0.0, 0.0, 0.5), (2.0, 0.0, 0.5), &room(), &wall, &[]).is_none());
    }
}
