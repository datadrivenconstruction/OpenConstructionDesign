// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! From an arrangement to a drawn plan: walls on round positions, stairs, lift, flats laid out
//! inside, columns, doors whose leaves keep clear of each other, windows.

use std::collections::BTreeMap;

use super::arrange::*;
use super::geo::*;
use super::shape::*;
use super::Req;

pub const CORRIDOR: &str = "Corridor";
const WINDOW_H: f64 = 1.4;
/// Walls closer than this meet.
const JOINT: f64 = 0.002;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Room {
    pub name: String,
    pub kind: String,
    pub poly: Vec<P>,
    pub holes: Vec<Vec<P>>,
    /// Area the brief asks; none for circulation and spare area.
    pub ask: Option<f64>,
    pub side: f64,
    pub day: bool,
    pub wet: bool,
    pub host: Option<String>,
    pub link: Vec<String>,
    /// The flat this room belongs to.
    pub unit: Option<String>,
    /// Index of the hall or corridor its door opens from.
    pub hall: usize,
    pub wins: Vec<(P, P)>,
    /// Where the door must stand: (centre, width).
    pub(super) door_at: Option<(P, f64)>,
}

impl Room {
    pub fn area(&self) -> f64 {
        area(&self.poly).abs() - self.holes.iter().map(|h| area(h).abs()).sum::<f64>()
    }
}

/// A leaf that opens into `room`, hinged at the end of the opening that `u` points away from;
/// `u` runs with the room's outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Door {
    pub at: P,
    pub u: P,
    pub w: f64,
    pub room: usize,
    pub other: Option<usize>,
}

/// Two flights with a landing half way: foot of the first flight and the way it climbs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stair {
    pub foot: P,
    pub dir: P,
    /// The second flight is to the left of the first.
    pub left: bool,
    pub width: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Storey {
    /// The corridor first.
    pub rooms: Vec<Room>,
    pub doors: Vec<Door>,
    pub columns: Vec<P>,
    pub entry: Option<usize>,
    /// Flats whose rooms found no layout inside their walls.
    pub bare: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub storeys: Vec<Storey>,
    pub stairs: Vec<Stair>,
    /// Clear shaft of the lift.
    pub lift: Option<Vec<P>>,
    /// Structure lines across the wings.
    pub grid: Vec<(P, P)>,
}

/// Walls of a row moved onto structure lines and round positions where the areas allow it; one
/// position per wall between rooms.
fn snap(g: &Seg, main: &[Place], ask: &[f64], spare: &[bool], firm: &[bool], side: &[f64], lines: &[f64], tol: f64) -> Vec<f64> {
    let n = main.len();
    let old: Vec<f64> = main.iter().map(|x| x.b).collect();
    if n < 2 {
        return old;
    }
    let own: Vec<f64> = main.iter().zip(ask).map(|(x, a)| (g.area_between(x.a, x.b) / a - 1.0).abs()).collect();
    let mut prev: Vec<(f64, f64, Vec<f64>)> = vec![(main[0].a, 0.0, vec![])];
    for i in 0..n {
        let mut cand = vec![old[i]];
        if i + 1 < n {
            cand.push((old[i] * 10.0).round() / 10.0);
            cand.extend(lines.iter().copied().filter(|q| (q - old[i]).abs() < 1.2));
        }
        let mut next: Vec<(f64, f64, Vec<f64>)> = vec![];
        for e in cand {
            let mut best: Option<(f64, &Vec<f64>)> = None;
            for (s, c, path) in &prev {
                if e - s < side[i].min(old[i] - main[i].a) - 1e-6 {
                    continue;
                }
                let dev = (g.area_between(*s, e) / ask[i] - 1.0).abs();
                let lim = (tol * 0.85).max(own[i] + 0.005);
                let mut v = c + if spare[i] { 0.0 } else { (if firm[i] { 200.0 } else { 4.0 }) * (dev / tol).powi(2) };
                if !spare[i] && dev > lim {
                    v += 30.0 * (dev - lim) / tol + if dev > tol && own[i] <= tol { 1000.0 } else { 0.0 };
                }
                if i + 1 < n && !lines.iter().any(|q| (q - e).abs() < 1e-6) {
                    v += 0.6;
                }
                if best.is_none_or(|b| v < b.0) {
                    best = Some((v, path));
                }
            }
            if let Some((v, path)) = best {
                let mut p = path.clone();
                p.push(e);
                next.push((e, v, p));
            }
        }
        if next.is_empty() {
            return old;
        }
        prev = next;
    }
    prev.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(old, |x| x.2)
}

struct Loc {
    pi: usize,
    st: Vec<P>,
    room: Room,
}

fn room_of(r: &Req) -> Room {
    Room {
        name: r.name.clone(),
        kind: r.kind.clone(),
        ask: (r.kind != SPARE).then_some(r.area),
        side: r.side,
        day: r.day,
        wet: r.wet,
        host: r.host.clone(),
        link: r.link.clone(),
        ..Room::default()
    }
}

fn named(name: impl Into<String>, kind: &str) -> Room {
    Room { name: name.into(), kind: kind.into(), ..Room::default() }
}

/// Flats laid out once and kept: equal flats get equal plans.
type Flats = BTreeMap<String, Option<Storey>>;

/// Corner points of bent walls: every outline takes the facets and the corners of its neighbours.
fn imprint(q: &[P], pts: &[P], tight: &[(f64, f64, f64)], lo: f64, step: f64, n: usize) -> Vec<P> {
    let mut out = vec![];
    for i in 0..q.len() {
        let (a, b) = (q[i], q[(i + 1) % q.len()]);
        out.push(a);
        if (a.1 - b.1).abs() > 1e-6 {
            continue;
        }
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
        let on: Vec<f64> = pts.iter().filter(|v| (v.1 - a.1).abs() < 1e-6).map(|v| v.0).collect();
        let mut xs: Vec<f64> = on.iter().copied().filter(|v| *v > x0 + 1e-4 && *v < x1 - 1e-4).collect();
        for j in 0..=n {
            let v = lo + step * j as f64;
            let free = on.iter().all(|w| (v - w).abs() > 0.35) && !tight.iter().any(|t| (t.2 - a.1).abs() < 1e-6 && t.0 - 1e-6 < v && v < t.1 + 1e-6);
            if v > x0 + 0.02 && v < x1 - 0.02 && free {
                xs.push(v);
            }
        }
        xs.sort_by(f64::total_cmp);
        xs.dedup_by(|a, b| *a - *b < 1e-4);
        if a.0 > b.0 {
            xs.reverse();
        }
        out.extend(xs.into_iter().map(|v| (v, a.1)));
    }
    out
}

