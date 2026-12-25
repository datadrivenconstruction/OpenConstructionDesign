// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where the downpipes of a roof stand: outside the face of the walls below the eave, clear of
//! doors, windows and walls running out, down to the ground or to the roof below them.

use super::roof::{spread, GUTTER_R, PIPE_OFF, PIPE_R};
use crate::math::{v2, V2, V3};

/// Clear distance between a pipe and the jamb of an opening; the second is taken where the first
/// leaves no place on the edge.
const CLEAR: [f64; 2] = [0.10, 0.02];
/// Distance of a pipe at a corner from the end of the facade.
const CORNER: f64 = 0.15;
/// Step of the search along an edge.
const STEP: f64 = 0.05;
/// How far behind the drawn outline a wall still counts as the facade.
const BEHIND: f64 = 1.0;
/// How far past the roof edge a facade may stand; a wall reaching further runs out from it.
const PAST: f64 = 0.6;
/// Least distance between two pipes of a roof.
const APART: f64 = 0.4;
/// Shortest pipe down a wall; one that swings back to the wall needs its offset more.
const SHORT: f64 = 0.44;

/// A straight piece of a wall: its axis, the offsets of its faces to the left of a -> b, its height.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub a: V2,
    pub b: V2,
    pub right: f64,
    pub left: f64,
    pub z0: f64,
    pub z1: f64,
}

/// A door, a window or glazing, from jamb to jamb on the axis of its wall.
#[derive(Clone, Copy, Debug)]
pub struct Hole {
    pub a: V2,
    pub b: V2,
    pub z0: f64,
    pub z1: f64,
}

/// A drained roof edge, the top of its pipes, its outward normal and how far the drawn outline of
/// the roof lies behind it.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub a: V3,
    pub b: V3,
    pub out: V2,
    pub inset: f64,
}

/// A pipe: its edge, the point on the edge above it, the wall face behind it, its foot.
#[derive(Clone, Copy, Debug)]
pub struct Stand {
    pub edge: usize,
    pub p: V3,
    pub face: V2,
    pub foot: f64,
    /// There is a wall behind it.
    pub on_wall: bool,
}

fn flat(p: V3) -> V2 {
    v2(p.x, p.y)
}

impl Edge {
    fn len(&self) -> f64 {
        (flat(self.b) - flat(self.a)).len()
    }

    fn dir(&self) -> V2 {
        (flat(self.b) - flat(self.a)) * (1.0 / self.len().max(1e-12))
    }
}

impl Body {
    /// The part of the body within `half` of the line through `p` along `out`: its range along it.
    fn across(&self, p: V2, out: V2, dir: V2, half: f64) -> Option<(f64, f64)> {
        let d = self.b - self.a;
        let l = d.len();
        if l < 1e-9 {
            return None;
        }
        let n = v2(-d.y / l, d.x / l);
        // corners as (across the line, along it)
        let mut ring: Vec<V2> = [(self.a, self.right), (self.b, self.right), (self.b, self.left), (self.a, self.left)]
            .map(|(q, o)| q + n * o - p)
            .map(|q| v2(q.dot(dir), q.dot(out)))
            .to_vec();
        for sign in [1.0, -1.0] {
            let inside = |q: &V2| sign * q.x <= half;
            let mut cut = vec![];
            for i in 0..ring.len() {
                let (q, r) = (ring[i], ring[(i + 1) % ring.len()]);
                if inside(&q) {
                    cut.push(q);
                }
                if inside(&q) != inside(&r) {
                    let t = (sign * half - q.x) / (r.x - q.x);
                    cut.push(q + (r - q) * t);
                }
            }
            ring = cut;
        }
        let lo = ring.iter().map(|q| q.y).fold(f64::INFINITY, f64::min);
        let hi = ring.iter().map(|q| q.y).fold(f64::NEG_INFINITY, f64::max);
        (hi > lo).then_some((lo, hi))
    }
}

/// What the pipes have to keep clear of. `low(p, z)`: the highest surface under the point `p`
/// that a pipe starting at `z` can end on, a lower roof or the ground.
pub struct Site<'a> {
    pub bodies: &'a [Body],
    pub holes: &'a [Hole],
    pub low: &'a dyn Fn(V2, f64) -> f64,
}

