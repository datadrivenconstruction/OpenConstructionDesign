// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A view larger than its sheet, drawn in parts. The parts meet at match lines: on an axis or a
//! wall, clear of openings, stairs and texts. Every part reaches past its match lines by the same
//! overlap; a dimension that crosses one is continued on the next part, a mark stands on the part
//! that holds its point, and axes and levels are marked on every part they cross.

use std::collections::{BTreeMap, HashMap};

use ddc_geom::V2;

use crate::views::{PlanView, Side, ViewPrim};
use crate::{AnnoShape, DimGeom};

type P = (f64, f64);
/// Box [x0, y0, x1, y1], m.
type B = [f64; 4];

/// One part of a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// Between its match lines (at a side without a neighbour, the edge of the crop).
    pub own: B,
    /// What the viewport shows: `own` and the overlap.
    pub crop: B,
    /// The neighbour's place in the list: west, south, east, north.
    pub next: [Option<usize>; 4],
}

impl Part {
    /// The part holds point `p` of the view: the parts share no point and leave none out.
    pub fn holds(&self, p: P) -> bool {
        const E: f64 = 1e-9;
        let q = [p.0, p.1];
        let c = self.crop;
        self.faces(p) && (0..2).all(|x| q[x] >= c[x] - E && q[x] <= c[x + 2] + E)
    }

    /// Point `p` of this part moved off its match lines, so a room name about it stands clear: by
    /// the overlap in height, by half as much again in width. It stays where another of the
    /// `names` stands closer to the new place than the room it needs.
    fn off_lines(&self, p: P, names: &[P]) -> P {
        let mut q = [p.0, p.1];
        for (x, k) in [(0, 1.5), (1, 1.0)] {
            let lap = |i: usize| if self.next[i].is_some() { (self.own[i] - self.crop[i]).abs() * k } else { 0.0 };
            let (lo, hi) = (self.own[x] + lap(x), self.own[x + 2] - lap(x + 2));
            if lo < hi {
                // a side without a neighbour asks nothing
                q[x] = if self.next[x].is_some() { q[x].max(lo) } else { q[x] };
                q[x] = if self.next[x + 2].is_some() { q[x].min(hi) } else { q[x] };
            }
        }
        let lap = (0..4).map(|i| (self.own[i] - self.crop[i]).abs()).fold(0.0, f64::max);
        let near = names.iter().any(|n| *n != p && (n.0 - q[0]).abs() < 2.0 * lap && (n.1 - q[1]).abs() < lap);
        if near { p } else { (q[0], q[1]) }
    }

    /// Point `p`, which may stand outside the view, is on this part's side of its match lines.
    pub fn faces(&self, p: P) -> bool {
        let q = [p.0, p.1];
        (0..2).all(|x| {
            let low = self.next[x].is_none() || q[x] >= self.own[x];
            let high = self.next[x + 2].is_none() || q[x] < self.own[x + 2];
            low && high
        })
    }
}

/// The parts that viewports with these crops show, in their order; None where they are not one
/// view cut into parts (every one meets another along a whole side).
pub fn of_crops(crops: &[B]) -> Option<Vec<Part>> {
    const E: f64 = 1e-6;
    let mut out: Vec<Part> = crops.iter().map(|&c| Part { own: c, crop: c, next: [None; 4] }).collect();
    for i in 0..crops.len() {
        for j in 0..crops.len() {
            let (a, b) = (crops[i], crops[j]);
            for x in 0..2 {
                let y = 1 - x;
                let row = (a[y] - b[y]).abs() < E && (a[y + 2] - b[y + 2]).abs() < E;
                // `b` starts inside `a` and ends beyond it
                if i == j || !row || !(b[x] > a[x] + E && b[x] < a[x + 2] + E && b[x + 2] > a[x + 2] + E) {
                    continue;
                }
                let nearer = out[i].next[x + 2].is_none_or(|k| crops[k][x] > b[x]);
                if nearer {
                    let at = (b[x] + a[x + 2]) / 2.0;
                    (out[i].own[x + 2], out[i].next[x + 2]) = (at, Some(j));
                    (out[j].own[x], out[j].next[x]) = (at, Some(i));
                }
            }
        }
    }
    (out.len() > 1 && out.iter().all(|p| p.next.iter().any(Option::is_some))).then_some(out)
}