/// The strip outline between `a` and `b`, `t0`..`t1` away from the corridor line `e0`.
fn cell(poly: &[P], side: i8, e0: f64, a: f64, b: f64, t0: f64, t1: f64) -> Vec<P> {
    let s = f64::from(side);
    clip(&clip(&band(poly, a, b), (0.0, -s), -(s * e0 + t0)), (0.0, s), s * e0 + t1)
}
const FAR: f64 = 1e3;

fn row_rooms(cfg: &Cfg, k: usize, gi: usize, spare_no: &mut usize, out: &mut Vec<Loc>) {
    let (sh, sol, rooms) = (&cfg.sh, &cfg.sol[k], &cfg.rooms[k]);
    let (g, pl, its) = (&sol.segs[gi], &sol.res[gi].1, &sol.items[gi]);
    let e0 = sh.p[g.piece].tc + f64::from(g.side) * sh.c / 2.0;
    if its.is_empty() {
        *spare_no += 1;
        let room = named(format!("Spare space {spare_no}"), SPARE);
        out.push(Loc { pi: g.piece, st: band(&g.poly, g.s0, g.s1), room });
        return;
    }
    let lift = LIFT.0 * LIFT.1;
    let main: Vec<Place> = pl.iter().filter(|x| !x.nest).copied().collect();
    let ask: Vec<f64> = its
        .iter()
        .enumerate()
        .map(|(j, it)| rooms[it.r].area + it.n.iter().map(|i| rooms[*i].area).sum::<f64>() + if g.notch && j == 0 { lift } else { 0.0 })
        .collect();
    let spare: Vec<bool> = its.iter().map(|it| rooms[it.r].kind == SPARE).collect();
    let side: Vec<f64> = its.iter().map(|it| rooms[it.r].side).collect();
    let firm: Vec<bool> = its.iter().map(|it| std::iter::once(&it.r).chain(&it.n).any(|i| rooms[*i].firm)).collect();
    let ends = snap(g, &main, &ask, &spare, &firm, &side, &sh.lines[g.piece], cfg.tol);
    let mut a = g.s0;
    for (j, it) in its.iter().enumerate() {
        let b = ends[j];
        let got = g.area_between(a, b);
        let d = got / (b - a);
        let lf = g.notch && j == 0;
        let f = if spare[j] { 1.0 } else { (got / ask[j]).clamp(0.7, 1.4) };
        let small: Vec<(f64, f64)> = it.n.iter().map(|i| (rooms[*i].area * f, rooms[*i].side)).collect();
        let ca = a.max(g.e0);
        let (sp, _) = bay(b.min(g.e1) - ca, d, &small, lf);
        let mut notch: Vec<(f64, f64, f64, Option<usize>)> = vec![];
        if lf {
            notch.push((ca, ca + LIFT.0, LIFT.1, None));
        }
        notch.extend(it.n.iter().zip(&sp).map(|(i, (o, w, dd))| (ca + o, ca + o + w, *dd, Some(*i))));
        notch.sort_by(|x, y| x.0.total_cmp(&y.0));
        let part = |x0: f64, x1: f64, t0: f64, t1: f64| cell(&g.poly, g.side, e0, x0, x1, t0, t1);
        let (mut parts, mut s) = (vec![], a);
        for (x0, x1, dd, i) in notch {
            if x0 - s > 1e-6 {
                parts.push(part(s, x0, 0.0, FAR));
            }
            parts.push(part(x0, x1, dd, FAR));
            s = x1;
            let room = i.map_or_else(|| named("Lift", "lift"), |i| room_of(&rooms[i]));
            out.push(Loc { pi: g.piece, st: part(x0, x1, 0.0, dd), room });
        }
        if b - s > 1e-6 {
            parts.push(part(s, b, 0.0, FAR));
        }
        let st = if parts.len() > 1 { weld(&parts, false).into_iter().next().unwrap_or_default() } else { parts.swap_remove(0) };
        out.push(Loc { pi: g.piece, st, room: room_of(&rooms[it.r]) });
        a = b;
    }
}

/// A stair and, with a bay of its own, the lift and the lobby in front of it.
fn core_rooms(cfg: &Cfg, n: usize, x: &Core, out: &mut Vec<Loc>, cor: &mut Vec<(usize, Vec<P>)>) -> Stair {
    let sh = &cfg.sh;
    let (poly, p) = (&sh.strips[x.strip].poly, &sh.p[x.piece]);
    let s = f64::from(x.side);
    let e0 = p.tc + s * sh.c / 2.0;
    let (mut a, mut b) = (x.a, x.b);
    if x.bay > 0.0 {
        // at the far side from the wing's end the stair stands at
        let bay = if x.low() { (b - x.bay, b) } else { (a, a + x.bay) };
        if x.low() {
            b = bay.0;
        } else {
            a = bay.1;
        }
        let (lo, hi) = span(poly, (bay.0 + bay.1) / 2.0);
        let d = (if x.side > 0 { hi } else { lo } - e0).abs();
        out.push(Loc { pi: x.piece, st: cell(poly, x.side, e0, bay.0, bay.1, d - LIFT.1, FAR), room: named("Lift", "lift") });
        cor.push((x.piece, cell(poly, x.side, e0, bay.0, bay.1, 0.0, d - LIFT.1)));
    }
    let w = cfg.flight;
    let land = w.max(1.0);
    let name = if cfg.core.len() > 1 { format!("Stair {}", n + 1) } else { "Stair".into() };
    let mut room = named(name, "stair");
    let m = (a + b) / 2.0;
    let at = |s1: f64, t: f64| p.f.xy((s1, t));
    let stair = if x.turn {
        let dir = unit(sub(at(m + 0.5, e0), at(m - 0.5, e0)));
        room.door_at = Some((at(a + 0.1 + land / 2.0, e0), (land - 0.1).min(1.0)));
        // the first flight on the far side, the second comes back beside the corridor
        let foot = add(at(a, e0 + s * (0.1 + w * 1.5 + 0.1)), dir, 0.1 + land);
        Stair { foot, dir, left: x.side < 0, width: w }
    } else {
        let dir = unit(sub(at(m, e0 + s), at(m, e0)));
        let along = if x.side > 0 { (dir.1, -dir.0) } else { (-dir.1, dir.0) };
        let foot = add(add(at(m, e0), dir, 0.1 + land), along, -(w + 0.1) / 2.0);
        Stair { foot, dir, left: x.side < 0, width: w }
    };
    out.push(Loc { pi: x.piece, st: band(poly, a, b), room });
    stair
}