impl Site<'_> {
    /// The pipe at `u` along the edge, if it stands free there.
    fn stand(&self, edges: &[Edge], edge: usize, u: f64, clear: f64) -> Option<Stand> {
        let e = &edges[edge];
        let (l, dir) = (e.len(), e.dir());
        if u < 2.0 * PIPE_R || u > l - 2.0 * PIPE_R {
            return None;
        }
        let p = e.a + (e.b - e.a) * (u / l);
        let q = flat(p);
        let mut foot = (self.low)(q, p.z);
        let mut found = None;
        // the foot depends on the face and the walls in the way on the foot
        for _ in 0..2 {
            let ranges: Vec<(f64, f64)> = self
                .bodies
                .iter()
                .filter(|b| b.z0 < p.z - 0.05 && b.z1 > foot + 0.05)
                .filter_map(|b| b.across(q, e.out, dir, PIPE_R + 0.01))
                .collect();
            let facade = ranges
                .iter()
                .filter(|r| r.0 <= 0.05 - e.inset && r.1 >= -e.inset - BEHIND)
                .map(|r| r.1)
                .fold(f64::NEG_INFINITY, f64::max);
            let on_wall = facade.is_finite();
            let mut face = if on_wall { facade } else { -e.inset };
            // from the wall to the outer side of the pipe and of the gutter nothing is in the way
            while let Some(r) = ranges.iter().find(|r| r.1 > face + 1e-9 && r.0 < (face + PIPE_OFF + 2.0 * PIPE_R + 0.01).max(2.0 * GUTTER_R)) {
                face = r.1;
            }
            if face > PAST {
                return None;
            }
            found = Some((face, on_wall));
            foot = (self.low)(q + e.out * (face + PIPE_OFF + PIPE_R), p.z);
        }
        let (face, on_wall) = found?;
        let swing = (GUTTER_R - face - PIPE_OFF - PIPE_R).abs();
        if p.z - foot < (SHORT + swing).min(0.6) {
            return None;
        }
        let blocked = self.holes.iter().any(|h| {
            let (a, b) = (h.a - q, h.b - q);
            let along = (a.dot(dir), b.dot(dir));
            let deep = (a.dot(e.out) + b.dot(e.out)) / 2.0;
            let l = (h.b - h.a).len();
            h.z0 < p.z
                && h.z1 > foot
                && (along.1 - along.0).abs() > 0.5 * l
                && deep > face - 0.8
                && deep < face + 0.3
                && along.0.min(along.1) < PIPE_R + clear
                && along.0.max(along.1) > -PIPE_R - clear
        });
        (!blocked).then_some(Stand { edge, p, face: q + e.out * face, foot, on_wall })
    }

    /// Places along the edge beside the corners of its facade.
    fn corners(&self, e: &Edge) -> Vec<f64> {
        let (dir, a) = (e.dir(), flat(e.a));
        let top = e.a.z.max(e.b.z);
        let mut runs: Vec<(f64, f64)> = self
            .bodies
            .iter()
            .filter(|b| {
                let d = b.b - b.a;
                let deep = (b.a - a).dot(e.out);
                b.z0 < top && d.dot(dir).abs() > 0.99 * d.len() && deep > -e.inset - BEHIND && deep < PAST
            })
            .map(|b| ((b.a - a).dot(dir), (b.b - a).dot(dir)))
            .map(|(s, t)| (s.min(t), s.max(t)))
            .collect();
        runs.sort_by(|s, t| s.0.total_cmp(&t.0));
        let mut whole: Vec<(f64, f64)> = vec![];
        for r in runs {
            match whole.last_mut() {
                Some(w) if r.0 < w.1 + 0.3 => w.1 = w.1.max(r.1),
                _ => whole.push(r),
            }
        }
        whole.iter().flat_map(|w| [w.0 + CORNER, w.1 - CORNER]).collect()
    }
}

