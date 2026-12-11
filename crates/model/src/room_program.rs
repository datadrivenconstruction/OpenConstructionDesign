// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room program -> storey layout: rooms with target areas and required adjacencies become
//! rectangles that tile one rectangular footprint; walls follow the room boundaries and every
//! met adjacency gets a door. Deterministic: the same program always gives the same layout.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::{Error, Model, OpeningSpec, RoomSpec, Swing, WallSpec};

pub const DOOR_WIDTH: f64 = 0.9;
pub const DOOR_HEIGHT: f64 = 2.1;
/// A door needs this much shared wall: the leaf plus 0.15 m of wall on each side.
pub const MIN_SHARED: f64 = DOOR_WIDTH + 0.3;
/// Footprint width / depth when the program gives no outline.
const ASPECT: f64 = 1.5;
/// Rooms narrower than this are penalised: a 2.4 m room is about the least that is usable.
const MIN_SIDE: f64 = 2.4;
/// A given outline further than this from the room total is reported.
const DRIFT: f64 = 0.10;
/// Up to this many rooms every order is tried; above it, seeded orders are improved by swaps.
const EXHAUSTIVE: usize = 7;
const MAX_ROOMS: usize = 40;
const MISS: f64 = 1000.0;
const EPS: f64 = 1e-6;
/// The name used in [`Layout::unmet`] for an entry room that does not reach the outline.
pub const OUTSIDE: &str = "outside";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramRoom {
    pub name: String,
    /// Target area, m².
    pub area: f64,
    /// Least short side, metres; a layout below it is avoided where any order can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_side: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomProgram {
    pub rooms: Vec<ProgramRoom>,
    /// Pairs of room names that must share a wall with a door.
    #[serde(default)]
    pub adjacent: Vec<(String, String)>,
    /// Room that gets the entrance door in the outline.
    #[serde(default)]
    pub entry: Option<String>,
    /// Footprint along x and y, metres. Both or neither; neither: derived from the total area.
    #[serde(default)]
    pub width: Option<f64>,
    #[serde(default)]
    pub depth: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn w(&self) -> f64 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f64 {
        self.y1 - self.y0
    }
    pub fn area(&self) -> f64 {
        self.w() * self.h()
    }
    pub fn center(&self) -> (f64, f64) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedRoom {
    pub name: String,
    pub target: f64,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedDoor {
    /// Indices into [`Layout::rooms`]; `None`: the entrance in the outline.
    pub rooms: (usize, Option<usize>),
    /// Centre of the leaf on the wall axis.
    pub at: (f64, f64),
    /// The host wall runs along x.
    pub along_x: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: f64,
    pub depth: f64,
    pub rooms: Vec<PlacedRoom>,
    pub doors: Vec<PlannedDoor>,
    /// Required adjacencies the layout could not meet (entry: `(room, OUTSIDE)`).
    pub unmet: Vec<(String, String)>,
    /// What the caller should be told, e.g. a given outline far from the room total.
    pub warnings: Vec<String>,
}

/// A room as an outline with doors on its edges: edge i runs from point i to point i+1,
/// `offset` is the leaf centre measured from point i.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineRoom {
    pub name: String,
    pub polygon: Vec<(f64, f64)>,
    pub doors: Vec<(usize, f64)>,
}

/// What [`Model::build_room_layout`] created.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuiltLayout {
    pub walls: Vec<i64>,
    pub doors: Vec<i64>,
    pub rooms: Vec<i64>,
}

fn invalid<T>(msg: String) -> Result<T, Error> {
    Err(Error::Invalid(format!("room program: {msg}")))
}

pub fn program_from_json(s: &str) -> Result<RoomProgram, Error> {
    Ok(serde_json::from_str(s)?)
}

struct Checked {
    areas: Vec<f64>,
    mins: Vec<f64>,
    pairs: Vec<(usize, usize)>,
    entry: Option<usize>,
    fp: Rect,
    warnings: Vec<String>,
}