/// Structure columns on walls at every line, clear of each other and of the way to stairs and lift.
fn columns(sh: &Shape, rooms: &[Room]) -> Vec<P> {
    let on_wall = |r: &Room, x: P| on_ring(x, &r.poly, 0.03);
    let mut out: Vec<P> = vec![];
    for (p, lines) in sh.p.iter().zip(&sh.lines) {
        for s in lines {
            let s = s.clamp(p.lo + 1e-3, p.hi - 1e-3);
            let (lo, hi) = span(&p.poly, s);
            for (t, outer) in [(lo, true), (p.tc - sh.c / 2.0, false), (p.tc + sh.c / 2.0, false), (hi, true)] {
                let x = p.f.xy((s, t));
                if t < lo - 1e-6 || t > hi + 1e-6 || out.iter().any(|y| dist(x, *y) < 1.0) {
                    continue;
                }
                let way = !outer && rooms.iter().any(|r| (r.kind == "stair" || r.kind == "lift") && on_wall(r, x));
                if !way && rooms.iter().skip(1).any(|r| on_wall(r, x)) {
                    out.push(x);
                }
            }
        }
    }
    out
}

/// Leaf: hinge, along the opening, into the room.
fn leaf(d: &Door) -> (P, P, P) {
    (add(d.at, d.u, -d.w / 2.0), d.u, (-d.u.1, d.u.0))
}

/// Are the leaves or the openings in each other's way.
pub fn hits(a: &Door, b: &Door) -> bool {
    let d = dist(a.at, b.at);
    if d > a.w + b.w + 0.5 {
        return false;
    }
    if cross(a.u, sub(b.at, a.at)).abs() < 0.05 && cross(a.u, b.u).abs() < 0.05 && d < (a.w + b.w) / 2.0 + 0.02 {
        return true;
    }
    let sweeps = |a: &Door, b: &Door| {
        let ((h, u, n), (g, v, m)) = (leaf(a), leaf(b));
        (1..7).any(|i| {
            (0..7).any(|j| {
                let (r, t) = (a.w * f64::from(i) / 6.5, f64::from(j) * std::f64::consts::PI / 12.0);
                let q = sub(add(add(h, u, r * super::fm::cos(t)), n, r * super::fm::sin(t)), g);
                let (x, y) = (dot(q, v), dot(q, m));
                x > 0.03 && y > 0.03 && super::fm::hypot(x, y) < b.w - 0.03
            })
        })
    };
    sweeps(a, b) || sweeps(b, a)
}

struct Doors<'a> {
    st: &'a mut Storey,
    pose: Pose,
    front: Option<usize>,
}

impl Doors<'_> {
    /// A leaf of room `r` on one of `edges`, near an end, clear of columns and other leaves.
    fn place(&mut self, r: usize, other: Option<usize>, edges: &[(P, P, usize)], width: f64) -> bool {
        let mut best: Option<(f64, Door)> = None;
        for &(a, b, e) in edges {
            let l = dist(a, b);
            let u = unit(sub(b, a));
            let w = ((width.min(l - 0.3)) * 20.0 + 1e-6).floor() / 20.0;
            if w < 0.75 {
                continue;
            }
            let n = ((l - w - 0.4) / 0.1 + 1e-6).floor().max(-1.0) as i64;
            let offs = (0..=n).map(|q| 0.2 + w / 2.0 + 0.1 * q as f64).chain([l / 2.0]);
            for off in offs {
                if off - w / 2.0 < 0.14 || off + w / 2.0 > l - 0.14 {
                    continue;
                }
                let at = add(a, u, off);
                let d = Door { at, u, w, room: r, other };
                let joint = |q: &P| cross(u, sub(*q, at)).abs() < JOINT && dot(u, sub(*q, at)).abs() < w / 2.0 + 0.05;
                if other.is_none() && self.st.rooms.iter().any(|r| r.poly.iter().any(joint)) {
                    continue;
                }
                let mut v = 0.25 * (off - w / 2.0).min(l - off - w / 2.0) - 0.15 * l.min(6.0);
                if self.st.columns.iter().any(|q| cross(u, sub(*q, a)).abs() < 0.3 && dot(u, sub(*q, at)).abs() < w / 2.0 + 0.2) {
                    v += 20.0;
                }
                if self.st.doors.iter().any(|x| hits(x, &d)) {
                    v += 40.0;
                }
                if other.is_none() && self.front.is_some_and(|f| f != e) {
                    v += 5.0;
                }
                let first = |b: &(f64, Door)| v < b.0 - 1e-6 || (v < b.0 + 1e-6 && self.pose.key(at) < self.pose.key(b.1.at));
                if best.as_ref().is_none_or(first) {
                    best = Some((v, d));
                }
            }
        }
        let Some((_, d)) = best else { return false };
        self.st.doors.push(d);
        true
    }

    fn between(&mut self, r: usize, o: usize, width: f64) -> bool {
        let edges: Vec<(P, P, usize)> = shared(&self.st.rooms[r].poly, &self.st.rooms[o].poly).into_iter().map(|e| (e.0, e.1, 0)).collect();
        self.place(r, Some(o), &edges, width)
    }
}