/// Part of segment `a`-`b` in box `r`, as the parameters of its ends.
fn within(a: P, b: P, r: B) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (o, d, lo, hi) in [(a.0, b.0 - a.0, r[0], r[2]), (a.1, b.1 - a.1, r[1], r[3])] {
        if d.abs() < 1e-12 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (u, v) = ((lo - o) / d, (hi - o) / d);
        (t0, t1) = (t0.max(u.min(v)), t1.min(u.max(v)));
    }
    (t1 >= t0).then_some((t0, t1))
}

fn at(a: P, b: P, t: f64) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// The share of dimension `a`-`b` that part `p` shows; one that only touches a match line belongs
/// to the part it lies in.
fn share(a: P, b: P, p: &Part) -> Option<(f64, f64)> {
    let (t0, t1) = within(a, b, p.own)?;
    let l = (b.0 - a.0).hypot(b.1 - a.1);
    ((t1 - t0) * l > 1e-6 && p.holds(at(a, b, (t0 + t1) / 2.0))).then_some((t0, t1))
}

/// Axis `a`-`b` in the part's crop. An end cut off takes the mark the axis lost with it, so the
/// axis is named on every part.
fn axis(a: P, b: P, marks: (bool, bool), p: &Part) -> Option<(P, P, (bool, bool))> {
    let (t0, t1) = within(a, b, p.crop)?;
    if t1 - t0 < 1e-9 {
        return None;
    }
    let (cut0, cut1) = (t0 > 1e-9, t1 < 1.0 - 1e-9);
    let named = (marks.0 && !cut0) || (marks.1 && !cut1);
    Some((at(a, b, t0), at(a, b, t1), (marks.0 && (!cut0 || !named), marks.1 && (!cut1 || !named))))
}

/// The view `d` as part `p` shows it: marks, dimensions, axes and levels of that part. Lines and
/// fills stay whole; the drawing cuts them at the crop.
pub fn show(d: &PlanView, p: &Part) -> PlanView {
    let mut prims = Vec::with_capacity(d.prims.len());
    let names: Vec<P> = d
        .prims
        .iter()
        .filter_map(|q| match q {
            ViewPrim::RoomTag { pos, .. } => Some(*pos),
            ViewPrim::Tag { tag } => Some(tag.head),
            _ => None,
        })
        .collect();
    for q in &d.prims {
        let q = match q {
            // the name of a room on a plan moves off the match line where no other name stands
            ViewPrim::RoomTag { pos, cut, .. } => p.holds(*pos).then(|| {
                let mut q = q.clone();
                if let (ViewPrim::RoomTag { pos, .. }, None) = (&mut q, cut) {
                    *pos = p.off_lines(*pos, &names);
                }
                q
            }),
            ViewPrim::Tag { tag } => p.holds(tag.head).then(|| {
                let mut tag = tag.clone();
                if tag.cat == crate::TagCat::Room {
                    tag.head = p.off_lines(tag.head, &names);
                }
                ViewPrim::Tag { tag }
            }),
            ViewPrim::Measure { a, b, .. } => p.holds(at(*a, *b, 0.5)).then(|| q.clone()),
            ViewPrim::Grid { label, a, b, bubbles } => axis(*a, *b, *bubbles, p).map(|(a, b, bubbles)| ViewPrim::Grid { label: label.clone(), a, b, bubbles }),
            ViewPrim::Level { name, elevation, a, b } => {
                // the height is read at the right end of the line, so every part ends it itself
                let (a, b) = ((a.0.max(p.crop[0]), a.1), (b.0.min(p.crop[2]), b.1));
                (b.0 > a.0 && p.holds(((p.own[0] + p.own[2]) / 2.0, a.1))).then(|| ViewPrim::Level { name: name.clone(), elevation: *elevation, a, b })
            }
            ViewPrim::Dim { side, chain, a, b, value } if *chain == crate::RADIUS_CHAIN => {
                p.holds(at(*a, *b, 0.5)).then(|| ViewPrim::Dim { side: *side, chain: *chain, a: *a, b: *b, value: *value })
            }
            ViewPrim::Dim { side, chain, a, b, value } => share(*a, *b, p).map(|(t0, t1)| ViewPrim::Dim {
                side: *side,
                chain: *chain,
                a: at(*a, *b, t0),
                b: at(*a, *b, t1),
                value: value * (t1 - t0),
            }),
            ViewPrim::Annot { dim, tier, orphan, geom } => piece(geom, p).map(|geom| ViewPrim::Annot { dim: *dim, tier: *tier, orphan: *orphan, geom }),
            ViewPrim::Anno { item } => {
                let mut item = item.clone();
                let keep = match &mut item.shape {
                    AnnoShape::Line { .. } | AnnoShape::Region { .. } => true,
                    AnnoShape::Dims { pts, .. } => chain(pts, p),
                    s => middle(&s.grips()).is_none_or(|m| p.holds(m)),
                };
                keep.then_some(ViewPrim::Anno { item })
            }
            _ => Some(q.clone()),
        };
        prims.extend(q);
    }
    once(&mut prims);
    PlanView { prims, bbox: p.crop }
}