fn check(p: &RoomProgram) -> Result<Checked, Error> {
    if p.rooms.is_empty() {
        return invalid("no rooms".into());
    }
    if p.rooms.len() > MAX_ROOMS {
        return invalid(format!("{} rooms, at most {MAX_ROOMS}", p.rooms.len()));
    }
    let mut by = HashMap::new();
    for (i, r) in p.rooms.iter().enumerate() {
        if r.name.trim().is_empty() {
            return invalid(format!("room {} has no name", i + 1));
        }
        if !(r.area.is_finite() && r.area > 0.0) {
            return invalid(format!("room {:?}: area must be above 0", r.name));
        }
        if by.insert(r.name.as_str(), i).is_some() {
            return invalid(format!("room {:?} is listed twice", r.name));
        }
    }
    let find = |n: &str| match by.get(n) {
        Some(&i) => Ok(i),
        None => invalid(format!("unknown room {n:?}")),
    };
    let mut pairs = Vec::new();
    for (a, b) in &p.adjacent {
        let (i, j) = (find(a)?, find(b)?);
        if i == j {
            return invalid(format!("room {a:?} cannot be adjacent to itself"));
        }
        let pr = (i.min(j), i.max(j));
        if !pairs.contains(&pr) {
            pairs.push(pr);
        }
    }
    let entry = p.entry.as_deref().map(find).transpose()?;
    let total: f64 = p.rooms.iter().map(|r| r.area).sum();
    let (w, d) = match (p.width, p.depth) {
        (Some(w), Some(d)) if w.is_finite() && d.is_finite() && w > 0.0 && d > 0.0 => (w, d),
        (None, None) => {
            let w = (total * ASPECT).sqrt();
            (w, total / w)
        }
        _ => return invalid("width and depth: both positive, or neither".into()),
    };
    let scale = w * d / total;
    let mut warnings = Vec::new();
    if (scale - 1.0).abs() > DRIFT {
        warnings.push(format!(
            "outline {w:.2} x {d:.2} m = {:.1} m² is {:+.0}% of the room total {total:.1} m²; every room scales with it",
            w * d,
            (scale - 1.0) * 100.0
        ));
    }
    Ok(Checked {
        areas: p.rooms.iter().map(|r| r.area * scale).collect(),
        mins: p.rooms.iter().map(|r| r.min_side.filter(|m| m.is_finite()).unwrap_or(0.0)).collect(),
        pairs,
        entry,
        fp: Rect { x0: 0.0, y0: 0.0, x1: w, y1: d },
        warnings,
    })
}

/// Slicing floorplan: split the order where the area halves balance, cut across the longer side.
/// Both children take the same computed cut, so shared edges are bit-identical.
fn slice(order: &[usize], areas: &[f64], r: Rect, out: &mut [Rect]) {
    if order.len() == 1 {
        out[order[0]] = r;
        return;
    }
    let total: f64 = order.iter().map(|&i| areas[i]).sum();
    let (mut acc, mut best, mut k) = (0.0, f64::INFINITY, 1);
    for (n, &i) in order.iter().enumerate().take(order.len() - 1) {
        acc += areas[i];
        let d = (2.0 * acc - total).abs();
        if d < best - EPS {
            best = d;
            k = n + 1;
        }
    }
    let f = order[..k].iter().map(|&i| areas[i]).sum::<f64>() / total;
    let (a, b) = if r.w() >= r.h() {
        let x = r.x0 + r.w() * f;
        (Rect { x1: x, ..r }, Rect { x0: x, ..r })
    } else {
        let y = r.y0 + r.h() * f;
        (Rect { y1: y, ..r }, Rect { y0: y, ..r })
    };
    slice(&order[..k], areas, a, out);
    slice(&order[k..], areas, b, out);
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < EPS
}

