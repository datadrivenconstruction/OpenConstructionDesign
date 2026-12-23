// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `check_layout`: read-only circulation and clearance findings over the scratch copy.
//! Doors whose leaf or landing is blocked by walls, furniture or columns; rooms that no door
//! chain connects to an entrance; rooms narrower than a minimum; rooms that overlap; rooms with no
//! door; wall ends that meet nothing; storeys no stair reaches. Lengths are metres.

use super::qspatial::{inside_ring, El, Room, Space};
use crate::editor::Editor;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type P = (f64, f64);

/// Metres: how far in front of a door furniture must stay away.
const LANDING: f64 = 0.6;
/// Metres: the narrowest a room may be unless the call says otherwise.
pub const MIN_WIDTH: f64 = 1.2;
/// Square metres: two rooms overlapping by less than this are a drawing tolerance, not a finding.
const OVERLAP_MIN: f64 = 0.5;
/// Metres: how far from a wall's axis or a column a wall end still counts as meeting it.
const JOIN_TOL: f64 = 0.05;

#[derive(Clone, Debug, PartialEq)]
pub struct Wl {
    pub id: i64,
    pub level: i64,
    pub a: P,
    pub b: P,
    pub thick: f64,
}

/// A door or a void cut in a wall; `along` and `width` from the axis start.
#[derive(Clone, Debug, PartialEq)]
pub struct Dr {
    pub id: i64,
    pub wall: i64,
    /// A passage with a leaf; a void is a passage only.
    pub leaf: bool,
    pub along: f64,
    pub width: f64,
    pub side: bool,
    pub hinge: bool,
    /// Absolute bottom and top of the opening.
    pub z: Option<(f64, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub walls: Vec<Wl>,
    pub doors: Vec<Dr>,
    pub space: Space,
    /// `(from level, to level)` of every stair.
    pub stairs: Vec<(i64, i64)>,
    /// Components a wall, slab or ceiling hosts.
    pub hosted: BTreeSet<i64>,
    pub levels: Vec<(i64, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub rule: &'static str,
    pub error: bool,
    pub level: i64,
    pub refs: Vec<String>,
    pub text: String,
}

impl Finding {
    pub fn json(&self) -> J {
        json!({
            "rule": self.rule,
            "severity": if self.error { "error" } else { "warning" },
            "level": self.level,
            "refs": self.refs,
            "text": self.text,
        })
    }
}

fn sql_err(e: rusqlite::Error) -> String {
    e.to_string()
}

pub fn plan_of(ed: &Editor) -> Result<Plan, String> {
    let m = &ed.model;
    let db = m.sql();
    let mut p = Plan {
        space: super::qspatial::space_of(ed)?,
        ..Plan::default()
    };
    let mut st = db
        .prepare(
            "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, \
             COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype),0) \
             FROM wall w ORDER BY w.id",
        )
        .map_err(sql_err)?;
    p.walls = st
        .query_map([], |x| {
            Ok(Wl {
                id: x.get(0)?,
                level: x.get(1)?,
                a: (x.get(2)?, x.get(3)?),
                b: (x.get(4)?, x.get(5)?),
                thick: x.get(6)?,
            })
        })
        .map_err(sql_err)?
        .collect::<Result<_, _>>()
        .map_err(sql_err)?;
    let mut st = db
        .prepare(
            "SELECT id, wall, along, width, kind, swing_side, swing_hinge FROM opening ORDER BY id",
        )
        .map_err(sql_err)?;
    let rows = st
        .query_map([], |x| {
            let kind: String = x.get(4)?;
            Ok((
                x.get::<_, i64>(0)?,
                x.get::<_, i64>(1)?,
                x.get::<_, f64>(2)?,
                x.get::<_, f64>(3)?,
                kind,
                x.get::<_, bool>(5)?,
                x.get::<_, bool>(6)?,
            ))
        })
        .map_err(sql_err)?;
    for r in rows {
        let (id, wall, along, width, kind, side, hinge) = r.map_err(sql_err)?;
        if kind == "window" {
            continue;
        }
        let z = p
            .space
            .els
            .iter()
            .find(|e| e.cat == "door" && e.id == id)
            .map(|e| (e.lo[2], e.hi[2]));
        p.doors.push(Dr {
            id,
            wall,
            leaf: kind == "door",
            along,
            width,
            side,
            hinge,
            z,
        });
    }
    let mut st = db
        .prepare("SELECT level, top_level FROM stair ORDER BY id")
        .map_err(sql_err)?;
    p.stairs = st
        .query_map([], |x| Ok((x.get(0)?, x.get(1)?)))
        .map_err(sql_err)?
        .collect::<Result<_, _>>()
        .map_err(sql_err)?;
    let mut st = db
        .prepare("SELECT id FROM comp WHERE host_wall IS NOT NULL OR host_slab IS NOT NULL OR host_ceiling IS NOT NULL")
        .map_err(sql_err)?;
    p.hosted = st
        .query_map([], |x| x.get(0))
        .map_err(sql_err)?
        .collect::<Result<_, _>>()
        .map_err(sql_err)?;
    p.levels = ed.levels().into_iter().map(|l| (l.0, l.1)).collect();
    Ok(p)
}

fn sub(p: P, q: P) -> P {
    (p.0 - q.0, p.1 - q.1)
}

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 < 1e-18 {
        0.0
    } else {
        (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0)
    };
    let q = (a.0 + t * d.0, a.1 + t * d.1);
    ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt()
}

/// A door standing in its wall: axis point, unit direction and left normal.
struct Frame<'a> {
    d: &'a Dr,
    w: &'a Wl,
    a: P,
    u: P,
    n: P,
}