fn openings(sh: &Shape, st: &mut Storey, k: usize, front: Option<usize>) {
    let count = st.rooms.len();
    let names: Vec<String> = st.rooms.iter().map(|r| r.name.clone()).collect();
    let idx = |n: &String| names.iter().position(|x| x == n);
    let mut d = Doors { st, pose: sh.out.pose, front };
    for i in 1..count {
        let r = d.st.rooms[i].clone();
        if r.kind == SPARE && r.area() < 1.5 {
            continue;
        }
        if let Some((at, w)) = r.door_at {
            let n = r.poly.len();
            let e = (0..n).filter(|j| dist(r.poly[*j], r.poly[(*j + 1) % n]) > 1.1).find(|j| on_seg(at, r.poly[*j], r.poly[(*j + 1) % n], SAME + 0.03));
            if let Some(j) = e {
                // on the facet itself: the place asked for lies on the bend
                let (a, b) = (r.poly[j], r.poly[(j + 1) % n]);
                let (u, l) = (unit(sub(b, a)), dist(a, b));
                let w = w.min(l - 0.3);
                let x = dot(sub(at, a), u).clamp(w / 2.0 + 0.14, l - w / 2.0 - 0.14);
                d.st.doors.push(Door { at: add(a, u, x), u, w, room: i, other: Some(0) });
                continue;
            }
        }
        if let Some(h) = r.host.as_ref().and_then(idx) {
            if d.between(i, h, 0.8) {
                continue;
            }
        }
        let width = match r.kind.as_str() {
            "stair" | "lift" | "ward" => 1.0,
            FLAT => DOOR,
            "wc" | "bath" | "storage" => 0.8,
            _ if r.ask.is_some_and(|a| a > 90.0) => 1.8,
            _ => DOOR,
        };
        d.between(i, r.hall, width);
    }
    for i in 1..count {
        for o in d.st.rooms[i].link.clone().iter().filter_map(idx) {
            d.between(i, o, DOOR);
        }
    }
    if k == 0 {
        let outer = |st: &Storey, i: usize| sh.lit_edges(&st.rooms[i].poly, 0);
        let by_size = |st: &Storey, kinds: &[&str]| {
            let mut v: Vec<usize> = (1..count).filter(|i| kinds.contains(&st.rooms[*i].kind.as_str())).collect();
            v.sort_by_cached_key(|i| (-(st.rooms[*i].area() * 10.0).round() as i64, sh.out.pose.key(middle(&st.rooms[*i].poly))));
            v
        };
        for i in by_size(d.st, &["lobby"]) {
            let e = outer(d.st, i);
            if d.place(i, None, &e, 1.8) {
                d.st.entry = Some(d.st.doors.len() - 1);
                break;
            }
        }
        // the wide entrance: on the front, else at one place of the own frame, never where the outline begins
        let mut ends = outer(d.st, 0);
        ends.sort_by_cached_key(|e| (front.is_none_or(|f| f != e.2), sh.out.pose.key(mid(e.0, e.1))));
        for (a, b, _) in ends {
            let l = dist(a, b);
            if l <= 1.2 {
                continue;
            }
            let w = if d.st.entry.is_none() && sh.c > 1.6 { 1.8 } else { 1.0f64 };
            let w = ((w.min(l - 0.3)) * 20.0 + 1e-6).floor() / 20.0;
            d.st.doors.push(Door { at: mid(a, b), u: unit(sub(b, a)), w, room: 0, other: None });
            d.st.entry = d.st.entry.or(Some(d.st.doors.len() - 1));
        }
        if d.st.entry.is_none() {
            for i in by_size(d.st, &["living", "hall", "dining", "retail", "office"]) {
                let e = outer(d.st, i);
                if d.place(i, None, &e, 1.0) {
                    d.st.entry = Some(d.st.doors.len() - 1);
                    break;
                }
            }
        }
    }
    for i in 0..count {
        let w = windows(sh, d.st, k, i);
        d.st.rooms[i].wins = w;
    }
}

/// Stretches of the facade `a b` free for a window: no wall ends there, no column, no outer door.
fn free_of(st: &Storey, a: P, b: P) -> Vec<(f64, f64)> {
    let (l, u) = (dist(a, b), unit(sub(b, a)));
    let mut shut: Vec<(f64, f64)> = vec![];
    // a window stands in one stretch of wall: the wall of another room or wing may end on this one
    for q in st.rooms.iter().flat_map(|r| r.poly.iter().chain(r.holes.iter().flatten())) {
        let x = dot(u, sub(*q, a));
        if cross(u, sub(*q, a)).abs() < JOINT && x > JOINT && x < l - JOINT {
            shut.push((x, x));
        }
    }
    for q in &st.columns {
        let x = dot(u, sub(*q, a));
        if cross(u, sub(*q, a)).abs() < 0.3 && x > 0.3 && x < l - 0.3 {
            shut.push((x, x));
        }
    }
    for d in st.doors.iter().filter(|d| d.other.is_none()) {
        let x = dot(u, sub(d.at, a));
        if cross(u, sub(d.at, a)).abs() < 0.05 && x > 0.0 && x < l {
            shut.push((x - d.w / 2.0, x + d.w / 2.0));
        }
    }
    shut.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut free, mut s) = (vec![], 0.0f64);
    for (x, y) in shut.into_iter().chain([(l, l)]) {
        if x - s > 1.095 {
            free.push((s, x));
        }
        s = s.max(y);
    }
    free
}