/// A chain that on this part measures the same as the one inside it goes, and those outside it
/// close up: the overall size of a view is cut to the size of a bay there.
fn once(prims: &mut Vec<ViewPrim>) {
    let mut chains: BTreeMap<(Side, u8), Vec<[i64; 4]>> = BTreeMap::new();
    let mm = |v: f64| (v * 1e4).round() as i64;
    for q in prims.iter() {
        if let ViewPrim::Dim { side, chain, a, b, .. } = q {
            if *chain < crate::INNER_CHAIN {
                chains.entry((*side, *chain)).or_default().push([mm(a.0), mm(a.1), mm(b.0), mm(b.1)]);
            }
        }
    }
    let mut to: BTreeMap<(Side, u8), Option<u8>> = BTreeMap::new();
    let mut last: Option<(Side, u8, Vec<[i64; 4]>)> = None;
    for ((side, chain), mut on) in chains {
        on.sort_unstable();
        let place = match &last {
            Some((s, _, same)) if *s == side && *same == on => None,
            Some((s, k, _)) if *s == side => Some(k + 1),
            // the innermost chain keeps its place
            _ => Some(chain),
        };
        to.insert((side, chain), place);
        if let Some(k) = place {
            last = Some((side, k, on));
        }
    }
    prims.retain_mut(|q| match q {
        ViewPrim::Dim { side, chain, .. } if *chain < crate::INNER_CHAIN => match to.get(&(*side, *chain)) {
            Some(Some(k)) => {
                *chain = *k;
                true
            }
            _ => false,
        },
        _ => true,
    });
}

fn middle(p: &[P]) -> Option<P> {
    let n = p.len() as f64;
    (!p.is_empty()).then(|| (p.iter().map(|q| q.0).sum::<f64>() / n, p.iter().map(|q| q.1).sum::<f64>() / n))
}