impl Frame<'_> {
    /// The point `s` along the wall axis and `t` to its left.
    fn at(&self, s: f64, t: f64) -> P {
        (
            self.a.0 + self.u.0 * s + self.n.0 * t,
            self.a.1 + self.u.1 * s + self.n.1 * t,
        )
    }
}

fn frame<'a>(d: &'a Dr, walls: &'a [Wl]) -> Option<Frame<'a>> {
    let w = walls.iter().find(|w| w.id == d.wall)?;
    let (dx, dy) = sub(w.b, w.a);
    let len = (dx * dx + dy * dy).sqrt();
    (len > 1e-9).then(|| {
        let u = (dx / len, dy / len);
        Frame {
            d,
            w,
            a: w.a,
            u,
            n: (-u.1, u.0),
        }
    })
}

fn in_box(e: &El, p: P) -> bool {
    p.0 >= e.lo[0] && p.0 <= e.hi[0] && p.1 >= e.lo[1] && p.1 <= e.hi[1]
}

fn z_meets(e: &El, z: Option<(f64, f64)>) -> bool {
    z.map_or(true, |(lo, hi)| e.lo[2] < hi - 0.05 && e.hi[2] > lo + 0.05)
}

/// What stands where a door leaf swings or a person stands to use it.
fn blockers(f: &Frame<'_>, p: &Plan, level: i64) -> BTreeMap<String, &'static str> {
    let mut hit: BTreeMap<String, &'static str> = BTreeMap::new();
    let obstacles: Vec<&El> = p
        .space
        .els
        .iter()
        .filter(|e| {
            e.level == level
                && z_meets(e, f.d.z)
                && (e.cat == "column" || (e.cat == "comp" && free_standing(p, e)))
        })
        .collect();
    let half = f.w.thick / 2.0;
    let probe =
        |pt: P, why: &'static str, walls: bool, hit: &mut BTreeMap<String, &'static str>| {
            for e in &obstacles {
                if in_box(e, pt) {
                    hit.entry(format!("{}:{}", e.cat, e.id)).or_insert(why);
                }
            }
            if walls {
                for w in p
                    .walls
                    .iter()
                    .filter(|w| w.level == level && w.id != f.w.id)
                {
                    if seg_dist(pt, w.a, w.b) < w.thick / 2.0 {
                        hit.entry(format!("wall:{}", w.id)).or_insert(why);
                    }
                }
            }
        };
    // the leaf: a quarter disc about the hinge, on the swing side
    if f.d.leaf {
        let (hinge_s, dir) = if f.d.hinge {
            (f.d.along + f.d.width, -1.0)
        } else {
            (f.d.along, 1.0)
        };
        let out = if f.d.side { -1.0 } else { 1.0 };
        for ri in 1..=6 {
            let r = f.d.width * f64::from(ri) / 6.5;
            for ai in 0..=8 {
                let th = (5.0 + 80.0 * f64::from(ai) / 8.0).to_radians();
                let (s, t) = (hinge_s + dir * r * th.cos(), out * r * th.sin());
                if t.abs() > half + 0.02 {
                    probe(f.at(s, t), "swing", true, &mut hit);
                }
            }
        }
    }
    // the opening itself and the floor in front of it, each side
    for si in 0..=6 {
        let s = f.d.along + f.d.width * (0.05 + 0.9 * f64::from(si) / 6.0);
        probe(f.at(s, 0.0), "opening", false, &mut hit);
        for side in [-1.0, 1.0] {
            for di in 1..=4 {
                let t = side * (half + LANDING * f64::from(di) / 4.0);
                probe(f.at(s, t), "landing", false, &mut hit);
            }
        }
    }
    hit
}

/// A component that stands on its own: not hosted by a wall, slab or ceiling.
fn free_standing(p: &Plan, e: &El) -> bool {
    !p.hosted.contains(&e.id)
}

fn room_at(rooms: &[&Room], pt: P) -> Option<i64> {
    rooms
        .iter()
        .find(|r| inside_ring(&r.rings, pt.0, pt.1))
        .map(|r| r.id)
}

/// Widest circle that fits in the room, as a width; `step` bounds its error.
fn room_width(r: &Room) -> (f64, f64) {
    let Some(ring) = r.rings.first() else {
        return (0.0, 0.0);
    };
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in ring {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    let span = (hi.0 - lo.0).max(hi.1 - lo.1);
    let step = (span / 160.0).clamp(0.02, 0.1);
    let edges: Vec<(P, P)> = r
        .rings
        .iter()
        .flat_map(|g| (0..g.len()).map(move |i| (g[i], g[(i + 1) % g.len()])))
        .collect();
    let mut best = 0.0f64;
    let mut y = lo.1 + step / 2.0;
    while y < hi.1 {
        let mut x = lo.0 + step / 2.0;
        while x < hi.0 {
            if inside_ring(&r.rings, x, y) {
                let d = edges
                    .iter()
                    .map(|e| seg_dist((x, y), e.0, e.1))
                    .fold(f64::MAX, f64::min);
                best = best.max(d);
            }
            x += step;
        }
        y += step;
    }
    (2.0 * best, step)
}

fn name_of(p: &Plan, level: i64) -> String {
    p.levels
        .iter()
        .find(|l| l.0 == level)
        .map_or_else(|| level.to_string(), |l| l.1.clone())
}

/// Findings for one level, in a fixed order.
fn check_level(p: &Plan, level: i64, min_width: f64, out: &mut Vec<Finding>) {
    let rooms: Vec<&Room> = p.space.rooms.iter().filter(|r| r.level == level).collect();
    let lname = name_of(p, level);
    // doors: blocked leaf, blocked landing
    let frames: Vec<Frame<'_>> = p
        .doors
        .iter()
        .filter_map(|d| frame(d, &p.walls))
        .filter(|f| f.w.level == level)
        .collect();
    for f in &frames {
        if !f.d.leaf {
            continue;
        }
        let hit = blockers(f, p, level);
        if hit.is_empty() {
            continue;
        }
        let why: BTreeSet<&str> = hit.values().copied().collect();
        let list = hit.keys().cloned().collect::<Vec<_>>();
        let mut refs = vec![format!("door:{}", f.d.id)];
        refs.extend(list.iter().cloned());
        out.push(Finding {
            rule: "door_blocked",
            error: true,
            level,
            refs,
            text: format!(
                "door:{} on {lname}: {} blocks its {}",
                f.d.id,
                list.join(", "),
                why.into_iter().collect::<Vec<_>>().join(" and ")
            ),
        });
    }
    // circulation graph: room - door - room, `None` is outside
    let mut edges: Vec<(Option<i64>, Option<i64>)> = vec![];
    for f in &frames {
        let c = f.d.along + f.d.width / 2.0;
        let off = f.w.thick / 2.0 + 0.4;
        let (a, b) = (
            room_at(&rooms, f.at(c, off)),
            room_at(&rooms, f.at(c, -off)),
        );
        if a != b {
            edges.push((a, b));
        }
    }
    let entrance = edges.iter().any(|e| e.0.is_none() || e.1.is_none());
    let mut seeds: Vec<i64> = vec![];
    for e in &edges {
        match *e {
            (None, Some(r)) | (Some(r), None) => seeds.push(r),
            _ => {}
        }
    }
    let stair_served = p.stairs.iter().any(|s| s.1 == level || s.0 == level);
    if !entrance && stair_served {
        // an upper level is entered by its stair: the rooms a stair stands in
        let stairs: Vec<&El> = p
            .space
            .els
            .iter()
            .filter(|e| e.cat == "stair" && e.level == level)
            .collect();
        for r in &rooms {
            if stairs.iter().any(|s| {
                inside_ring(
                    &r.rings,
                    (s.lo[0] + s.hi[0]) / 2.0,
                    (s.lo[1] + s.hi[1]) / 2.0,
                )
            }) {
                seeds.push(r.id);
            }
        }
    }
    if !rooms.is_empty() && seeds.is_empty() && !stair_served {
        out.push(Finding {
            rule: "no_entrance",
            error: false,
            level,
            refs: vec![],
            text: format!("{lname} has rooms but no door to the outside and no stair"),
        });
    } else if !seeds.is_empty() {
        let mut seen: BTreeSet<i64> = seeds.iter().copied().collect();
        let mut q: VecDeque<i64> = seen.iter().copied().collect();
        while let Some(r) = q.pop_front() {
            for e in &edges {
                if let (Some(a), Some(b)) = *e {
                    for (x, y) in [(a, b), (b, a)] {
                        if x == r && seen.insert(y) {
                            q.push_back(y);
                        }
                    }
                }
            }
        }
        for r in rooms.iter().filter(|r| !seen.contains(&r.id)) {
            out.push(Finding {
                rule: "room_unreachable",
                error: true,
                level,
                refs: vec![format!("room:{}", r.id)],
                text: format!("room:{} on {lname} has no door chain to an entrance", r.id),
            });
        }
    }
    if seeds.is_empty() {
        // with an entrance, a room without a door is already unreachable
        let doored: BTreeSet<i64> = edges.iter().flat_map(|e| [e.0, e.1]).flatten().collect();
        for r in rooms.iter().filter(|r| !doored.contains(&r.id)) {
            out.push(Finding {
                rule: "room_no_door",
                error: false,
                level,
                refs: vec![format!("room:{}", r.id)],
                text: format!("room:{} on {lname} has no door", r.id),
            });
        }
    }
    for r in &rooms {
        let (w, step) = room_width(r);
        if w + step < min_width {
            out.push(Finding {
                rule: "room_narrow",
                error: false,
                level,
                refs: vec![format!("room:{}", r.id)],
                text: format!(
                    "room:{} on {lname} is {:.2} m wide, under {:.2} m",
                    r.id, w, min_width
                ),
            });
        }
    }
    for (a, b, area) in room_overlaps(&rooms) {
        out.push(Finding {
            rule: "room_overlap",
            error: true,
            level,
            refs: vec![format!("room:{a}"), format!("room:{b}")],
            text: format!("room:{a} and room:{b} on {lname} overlap by {area:.1} m2"),
        });
    }
    for (id, end) in free_wall_ends(p, level) {
        out.push(Finding {
            rule: "wall_end_free",
            error: false,
            level,
            refs: vec![format!("wall:{id}")],
            text: format!(
                "wall:{id} on {lname} ends at ({:.2}, {:.2}) against no wall or column",
                end.0, end.1
            ),
        });
    }
}

fn ring_box(r: &Room) -> Option<(P, P)> {
    let ring = r.rings.first().filter(|g| g.len() >= 3)?;
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in ring {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    Some((lo, hi))
}

/// Pairs of rooms that share floor area of at least `OVERLAP_MIN`, with that area (cell sampling;
/// a pair with no common bounding box costs nothing). Sorted by room ids.
fn room_overlaps(rooms: &[&Room]) -> Vec<(i64, i64, f64)> {
    let boxes: Vec<Option<(P, P)>> = rooms.iter().map(|r| ring_box(r)).collect();
    let mut out = vec![];
    for (i, (ra, ba)) in rooms.iter().zip(&boxes).enumerate() {
        let Some((alo, ahi)) = *ba else { continue };
        for (rb, bb) in rooms.iter().zip(&boxes).skip(i + 1) {
            let Some((blo, bhi)) = *bb else { continue };
            let (lo, hi) = (
                (alo.0.max(blo.0), alo.1.max(blo.1)),
                (ahi.0.min(bhi.0), ahi.1.min(bhi.1)),
            );
            if hi.0 - lo.0 < 0.1 || hi.1 - lo.1 < 0.1 || (hi.0 - lo.0) * (hi.1 - lo.1) < OVERLAP_MIN
            {
                continue;
            }
            let step = ((hi.0 - lo.0).max(hi.1 - lo.1) / 80.0).clamp(0.05, 0.25);
            let mut n = 0u64;
            let mut y = lo.1 + step / 2.0;
            while y < hi.1 {
                let mut x = lo.0 + step / 2.0;
                while x < hi.0 {
                    if inside_ring(&ra.rings, x, y) && inside_ring(&rb.rings, x, y) {
                        n += 1;
                    }
                    x += step;
                }
                y += step;
            }
            let area = n as f64 * step * step;
            if area >= OVERLAP_MIN {
                let (a, b) = (ra.id, rb.id);
                out.push((a.min(b), a.max(b), area));
            }
        }
    }
    out.sort_by_key(|o| (o.0, o.1));
    out
}

/// Wall ends on `level` that touch neither another wall's body nor a column: `(wall id, end)`.
fn free_wall_ends(p: &Plan, level: i64) -> Vec<(i64, P)> {
    const CELL: f64 = 2.0;
    let walls: Vec<&Wl> = p.walls.iter().filter(|w| w.level == level).collect();
    // walls by grid cell, each over its box grown by its half thickness and the tolerance
    let mut grid: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, w) in walls.iter().enumerate() {
        let g = w.thick / 2.0 + JOIN_TOL;
        let cell = |v: f64| (v / CELL).floor() as i64;
        for cx in cell(w.a.0.min(w.b.0) - g)..=cell(w.a.0.max(w.b.0) + g) {
            for cy in cell(w.a.1.min(w.b.1) - g)..=cell(w.a.1.max(w.b.1) + g) {
                grid.entry((cx, cy)).or_default().push(i);
            }
        }
    }
    let columns: Vec<&El> = p
        .space
        .els
        .iter()
        .filter(|e| e.cat == "column" && e.level == level)
        .collect();
    let mut out = vec![];
    for (i, w) in walls.iter().enumerate() {
        let len = ((w.b.0 - w.a.0).powi(2) + (w.b.1 - w.a.1).powi(2)).sqrt();
        if len < 0.05 {
            continue;
        }
        for end in [w.a, w.b] {
            let key = ((end.0 / CELL).floor() as i64, (end.1 / CELL).floor() as i64);
            let on_wall = grid.get(&key).is_some_and(|c| {
                c.iter().any(|&k| {
                    k != i
                        && seg_dist(end, walls[k].a, walls[k].b) <= walls[k].thick / 2.0 + JOIN_TOL
                })
            });
            let on_column = columns.iter().any(|e| {
                end.0 >= e.lo[0] - JOIN_TOL
                    && end.0 <= e.hi[0] + JOIN_TOL
                    && end.1 >= e.lo[1] - JOIN_TOL
                    && end.1 <= e.hi[1] + JOIN_TOL
            });
            if !on_wall && !on_column {
                out.push((w.id, end));
            }
        }
    }
    out
}

/// Findings of one level, or of every level that has walls or rooms.
pub fn check(p: &Plan, level: Option<i64>, min_width: f64) -> Vec<Finding> {
    let mut levels: BTreeSet<i64> = p.walls.iter().map(|w| w.level).collect();
    levels.extend(p.space.rooms.iter().map(|r| r.level));
    let all = levels.clone();
    if let Some(l) = level {
        levels.retain(|x| *x == l);
    }
    // the lowest level with content is entered from outside; every other one by a stair
    let lowest = p
        .levels
        .iter()
        .map(|l| l.0)
        .find(|l| all.contains(l))
        .or_else(|| all.iter().next().copied());
    let mut out = vec![];
    for l in levels {
        check_level(p, l, min_width, &mut out);
        if Some(l) != lowest && !p.stairs.iter().any(|s| s.0 == l || s.1 == l) {
            out.push(Finding {
                rule: "level_no_stair",
                error: false,
                level: l,
                refs: vec![],
                text: format!(
                    "{} has walls or rooms but no stair reaches it",
                    name_of(p, l)
                ),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wl(id: i64, level: i64, a: P, b: P) -> Wl {
        Wl {
            id,
            level,
            a,
            b,
            thick: 0.2,
        }
    }

    fn rect(id: i64, x0: f64, y0: f64, x1: f64, y1: f64) -> Room {
        Room {
            id,
            level: 1,
            rings: vec![vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]],
        }
    }

    fn square(gap: bool) -> Plan {
        let c = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let n = if gap { 3 } else { 4 };
        Plan {
            walls: (0..n)
                .map(|i| wl(i as i64 + 1, 1, c[i], c[(i + 1) % 4]))
                .collect(),
            ..Plan::default()
        }
    }

    #[test]
    fn a_closed_square_has_no_free_wall_end_and_a_gap_has_two() {
        assert!(free_wall_ends(&square(false), 1).is_empty());
        let free = free_wall_ends(&square(true), 1);
        assert_eq!(free, vec![(1, (0.0, 0.0)), (3, (0.0, 4.0))], "{free:?}");
    }

    #[test]
    fn a_wall_ending_on_another_wall_or_a_column_is_joined_and_one_ending_short_is_free() {
        let mut p = Plan {
            walls: vec![
                wl(1, 1, (0.0, 0.0), (6.0, 0.0)),
                wl(2, 1, (3.0, 0.0), (3.0, 4.0)),
            ],
            ..Plan::default()
        };
        // the long wall's two ends and the tee's far end are free; the tee's foot sits on the long wall
        let ids = |p: &Plan| free_wall_ends(p, 1).iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(ids(&p), vec![1, 1, 2]);
        p.walls[1].a = (3.0, 0.6);
        assert_eq!(
            ids(&p),
            vec![1, 1, 2, 2],
            "an end 0.6 m off the wall is free"
        );
        p.space.els.push(El {
            cat: "column",
            id: 9,
            level: 1,
            lo: [2.8, 0.5, 0.0],
            hi: [3.2, 0.9, 3.0],
            axis: None,
        });
        assert_eq!(ids(&p), vec![1, 1, 2], "a column under the end joins it");
        assert!(free_wall_ends(&p, 2).is_empty(), "another level");
    }

    #[test]
    fn rooms_sharing_floor_area_overlap_and_neighbours_do_not() {
        let (a, b, c, d) = (
            rect(1, 0.0, 0.0, 4.0, 4.0),
            rect(2, 2.0, 2.0, 6.0, 6.0),
            rect(3, 4.0, 0.0, 8.0, 4.0),
            rect(4, 3.9, 0.0, 8.0, 4.0),
        );
        let o = room_overlaps(&[&a, &b]);
        assert_eq!(o.len(), 1, "{o:?}");
        assert_eq!((o[0].0, o[0].1), (1, 2));
        assert!((o[0].2 - 4.0).abs() < 0.3, "{o:?}");
        assert!(room_overlaps(&[&a, &c]).is_empty(), "rooms that only touch");
        assert!(
            room_overlaps(&[&a, &d]).is_empty(),
            "a 0.4 m2 sliver is a tolerance"
        );
        assert_eq!(room_overlaps(&[&a, &a]).len(), 1, "the same ring twice");
    }

    #[test]
    fn a_storey_no_stair_reaches_is_named_and_a_stair_ends_it() {
        let mut p = square(false);
        p.walls.extend(square(false).walls.into_iter().map(|w| Wl {
            id: w.id + 10,
            level: 2,
            ..w
        }));
        p.levels = vec![(1, "Ground".into()), (2, "First".into())];
        let named = |p: &Plan| {
            check(p, None, MIN_WIDTH)
                .into_iter()
                .filter(|f| f.rule == "level_no_stair")
                .map(|f| f.level)
                .collect::<Vec<_>>()
        };
        assert_eq!(named(&p), vec![2]);
        p.stairs = vec![(1, 2)];
        assert!(named(&p).is_empty());
    }

    #[test]
    fn a_room_with_no_door_and_no_entrance_is_named_beside_the_missing_entrance() {
        let p = Plan {
            space: Space {
                rooms: vec![rect(1, 0.0, 0.0, 4.0, 4.0)],
                ..Space::default()
            },
            ..Plan::default()
        };
        let rules: Vec<&str> = check(&p, None, MIN_WIDTH).iter().map(|f| f.rule).collect();
        assert_eq!(rules, vec!["no_entrance", "room_no_door"]);
    }
}