/// An eighth of the floor as glass on the longest facade, then the next; facades of one length share
/// it evenly, so no side is preferred.
fn windows(sh: &Shape, st: &Storey, k: usize, i: usize) -> Vec<(P, P)> {
    let r = &st.rooms[i];
    if matches!(r.kind.as_str(), "lift" | "stair") {
        return vec![];
    }
    let mut ed: Vec<(P, P)> = sh.lit_edges(&r.poly, k).into_iter().map(|e| (e.0, e.1)).filter(|e| dist(e.0, e.1) > 0.9).collect();
    ed.sort_by(|a, b| dist(b.0, b.1).total_cmp(&dist(a.0, a.1)));
    let mut left = if r.day { r.area() / 8.0 } else { (r.area() / 12.0).min(2.0) } / WINDOW_H;
    let (mut out, mut at) = (vec![], 0);
    while at < ed.len() {
        let long = dist(ed[at].0, ed[at].1);
        let n = ed[at..].iter().take_while(|e| long - dist(e.0, e.1) < 0.055).count();
        // (start of the facade, its direction, middle of the stretch, the widest window there)
        let free: Vec<(P, P, f64, f64)> = ed[at..at + n]
            .iter()
            .flat_map(|(a, b)| free_of(st, *a, *b).into_iter().map(move |(x, y)| (*a, unit(sub(*b, *a)), (x + y) / 2.0, y - x - 0.5)))
            .collect();
        at += n;
        let room: f64 = free.iter().map(|f| f.3).sum();
        for (a, u, m, most) in &free {
            let w = ((left * most / room).max(0.6).min(*most).min(4.0) * 20.0).round() / 20.0;
            out.push((add(*a, *u, m - w / 2.0), add(*a, *u, m + w / 2.0)));
        }
        // what these facades can hold settles it, not the rounding of their windows
        left -= free.iter().map(|f| f.3.min(4.0)).sum::<f64>();
        if left < 0.1 {
            break;
        }
    }
    out
}

/// A flat with rooms of its own is laid out inside its walls.
fn split_flats(cfg: &Cfg, st: &mut Storey, k: usize, flats: &mut Flats) {
    let mut gone = vec![];
    for i in 1..st.rooms.len() {
        let flat = st.rooms[i].clone();
        let Some(q) = cfg.rooms[k].iter().find(|r| r.name == flat.name && !r.rooms.is_empty()) else { continue };
        let ring = straighten(&flat.poly);
        let n = ring.len();
        let lit = cfg.sh.lit_edges(&ring, k);
        let blind: Vec<usize> = (0..n).filter(|j| !lit.iter().any(|e| on_seg(mid(ring[*j], ring[(*j + 1) % n]), e.0, e.1, 1e-3))).collect();
        let door = shared(&ring, &st.rooms[0].poly).into_iter().max_by(|a, b| dist(a.0, a.1).total_cmp(&dist(b.0, b.1)));
        let Some(door) = door else { continue };
        let key = format!("{} {:?} {blind:?}", flat.name, ring.iter().map(|p| ((p.0 * 1e3).round(), (p.1 * 1e3).round())).collect::<Vec<_>>());
        let inside = flats.entry(key).or_insert_with(|| flat_inside(&ring, blind, door, &q.rooms, cfg.tol));
        let Some(inside) = inside else {
            st.bare.push(flat.name.clone());
            continue;
        };
        gone.push(i);
        let base = st.rooms.len();
        let full = |n: &String| format!("{} {n}", flat.name);
        for (j, r) in inside.rooms.iter().enumerate() {
            let mut r = r.clone();
            r.unit = Some(flat.name.clone());
            r.host = r.host.as_ref().map(full);
            r.link = r.link.iter().map(full).collect();
            if j == 0 {
                (r.name, r.kind) = (full(&"Hall".to_string()), "hall".into());
            } else {
                r.name = full(&r.name);
                r.hall = base;
            }
            st.rooms.push(r);
        }
    }
    for i in gone.into_iter().rev() {
        st.rooms.remove(i);
        for r in &mut st.rooms {
            if r.hall > i {
                r.hall -= 1;
            }
        }
    }
}