/// The downpipes of the edges, one per `spacing` of their length. A pipe stands in the middle of
/// its share; where an opening or a wall is in the way, at the nearest free corner of the facade,
/// then at the nearest free place of the edge, then of another edge. Away from the walls it stands
/// only on an edge without a facade, or where no wall has a free place. No free place: no pipe.
pub fn stands(edges: &[Edge], spacing: f64, site: &Site) -> Vec<Stand> {
    let plan: Vec<(V2, V2, V2)> = edges.iter().map(|e| (flat(e.a), flat(e.b), e.out)).collect();
    let mut out: Vec<Stand> = vec![];
    for (p, _) in spread(&plan, spacing) {
        let on = |e: &Edge| {
            let u = (p - flat(e.a)).dot(e.dir());
            (u > -1e-6 && u < e.len() + 1e-6 && (flat(e.a) + e.dir() * u - p).len() < 1e-6).then_some(u)
        };
        let Some((own, u0)) = edges.iter().enumerate().find_map(|(i, e)| Some((i, on(e)?))) else { continue };
        let free = |i: usize, u: f64, clear: f64| {
            site.stand(edges, i, u, clear).filter(|s| out.iter().all(|o| (o.face - s.face).len() > APART))
        };
        // the places of edge `i`, those near `p` first
        let places = |i: usize| {
            let e = &edges[i];
            let u = (p - flat(e.a)).dot(e.dir()).clamp(0.0, e.len());
            let near = |v: &mut Vec<f64>| v.sort_by(|s, t| (s - u).abs().total_cmp(&(t - u).abs()));
            let mut c = site.corners(e);
            near(&mut c);
            let mut g: Vec<f64> = (0..=(e.len() / STEP) as usize).map(|k| k as f64 * STEP).collect();
            near(&mut g);
            c.extend(g);
            c
        };
        let search = |i: usize, wall: bool| {
            let at = places(i);
            CLEAR.iter().find_map(|&c| at.iter().find_map(|&u| free(i, u, c).filter(|s| s.on_wall || !wall)))
        };
        let mut others: Vec<usize> = (0..edges.len()).filter(|&i| i != own).collect();
        let far = |i: usize| {
            let e = &edges[i];
            let u = (p - flat(e.a)).dot(e.dir()).clamp(0.0, e.len());
            (flat(e.a) + e.dir() * u - p).len()
        };
        others.sort_by(|&i, &j| far(i).total_cmp(&far(j)));
        let bare = || free(own, u0, CLEAR[0]).or_else(|| search(own, false));
        let elsewhere = || others.iter().find_map(|&i| search(i, true));
        let s = free(own, u0, CLEAR[0]).filter(|s| s.on_wall).or_else(|| search(own, true));
        let s = s.or_else(|| if site.corners(&edges[own]).len() < usize::MAX { bare().or_else(elsewhere) } else { elsewhere().or_else(bare) });
        out.extend(s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::v3;

    fn eave(l: f64) -> Edge {
        Edge { a: v3(0.0, -0.5, 3.0), b: v3(l, -0.5, 3.0), out: v2(0.0, -1.0), inset: 0.5 }
    }

    fn wall(a: V2, b: V2) -> Body {
        Body { a, b, right: -0.2, left: 0.2, z0: 0.0, z1: f64::INFINITY }
    }

    fn one(bodies: &[Body], holes: &[Hole], low: &dyn Fn(V2, f64) -> f64) -> Vec<Stand> {
        stands(&[eave(10.0)], 20.0, &Site { bodies, holes, low })
    }

    #[test]
    fn a_pipe_keeps_clear_of_a_wall_that_runs_out() {
        let front = wall(v2(0.0, 0.0), v2(10.0, 0.0));
        let s = one(&[front], &[], &|_, _| 0.0);
        assert!((s[0].p.x - 5.0).abs() < 1e-9 && (s[0].face.y + 0.2).abs() < 1e-9 && s[0].on_wall);
        let s = one(&[front, wall(v2(5.0, 0.0), v2(5.0, -4.0))], &[], &|_, _| 0.0);
        assert_eq!(s.len(), 1);
        assert!((s[0].p.x - 5.0).abs() > 0.2 + PIPE_R, "beside the wall: {:?}", s[0]);
    }

    #[test]
    fn a_pipe_ends_on_the_roof_below_it_and_minds_no_door_under_that() {
        let front = wall(v2(0.0, 0.0), v2(10.0, 0.0));
        let door = Hole { a: v2(4.0, 0.0), b: v2(6.0, 0.0), z0: 0.0, z1: 2.1 };
        let s = one(&[front], &[door], &|_, _| 2.2);
        assert!((s[0].p.x - 5.0).abs() < 1e-9 && s[0].foot == 2.2);
        assert!(one(&[front], &[door], &|_, _| 2.8).is_empty(), "no room for a pipe");
    }

    #[test]
    fn no_free_place_no_pipe() {
        let front = wall(v2(0.0, 0.0), v2(10.0, 0.0));
        let all = Hole { a: v2(-1.0, 0.0), b: v2(11.0, 0.0), z0: 0.0, z1: 2.1 };
        assert!(one(&[front], &[all], &|_, _| 0.0).is_empty());
    }

    #[test]
    fn a_pipe_that_swings_back_to_the_wall_has_the_room_for_it() {
        let front = Body { a: v2(0.0, 0.3), b: v2(10.0, 0.3), ..wall(v2(0.0, 0.0), v2(0.0, 0.0)) };
        let e = Edge { inset: 0.8, ..eave(10.0) };
        // 0.6 m from the edge to the face
        let room = |foot: f64| stands(&[e], 20.0, &Site { bodies: &[front], holes: &[], low: &|_, _| foot }).len();
        assert_eq!((room(2.2), room(1.9)), (0, 1));
    }

    #[test]
    fn a_shut_facade_sends_its_pipe_to_the_next_wall() {
        let glass = Hole { a: v2(-1.0, 0.0), b: v2(10.5, 0.0), z0: 0.0, z1: 2.9 };
        let back = Edge { a: v3(0.0, 8.5, 3.0), b: v3(8.0, 8.5, 3.0), out: v2(0.0, 1.0), inset: 0.5 };
        let bodies = [wall(v2(0.0, 0.0), v2(10.0, 0.0)), wall(v2(0.0, 8.0), v2(10.0, 8.0))];
        // the edge runs 2 m past its shut facade: no wall there
        let s = stands(&[eave(12.0), back], 20.0, &Site { bodies: &bodies, holes: &[glass], low: &|_, _| 0.0 });
        assert!(s.len() == 1 && s[0].edge == 1 && s[0].on_wall, "{s:?}");
    }
}