/// Common wall of two rooms: (runs along x, line coordinate, from, to).
pub fn shared_wall(a: &Rect, b: &Rect) -> Option<(bool, f64, f64, f64)> {
    for (p, q) in [(a, b), (b, a)] {
        if near(p.x1, q.x0) {
            let (lo, hi) = (p.y0.max(q.y0), p.y1.min(q.y1));
            if hi - lo > EPS {
                return Some((false, p.x1, lo, hi));
            }
        }
        if near(p.y1, q.y0) {
            let (lo, hi) = (p.x0.max(q.x0), p.x1.min(q.x1));
            if hi - lo > EPS {
                return Some((true, p.y1, lo, hi));
            }
        }
    }
    None
}

/// Longest edge of `r` on the outline `fp`: (runs along x, line coordinate, from, to).
fn outer_edge(r: &Rect, fp: &Rect) -> Option<(bool, f64, f64, f64)> {
    let cands = [
        (near(r.y0, fp.y0), true, r.y0, r.x0, r.x1),
        (near(r.y1, fp.y1), true, r.y1, r.x0, r.x1),
        (near(r.x0, fp.x0), false, r.x0, r.y0, r.y1),
        (near(r.x1, fp.x1), false, r.x1, r.y0, r.y1),
    ];
    let mut best: Option<(bool, f64, f64, f64)> = None;
    for (on, ax, c, lo, hi) in cands {
        let longer = match best {
            None => true,
            Some(b) => hi - lo > b.3 - b.2 + EPS,
        };
        if on && longer {
            best = Some((ax, c, lo, hi));
        }
    }
    best
}

fn door_fits(s: Option<(bool, f64, f64, f64)>) -> bool {
    s.is_some_and(|(_, _, lo, hi)| hi - lo >= MIN_SHARED - EPS)
}

fn score(rects: &[Rect], c: &Checked) -> f64 {
    let mut s = 0.0;
    for &(a, b) in &c.pairs {
        if !door_fits(shared_wall(&rects[a], &rects[b])) {
            s += MISS;
        }
    }
    if let Some(e) = c.entry {
        if !door_fits(outer_edge(&rects[e], &c.fp)) {
            s += MISS;
        }
    }
    for (r, &min) in rects.iter().zip(&c.mins) {
        let lo = r.w().min(r.h());
        s += (r.w().max(r.h()) / lo - 2.0).max(0.0);
        if lo < MIN_SIDE {
            s += (MIN_SIDE - lo) * 5.0;
        }
        if lo < min {
            s += (min - lo) * MISS / 10.0;
        }
    }
    s
}

fn eval(order: &[usize], c: &Checked) -> (f64, Vec<Rect>) {
    let mut out = vec![c.fp; c.areas.len()];
    slice(order, &c.areas, c.fp, &mut out);
    (score(&out, c), out)
}

fn next_permutation(v: &mut [usize]) -> bool {
    let n = v.len();
    let Some(i) = (1..n).rev().find(|&i| v[i - 1] < v[i]) else {
        return false;
    };
    let j = (i..n).rev().find(|&j| v[j] > v[i - 1]).unwrap_or(i);
    v.swap(i - 1, j);
    v[i..].reverse();
    true
}

/// Breadth-first order over the adjacency graph from `start`; unreached rooms follow by index.
fn bfs_order(start: usize, n: usize, pairs: &[(usize, usize)]) -> Vec<usize> {
    let mut seen = vec![false; n];
    let mut out = Vec::with_capacity(n);
    for root in std::iter::once(start).chain(0..n) {
        if seen[root] {
            continue;
        }
        seen[root] = true;
        let mut q = std::collections::VecDeque::from([root]);
        while let Some(u) = q.pop_front() {
            out.push(u);
            let mut nb: Vec<usize> = pairs
                .iter()
                .filter_map(|&(a, b)| (a == u).then_some(b).or((b == u).then_some(a)))
                .collect();
            nb.sort_unstable();
            for v in nb {
                if !seen[v] {
                    seen[v] = true;
                    q.push_back(v);
                }
            }
        }
    }
    out
}