fn flat_inside(ring: &[P], blind: Vec<usize>, door: (P, P), rooms: &[Req], tol: f64) -> Option<Storey> {
    let out = outline_of(&ring.iter().map(|p| [p.0, p.1, 0.0]).collect::<Vec<_>>());
    let storeys = [rooms.to_vec()];
    let ask = Ask {
        out: &out,
        blind: &[blind],
        storeys: &storeys,
        corridor: 1.2,
        storey_h: 3.0,
        tol,
        grid: None,
        stairs: Some(0),
        lift: Some(false),
        home: true,
        front: None,
        door: Some(door),
    };
    let e = Effort { picks: 24, first: 600, last: 3000, seeds: 2, keep: 4 };
    let found = best_of(configs(&ask, None, &|| false), &ask, true, &e, &|| false);
    found
        .iter()
        .map(|c| {
            let st = draw(c, None, false, &mut Flats::new()).storeys.swap_remove(0);
            let (lean, off) = flat_flaws(&st, tol);
            (c.cost + 4.0 * lean + 2.0 * off, st)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
}

fn flat_flaws(st: &Storey, tol: f64) -> (f64, f64) {
    let (mut lean, mut off) = (0.0, 0.0);
    for r in st.rooms.iter().skip(1) {
        if inner_width(&r.poly) < r.side * 0.9 {
            lean += 1.0;
        }
        if r.ask.is_some_and(|a| (r.area() / a - 1.0).abs() > tol) {
            off += 1.0;
        }
    }
    (lean, off)
}

/// What keeps a storey from being built: rooms that do not tile the outline of area `gross`, steps
/// too short for a wall, openings that do not lie in one piece of wall.
pub fn faults(s: &Storey, gross: Option<f64>) -> Vec<String> {
    let mut bad = vec![];
    for r in &s.rooms {
        let n = r.poly.len();
        if n < 3 || (0..n).any(|i| dist(r.poly[i], r.poly[(i + 1) % n]) < SAME - 1e-6) {
            bad.push(format!("{}: a step too short for a wall", r.name));
        }
    }
    // rooms that tile an outline cancel along every common wall and leave one ring of their size
    let all: Vec<Vec<P>> = s.rooms.iter().flat_map(|r| std::iter::once(&r.poly).chain(&r.holes)).cloned().collect();
    let rings = weld(&all, false);
    let sum: f64 = s.rooms.iter().map(Room::area).sum();
    let whole = rings.first().map_or(0.0, |r| area(r));
    if rings.len() != 1 || (whole - sum).abs() > 0.01 || gross.is_some_and(|g| (g - sum).abs() > 0.01) {
        bad.push(format!("rooms of {sum:.2} m2 leave {} rings, the outer of {whole:.2} m2, in an outline of {:.2} m2", rings.len(), gross.unwrap_or(whole)));
    }
    let doors = s.doors.iter().map(|d| (d.room, add(d.at, d.u, -d.w / 2.0), add(d.at, d.u, d.w / 2.0)));
    let wins = s.rooms.iter().enumerate().flat_map(|(i, r)| r.wins.iter().map(move |w| (i, w.0, w.1)));
    for (i, a, b) in doors.chain(wins) {
        let (r, u, l) = (&s.rooms[i], unit(sub(b, a)), dist(a, b));
        let n = r.poly.len();
        let held = (0..n).any(|j| on_seg(a, r.poly[j], r.poly[(j + 1) % n], 1e-4) && on_seg(b, r.poly[j], r.poly[(j + 1) % n], 1e-4));
        let split = all.iter().flatten().any(|q| {
            let (x, y) = (dot(u, sub(*q, a)), cross(u, sub(*q, a)));
            y.abs() < 1e-3 && x > 1e-6 && x < l - 1e-6
        });
        if !held || split {
            bad.push(format!("an opening of {} at {:.2}, {:.2} is not in one piece of wall", r.name, mid(a, b).0, mid(a, b).1));
        }
    }
    bad
}

/// The plans of every storey. `front`: the brief edge the entrance is wanted on; `frame`: with columns.
pub fn finish(cfg: &Cfg, front: Option<usize>, frame: bool) -> Drawn {
    draw(cfg, front, frame, &mut Flats::new())
}

fn draw(cfg: &Cfg, front: Option<usize>, frame: bool, flats: &mut Flats) -> Drawn {
    let sh = &cfg.sh;
    let mut out = Drawn::default();
    let cuts = cuts(sh);
    // a bent bar is drawn with facets of its own
    let ring: &[P] = if sh.out.arc.is_some() { &[] } else { &sh.out.ring };
    let fixed: Vec<P> = ring.iter().copied().chain(cuts.iter().flat_map(|c| c.0.iter().map(|x| x.1))).collect();
    let real = sh.placed();
    let real_ring: &[P] = if sh.out.arc.is_some() { &[] } else { &real.out.ring };
    let real_fixed: Vec<P> = fixed.iter().map(|q| sh.out.put(*q)).collect();
    for (p, lines) in sh.p.iter().zip(&sh.lines).filter(|_| frame) {
        for s in lines {
            let (lo, hi) = span(&p.poly, s.clamp(p.lo + 1e-3, p.hi - 1e-3));
            if hi - lo > 1.0 {
                out.grid.push((sh.out.put(p.f.xy((*s, lo))), sh.out.put(p.f.xy((*s, hi)))));
            }
        }
    }
    for k in 0..cfg.sol.len() {
        let mut locs: Vec<Loc> = vec![];
        let mut cor: Vec<(usize, Vec<P>)> = vec![];
        let mut spare_no = 0;
        for gi in 0..cfg.sol[k].segs.len() {
            row_rooms(cfg, k, gi, &mut spare_no, &mut locs);
        }
        let mut trim: Vec<[f64; 2]> = sh.p.iter().map(|p| [p.lo, p.hi]).collect();
        for x in &cfg.across[k] {
            let p = &sh.p[x.piece];
            let st = if x.end == 0 {
                trim[x.piece][0] = p.lo + x.w;
                clip(&p.poly, (1.0, 0.0), p.lo + x.w)
            } else {
                trim[x.piece][1] = p.hi - x.w;
                clip(&p.poly, (-1.0, 0.0), x.w - p.hi)
            };
            locs.push(Loc { pi: x.piece, st, room: room_of(&cfg.rooms[k][x.r]) });
        }
        let stairs: Vec<Stair> = cfg.core.iter().enumerate().map(|(n, x)| core_rooms(cfg, n, x, &mut locs, &mut cor)).collect();
        for (pi, p) in sh.p.iter().enumerate() {
            let q = clip(&clip(&p.poly, (0.0, 1.0), p.tc + sh.c / 2.0), (0.0, -1.0), sh.c / 2.0 - p.tc);
            cor.push((pi, band(&q, trim[pi][0], trim[pi][1])));
            for (side, a, b) in &p.stubs {
                cor.push((pi, cell(&p.poly, *side, p.tc + f64::from(*side) * sh.c / 2.0, *a, *b, 0.0, FAR)));
            }
        }
        cor.retain(|c| c.1.len() >= 3);
        let mut hall = named(CORRIDOR, "corridor");
        let mut st = Storey::default();
        if sh.p[0].f.k() > 0.0 {
            let p = &sh.p[0];
            let n = ((p.hi - p.lo) / 1.5).ceil();
            let step = (p.hi - p.lo) / n;
            let pts: Vec<P> = locs.iter().map(|l| &l.st).chain(cor.iter().map(|c| &c.1)).flatten().copied().collect();
            // short walls stay straight so that a door fits
            let tight: Vec<(f64, f64, f64)> = locs
                .iter()
                .flat_map(|l| (0..l.st.len()).map(move |i| (l.st[i], l.st[(i + 1) % l.st.len()])))
                .filter(|(a, b)| (a.1 - b.1).abs() < 1e-6 && (a.0 - b.0).abs() < 2.6)
                .map(|(a, b)| (a.0.min(b.0), a.0.max(b.0), a.1))
                .collect();
            for q in locs.iter_mut().map(|l| &mut l.st).chain(cor.iter_mut().map(|c| &mut c.1)) {
                *q = imprint(q, &pts, &tight, p.lo, step, n as usize);
            }
        }
        let plane = |pi: usize, q: &[P]| -> Vec<P> { sh.p[pi].f.all(q).into_iter().map(|q| cuts.iter().fold(q, |q, c| c.moved(q))).collect() };
        let halls = cor.len();
        let mut polys: Vec<Vec<P>> = cor.iter().map(|(pi, q)| plane(*pi, q)).chain(locs.iter().map(|l| plane(l.pi, &l.st))).collect();
        let core: Vec<usize> = (0..locs.len()).filter(|i| is_core(&locs[*i].room)).map(|i| i + halls).collect();
        settle(&mut polys, &fixed, ring, &core, false);
        let rest = polys.split_off(halls);
        polys.retain(|p| p.len() >= 3);
        let mut rings = weld(&polys, false).into_iter();
        hall.poly = rings.next().unwrap_or_default();
        hall.holes = rings.collect();
        st.rooms.push(hall);
        for (l, mut poly) in locs.into_iter().zip(rest) {
            if area(&poly) < 0.0 {
                poly.reverse();
            }
            st.rooms.push(Room { poly, ..l.room });
        }
        tidy(&mut st, &fixed, ring);
        if !cfg.unit {
            if frame {
                st.columns = columns(sh, &st.rooms);
            }
            split_flats(cfg, &mut st, k, flats);
            put(&mut st, &sh.out);
            tidy(&mut st, &real_fixed, real_ring);
            openings(&real, &mut st, k, front);
        }
        if k == 0 {
            out.lift = st.rooms.iter().find(|r| r.kind == "lift").map(|r| inset(&r.poly, 0.1));
            let at = &sh.out.pose;
            let turn = |s: Stair| Stair { foot: sh.out.put(s.foot), dir: at.dir(s.dir), left: s.left != at.mirrored(), ..s };
            out.stairs = stairs.into_iter().map(turn).collect();
        }
        out.storeys.push(st);
    }
    out
}

/// The storey where the building stands.
fn put(st: &mut Storey, out: &Outline) {
    let turn = |p: &mut Vec<P>| {
        p.iter_mut().for_each(|q| *q = out.put(*q));
        if out.pose.mirrored() {
            p.reverse();
        }
    };
    for r in &mut st.rooms {
        turn(&mut r.poly);
        r.holes.iter_mut().for_each(turn);
        r.door_at = r.door_at.map(|d| (out.put(d.0), d.1));
    }
    st.columns.iter_mut().for_each(|q| *q = out.put(*q));
}

fn is_core(r: &Room) -> bool {
    r.kind == "stair" || r.kind == "lift"
}

/// All outlines of a storey on shared corners: the last word on where walls stand.
fn tidy(st: &mut Storey, fixed: &[P], ring: &[P]) {
    let mut polys: Vec<Vec<P>> = st.rooms.iter_mut().flat_map(|r| std::iter::once(&mut r.poly).chain(&mut r.holes).map(std::mem::take)).collect();
    let mut at = 0;
    let mut core = vec![];
    for r in &st.rooms {
        if is_core(r) {
            core.push(at);
        }
        at += 1 + r.holes.len();
    }
    settle(&mut polys, fixed, ring, &core, true);
    let mut polys = polys.into_iter();
    for r in &mut st.rooms {
        r.poly = polys.next().unwrap_or_default();
        for h in &mut r.holes {
            *h = polys.next().unwrap_or_default();
        }
        r.holes.retain(|h| h.len() >= 3);
    }
}

/// The cut between two wings as (place along it, where that point goes). Wings of unequal width
/// bring the walls of their corridors to the cut at slightly different places; both go to the point
/// where the walls meet, and the cut follows.
struct Cut(Vec<(f64, P)>, P, P);

impl Cut {
    fn moved(&self, q: P) -> P {
        let (c, w) = (self.1, self.2);
        let t = dot(sub(q, c), w);
        if cross(w, sub(q, c)).abs() > 0.005 {
            return q;
        }
        let hit = self.0.windows(2).find(|x| x[0].0 - 0.005 <= t && t <= x[1].0 + 0.005);
        hit.map_or(q, |x| {
            let f = if x[1].0 - x[0].0 < 1e-9 { 0.0 } else { ((t - x[0].0) / (x[1].0 - x[0].0)).clamp(0.0, 1.0) };
            add(x[0].1, sub(x[1].1, x[0].1), f)
        })
    }
}

fn cuts(sh: &Shape) -> Vec<Cut> {
    let mut out = vec![];
    if sh.out.arc.is_some() {
        return out;
    }
    let meet = |a: P, u: P, b: P, v: P| add(a, u, cross(sub(b, a), v) / cross(u, v));
    for (i, p) in sh.p.iter().enumerate() {
        for q in &sh.p[..i] {
            let (u, v) = (p.f.dir(), q.f.dir());
            for (c, d) in shared(&p.f.all(&p.poly), &q.f.all(&q.poly)) {
                let w = unit(sub(d, c));
                if cross(u, v).abs() < 0.01 || cross(u, w).abs() < 0.3 || cross(v, w).abs() < 0.3 {
                    continue;
                }
                let mut at = vec![(0.0, c), (dist(c, d), d)];
                for (s, t) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                    let (a, b) = (p.f.xy((0.0, p.tc + s * sh.c / 2.0)), q.f.xy((0.0, q.tc + t * sh.c / 2.0)));
                    let (x, y, j) = (meet(a, u, c, w), meet(b, v, c, w), meet(a, u, b, v));
                    let on = |x: P| (0.0..dist(c, d)).contains(&dot(sub(x, c), w));
                    if on(x) && on(y) && dist(x, y) < SAME && dist(x, j) < 1.0 {
                        at.extend([(dot(sub(x, c), w), j), (dot(sub(y, c), w), j)]);
                    }
                }
                if at.len() > 2 {
                    at.sort_by(|a, b| a.0.total_cmp(&b.0));
                    out.push(Cut(at, c, w));
                }
            }
        }
    }
    out
}

/// The outline of a convex room moved inward by `d`.
fn inset(p: &[P], d: f64) -> Vec<P> {
    let mut out = p.to_vec();
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let u = unit(sub(b, a));
        let n = (u.1, -u.0);
        out = clip(&out, n, dot(n, a) - d);
    }
    out
}