/// A dimension object on part `p`.
fn piece(g: &DimGeom, p: &Part) -> Option<DimGeom> {
    let DimGeom::Linear(l) = g else {
        let c = match g {
            DimGeom::Angular { center, radius, a0, a1, .. } | DimGeom::Arc { center, radius, a0, a1, .. } => {
                let m = (a0 + (a1 - a0).rem_euclid(360.0) / 2.0).to_radians();
                (center.0 + radius * m.cos(), center.1 + radius * m.sin())
            }
            DimGeom::Radial { center, radius, angle } => (center.0 + radius * angle.to_radians().cos(), center.1 + radius * angle.to_radians().sin()),
            DimGeom::Spot { at, .. } => *at,
            DimGeom::Linear(_) => return None,
        };
        return p.holds(c).then(|| g.clone());
    };
    // the ends on the dimension line itself
    let on = |q: V2| l.base + l.dir * (q - l.base).dot(l.dir);
    let (a, b) = (on(l.a), on(l.b));
    let (pa, pb) = ((a.x, a.y), (b.x, b.y));
    let (t0, t1) = share(pa, pb, p)?;
    let mut n = *l;
    if t0 > 1e-9 {
        n.a = a + (b - a) * t0;
    }
    if t1 < 1.0 - 1e-9 {
        n.b = a + (b - a) * t1;
    }
    Some(DimGeom::Linear(n))
}

/// Cuts a chain of dimension points to part `p`; false when nothing of it is there.
fn chain(pts: &mut Vec<P>, p: &Part) -> bool {
    let (Some(&a), Some(&b)) = (pts.first(), pts.last()) else {
        return false;
    };
    let Some((t0, t1)) = share(a, b, p) else {
        return false;
    };
    let l2 = (b.0 - a.0).powi(2) + (b.1 - a.1).powi(2);
    let t = |q: &P| ((q.0 - a.0) * (b.0 - a.0) + (q.1 - a.1) * (b.1 - a.1)) / l2;
    let mut out: Vec<P> = pts.iter().copied().filter(|q| (t0 - 1e-9..=t1 + 1e-9).contains(&t(q))).collect();
    if out.first().is_none_or(|q| t(q) > t0 + 1e-6) {
        out.insert(0, at(a, b, t0));
    }
    if out.last().is_none_or(|q| t(q) < t1 - 1e-6) {
        out.push(at(a, b, t1));
    }
    *pts = out;
    true
}

/// Where a view may be cut across direction `x` (0: at x = v, 1: at y = v).
#[derive(Default)]
struct Seams {
    /// Position and cost: an axis or a level is the best place, then a wall.
    good: Vec<(f64, f64)>,
    /// What a match line must not run through: from, to, cost.
    bad: Vec<(f64, f64, f64)>,
}

/// Cost of a cut at no axis or wall, through an opening or a text, and through a stair.
const NOWHERE: f64 = 0.8;
const WALL: f64 = 0.25;
const THROUGH: f64 = 4.0;
const STAIR: f64 = 1.5;
/// Where the chains of a side stand off the points they measure, mm: the first and each next one.
const CHAIN_FIRST: f64 = 10.0;
const CHAIN_STEP: f64 = 8.0;
/// How far inside the measured points a cut would still part the chain from its building, mm.
const CHAIN_NEAR: f64 = 30.0;
/// Room of an axis bubble past the end of its axis or past the last chain, mm.
const BUBBLE: f64 = 16.0;