fn best_rects(c: &Checked) -> Vec<Rect> {
    let n = c.areas.len();
    let mut order: Vec<usize> = (0..n).collect();
    let mut best = eval(&order, c);
    if n <= EXHAUSTIVE {
        while next_permutation(&mut order) {
            let e = eval(&order, c);
            if e.0 < best.0 - EPS {
                best = e;
            }
        }
        return best.1;
    }
    for start in 0..n {
        let mut o = bfs_order(start, n, &c.pairs);
        let mut cur = eval(&o, c);
        // First-improvement swaps; bounded so 40 rooms stay well under a second.
        for _ in 0..200 {
            let mut moved = false;
            'swap: for i in 0..n {
                for j in i + 1..n {
                    o.swap(i, j);
                    let e = eval(&o, c);
                    if e.0 < cur.0 - EPS {
                        cur = e;
                        moved = true;
                        break 'swap;
                    }
                    o.swap(i, j);
                }
            }
            if !moved {
                break;
            }
        }
        if cur.0 < best.0 - EPS {
            best = cur;
        }
    }
    best.1
}

fn door_at(ax: bool, c: f64, lo: f64, hi: f64) -> (f64, f64) {
    let m = (lo + hi) / 2.0;
    if ax {
        (m, c)
    } else {
        (c, m)
    }
}

/// Lays the program out on one storey with the lower-left outer corner at (0, 0).
pub fn layout_program(p: &RoomProgram) -> Result<Layout, Error> {
    let c = check(p)?;
    let rects = best_rects(&c);
    let rooms: Vec<PlacedRoom> = p
        .rooms
        .iter()
        .zip(&rects)
        .map(|(r, &rect)| PlacedRoom { name: r.name.clone(), target: r.area, rect })
        .collect();
    let (mut doors, mut unmet) = (Vec::new(), Vec::new());
    for &(a, b) in &c.pairs {
        match shared_wall(&rects[a], &rects[b]) {
            Some((ax, k, lo, hi)) if hi - lo >= MIN_SHARED - EPS => doors.push(PlannedDoor {
                rooms: (a, Some(b)),
                at: door_at(ax, k, lo, hi),
                along_x: ax,
            }),
            _ => unmet.push((rooms[a].name.clone(), rooms[b].name.clone())),
        }
    }
    if let Some(e) = c.entry {
        match outer_edge(&rects[e], &c.fp) {
            Some((ax, k, lo, hi)) if hi - lo >= MIN_SHARED - EPS => doors.push(PlannedDoor {
                rooms: (e, None),
                at: door_at(ax, k, lo, hi),
                along_x: ax,
            }),
            _ => unmet.push((rooms[e].name.clone(), OUTSIDE.into())),
        }
    }
    Ok(Layout { width: c.fp.w(), depth: c.fp.h(), rooms, doors, unmet, warnings: c.warnings })
}

/// Rooms as counter-clockwise outlines from the lower-left corner (edges: 0 south, 1 east,
/// 2 north, 3 west); a door between two rooms goes on the first of them only.
pub fn outline_rooms(l: &Layout) -> Vec<OutlineRoom> {
    let mut out: Vec<OutlineRoom> = l
        .rooms
        .iter()
        .map(|r| {
            let Rect { x0, y0, x1, y1 } = r.rect;
            OutlineRoom { name: r.name.clone(), polygon: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)], doors: vec![] }
        })
        .collect();
    for d in &l.doors {
        let i = d.rooms.0;
        let Rect { x0, y0, x1, y1 } = l.rooms[i].rect;
        let (x, y) = d.at;
        let door = if d.along_x {
            if near(y, y0) {
                (0, x - x0)
            } else {
                (2, x1 - x)
            }
        } else if near(x, x1) {
            (1, y - y0)
        } else {
            (3, y1 - y)
        };
        out[i].doors.push(door);
    }
    out
}