/// What a person would count on the drawn plans.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Numbers {
    pub rooms: usize,
    /// Mean and largest area deviation, as fractions.
    pub err: f64,
    pub worst: f64,
    pub off: usize,
    pub unreachable: usize,
    /// Rooms reached only through a room that is not theirs.
    pub through: usize,
    pub dark: usize,
    pub unstacked: usize,
    pub narrow: usize,
    pub clash: usize,
    pub unlinked: usize,
    /// Corridor share of the floor.
    pub corridor: f64,
    pub spare: f64,
    pub gross: f64,
    /// (storey, room, what is wrong).
    pub flaws: Vec<(usize, String, String)>,
}

impl Numbers {
    /// One figure for choosing between plans, lower is better.
    pub fn weight(&self) -> f64 {
        let n = |x: usize, w: f64| x as f64 * w;
        n(self.unreachable, 12.0) + n(self.through, 6.0) + n(self.clash, 6.0) + n(self.dark, 4.0) + n(self.unlinked, 4.0) + n(self.off, 3.0) + n(self.narrow, 2.0) + n(self.unstacked, 1.0)
    }
}

/// Numbers read from the drawn plans alone, whoever drew them.
pub fn measure(storeys: &[Storey], gross: f64, tol: f64) -> Numbers {
    let mut m = Numbers { gross: gross * storeys.len() as f64, ..Numbers::default() };
    let (mut errs, mut cor) = (vec![], 0.0);
    let mut below: Option<Vec<Vec<P>>> = None;
    for (k, st) in storeys.iter().enumerate() {
        let mut reach: Vec<bool> = st.rooms.iter().map(|r| r.kind == "corridor").collect();
        if let Some(e) = st.entry.and_then(|e| st.doors.get(e)) {
            reach[e.room] = true;
        }
        loop {
            let mut go = false;
            for d in &st.doors {
                let Some(o) = d.other else { continue };
                if reach[d.room] != reach[o] {
                    (reach[d.room], reach[o], go) = (true, true, true);
                }
            }
            if !go {
                break;
            }
        }
        let mut flaw = |r: &Room, t: String| m.flaws.push((k, r.name.clone(), t));
        for (i, r) in st.rooms.iter().enumerate() {
            if r.kind == "corridor" {
                cor += r.area();
                continue;
            }
            if r.kind == SPARE {
                m.spare += r.area();
                continue;
            }
            if !reach[i] {
                m.unreachable += 1;
                flaw(r, "no way in".into());
            }
            let way = |d: &Door| {
                let o = match d.other {
                    Some(o) if d.room == i => Some(&st.rooms[o]),
                    Some(o) if o == i => Some(&st.rooms[d.room]),
                    None if d.room == i => return k == 0,
                    _ => None,
                };
                o.is_some_and(|o| matches!(o.kind.as_str(), "corridor" | "hall" | "lobby") || r.host.as_ref() == Some(&o.name))
            };
            if reach[i] && r.ask.is_some() && !st.doors.iter().any(way) {
                m.through += 1;
                flaw(r, "reached only through another room".into());
            }
            let Some(ask) = r.ask else { continue };
            m.rooms += 1;
            let e = r.area() / ask - 1.0;
            errs.push(e.abs());
            if e.abs() > tol + 1e-6 {
                m.off += 1;
                flaw(r, format!("{:.1} m2 for {ask:.1} ({:+.0} %)", r.area(), e * 100.0));
            }
            let glass: f64 = r.wins.iter().map(|w| dist(w.0, w.1)).sum::<f64>() * WINDOW_H;
            if r.day && glass < r.area() / 12.0 {
                m.dark += 1;
                flaw(r, format!("window {glass:.1} m2 for {:.0} m2 of floor", r.area()));
            }
            let w = inner_width(&r.poly);
            if w < r.side.min(ask.sqrt() * 0.95) * 0.9 {
                m.narrow += 1;
                flaw(r, format!("only {w:.1} m wide"));
            }
            for n in &r.link {
                let to = |x: usize| &st.rooms[x].name == n;
                if st.rooms.iter().any(|x| &x.name == n) && !st.doors.iter().any(|d| d.other.is_some_and(|o| (d.room == i && to(o)) || (o == i && to(d.room)))) {
                    m.unlinked += 1;
                    flaw(r, format!("no door to {n}"));
                }
            }
        }
        let wet: Vec<&Room> = st.rooms.iter().filter(|r| r.wet).collect();
        if let Some(b) = &below {
            for r in &wet {
                let ring: Vec<_> = r.poly.iter().map(|p| ddc_geom::math::v2(p.0, p.1)).collect();
                let over = |q: &Vec<P>| {
                    let q: Vec<_> = q.iter().map(|p| ddc_geom::math::v2(p.0, p.1)).collect();
                    ddc_geom::poly::overlap_area(&ring, &ddc_geom::poly::convex_pieces(&q)).abs()
                };
                if !b.iter().any(|q| over(q) > (0.3 * r.area()).min(0.8)) {
                    m.unstacked += 1;
                    flaw(r, "no wet room below".into());
                }
            }
        }
        below = Some(wet.iter().map(|r| r.poly.clone()).collect());
        for (i, a) in st.doors.iter().enumerate() {
            let column = st.columns.iter().any(|q| dist(*q, a.at) < a.w / 2.0 + 0.1);
            if column || st.doors[..i].iter().any(|b| hits(a, b)) {
                m.clash += 1;
                flaw(&st.rooms[a.room], if column { "a column in its door".into() } else { "door leaves collide".into() });
            }
        }
    }
    m.err = errs.iter().sum::<f64>() / errs.len().max(1) as f64;
    m.worst = errs.iter().copied().fold(0.0, f64::max);
    m.corridor = cor / m.gross.max(1e-9);
    m
}