impl Seams {
    /// `mm`: model metres per sheet millimetre.
    fn of(d: &PlanView, filled: &HashMap<i64, &'static str>, x: usize, mm: f64) -> Seams {
        let y = 1 - x;
        let mut s = Seams::default();
        let mut parts: BTreeMap<(&str, i64), B> = BTreeMap::new();
        let mut chains: Vec<(f64, f64)> = vec![];
        let mut grow = |k: (&'static str, i64), pts: &[P]| {
            let b = parts.entry(k).or_insert([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]);
            for q in pts {
                *b = [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)];
            }
        };
        for p in &d.prims {
            match p {
                ViewPrim::Grid { a, b, bubbles, .. } => {
                    let (a, b) = ([a.0, a.1], [b.0, b.1]);
                    // the bubble at an end that points across the cut
                    for (on, end, other) in [(bubbles.0, a, b), (bubbles.1, b, a)] {
                        if on && (end[x] - other[x]).abs() > (end[y] - other[y]).abs() {
                            let far = end[x] + BUBBLE * mm * (end[x] - other[x]).signum();
                            let near = end[x] - 3.0 * mm * (end[x] - other[x]).signum();
                            chains.push((near.min(far), near.max(far)));
                        }
                    }
                    if (a[x] - b[x]).abs() < 0.01 {
                        s.good.push((a[x], 0.0));
                    }
                }
                // a door or window drawn by its component: an opening like any other
                ViewPrim::Edge { table: "comp", element, a, b, .. } if filled.contains_key(element) => {
                    grow(("comp", *element), &[*a, *b])
                }
                // a chain along the cut: the line would run through its figures
                ViewPrim::Dim { side, chain, a, .. } if *chain < crate::INNER_CHAIN => {
                    let out = match (side, x) {
                        (Side::North, 1) | (Side::East, 0) => 1.0,
                        (Side::South, 1) | (Side::West, 0) => -1.0,
                        _ => continue,
                    };
                    let (from, far) = ([a.0, a.1][x], (CHAIN_FIRST + f64::from(*chain) * CHAIN_STEP + BUBBLE) * mm * out);
                    // what the chain measures stays on its side of the line
                    let near = from - CHAIN_NEAR * mm * out;
                    chains.push((near.min(from + far), near.max(from + far)));
                }
                ViewPrim::Level { a, .. } if x == 1 => s.good.push((a.1, 0.0)),
                ViewPrim::Cut { ring, .. } => s.wall(ring, x, y),
                ViewPrim::SectionCut { table, element, rings, .. } => match *table {
                    "wall" => s.wall(rings, x, y),
                    "opening" => grow(("opening", *element), rings),
                    "stair" => grow(("stair", *element), rings),
                    _ => {}
                },
                ViewPrim::Edge { table: "opening", element, a, b, .. } => grow(("opening", *element), &[*a, *b]),
                ViewPrim::Edge { table: "stair", element, a, b, .. } => grow(("stair", *element), &[*a, *b]),
                ViewPrim::DoorLeaf { opening, a, b } | ViewPrim::WindowLine { opening, a, b } => grow(("opening", *opening), &[*a, *b]),
                ViewPrim::RoomTag { pos, name, number, .. } => {
                    let half = (name.chars().count().max(number.chars().count()).max(8) as f64 * 1.0 + 1.0) * mm;
                    // name, area and floor finish one under another
                    let half = if x == 0 { half } else { 10.0 * mm };
                    let v = [pos.0, pos.1][x];
                    s.bad.push((v - half, v + half, THROUGH));
                }
                ViewPrim::Tag { tag } => {
                    let v = [tag.head.0, tag.head.1][x];
                    let half = if tag.cat == crate::TagCat::Room { 10.0 } else { 6.0 };
                    s.bad.push((v - half * mm, v + half * mm, THROUGH));
                }
                _ => {}
            }
        }
        // chains of one side count once, however many figures they hold
        chains.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut runs: Vec<(f64, f64)> = vec![];
        for c in chains {
            match runs.last_mut() {
                Some(r) if c.0 <= r.1 => r.1 = r.1.max(c.1),
                _ => runs.push(c),
            }
        }
        s.bad.extend(runs.iter().map(|r| (r.0, r.1, THROUGH)));
        s.bad.extend(parts.iter().map(|((t, _), b)| (b[x], b[x + 2], if *t == "stair" { STAIR } else { THROUGH })));
        s
    }

    /// A wall that runs along the cut: its middle is a place to cut.
    fn wall(&mut self, ring: &[P], x: usize, y: usize) {
        let ends = |k: usize| ring.iter().map(|p| [p.0, p.1][k]).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
        let ((a0, a1), (b0, b1)) = (ends(x), ends(y));
        if a1 - a0 < 0.6 && b1 - b0 > 1.0 {
            self.good.push(((a0 + a1) / 2.0, WALL));
        }
    }

    fn cost(&self, v: f64) -> f64 {
        let seat = self.good.iter().filter(|g| (g.0 - v).abs() < 1e-6).map(|g| g.1).fold(NOWHERE, f64::min);
        seat + self.bad.iter().filter(|b| v > b.0 + 1e-6 && v < b.1 - 1e-6).map(|b| b.2).fold(0.0, |s, c| (s + c).min(5.0 * THROUGH))
    }

    /// `n - 1` cuts of `lo`..`hi` into pieces that with the overlap `lap` at every cut are no
    /// longer than `room`; None when `n` pieces do not reach.
    fn cuts(&self, lo: f64, hi: f64, n: usize, room: f64, lap: f64) -> Option<Vec<f64>> {
        if n == 1 {
            return (hi - lo <= room + 1e-9).then(Vec::new);
        }
        let (end, mid) = (room - lap, room - 2.0 * lap);
        if mid <= lap || 2.0 * end + (n - 2) as f64 * mid < hi - lo {
            return None;
        }
        let share = (hi - lo) / n as f64;
        let mut out: Vec<f64> = vec![];
        for k in 1..n {
            let from = out.last().copied().unwrap_or(lo);
            let most = from + if k == 1 { end } else { mid };
            let least = hi - end - (n - 1 - k) as f64 * mid;
            // a piece is never a sliver
            let least = least.max(from + share * 0.4);
            let most = most.min(hi - (n - k) as f64 * share * 0.4);
            let ideal = lo + share * k as f64;
            let mut best: Option<(f64, f64)> = None;
            let steps = 64;
            let free = (0..=steps).map(|i| least + (most - least) * i as f64 / steps as f64);
            for v in self.good.iter().map(|g| g.0).chain(free).filter(|v| *v >= least - 1e-9 && *v <= most + 1e-9) {
                let c = self.cost(v) + (v - ideal).abs() / share;
                if best.is_none_or(|b| c < b.1 - 1e-9) {
                    best = Some((v, c));
                }
            }
            out.push(best?.0);
        }
        Some(out)
    }
}