/// Wall axes along the room boundaries: collinear edges merge into one wall each.
/// Every axis runs from its lower to its higher coordinate.
pub fn wall_axes(l: &Layout) -> Vec<((f64, f64), (f64, f64))> {
    let mut lines: BTreeMap<(bool, i64), (f64, Vec<(f64, f64)>)> = BTreeMap::new();
    let mut put = |ax: bool, c: f64, lo: f64, hi: f64| {
        let e = lines.entry((ax, (c / EPS).round() as i64)).or_insert((c, Vec::new()));
        e.1.push((lo, hi));
    };
    for r in l.rooms.iter().map(|r| r.rect) {
        put(true, r.y0, r.x0, r.x1);
        put(true, r.y1, r.x0, r.x1);
        put(false, r.x0, r.y0, r.y1);
        put(false, r.x1, r.y0, r.y1);
    }
    let mut out = Vec::new();
    for ((ax, _), (c, mut iv)) in lines {
        iv.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cur = iv[0];
        for &(lo, hi) in &iv[1..] {
            if lo <= cur.1 + EPS {
                cur.1 = cur.1.max(hi);
            } else {
                out.push(seg(ax, c, cur));
                cur = (lo, hi);
            }
        }
        out.push(seg(ax, c, cur));
    }
    out
}

fn seg(ax: bool, c: f64, (lo, hi): (f64, f64)) -> ((f64, f64), (f64, f64)) {
    if ax {
        ((lo, c), (hi, c))
    } else {
        ((c, lo), (c, hi))
    }
}

/// Index of the wall axis that hosts `d` and the leaf start measured from the axis start.
pub fn door_host(axes: &[((f64, f64), (f64, f64))], d: &PlannedDoor) -> Option<(usize, f64)> {
    axes.iter().enumerate().find_map(|(i, &(a, b))| {
        let (c, lo, hi, m, dc) = if d.along_x {
            (a.1, a.0, b.0, d.at.0, d.at.1)
        } else {
            (a.0, a.1, b.1, d.at.1, d.at.0)
        };
        let on = (a.1 == b.1) == d.along_x && near(c, dc);
        let half = DOOR_WIDTH / 2.0;
        (on && m - half >= lo - EPS && m + half <= hi + EPS).then_some((i, m - half - lo))
    })
}

impl Model {
    /// Walls, doors and rooms of `l` on `level` as one undo step.
    pub fn build_room_layout(
        &mut self,
        level: i64,
        wall_type: i64,
        height: f64,
        l: &Layout,
    ) -> Result<BuiltLayout, Error> {
        let axes = wall_axes(l);
        let mut hosted = Vec::with_capacity(l.doors.len());
        for d in &l.doors {
            match door_host(&axes, d) {
                Some(h) => hosted.push(h),
                None => return invalid(format!("no wall for the door at {:?}", d.at)),
            }
        }
        self.atomic("wall_room_program", |m| {
            let specs: Vec<WallSpec> = axes
                .iter()
                .map(|&(a, b)| WallSpec {
                    a,
                    b,
                    level,
                    base_offset: 0.0,
                    height,
                    wall_type,
                    offset0: None,
                })
                .collect();
            let walls = m.add_walls(&specs)?;
            let ops: Vec<(i64, OpeningSpec, Swing)> = hosted
                .iter()
                .map(|&(w, along)| {
                    let o = OpeningSpec {
                        along,
                        width: DOOR_WIDTH,
                        sill: 0.0,
                        height: DOOR_HEIGHT,
                        kind: "door".into(),
                    };
                    (walls[w], o, Swing::default())
                })
                .collect();
            let doors = m.add_openings_with(&ops)?;
            let rs: Vec<RoomSpec> = l
                .rooms
                .iter()
                .enumerate()
                .map(|(i, r)| RoomSpec {
                    level,
                    name: r.name.clone(),
                    number: (i + 1).to_string(),
                    point: r.rect.center(),
                    height,
                })
                .collect();
            let rooms = m.add_rooms(&rs)?;
            Ok(BuiltLayout { walls, doors, rooms })
        })
    }
}

#[cfg(test)]
#[path = "room_program_tests.rs"]
mod tests;