/// View `d` with everything it draws in the box `all`, cut into `nx` by `ny` parts no larger than
/// `room` (width, height, m) with the overlap; row by row from the top, left to right. `mm`: model
/// metres per sheet millimetre.
pub fn split(d: &PlanView, all: B, nx: usize, ny: usize, room: (f64, f64), lap: f64, mm: f64) -> Option<Vec<Part>> {
    split_filled(d, &HashMap::new(), all, nx, ny, room, lap, mm)
}

/// `split` where the components `filled` are the doors and windows of the view
/// (`Model::filled_categories`): no match line runs through one.
#[allow(clippy::too_many_arguments)]
pub fn split_filled(
    d: &PlanView,
    filled: &HashMap<i64, &'static str>,
    all: B,
    nx: usize,
    ny: usize,
    room: (f64, f64),
    lap: f64,
    mm: f64,
) -> Option<Vec<Part>> {
    let xs = Seams::of(d, filled, 0, mm).cuts(all[0], all[2], nx, room.0, lap)?;
    let ys = Seams::of(d, filled, 1, mm).cuts(all[1], all[3], ny, room.1, lap)?;
    let edge = |v: &[f64], lo: f64, hi: f64, k: usize| match k {
        0 => lo,
        k if k > v.len() => hi,
        k => v[k - 1],
    };
    let mut crops = vec![];
    for j in (0..ny).rev() {
        for i in 0..nx {
            let l = |on: bool| if on { lap } else { 0.0 };
            crops.push([
                edge(&xs, all[0], all[2], i) - l(i > 0),
                edge(&ys, all[1], all[3], j) - l(j > 0),
                edge(&xs, all[0], all[2], i + 1) + l(i + 1 < nx),
                edge(&ys, all[1], all[3], j + 1) + l(j + 1 < ny),
            ]);
        }
    }
    of_crops(&crops)
}

#[cfg(test)]
#[path = "view_parts_tests.rs"]
mod tests;
