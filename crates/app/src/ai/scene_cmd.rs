// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `author_scene`: a declarative description of a building (or a part of one) checked in full
//! first, every problem answered at once with its argument path, then written as one plan
//! item through the universal create steps (`plan::compile_create`), so Apply is one undo step.
//! Levels match by name: `merge` adds to an existing level, `replace` clears it first.
//! Room outlines are wall axes; edges of neighbouring rooms on one line become one set of
//! walls split where another wall meets them, so a shared edge is one wall.

use super::modify_plan::{levels, ToolAct, P2};
use super::plan::{ElRef, IdOrNew, NewElem, PlanOp};
use super::session::{Core, Done};
use super::tools_write::{added_of, reply, title_of, why_of};
use ddc_ai::refusal::{self, RefusalCode};
use ddc_ai::CallCx;
use ddc_model::Model;
use serde_json::Value as J;
use std::collections::{HashMap, HashSet};

/// Free wall between an opening and a wall end, metres.
pub const END_CLEARANCE: f64 = 0.1;
/// An opening centre at most this far past its edge's free length is moved in, not refused.
const NUDGE: f64 = 0.1;
/// Storey height when nothing above a level tells it.
pub const STOREY: f64 = 3.0;
/// Most problems one refusal lists.
pub const PROBLEMS_MOST: usize = 60;
const ON_LINE: f64 = 1e-3;
const EPS: f64 = 1e-6;

/// What replace deletes; openings go with their walls.
pub const CLEARED: [&str; 7] = ["wall", "slab", "room", "col", "beam", "roof", "comp"];

/// Why replace cannot clear `level` whole: the element types it holds that replace does not
/// delete, with their counts. `None`: everything on it can go.
pub fn cannot_clear(m: &Model, level: i64) -> Result<Option<String>, ddc_model::Error> {
    let mut held = vec![];
    for t in super::storey_lock::ON_LEVEL.iter().copied() {
        if CLEARED.contains(&t) {
            continue;
        }
        let here = "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1";
        if m.sql().query_row(here, [t], |r| r.get::<_, i64>(0))? == 0 {
            continue;
        }
        let q = format!("SELECT count(*) FROM {t} WHERE level=?1");
        let n: i64 = m.sql().query_row(&q, [level], |r| r.get(0))?;
        if n > 0 {
            held.push(format!("{t} ({n})"));
        }
    }
    Ok((!held.is_empty()).then(|| {
        format!(
            "replace cannot clear {} on this level: delete them first or use merge",
            held.join(", ")
        )
    }))
}

/// Nothing stands on the level: no row of any table that keeps a level.
pub fn level_is_empty(m: &Model, level: i64) -> bool {
    super::storey_lock::ON_LEVEL.iter().copied().all(|t| {
        let here = "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1";
        if m.sql()
            .query_row(here, [t], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            == 0
        {
            return true;
        }
        let q = format!("SELECT count(*) FROM {t} WHERE level=?1");
        m.sql()
            .query_row(&q, [level], |r| r.get::<_, i64>(0))
            .unwrap_or(1)
            == 0
    })
}

/// The roof offset a roof without one gets: on a level with walls or columns the roof bears on
/// their highest top (plus the roof's own plumb depth, as its plane is its top), else 0.
pub fn roof_offset_default(
    m: &Model,
    level: i64,
    stype: &Option<ElRef>,
    slope: Option<f64>,
) -> f64 {
    supports_top(m, level).map_or(0.0, |top| top + roof_depth(m, stype, slope))
}

/// The highest top of the walls and columns standing on a level, above its elevation; `None`
/// when it holds neither. A frame without walls carries its roof on the column heads.
pub fn supports_top(m: &Model, level: i64) -> Option<f64> {
    // a column that rises nowhere (no top level, no height) carries nothing
    let cols = "SELECT max(c.top_offset + COALESCE((SELECT t.elevation - l.elevation FROM level t, level l \
                WHERE t.id=c.top_level AND l.id=c.level), 0.0)) FROM col c WHERE c.level=?1 \
                AND (c.top_level IS NOT NULL OR c.top_offset > c.base_offset)";
    let cols = m
        .sql()
        .query_row(cols, [level], |r| r.get::<_, Option<f64>>(0))
        .ok()
        .flatten();
    match (walls_top(m, level), cols) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Depth of the floor slab and the beam a scene item gets when it names no type: the first
/// slab type and member type of the model, else the standard ones the create step makes.
fn floor_and_beam_depth(m: &Model) -> (f64, f64) {
    let q = |sql: &str| {
        m.sql()
            .query_row(sql, [], |r| r.get::<_, Option<f64>>(0))
            .ok()
            .flatten()
    };
    // the scene names no type, so its floors and beams are the model's first (plan.rs `first_id`)
    let floor = q(
        "SELECT sum(thickness) FROM slab_type_layer WHERE stype=(SELECT min(id) FROM slab_type)",
    )
    .unwrap_or_else(|| {
        ddc_model::standard_slab_type()
            .1
            .iter()
            .map(|l| l.thickness)
            .sum::<f64>()
    });
    let beam = match m
        .member_types()
        .ok()
        .and_then(|t| t.into_iter().min_by_key(|t| t.0))
    {
        Some(t) => t.2.size().1,
        None => ddc_model::standard_member_type().1.size().1,
    };
    (floor, beam)
}

/// The highest wall top of a level above its elevation; `None` without walls.
pub fn walls_top(m: &Model, level: i64) -> Option<f64> {
    let q = "SELECT max(base_offset + height) FROM wall WHERE level=?1";
    m.sql()
        .query_row(q, [level], |r| r.get::<_, Option<f64>>(0))
        .ok()
        .flatten()
}

/// Plumb depth of a roof of slab type `stype` (the type a roof without one gets when `None`)
/// at `slope` degrees: the drop from its top plane to its underside.
pub fn roof_depth(m: &Model, stype: &Option<ElRef>, slope: Option<f64>) -> f64 {
    let q = |sql: &str| {
        m.sql()
            .query_row(sql, [], |r| r.get::<_, Option<i64>>(0))
            .ok()
            .flatten()
    };
    let id = match stype {
        Some(ElRef {
            id: IdOrNew::Id(id),
            ..
        }) => Some(*id),
        Some(_) => None,
        None => q("SELECT min(id) FROM slab_type WHERE name LIKE 'Gen Flat Roof%'")
            .or_else(|| q("SELECT min(id) FROM slab_type")),
    };
    let t = match id {
        Some(id) => m
            .sql()
            .query_row(
                "SELECT COALESCE(SUM(thickness), 0.0) FROM slab_type_layer WHERE stype=?1",
                [id],
                |r| r.get::<_, f64>(0),
            )
            .unwrap_or(0.0),
        None => ddc_model::standard_slab_type()
            .1
            .iter()
            .map(|l| l.thickness)
            .sum::<f64>(),
    };
    let cos = slope.unwrap_or(0.0).clamp(0.0, 85.0).to_radians().cos();
    t / cos
}

/// One problem of the description: argument path and what is wrong.
pub type Problem = (String, String);

/// A whole scene, every reference resolved; a new level `k` is written as level `-1 - k`
/// until compile creates it.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// New levels: name, elevation.
    pub new_levels: Vec<(String, f64)>,
    /// Existing levels cleared before the scene is written.
    pub replace: Vec<i64>,
    pub slot0: u32,
    pub items: Vec<NewElem>,
    /// Doors of `items` whose leaf and hinge turn over, so that it opens into its room.
    pub flips: Vec<usize>,
}

/// The level id a placeholder stands for, once the new levels exist.
pub fn placeholder(k: usize) -> i64 {
    -1 - k as i64
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lv {
    Old(i64),
    New(usize),
}

impl Lv {
    fn id(self) -> i64 {
        match self {
            Lv::Old(id) => id,
            Lv::New(k) => placeholder(k),
        }
    }
}

struct LevelInfo {
    name: String,
    lv: Lv,
    elevation: f64,
    height: f64,
    replace: bool,
    /// Stairs up to the next level.
    stairs: Vec<Flight>,
}

struct Flight {
    path: String,
    foot: P2,
    toward: P2,
    /// Two flights with a landing: the second to the left, and the flight width; none: straight.
    back: Option<(bool, f64)>,
}

/// A door or a window on room edge `edge`.
struct Opening {
    path: String,
    kind: &'static str,
    edge: usize,
    offset: Option<f64>,
    width: f64,
    height: f64,
    sill: f64,
    /// The leaf opens into the room, hinged at the start of its edge.
    inward: bool,
}

struct Room {
    /// Index in `rooms` of the call.
    idx: usize,
    lv: Lv,
    name: String,
    kind: String,
    polygon: Vec<P2>,
    height: f64,
    openings: Vec<Opening>,
}

/// A wall the scene asks for: from a room edge or given alone.
struct Seg {
    lv: Lv,
    a: P2,
    b: P2,
    height: f64,
}

struct Problems(Vec<Problem>);

impl Problems {
    fn add(&mut self, path: impl Into<String>, why: impl Into<String>) {
        self.0.push((format!("args.{}", path.into()), why.into()));
    }
}

const ROOF_KINDS: &[&str] = &["flat", "gable", "hip"];
/// Roof words a model writes for the three kinds.
const ROOF_NEAR: &[(&str, &str)] = &[
    ("gabled", "gable"),
    ("pitched", "gable"),
    ("saddle", "gable"),
    ("dual pitch", "gable"),
    ("hipped", "hip"),
    ("pyramid", "hip"),
];

fn finite(v: &J) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

fn pair(v: &J) -> Option<P2> {
    match v.as_array()?.as_slice() {
        [x, y] => Some((finite(x)?, finite(y)?)),
        _ => None,
    }
}

fn list<'a>(v: &'a J, path: &str, p: &mut Problems) -> &'a [J] {
    match v {
        J::Null => &[],
        J::Array(a) => a,
        _ => {
            p.add(path, "needs a list");
            &[]
        }
    }
}

fn number(o: &J, k: &str, path: &str, p: &mut Problems) -> Option<f64> {
    match &o[k] {
        J::Null => None,
        v => {
            let n = finite(v);
            if n.is_none() {
                p.add(format!("{path}.{k}"), "needs a number in metres");
            }
            n
        }
    }
}

fn sub(a: P2, b: P2) -> P2 {
    (a.0 - b.0, a.1 - b.1)
}

fn cross(a: P2, b: P2) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn dot(a: P2, b: P2) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn dist(a: P2, b: P2) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn signed_area(p: &[P2]) -> f64 {
    let n = p.len();
    (0..n).map(|i| cross(p[i], p[(i + 1) % n])).sum::<f64>() / 2.0
}

/// Most points of an outline: a bent corridor has one at every facet and wall it meets.
const MOST_POINTS: usize = 400;

/// Why `p` is no closed simple outline, if it is not.
pub fn outline_problem(p: &[P2]) -> Option<String> {
    let n = p.len();
    if !(3..=MOST_POINTS).contains(&n) {
        return Some(format!("needs 3..={MOST_POINTS} [x, y] points in metres"));
    }
    for i in 0..n {
        if dist(p[i], p[(i + 1) % n]) < 0.01 {
            return Some(format!("edge {i} is shorter than 1 cm"));
        }
    }
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (a, b, c, d) = (p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]);
            let (d1, d2) = (cross(sub(b, a), sub(c, a)), cross(sub(b, a), sub(d, a)));
            let (d3, d4) = (cross(sub(d, c), sub(a, c)), cross(sub(d, c), sub(b, c)));
            if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                return Some(format!("edges {i} and {j} cross"));
            }
        }
    }
    (signed_area(p).abs() < 0.5).then(|| "encloses less than 0.5 m²".into())
}

fn ring(o: &J, k: &str, path: &str, p: &mut Problems) -> Option<Vec<P2>> {
    let pts: Option<Vec<P2>> = o[k].as_array().and_then(|a| a.iter().map(pair).collect());
    let Some(pts) = pts else {
        p.add(format!("{path}.{k}"), "needs [[x, y], ...] in metres");
        return None;
    };
    if let Some(why) = outline_problem(&pts) {
        p.add(format!("{path}.{k}"), why);
        return None;
    }
    Some(pts)
}

/// A point inside the outline: the middle of the widest inside span on the horizontal lines
/// half way between neighbouring vertex heights.
pub fn inner_point(p: &[P2]) -> P2 {
    let mut ys: Vec<f64> = p.iter().map(|q| q.1).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < EPS);
    let n = p.len();
    let mut best = (f64::NEG_INFINITY, p[0]);
    for w in ys.windows(2) {
        let y = (w[0] + w[1]) / 2.0;
        let mut xs: Vec<f64> = (0..n)
            .filter_map(|i| {
                let (a, b) = (p[i], p[(i + 1) % n]);
                ((a.1 > y) != (b.1 > y)).then(|| a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0))
            })
            .collect();
        xs.sort_by(f64::total_cmp);
        for s in xs.chunks(2).filter(|c| c.len() == 2) {
            if s[1] - s[0] > best.0 {
                best = (s[1] - s[0], ((s[0] + s[1]) / 2.0, y));
            }
        }
    }
    best.1
}

fn seg_dist(q: P2, a: P2, b: P2) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 {
        (dot(sub(q, a), ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    dist(q, (a.0 + ab.0 * t, a.1 + ab.1 * t))
}

/// Inside the outline or on its edge.
fn covers(p: &[P2], q: P2) -> bool {
    let n = p.len();
    (0..n).any(|i| seg_dist(q, p[i], p[(i + 1) % n]) < 0.05) || strictly_inside(p, q)
}

/// Roofs of the model: id, level, the height of their plane, outline.
fn old_roofs(m: &Model) -> Vec<(i64, i64, f64, Vec<P2>)> {
    let q = "SELECT r.id, r.level, l.elevation + r.offset FROM roof r JOIN level l ON l.id=r.level ORDER BY r.id";
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    let rows: Vec<(i64, i64, f64)> =
        match st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))) {
            Ok(rows) => rows.flatten().collect(),
            Err(_) => return vec![],
        };
    let ring = |id: i64| -> Vec<P2> {
        let Ok(mut st) = m
            .sql()
            .prepare("SELECT x, y FROM roof_vertex WHERE roof=?1 ORDER BY idx")
        else {
            return vec![];
        };
        let pts: Vec<P2> = match st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))) {
            Ok(rows) => rows.flatten().collect(),
            Err(_) => vec![],
        };
        pts
    };
    rows.into_iter()
        .map(|(id, lv, z)| (id, lv, z, ring(id)))
        .filter(|r| r.3.len() >= 3)
        .collect()
}

/// Roofs of the model that new walls rise through (base under the roof plane, top above it, axis
/// under it): id, level, plane height, and whether one of `tops` (plane height, outline) covers
/// it from above, so it takes its place.
pub fn buried_roofs(
    m: &Model,
    walls: &[(f64, f64, P2)],
    tops: &[(f64, Vec<P2>)],
) -> Vec<(i64, i64, f64, bool)> {
    let mut out = vec![];
    for (id, lv, z, ring) in old_roofs(m) {
        let through = walls
            .iter()
            .any(|w| w.0 < z - 0.05 && w.1 > z + 0.05 && covers(&ring, w.2));
        if !through {
            continue;
        }
        // the new roof may overhang: a corner of the old one within 0.6 m of its outline counts
        let over = tops.iter().any(|(tz, top)| {
            *tz > z + 0.05
                && ring.iter().all(|q| {
                    covers(top, *q)
                        || (0..top.len())
                            .any(|i| seg_dist(*q, top[i], top[(i + 1) % top.len()]) < 0.6)
                })
        });
        out.push((id, lv, z, over));
    }
    out
}

/// Whether the ray from `p` along `d` crosses the segment `a`-`b`.
fn ray_hits(p: P2, d: P2, a: P2, b: P2) -> bool {
    let e = sub(b, a);
    let den = cross(d, e);
    if den.abs() < 1e-12 {
        return false;
    }
    let ap = sub(a, p);
    let (t, u) = (cross(ap, e) / den, cross(ap, d) / den);
    t > 1e-6 && (-1e-9..=1.0 + 1e-9).contains(&u)
}

/// What a copy up leaves wrong, for its reply: doors of copied outer walls above the lowest
/// storey that open into the air (an entrance copied up), and roofs the copied walls rise
/// through or stand on. `wall_from`, `opening_from`: the highest ids before the copy.
pub fn copy_up_notes(m: &Model, wall_from: i64, opening_from: i64) -> Vec<String> {
    // (id, level, a, b, base z, top z, curved)
    type W = (i64, i64, P2, P2, f64, f64, bool);
    let q = "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, l.elevation + w.base_offset, l.elevation + w.base_offset + w.height, COALESCE(w.bulge, 0)<>0 \
             FROM wall w JOIN level l ON l.id=w.level";
    let walls: Vec<W> = match m.sql().prepare(q) {
        Ok(mut st) => {
            let rows = st.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    (r.get(2)?, r.get(3)?),
                    (r.get(4)?, r.get(5)?),
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            });
            let all: Vec<W> = rows.map(|r| r.flatten().collect()).unwrap_or_default();
            all
        }
        Err(_) => return vec![],
    };
    // the ground: the lowest wall base, a basement below 0 aside
    let Some(lowest) = walls
        .iter()
        .map(|w| w.4)
        .min_by(f64::total_cmp)
        .map(|z| z.max(0.0))
    else {
        return vec![];
    };
    let slabs = |level: i64| -> Vec<Vec<P2>> {
        let ids: Vec<i64> = match m.sql().prepare("SELECT id FROM slab WHERE level=?1") {
            Ok(mut st) => {
                let v: Vec<i64> = st
                    .query_map([level], |r| r.get(0))
                    .map(|r| r.flatten().collect())
                    .unwrap_or_default();
                v
            }
            Err(_) => vec![],
        };
        let ring = |id: i64| -> Vec<P2> {
            match m
                .sql()
                .prepare("SELECT x, y FROM slab_vertex WHERE slab=?1 AND ring=0 ORDER BY idx")
            {
                Ok(mut st) => {
                    let v: Vec<P2> = st
                        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
                        .map(|r| r.flatten().collect())
                        .unwrap_or_default();
                    v
                }
                Err(_) => vec![],
            }
        };
        ids.into_iter().map(ring).filter(|r| r.len() >= 3).collect()
    };
    let mut out = vec![];
    let doors: Vec<(i64, i64)> = match m.sql().prepare(
        "SELECT id, wall FROM opening WHERE id>?1 AND lower(kind) LIKE '%door%' ORDER BY id",
    ) {
        Ok(mut st) => {
            let v: Vec<(i64, i64)> = st
                .query_map([opening_from], |r| Ok((r.get(0)?, r.get(1)?)))
                .map(|r| r.flatten().collect())
                .unwrap_or_default();
            v
        }
        Err(_) => vec![],
    };
    let names = levels(m).unwrap_or_default();
    let name = |lv: i64| {
        names
            .iter()
            .find(|l| l.0 == lv)
            .map_or(format!("level:{lv}"), |l| l.1.clone())
    };
    for (door, wall) in doors {
        // a door in a curved wall has no straight normal: not judged
        let Some(w) = walls.iter().find(|w| w.0 == wall && !w.6) else {
            continue;
        };
        if w.4 < lowest + 0.5 {
            continue;
        }
        let l = dist(w.2, w.3).max(EPS);
        let n = (-(w.3 .1 - w.2 .1) / l, (w.3 .0 - w.2 .0) / l);
        let mid = ((w.2 .0 + w.3 .0) / 2.0, (w.2 .1 + w.3 .1) / 2.0);
        let floors = slabs(w.1);
        let into_air = [n, (-n.0, -n.1)].into_iter().any(|d| {
            let p = (mid.0 + d.0 * 0.3, mid.1 + d.1 * 0.3);
            let outside = !walls
                .iter()
                .any(|o| o.0 != w.0 && o.1 == w.1 && ray_hits(p, d, o.2, o.3));
            outside && !floors.iter().any(|f| covers(f, p))
        });
        if into_air {
            out.push(format!(
                "door:{door} on {:?} opens into the air from an outer wall above the ground floor: delete it or make it a window",
                name(w.1)
            ));
        }
    }
    for (id, lv, z, ring) in old_roofs(m) {
        let hit = walls.iter().filter(|w| w.0 > wall_from && !w.6).find(|w| {
            let mid = ((w.2 .0 + w.3 .0) / 2.0, (w.2 .1 + w.3 .1) / 2.0);
            w.4 - 0.05 <= z && z < w.5 - 0.05 && covers(&ring, mid)
        });
        if let Some(w) = hit {
            out.push(format!(
                "roof:{id} on {:?} stands at {z:.2} m inside the copied walls (up to {:.2} m): raise its offset onto them or delete it",
                name(lv),
                w.5
            ));
        }
    }
    out
}

/// The scene's walls (base, top, middle of the axis) and roofs (plane height, outline), once
/// every level has its elevation.
pub fn walls_and_roofs(
    items: &[NewElem],
    elevation: impl Fn(i64) -> f64,
) -> (Vec<(f64, f64, P2)>, Vec<(f64, Vec<P2>)>) {
    let mut walls = vec![];
    let mut roofs = vec![];
    for e in items {
        match e {
            NewElem::Wall {
                level,
                a,
                b,
                base_offset,
                height,
                ..
            } => {
                let z = elevation(*level) + base_offset;
                walls.push((z, z + height, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)));
            }
            NewElem::Roof {
                level,
                offset,
                ring,
                ..
            } => roofs.push((elevation(*level) + offset, ring.clone())),
            _ => {}
        }
    }
    (walls, roofs)
}

/// Inside the outline and more than `ON_LINE` away from its edges.
fn strictly_inside(p: &[P2], q: P2) -> bool {
    let n = p.len();
    if (0..n).any(|i| seg_dist(q, p[i], p[(i + 1) % n]) < ON_LINE) {
        return false;
    }
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (p[i], p[(i + 1) % n]);
        if (a.1 > q.1) != (b.1 > q.1) && q.0 < a.0 + (q.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            inside = !inside;
        }
    }
    inside
}

/// Whether two outlines share area, not only edges or corners: an edge of one crosses an edge
/// of the other, a corner lies inside the other, or a cell of the grid through both outlines'
/// corners lies inside both (outlines that run along each other's edges).
fn overlap(a: &[P2], b: &[P2]) -> bool {
    let bounds = |p: &[P2]| {
        p.iter()
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, q| {
                [r[0].min(q.0), r[1].min(q.1), r[2].max(q.0), r[3].max(q.1)]
            })
    };
    let (ba, bb) = (bounds(a), bounds(b));
    let lo = (ba[0].max(bb[0]), ba[1].max(bb[1]));
    let hi = (ba[2].min(bb[2]), ba[3].min(bb[3]));
    if hi.0 - lo.0 < 2.0 * ON_LINE || hi.1 - lo.1 < 2.0 * ON_LINE {
        return false;
    }
    let side = |x: f64| {
        if x > EPS {
            1
        } else if x < -EPS {
            -1
        } else {
            0
        }
    };
    for i in 0..a.len() {
        let (p, q) = (a[i], a[(i + 1) % a.len()]);
        for j in 0..b.len() {
            let (r, s) = (b[j], b[(j + 1) % b.len()]);
            let (d1, d2) = (
                side(cross(sub(q, p), sub(r, p))),
                side(cross(sub(q, p), sub(s, p))),
            );
            let (d3, d4) = (
                side(cross(sub(s, r), sub(p, r))),
                side(cross(sub(s, r), sub(q, r))),
            );
            if d1 * d2 < 0 && d3 * d4 < 0 {
                return true;
            }
        }
    }
    if a.iter().any(|q| strictly_inside(b, *q)) || b.iter().any(|q| strictly_inside(a, *q)) {
        return true;
    }
    let cuts = |along_x: bool, lo: f64, hi: f64| {
        let k = |q: &P2| if along_x { q.0 } else { q.1 };
        let mut v: Vec<f64> = a
            .iter()
            .chain(b)
            .map(k)
            .filter(|x| *x > lo && *x < hi)
            .chain([lo, hi])
            .collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|x, y| (*x - *y).abs() < 2.0 * ON_LINE);
        v.windows(2)
            .map(|w| (w[0] + w[1]) / 2.0)
            .collect::<Vec<f64>>()
    };
    let (xs, ys) = (cuts(true, lo.0, hi.0), cuts(false, lo.1, hi.1));
    xs.iter().any(|x| {
        ys.iter()
            .any(|y| strictly_inside(a, (*x, *y)) && strictly_inside(b, (*x, *y)))
    })
}

/// One line of walls on a level: direction `u` (canonical sign) and its offset.
struct Line {
    lv: Lv,
    u: P2,
    c: f64,
    /// Pieces along the line, `t0 < t1`: a new wall (index into the scene's walls) or an
    /// existing wall (id, `t` of its start point).
    pieces: Vec<(f64, f64, Piece)>,
}

#[derive(Clone, Copy, Debug)]
enum Piece {
    New(usize),
    Old(i64, f64),
}

fn canonical(a: P2, b: P2) -> P2 {
    let l = dist(a, b);
    let u = ((b.0 - a.0) / l, (b.1 - a.1) / l);
    if u.0 < -EPS || (u.0.abs() <= EPS && u.1 < 0.0) {
        (-u.0, -u.1)
    } else {
        u
    }
}

fn on_line(u: P2, c: f64, q: P2) -> bool {
    (cross(u, q) - c).abs() < ON_LINE
}

/// The walls of every line: scene segments united, cut where any scene wall ends on them,
/// less what existing walls of a merged level already cover. New walls are pushed to `walls`
/// as (level, a, b, height).
fn lines_of(
    segs: &[Seg],
    old: &[(Lv, i64, P2, P2)],
    walls: &mut Vec<(Lv, P2, P2, f64)>,
) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![];
    let mut members: Vec<Vec<usize>> = vec![];
    for (i, s) in segs.iter().enumerate() {
        let u = canonical(s.a, s.b);
        let c = cross(u, s.a);
        match lines
            .iter()
            .position(|l| l.lv == s.lv && cross(l.u, u).abs() < 1e-6 && (l.c - c).abs() < ON_LINE)
        {
            Some(k) => members[k].push(i),
            None => {
                lines.push(Line {
                    lv: s.lv,
                    u,
                    c,
                    pieces: vec![],
                });
                members.push(vec![i]);
            }
        }
    }
    for (line, idx) in lines.iter_mut().zip(&members) {
        let (u, c) = (line.u, line.c);
        let t = |q: P2| dot(q, u);
        let at = |t: f64| (u.0 * t - u.1 * c, u.1 * t + u.0 * c);
        let mut spans: Vec<(f64, f64, f64)> = idx
            .iter()
            .map(|&i| {
                let (a, b) = (t(segs[i].a), t(segs[i].b));
                (a.min(b), a.max(b), segs[i].height)
            })
            .collect();
        spans.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut cuts: Vec<f64> = segs
            .iter()
            .filter(|s| s.lv == line.lv)
            .flat_map(|s| [s.a, s.b])
            .filter(|q| on_line(u, c, *q))
            .map(t)
            .collect();
        let covered: Vec<(f64, f64, i64, f64)> = old
            .iter()
            .filter(|w| w.0 == line.lv && on_line(u, c, w.2) && on_line(u, c, w.3))
            .map(|w| (t(w.2).min(t(w.3)), t(w.2).max(t(w.3)), w.1, t(w.2)))
            .collect();
        cuts.extend(covered.iter().flat_map(|w| [w.0, w.1]));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        // united spans with the tallest height over them
        let mut united: Vec<(f64, f64, f64)> = vec![];
        for s in spans {
            match united.last_mut() {
                Some(l) if s.0 <= l.1 + 0.01 => {
                    l.1 = l.1.max(s.1);
                    l.2 = l.2.max(s.2);
                }
                _ => united.push(s),
            }
        }
        for (t0, t1, h) in united {
            let mut stops: Vec<f64> = vec![t0];
            stops.extend(
                cuts.iter()
                    .copied()
                    .filter(|x| *x > t0 + 0.01 && *x < t1 - 0.01),
            );
            stops.push(t1);
            for w in stops.windows(2) {
                let mid = (w[0] + w[1]) / 2.0;
                if let Some(o) = covered.iter().find(|o| o.0 <= mid && mid <= o.1) {
                    line.pieces.push((o.0, o.1, Piece::Old(o.2, o.3)));
                    continue;
                }
                walls.push((line.lv, at(w[0]), at(w[1]), h));
                line.pieces.push((w[0], w[1], Piece::New(walls.len() - 1)));
            }
        }
        line.pieces.sort_by(|x, y| x.0.total_cmp(&y.0));
        line.pieces
            .dedup_by(|x, y| (x.0 - y.0).abs() < EPS && (x.1 - y.1).abs() < EPS);
    }
    lines
}

/// Room numbers taken on a level.
fn numbers(m: &Model, level: i64) -> Vec<String> {
    let q = "SELECT number FROM room WHERE level=?1";
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    st.query_map([level], |r| r.get(0))
        .map(|r| r.flatten().collect())
        .unwrap_or_default()
}

fn names_of(m: &Model, sql: &str, level: i64) -> Vec<String> {
    let Ok(mut st) = m.sql().prepare(sql) else {
        return vec![];
    };
    st.query_map([level], |r| r.get(0))
        .map(|r| r.flatten().collect())
        .unwrap_or_default()
}

/// Rooms on a level: id, name, point and the sketched outline when there is one.
fn old_rooms(m: &Model, level: i64) -> Vec<(i64, String, P2, Option<Vec<P2>>)> {
    let q = "SELECT id, COALESCE(name, ''), px, py FROM room WHERE level=?1 ORDER BY id";
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    let rows: Vec<(i64, String, P2)> = st
        .query_map([level], |r| {
            Ok((r.get(0)?, r.get(1)?, (r.get(2)?, r.get(3)?)))
        })
        .map(|r| r.flatten().collect())
        .unwrap_or_default();
    rows.into_iter()
        .map(|(id, name, at)| (id, name, at, m.room_outline(id).ok().flatten()))
        .collect()
}

fn old_walls(m: &Model, level: i64) -> Vec<(i64, P2, P2)> {
    let q =
        "SELECT id, ax, ay, bx, by FROM wall WHERE level=?1 AND COALESCE(bulge, 0)=0 ORDER BY id";
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    st.query_map([level], |r| {
        Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?)))
    })
    .map(|r| r.flatten().collect())
    .unwrap_or_default()
}

/// The comp type of a family named `name` (its first type), or of a type of that name.
fn comp_type(m: &Model, name: &str) -> Option<i64> {
    let q = "SELECT t.id FROM comp_type t JOIN comp_family f ON f.id=t.family \
             WHERE lower(f.name)=lower(?1) OR lower(t.name)=lower(?1) ORDER BY t.id LIMIT 1";
    m.sql().query_row(q, [name.trim()], |r| r.get(0)).ok()
}

fn opening_list(
    o: &J,
    key: &str,
    kind: &'static str,
    path: &str,
    poly: Option<&[P2]>,
    p: &mut Problems,
) -> Vec<Opening> {
    let (w0, h0, s0) = if kind == "door" {
        (0.9, 2.1, 0.0)
    } else {
        (1.2, 1.4, 0.9)
    };
    let mut out = vec![];
    for (i, d) in list(&o[key], &format!("{path}.{key}"), p)
        .iter()
        .enumerate()
    {
        let path = format!("{path}.{key}[{i}]");
        let edge = d["edge"].as_u64().map(|e| e as usize);
        let n = poly.map_or(usize::MAX, <[P2]>::len);
        let Some(edge) = edge.filter(|e| *e < n) else {
            let most = if n == usize::MAX {
                "the outline's".to_string()
            } else {
                format!("0..={}", n - 1)
            };
            p.add(
                format!("{path}.edge"),
                format!("needs a room edge index, {most}"),
            );
            continue;
        };
        let width = number(d, "width", &path, p).unwrap_or(w0);
        let height = number(d, "height", &path, p).unwrap_or(h0);
        let sill = number(d, "sill", &path, p).unwrap_or(s0);
        if !(0.3..=6.0).contains(&width) {
            p.add(format!("{path}.width"), "needs 0.3..=6 metres");
        }
        if !(0.3..=6.0).contains(&height) {
            p.add(format!("{path}.height"), "needs 0.3..=6 metres");
        }
        if sill < 0.0 {
            p.add(format!("{path}.sill"), "needs 0 or more metres");
        }
        let offset = number(d, "offset", &path, p);
        let inward = d["swing"] == "in";
        out.push(Opening {
            path,
            kind,
            edge,
            offset,
            width,
            height,
            sill,
            inward,
        });
    }
    out
}

/// Reads and checks the whole description against the model as it stands; every problem is
/// returned, nothing is written.
pub fn scene_of(c: &Core, a: &J, slot0: u32) -> Result<Scene, Vec<Problem>> {
    read_scene(c, a, slot0).map(|r| r.0)
}

/// The scene and what it still lacks ([`lacks`]), or every problem of the description.
fn read_scene(c: &Core, a: &J, slot0: u32) -> Result<(Scene, Vec<String>), Vec<Problem>> {
    let m = &c.ed.model;
    let mut p = Problems(vec![]);
    let all = levels(m).map_err(|e| vec![("args".to_string(), e.to_string())])?;
    // levels: existing by name, the rest new
    let mut infos: Vec<LevelInfo> = vec![];
    let mut new_levels: Vec<(String, f64)> = vec![];
    for (i, l) in list(&a["levels"], "levels", &mut p).iter().enumerate() {
        let path = format!("levels[{i}]");
        let Some(name) = l["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= 80)
        else {
            p.add(format!("{path}.name"), "needs a name of 1..=80 characters");
            continue;
        };
        if infos.iter().any(|x| x.name == name) {
            p.add(
                format!("{path}.name"),
                format!("level {name:?} is given twice"),
            );
            continue;
        }
        let mode = l["mode"]
            .as_str()
            .map(|s| super::modify_cmds::word_of(s, &["merge", "replace"], &[("add", "merge")]));
        let replace = match mode {
            None | Some(Some("merge")) => false,
            Some(Some(_)) => true,
            Some(None) => {
                p.add(format!("{path}.mode"), "needs merge or replace");
                false
            }
        };
        let z = number(l, "elevation", &path, &mut p);
        let height = number(l, "height", &path, &mut p);
        if height.is_some_and(|h| !(h > 0.0 && h <= 30.0)) {
            p.add(
                format!("{path}.height"),
                "needs above 0 and up to 30 metres",
            );
        }
        let (lv, elevation) = match all.iter().find(|x| x.1 == name) {
            Some(x) => {
                if z.is_some_and(|z| (z - x.2).abs() > 1e-6) {
                    p.add(
                        format!("{path}.elevation"),
                        format!("level {name:?} stands at {} m; edit_level moves it", x.2),
                    );
                }
                if replace {
                    match cannot_clear(m, x.0) {
                        Ok(None) => {}
                        Ok(Some(why)) => p.add(format!("{path}.mode"), why),
                        Err(e) => p.add(format!("{path}.mode"), e.to_string()),
                    }
                }
                (Lv::Old(x.0), x.2)
            }
            None => {
                let Some(z) = z else {
                    p.add(
                        format!("{path}.elevation"),
                        format!("level {name:?} is new: give its elevation in metres"),
                    );
                    continue;
                };
                if replace {
                    p.add(
                        format!("{path}.mode"),
                        format!("level {name:?} does not exist: replace needs an existing level"),
                    );
                }
                new_levels.push((name.to_string(), z));
                (Lv::New(new_levels.len() - 1), z)
            }
        };
        let mut stairs: Vec<Flight> = vec![];
        for (j, s) in l["stairs"].as_array().into_iter().flatten().enumerate() {
            let path = format!("{path}.stairs[{j}]");
            match (pair(&s["at"]), pair(&s["dir"]), finite(&s["width"])) {
                (Some(foot), Some(d), Some(w)) if w > 0.0 && d != (0.0, 0.0) => {
                    stairs.push(Flight {
                        path,
                        foot,
                        toward: (foot.0 + d.0, foot.1 + d.1),
                        back: Some((s["left"] == true, w)),
                    });
                }
                _ => p.add(path, "needs at [x, y], dir [x, y] and width in metres"),
            }
        }
        let stair = match &l["stair"] {
            J::Null => None,
            v => match v
                .as_array()
                .map(|a| a.iter().filter_map(finite).collect::<Vec<f64>>())
                .as_deref()
            {
                Some(&[x0, y0, x1, y1]) if dist((x0, y0), (x1, y1)) >= 0.5 => {
                    Some(((x0, y0), (x1, y1)))
                }
                _ => {
                    p.add(format!("{path}.stair"), "needs [x0, y0, x1, y1] in metres: the foot of the stair, then a point 0.5 m or more along its climb");
                    None
                }
            },
        };
        stairs.extend(stair.map(|(foot, toward)| Flight {
            path: format!("{path}.stair"),
            foot,
            toward,
            back: None,
        }));
        infos.push(LevelInfo {
            name: name.to_string(),
            lv,
            elevation,
            height: height.unwrap_or(0.0),
            replace,
            stairs,
        });
    }
    // storey heights: given, else up to the next level above, else the default
    let zs: Vec<f64> = all
        .iter()
        .map(|l| l.2)
        .chain(infos.iter().map(|l| l.elevation))
        .collect();
    for l in infos.iter_mut().filter(|l| l.height <= 0.0) {
        let next = zs
            .iter()
            .copied()
            .filter(|z| *z > l.elevation + 1e-6)
            .fold(f64::INFINITY, f64::min);
        l.height = if next.is_finite() {
            next - l.elevation
        } else {
            STOREY
        };
    }
    let default_lv = if infos.len() == 1 { Some(0) } else { None };
    let view_level = c.view.level;
    let level_of = |o: &J, k: &str, path: &str, p: &mut Problems| -> Option<(Lv, f64)> {
        match o[k].as_str().map(str::trim) {
            None if o[k].is_null() => match default_lv {
                Some(i) => Some((infos[i].lv, infos[i].height)),
                None => {
                    let z = all.iter().find(|l| l.0 == view_level).map_or(0.0, |l| l.2);
                    let next = zs
                        .iter()
                        .copied()
                        .filter(|x| *x > z + 1e-6)
                        .fold(f64::INFINITY, f64::min);
                    Some((
                        Lv::Old(view_level),
                        if next.is_finite() { next - z } else { STOREY },
                    ))
                }
            },
            Some(s) => {
                if let Some(l) = infos.iter().find(|l| l.name == s) {
                    return Some((l.lv, l.height));
                }
                if let Some(l) = all.iter().find(|l| l.1 == s) {
                    let next = zs
                        .iter()
                        .copied()
                        .filter(|x| *x > l.2 + 1e-6)
                        .fold(f64::INFINITY, f64::min);
                    return Some((
                        Lv::Old(l.0),
                        if next.is_finite() { next - l.2 } else { STOREY },
                    ));
                }
                p.add(
                    format!("{path}.{k}"),
                    format!("no level {s:?}: name one of levels or of the model"),
                );
                None
            }
            None => {
                p.add(format!("{path}.{k}"), "needs a level name");
                None
            }
        }
    };
    let replaced: HashSet<i64> = infos
        .iter()
        .filter(|l| l.replace)
        .filter_map(|l| {
            if let Lv::Old(id) = l.lv {
                Some(id)
            } else {
                None
            }
        })
        .collect();
    let mut items: Vec<NewElem> = vec![];
    // grids
    let mut grids = vec![];
    let taken: Vec<String> = m
        .grids()
        .map(|g| g.into_iter().map(|g| g.name).collect())
        .unwrap_or_default();
    for (i, g) in list(&a["grids"], "grids", &mut p).iter().enumerate() {
        let path = format!("grids[{i}]");
        let name = g["name"]
            .as_str()
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if name.is_empty()
            || taken.contains(&name)
            || grids
                .iter()
                .any(|x: &NewElem| matches!(x, NewElem::Grid { name: n, .. } if *n == name))
        {
            p.add(
                format!("{path}.name"),
                format!("needs a free grid name; {name:?} is empty or taken"),
            );
        }
        match (pair(&g["a"]), pair(&g["b"])) {
            (Some(a), Some(b)) if dist(a, b) > 0.1 => grids.push(NewElem::Grid { name, a, b }),
            _ => p.add(
                format!("{path}.b"),
                "needs a and b [x, y] in metres, 0.1 m or more apart",
            ),
        }
    }
    // rooms and walls
    let mut rooms: Vec<Room> = vec![];
    let mut segs: Vec<Seg> = vec![];
    for (i, r) in list(&a["rooms"], "rooms", &mut p).iter().enumerate() {
        let path = format!("rooms[{i}]");
        let lv = level_of(r, "level", &path, &mut p);
        let poly = ring(r, "polygon", &path, &mut p);
        let height = number(r, "height", &path, &mut p);
        if height.is_some_and(|h| !(h > 0.0 && h <= 30.0)) {
            p.add(
                format!("{path}.height"),
                "needs above 0 and up to 30 metres",
            );
        }
        let kind = super::gen_import::kind_arg(r, "use").unwrap_or_else(|e| {
            p.add(
                format!("{path}.use"),
                e.trim_start_matches("use: ").to_string(),
            );
            String::new()
        });
        let name = match &r["name"] {
            J::Null => String::new(),
            v => match v
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 80)
            {
                Some(s) => s.to_string(),
                None => {
                    p.add(format!("{path}.name"), "needs a name of 1..=80 characters");
                    String::new()
                }
            },
        };
        let mut openings = opening_list(r, "doors", "door", &path, poly.as_deref(), &mut p);
        openings.extend(opening_list(
            r,
            "windows",
            "window",
            &path,
            poly.as_deref(),
            &mut p,
        ));
        let (Some((lv, storey)), Some(polygon)) = (lv, poly) else {
            continue;
        };
        if !name.is_empty() {
            if let Lv::Old(id) = lv {
                let held = names_of(m, "SELECT name FROM room WHERE level=?1", id);
                if !replaced.contains(&id) && held.iter().any(|h| h.trim() == name) {
                    p.add(format!("{path}.name"), format!("room {name:?} is on that level already: replace the level or give another name"));
                }
            }
            if rooms.iter().any(|x| x.lv == lv && x.name == name) {
                p.add(
                    format!("{path}.name"),
                    format!("room {name:?} is given twice on one level"),
                );
            }
        }
        let height = height.unwrap_or(storey);
        let n = polygon.len();
        for k in 0..n {
            segs.push(Seg {
                lv,
                a: polygon[k],
                b: polygon[(k + 1) % n],
                height,
            });
        }
        for o in &openings {
            if o.sill + o.height > height + EPS {
                p.add(
                    format!("{}.height", o.path),
                    format!(
                        "its top at {:.2} m is above the {height:.2} m walls",
                        o.sill + o.height
                    ),
                );
            }
        }
        rooms.push(Room {
            idx: i,
            lv,
            name,
            kind,
            polygon,
            height,
            openings,
        });
    }
    for (j, b) in rooms.iter().enumerate() {
        for a in &rooms[..j] {
            if a.lv == b.lv && overlap(&a.polygon, &b.polygon) {
                let why = format!(
                    "overlaps rooms[{}] on its level: neighbours share an edge and never overlap; move an edge, or split the larger room around the smaller one",
                    a.idx
                );
                p.add(format!("rooms[{}].polygon", b.idx), why);
            }
        }
    }
    // rooms already on a merged level: by their sketched outline, else by their point
    for r in &rooms {
        let Lv::Old(id) = r.lv else { continue };
        if replaced.contains(&id) {
            continue;
        }
        for (rid, name, at, outline) in old_rooms(m, id) {
            let hit = match &outline {
                Some(o) => overlap(&r.polygon, o),
                None => strictly_inside(&r.polygon, at),
            };
            if hit {
                let why = format!(
                    "overlaps room {name:?} (room:{rid}) already on the level: share its edge instead, or replace the level"
                );
                p.add(format!("rooms[{}].polygon", r.idx), why);
            }
        }
    }
    for (i, w) in list(&a["walls"], "walls", &mut p).iter().enumerate() {
        let path = format!("walls[{i}]");
        let lv = level_of(w, "level", &path, &mut p);
        let height = number(w, "height", &path, &mut p);
        let ends = match (pair(&w["a"]), pair(&w["b"])) {
            (Some(a), Some(b)) if dist(a, b) >= 0.1 => Some((a, b)),
            _ => {
                p.add(
                    format!("{path}.b"),
                    "needs a and b [x, y] in metres, 0.1 m or more apart",
                );
                None
            }
        };
        if let (Some((lv, storey)), Some((a, b))) = (lv, ends) {
            segs.push(Seg {
                lv,
                a,
                b,
                height: height.filter(|h| *h > 0.0).unwrap_or(storey),
            });
        }
    }
    let mut old: Vec<(Lv, i64, P2, P2)> = vec![];
    let used: HashSet<i64> = segs
        .iter()
        .filter_map(|s| {
            if let Lv::Old(id) = s.lv {
                Some(id)
            } else {
                None
            }
        })
        .collect();
    for id in used.iter().filter(|id| !replaced.contains(id)) {
        old.extend(
            old_walls(m, *id)
                .into_iter()
                .map(|w| (Lv::Old(*id), w.0, w.1, w.2)),
        );
    }
    let mut walls: Vec<(Lv, P2, P2, f64)> = vec![];
    let lines = lines_of(&segs, &old, &mut walls);
    items.extend(walls.iter().map(|w| NewElem::Wall {
        level: w.0.id(),
        a: w.1,
        b: w.2,
        bulge: 0.0,
        base_offset: 0.0,
        height: w.3,
        wtype: None,
    }));
    // openings: each on the one wall piece that holds it whole, none overlapping
    let mut placed: Vec<(String, f64, f64, String)> = vec![];
    let mut doors: Vec<(Lv, P2, P2)> = vec![];
    let mut flips: Vec<usize> = vec![];
    for r in &rooms {
        let n = r.polygon.len();
        for o in &r.openings {
            let (s, e) = (r.polygon[o.edge], r.polygon[(o.edge + 1) % n]);
            let len = dist(s, e);
            let (lo, hi) = (
                END_CLEARANCE + o.width / 2.0,
                len - END_CLEARANCE - o.width / 2.0,
            );
            // a centre a few centimetres too near a corner is moved in: the person meant that door
            let centre = match o.offset {
                Some(c) if hi >= lo && c >= lo - NUDGE && c <= hi + NUDGE => c.clamp(lo, hi),
                Some(c) => c,
                None => len / 2.0,
            };
            if centre < lo - EPS || centre > hi + EPS {
                let why = if hi < lo {
                    format!(
                        "a {:.2} m {} needs an edge of {:.2} m, edge {} is {len:.2} m",
                        o.width,
                        o.kind,
                        o.width + 2.0 * END_CLEARANCE,
                        o.edge
                    )
                } else {
                    format!(
                        "centre {centre:.2} m is off edge {} ({len:.2} m): give {lo:.2}..={hi:.2}",
                        o.edge
                    )
                };
                p.add(format!("{}.offset", o.path), why);
                continue;
            }
            let d = ((e.0 - s.0) / len, (e.1 - s.1) / len);
            let q0 = (
                s.0 + d.0 * (centre - o.width / 2.0),
                s.1 + d.1 * (centre - o.width / 2.0),
            );
            let q1 = (
                s.0 + d.0 * (centre + o.width / 2.0),
                s.1 + d.1 * (centre + o.width / 2.0),
            );
            let ends = |l: &Line| {
                (
                    dot(q0, l.u).min(dot(q1, l.u)),
                    dot(q0, l.u).max(dot(q1, l.u)),
                )
            };
            let near: Vec<&Line> = lines
                .iter()
                .filter(|l| l.lv == r.lv && on_line(l.u, l.c, q0) && on_line(l.u, l.c, q1))
                .collect();
            // two walls may run almost in line: the one that holds the opening is meant
            let holds = |l: &&Line| {
                l.pieces
                    .iter()
                    .any(|pc| pc.0 <= ends(l).0 + EPS && ends(l).1 <= pc.1 + EPS)
            };
            let Some(line) = near.iter().copied().find(holds).or(near.first().copied()) else {
                let why = format!(
                    "no wall holds it: edge {} runs off the wall line it joins; align its ends",
                    o.edge
                );
                p.add(format!("{}.edge", o.path), why);
                continue;
            };
            let (t0, t1) = ends(line);
            let Some(piece) = line
                .pieces
                .iter()
                .find(|pc| pc.0 <= t0 + EPS && t1 <= pc.1 + EPS)
            else {
                p.add(
                    format!("{}.offset", o.path),
                    "it spans the joint of two walls: move it along the edge",
                );
                continue;
            };
            let (wall, host, along) = match piece.2 {
                Piece::New(k) => (
                    ElRef {
                        cat: "wall".into(),
                        id: IdOrNew::New(slot0 + k as u32),
                    },
                    format!("n{k}"),
                    t0 - piece.0,
                ),
                Piece::Old(id, ta) => (
                    ElRef {
                        cat: "wall".into(),
                        id: IdOrNew::Id(id),
                    },
                    format!("{id}"),
                    (t0 - ta).abs().min((t1 - ta).abs()),
                ),
            };
            if along < END_CLEARANCE - EPS
                || along + o.width > (piece.1 - piece.0) - END_CLEARANCE + EPS
            {
                p.add(
                    format!("{}.offset", o.path),
                    "it is too close to the end of its wall",
                );
                continue;
            }
            if let Some(other) = placed
                .iter()
                .find(|x| x.0 == host && along < x.2 - EPS && x.1 < along + o.width - EPS)
            {
                p.add(
                    format!("{}.offset", o.path),
                    format!("it overlaps {} on the same wall", other.3),
                );
                continue;
            }
            placed.push((host, along, along + o.width, o.path.clone()));
            if o.kind == "door" {
                doors.push((r.lv, q0, q1));
            }
            // a leaf opens left of its wall and hangs at the lower end; an outline runs with its room on the left
            if o.inward && matches!(piece.2, Piece::New(_)) && dot(d, line.u) < 0.0 {
                flips.push(items.len());
            }
            items.push(NewElem::Opening {
                wall,
                along,
                width: o.width,
                height: o.height,
                sill: o.sill,
                kind: o.kind.to_string(),
            });
        }
    }
    // floors
    let mut floored: Vec<Lv> = vec![];
    for (i, s) in list(&a["slabs"], "slabs", &mut p).iter().enumerate() {
        let path = format!("slabs[{i}]");
        let lv = level_of(s, "level", &path, &mut p);
        let outer = ring(s, "polygon", &path, &mut p);
        let offset = number(s, "offset", &path, &mut p).unwrap_or(0.0);
        if let (Some((lv, _)), Some(outer)) = (lv, outer) {
            floored.push(lv);
            items.push(NewElem::Slab {
                level: lv.id(),
                stype: None,
                offset,
                outer,
                holes: vec![],
            });
        }
    }
    // stairs: each up to the next level above, the scene's or the model's
    let mut joined: Vec<(f64, f64)> = vec![];
    for (l, f) in infos
        .iter()
        .flat_map(|l| l.stairs.iter().map(move |f| (l, f)))
    {
        let (foot, toward, path) = (f.foot, f.toward, f.path.clone());
        let above = infos
            .iter()
            .map(|x| (x.lv, x.elevation))
            .chain(
                all.iter()
                    .filter(|x| !infos.iter().any(|y| y.lv == Lv::Old(x.0)))
                    .map(|x| (Lv::Old(x.0), x.2)),
            )
            .filter(|x| x.1 > l.elevation + EPS)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((top, z1)) = above else {
            p.add(
                path,
                format!(
                    "no level above {:?} for the stair to climb to: add one to levels",
                    l.name
                ),
            );
            continue;
        };
        let angle = (toward.1 - foot.1).atan2(toward.0 - foot.0);
        let mut spec = m.country_stair(l.lv.id(), top.id(), foot, angle);
        if let Some((left, width)) = f.back {
            spec.shape = ddc_geom::stair::Shape::U {
                left,
                first: None,
                gap: 0.1,
            };
            spec.width = width;
            spec.landing = width.max(1.0);
            spec.max_riser = spec.max_riser.min(0.17);
        }
        let def = ddc_geom::stair::StairDef {
            origin: ddc_geom::math::v2(foot.0, foot.1),
            angle,
            base_z: l.elevation,
            height: z1 - l.elevation,
            width: spec.width,
            max_riser: spec.max_riser,
            tread: spec.tread,
            landing: spec.landing,
            thickness: spec.thickness,
            stringer: spec.stringer,
            shape: spec.shape,
        };
        if let Err(e) = def.layout() {
            p.add(
                path,
                format!("the stair does not work up to the next level: {e:?}"),
            );
            continue;
        }
        // the create step cuts the stair's well in the floor above, as the stair tool does
        joined.push((l.elevation, z1));
        items.push(NewElem::GenStair {
            level: l.lv.id(),
            top_level: top.id(),
            top_offset: 0.0,
            origin: foot,
            angle,
            shape: spec.shape,
            width: spec.width,
            max_riser: spec.max_riser,
            landing: spec.landing,
        });
    }
    for (i, s) in list(&a["shafts"], "shafts", &mut p).iter().enumerate() {
        let path = format!("shafts[{i}]");
        let (lv, top) = (
            level_of(s, "level", &path, &mut p),
            level_of(s, "top_level", &path, &mut p),
        );
        if let (Some((lv, _)), Some((top, _)), Some(ring)) =
            (lv, top, ring(s, "polygon", &path, &mut p))
        {
            // it starts above the lowest floor, which stays whole
            items.push(NewElem::Shaft {
                level: lv.id(),
                top_level: top.id(),
                base_offset: 0.1,
                top_offset: 0.0,
                ring,
            });
        }
    }
    // rooms, numbered on from what each level holds
    let mut taken_numbers: Vec<(Lv, Vec<String>)> = vec![];
    let base = crate::tr("tool.room.name", &[]);
    for r in &rooms {
        let k = match taken_numbers.iter().position(|t| t.0 == r.lv) {
            Some(k) => k,
            None => {
                let held = match r.lv {
                    Lv::Old(id) if !replaced.contains(&id) => numbers(m, id),
                    _ => vec![],
                };
                taken_numbers.push((r.lv, held));
                taken_numbers.len() - 1
            }
        };
        let used = &mut taken_numbers[k].1;
        let mut n = 1;
        while used.iter().any(|u| u.trim() == n.to_string()) {
            n += 1;
        }
        used.push(n.to_string());
        let name = if r.name.is_empty() {
            format!("{base} {n}")
        } else {
            r.name.clone()
        };
        items.push(NewElem::Room {
            level: r.lv.id(),
            name,
            number: n.to_string(),
            point: inner_point(&r.polygon),
            height: r.height,
            kind: r.kind.clone(),
        });
    }
    // roofs
    let elevation_of = |id: i64| -> f64 {
        match infos.iter().find(|l| l.lv.id() == id) {
            Some(l) => l.elevation,
            None => all.iter().find(|l| l.0 == id).map_or(0.0, |l| l.2),
        }
    };
    // the frame's column heads, read ahead of the structure below: a roof without walls bears on them
    let mut heads: Vec<(Lv, f64)> = vec![];
    let mut ahead = Problems(vec![]);
    for col in a["structure"]["columns"].as_array().into_iter().flatten() {
        let Some((lv, storey)) = level_of(col, "level", "", &mut ahead) else {
            continue;
        };
        let top = if col["top_level"].is_null() {
            storey
        } else {
            match level_of(col, "top_level", "", &mut ahead) {
                Some((t, _)) => elevation_of(t.id()) - elevation_of(lv.id()),
                None => continue,
            }
        };
        heads.push((lv, top));
    }
    for (i, r) in list(&a["roofs"], "roofs", &mut p).iter().enumerate() {
        let path = format!("roofs[{i}]");
        let lv = level_of(r, "level", &path, &mut p);
        let outer = ring(r, "polygon", &path, &mut p);
        let slope = number(r, "slope", &path, &mut p).unwrap_or(30.0);
        if !(1.0..=75.0).contains(&slope) {
            p.add(format!("{path}.slope"), "needs 1..=75 degrees");
        }
        let overhang = number(r, "overhang", &path, &mut p).unwrap_or(0.0);
        if !(0.0..=3.0).contains(&overhang) {
            p.add(format!("{path}.overhang"), "needs 0..=3 metres");
        }
        let offset = number(r, "offset", &path, &mut p).unwrap_or(0.0);
        let (Some((lv, _)), Some(ring)) = (lv, outer) else {
            continue;
        };
        // no offset given: a roof on a level with walls goes on top of them, not at the floor
        let planned = items
            .iter()
            .filter_map(|e| match e {
                NewElem::Wall {
                    level,
                    base_offset,
                    height,
                    ..
                } if *level == lv.id() => Some(base_offset + height),
                _ => None,
            })
            .chain(heads.iter().filter(|h| h.0 == lv).map(|h| h.1))
            .fold(None, |acc: Option<f64>, z| {
                Some(acc.map_or(z, |acc| acc.max(z)))
            });
        let built = match lv {
            Lv::Old(id) if !replaced.contains(&id) => supports_top(m, id),
            _ => None,
        };
        let top = match (planned, built) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let on_walls = if r["offset"].is_null() { top } else { None };
        let kind = r["kind"].as_str().map_or(Some("gable"), |s| {
            super::modify_cmds::word_of(s, ROOF_KINDS, ROOF_NEAR)
        });
        let (slope, edges) = match kind.unwrap_or("") {
            "flat" => (None, vec![]),
            "hip" => (Some(slope), vec![]),
            "gable" if ring.len() == 4 => {
                let long = |i: usize| dist(ring[i], ring[(i + 1) % 4]);
                let first = if long(0) + long(2) >= long(1) + long(3) {
                    0
                } else {
                    1
                };
                (
                    Some(slope),
                    (0..4).map(|e| (e % 2 == first).then_some(slope)).collect(),
                )
            }
            "gable" => {
                p.add(
                    format!("{path}.kind"),
                    "a gable roof needs a 4-point outline; use hip or flat",
                );
                continue;
            }
            _ => {
                p.add(format!("{path}.kind"), "needs flat, gable or hip");
                continue;
            }
        };
        let offset = on_walls.map_or(offset, |top| top + roof_depth(m, &None, slope));
        items.push(NewElem::Roof {
            level: lv.id(),
            stype: None,
            offset,
            overhang,
            ring,
            slope,
            edges,
            vault: None,
            eave: None,
        });
    }
    // structure
    let st = &a["structure"];
    for (i, col) in list(&st["columns"], "structure.columns", &mut p)
        .iter()
        .enumerate()
    {
        let path = format!("structure.columns[{i}]");
        let lv = level_of(col, "level", &path, &mut p);
        let at = pair(&col["at"]);
        if at.is_none() {
            p.add(format!("{path}.at"), "needs [x, y] in metres");
        }
        let top = if col["top_level"].is_null() {
            None
        } else {
            level_of(col, "top_level", &path, &mut p).map(|t| t.0)
        };
        if let (Some((lv, storey)), Some(at)) = (lv, at) {
            items.push(NewElem::Column {
                level: lv.id(),
                top_level: top.map(Lv::id),
                mtype: None,
                at,
                base_offset: 0.0,
                top_offset: if top.is_some() { 0.0 } else { storey },
                rotation: 0.0,
                structural: true,
                top_at: None,
            });
        }
    }
    let (floor_depth, beam_depth) = floor_and_beam_depth(m);
    for (i, b) in list(&st["beams"], "structure.beams", &mut p)
        .iter()
        .enumerate()
    {
        let path = format!("structure.beams[{i}]");
        let lv = level_of(b, "level", &path, &mut p);
        let z = number(b, "z", &path, &mut p);
        let ends = match (pair(&b["a"]), pair(&b["b"])) {
            (Some(a), Some(b)) if dist(a, b) >= 0.1 => Some((a, b)),
            _ => {
                p.add(
                    format!("{path}.b"),
                    "needs a and b [x, y] in metres, 0.1 m or more apart",
                );
                None
            }
        };
        if let (Some((lv, storey)), Some((a, b))) = (lv, ends) {
            // no height: the beam carries the floor at the storey's top, so it hangs under it
            let z = z.unwrap_or(storey - floor_depth - beam_depth / 2.0);
            items.push(NewElem::Beam {
                level: lv.id(),
                mtype: None,
                a: (a.0, a.1, z),
                b: (b.0, b.1, z),
            });
        }
    }
    // family instances
    for (i, f) in list(&a["families"], "families", &mut p).iter().enumerate() {
        let path = format!("families[{i}]");
        let lv = level_of(f, "level", &path, &mut p);
        let fam = f["family"].as_str().unwrap_or_default();
        let ctype = comp_type(m, fam);
        if ctype.is_none() {
            p.add(
                format!("{path}.family"),
                format!("no family or type {fam:?} in the project: family_find lists them"),
            );
        }
        let at = pair(&f["at"]);
        if at.is_none() {
            p.add(format!("{path}.at"), "needs [x, y] in metres");
        }
        let rotation = number(f, "rotation", &path, &mut p).unwrap_or(0.0);
        if let (Some((lv, _)), Some(t), Some(at)) = (lv, ctype, at) {
            items.push(NewElem::Comp {
                level: lv.id(),
                ctype: ElRef {
                    cat: "comp_type".into(),
                    id: IdOrNew::Id(t),
                },
                at: (at.0, at.1, 0.0),
                rotation: rotation.to_radians(),
                host: None,
                scale: 1.0,
                min_clear: 0.0,
                values: vec![],
                named: None,
            });
        }
    }
    items.extend(grids);
    if p.0.is_empty() && items.is_empty() && new_levels.is_empty() && replaced.is_empty() {
        p.add("rooms", "the scene is empty: give rooms, walls, slabs, roofs, structure, families, grids or levels");
    }
    if !p.0.is_empty() {
        return Err(p.0);
    }
    // a roof of the model the new storeys rise through: the scene's roof over it takes its place
    // (compile deletes it), else the reply says it is left inside the building
    let (planned, tops) = walls_and_roofs(&items, elevation_of);
    let name = |lv: i64| {
        all.iter()
            .find(|l| l.0 == lv)
            .map_or(format!("level:{lv}"), |l| l.1.clone())
    };
    let mut notes: Vec<String> = vec![];
    for (id, lv, z, over) in buried_roofs(m, &planned, &tops) {
        if replaced.contains(&lv) {
            continue;
        }
        if !over {
            notes.push(format!(
                "roof:{id} on {:?} stays at {z:.2} m inside the new storeys: give roofs [{{level, polygon}}] over the new top (it replaces that one) or delete it",
                name(lv)
            ));
        }
    }
    notes.extend(clear_columns(m, &mut items));
    notes.extend(lacks(
        m,
        &all,
        &new_levels,
        &rooms,
        &doors,
        &floored,
        &replaced,
        &joined,
    ));
    let mut replace: Vec<i64> = replaced.into_iter().collect();
    replace.sort_unstable();
    Ok((
        Scene {
            new_levels,
            replace,
            slot0,
            items,
            flips,
        },
        notes,
    ))
}

/// Most notes one reply lists.
const LACKS_MOST: usize = 20;

/// What a sound scene still lacks to be a usable building: rooms no door opens into, storeys of
/// rooms no stair joins, levels of rooms without a floor slab. Notes for the model, not problems.
fn lacks(
    m: &Model,
    all: &[(i64, String, f64)],
    new_levels: &[(String, f64)],
    rooms: &[Room],
    doors: &[(Lv, P2, P2)],
    floored: &[Lv],
    replaced: &HashSet<i64>,
    joined: &[(f64, f64)],
) -> Vec<String> {
    let level = |lv: Lv| -> (String, f64) {
        match lv {
            Lv::New(k) => new_levels[k].clone(),
            Lv::Old(id) => all
                .iter()
                .find(|l| l.0 == id)
                .map_or((format!("level:{id}"), 0.0), |l| (l.1.clone(), l.2)),
        }
    };
    let kept = |lv: Lv| match lv {
        Lv::Old(id) if !replaced.contains(&id) => Some(id),
        _ => None,
    };
    let mut out = vec![];
    let mut held: HashMap<i64, Vec<(P2, P2)>> = HashMap::new();
    for r in rooms {
        let n = r.polygon.len();
        let on_edge = |a: P2, b: P2| {
            let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            (0..n).any(|k| seg_dist(mid, r.polygon[k], r.polygon[(k + 1) % n]) < 0.01)
        };
        let mut has = doors.iter().any(|d| d.0 == r.lv && on_edge(d.1, d.2));
        if let (false, Some(id)) = (has, kept(r.lv)) {
            has = held
                .entry(id)
                .or_insert_with(|| old_doors(m, id))
                .iter()
                .any(|d| on_edge(d.0, d.1));
        }
        if !has {
            let name = if r.name.is_empty() {
                String::new()
            } else {
                format!(" ({})", r.name)
            };
            out.push(format!(
                "rooms[{}]{name} has no door: add doors on an edge it shares with a room that has one, or on the outside",
                r.idx
            ));
        }
    }
    let mut storeys: Vec<(f64, String)> = vec![];
    for r in rooms {
        let (name, z) = level(r.lv);
        if !storeys.iter().any(|s| s.1 == name) {
            storeys.push((z, name));
        }
    }
    storeys.sort_by(|a, b| a.0.total_cmp(&b.0));
    let q = "SELECT count(*) FROM stair s JOIN level a ON a.id=s.level JOIN level b ON b.id=s.top_level WHERE a.elevation<=?1 AND b.elevation>=?2";
    for w in storeys.windows(2) {
        let n: i64 = m
            .sql()
            .query_row(q, [w[0].0 + 1e-6, w[1].0 - 1e-6], |r| r.get(0))
            .unwrap_or(0);
        let here = joined
            .iter()
            .any(|j| j.0 <= w[0].0 + 1e-6 && j.1 >= w[1].0 - 1e-6);
        if n == 0 && !here {
            out.push(format!(
                "no stair joins levels {:?} and {:?}: give the lower level a stair [x0, y0, x1, y1] inside a room, or add one with create_elements (cat stair, level, top_level)",
                w[0].1, w[1].1
            ));
        }
    }
    let mut seen: Vec<Lv> = vec![];
    for r in rooms {
        if seen.contains(&r.lv) || floored.contains(&r.lv) {
            continue;
        }
        seen.push(r.lv);
        let q = "SELECT count(*) FROM slab WHERE level=?1";
        let has = kept(r.lv).is_some_and(|id| {
            m.sql()
                .query_row(q, [id], |x| x.get::<_, i64>(0))
                .unwrap_or(0)
                > 0
        });
        if !has {
            out.push(format!(
                "level {:?} has rooms but no floor slab: add slabs [{{level, polygon}}] under them",
                level(r.lv).0
            ));
        }
    }
    if out.len() > LACKS_MOST {
        let more = out.len() - LACKS_MOST;
        out.truncate(LACKS_MOST);
        out.push(format!("and {more} more"));
    }
    out
}

/// Doors in the straight walls of a level, as their two ends on the wall axis.
fn old_doors(m: &Model, level: i64) -> Vec<(P2, P2)> {
    let q = "SELECT w.ax, w.ay, w.bx, w.by, o.along, o.width FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 AND lower(o.kind) LIKE '%door%' AND COALESCE(w.bulge, 0)=0";
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    let rows = st.query_map([level], |r| {
        let f = |k: usize| r.get::<_, f64>(k);
        Ok(((f(0)?, f(1)?), (f(2)?, f(3)?), f(4)?, f(5)?))
    });
    let Ok(rows) = rows else { return vec![] };
    let out: Vec<(P2, P2)> = rows
        .flatten()
        .filter_map(|(a, b, along, width)| {
            let l = dist(a, b);
            let u = ((b.0 - a.0) / l.max(EPS), (b.1 - a.1) / l.max(EPS));
            let at = |t: f64| (a.0 + u.0 * t, a.1 + u.1 * t);
            (l > EPS).then(|| (at(along), at(along + width)))
        })
        .collect();
    out
}

/// The reply with the notes in its `lacks` field: a JSON object stays one object.
fn with_lacks(reply: &str, notes: &[String]) -> String {
    with_list(reply, "lacks", notes)
}

pub(super) fn with_list(reply: &str, key: &str, notes: &[String]) -> String {
    if notes.is_empty() {
        return reply.to_string();
    }
    let body = reply.trim_end();
    let list = J::from(notes.to_vec());
    match body.strip_suffix('}') {
        Some(head) if serde_json::from_str::<J>(body).is_ok_and(|v| v.is_object()) => {
            let sep = if head.trim_end().ends_with('{') {
                ""
            } else {
                ","
            };
            format!("{head}{sep}\"{key}\":{list}}}")
        }
        _ => format!("{reply}\n{key}: {}", notes.join("; ")),
    }
}

/// The refusal of a description with problems: every one, with its path.
pub fn refusal_of(problems: &[Problem]) -> refusal::Refusal {
    let mut lines: Vec<String> = problems
        .iter()
        .take(PROBLEMS_MOST)
        .map(|(f, w)| format!("{f}: {w}"))
        .collect();
    if problems.len() > PROBLEMS_MOST {
        lines.push(format!("{} more", problems.len() - PROBLEMS_MOST));
    }
    refusal::of(RefusalCode::InvalidArgs)
        .arg(
            "path",
            problems.first().map_or("args".to_string(), |p| p.0.clone()),
        )
        .arg("n", problems.len().to_string())
        .detail(format!(
            "{} problem(s), nothing was written: {}",
            problems.len(),
            lines.join("; ")
        ))
}

fn cat_table(e: &NewElem) -> &'static str {
    match e {
        NewElem::Wall { .. } => "wall",
        NewElem::Opening { .. } => "opening",
        NewElem::Slab { .. } => "slab",
        NewElem::Room { .. } => "room",
        NewElem::Column { .. } => "col",
        NewElem::Beam { .. } => "beam",
        NewElem::Roof { .. } => "roof",
        NewElem::Comp { .. } => "comp",
        NewElem::Grid { .. } => "grid",
        NewElem::GenStair { .. } => "stair",
        NewElem::Shaft { .. } => "shaft",
        _ => "",
    }
}

/// Every difference between the scene and what the model holds, element by element: that it
/// is there, its level, sizes, position and, for an opening, its wall; then the counts of every
/// replaced level.
pub fn differences(m: &Model, s: &Scene, slots: &HashMap<u32, i64>) -> Vec<Problem> {
    let mut out: Vec<Problem> = vec![];
    let mut ids = vec![];
    let all = levels(m).unwrap_or_default();
    for (name, z) in &s.new_levels {
        let got = all.iter().find(|l| &l.1 == name);
        ids.push(got.map_or(0, |l| l.0));
        if !got.is_some_and(|l| (l.2 - z).abs() < EPS) {
            out.push((
                format!("level {name}"),
                format!("asked at {z} m, the model holds {:?}", got.map(|l| l.2)),
            ));
        }
    }
    let items = with_levels(&s.items, &ids);
    let points = |sql: &str, id: i64| -> Vec<P2> {
        let Ok(mut st) = m.sql().prepare(sql) else {
            return vec![];
        };
        let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    };
    for (i, e) in items.iter().enumerate() {
        let what = format!("{} {i}", e.cat());
        let id = slots.get(&(s.slot0 + i as u32)).copied();
        let row = id.and_then(|id| super::achieved::one_row(m, cat_table(e), id));
        let (Some(id), Some(row)) = (id, row) else {
            out.push((what, "not in the model".into()));
            continue;
        };
        let mut nums: Vec<(&str, f64)> = vec![];
        let mut words: Vec<(&str, &str)> = vec![];
        let mut outline: Option<(Vec<P2>, Vec<P2>)> = None;
        if let Some(l) = level_of_item(e) {
            nums.push(("level", l as f64));
        }
        match e {
            NewElem::Wall {
                a,
                b,
                base_offset,
                height,
                ..
            } => {
                nums.extend([("ax", a.0), ("ay", a.1), ("bx", b.0), ("by", b.1)]);
                nums.extend([("base_offset", *base_offset), ("height", *height)]);
            }
            NewElem::Opening {
                wall,
                along,
                width,
                height,
                sill,
                kind,
            } => {
                let host = match wall.id {
                    IdOrNew::Id(id) => Some(id),
                    IdOrNew::New(n) => slots.get(&n).copied(),
                };
                nums.extend([("wall", host.unwrap_or(0) as f64), ("along", *along)]);
                nums.extend([("width", *width), ("height", *height), ("sill", *sill)]);
                words.push(("kind", kind));
            }
            NewElem::Slab { offset, outer, .. } => {
                nums.push(("offset", *offset));
                outline = Some((
                    outer.clone(),
                    points("SELECT x, y FROM slab_vertex WHERE slab=?1 AND ring=0", id),
                ));
            }
            NewElem::Room {
                name,
                number,
                point,
                height,
                ..
            } => {
                nums.extend([("px", point.0), ("py", point.1), ("height", *height)]);
                words.extend([("name", name.as_str()), ("number", number.as_str())]);
            }
            NewElem::Column {
                top_level,
                at,
                base_offset,
                top_offset,
                ..
            } => {
                nums.extend([
                    ("x", at.0),
                    ("y", at.1),
                    ("base_offset", *base_offset),
                    ("top_offset", *top_offset),
                ]);
                nums.extend(top_level.map(|t| ("top_level", t as f64)));
            }
            NewElem::Beam { a, b, .. } => {
                nums.extend([
                    ("ax", a.0),
                    ("ay", a.1),
                    ("az", a.2),
                    ("bx", b.0),
                    ("by", b.1),
                    ("bz", b.2),
                ]);
            }
            NewElem::Roof {
                offset,
                overhang,
                ring,
                slope,
                ..
            } => {
                nums.push(("offset", *offset));
                // a flat roof is written as its outline with the overhang already in it
                let want = match slope {
                    Some(_) => {
                        nums.push(("overhang", *overhang));
                        ring.clone()
                    }
                    None => ddc_gen::project::outset_ring(ring, *overhang),
                };
                outline = Some((
                    want,
                    points("SELECT x, y FROM roof_vertex WHERE roof=?1", id),
                ));
                if let Some(d) = slope {
                    let got = match m.roof(id).map(|r| r.kind) {
                        Ok(ddc_model::RoofKind::Footprint { slopes, .. }) => {
                            slopes.into_iter().flatten().next()
                        }
                        _ => None,
                    };
                    if !got.is_some_and(|g| (g - d).abs() < EPS) {
                        out.push((
                            format!("{what}.slope"),
                            format!("asked {d}, the model holds {got:?}"),
                        ));
                    }
                }
            }
            NewElem::Comp { at, rotation, .. } => {
                nums.extend([("x", at.0), ("y", at.1), ("rotation", *rotation)]);
            }
            NewElem::Grid { name, a, b } => {
                nums.extend([("ax", a.0), ("ay", a.1), ("bx", b.0), ("by", b.1)]);
                words.push(("name", name));
            }
            NewElem::GenStair {
                top_level,
                origin,
                angle,
                ..
            } => {
                nums.extend([
                    ("top_level", *top_level as f64),
                    ("x", origin.0),
                    ("y", origin.1),
                    ("angle", *angle),
                ]);
            }
            _ => {}
        }
        for (k, want) in nums {
            let got = row.get(k).and_then(J::as_f64);
            if !got.is_some_and(|g| (g - want).abs() < EPS) {
                out.push((
                    format!("{what}.{k}"),
                    format!("asked {want}, the model holds {got:?}"),
                ));
            }
        }
        for (k, want) in words {
            let got = row.get(k).and_then(J::as_str);
            if got != Some(want) {
                out.push((
                    format!("{what}.{k}"),
                    format!("asked {want:?}, the model holds {got:?}"),
                ));
            }
        }
        if let Some((want, got)) = outline {
            let held = |q: &P2| got.iter().any(|x| dist(*x, *q) < EPS);
            if want.len() != got.len() || !want.iter().all(held) {
                out.push((
                    format!("{what}.polygon"),
                    format!("asked {want:?}, the model holds {got:?}"),
                ));
            }
        }
    }
    for lv in &s.replace {
        for t in CLEARED {
            let want = items
                .iter()
                .filter(|e| cat_table(e) == t && level_of_item(e) == Some(*lv))
                .count() as i64;
            let q = format!("SELECT count(*) FROM {t} WHERE level=?1");
            let got: i64 = m.sql().query_row(&q, [lv], |r| r.get(0)).unwrap_or(-1);
            if got != want {
                out.push((
                    format!("level:{lv} {t}"),
                    format!("asked for {want}, the model holds {got}"),
                ));
            }
        }
    }
    out
}

fn level_of_item(e: &NewElem) -> Option<i64> {
    match e {
        NewElem::Wall { level, .. }
        | NewElem::Slab { level, .. }
        | NewElem::Room { level, .. }
        | NewElem::Column { level, .. }
        | NewElem::Beam { level, .. }
        | NewElem::Roof { level, .. }
        | NewElem::Comp { level, .. }
        | NewElem::Shaft { level, .. }
        | NewElem::GenStair { level, .. } => Some(*level),
        _ => None,
    }
}

/// `program` (rooms first) laid out and appended to `rooms` as outlines with doors, plus the
/// layout's warnings; `None` without a program.
/// The scene with the program laid out, its warnings, and for a house series one line per variant.
pub fn with_program(
    a: &J,
    existing: &[(String, f64)],
) -> Result<Option<(J, Vec<String>, Vec<String>)>, Problem> {
    use ddc_model::room_program::{layout_program, outline_rooms, RoomProgram};
    let Some(pg) = a.get("program").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let bad = |w: String| ("program".to_string(), w);
    if pg.get("storeys").is_some() {
        return with_house(a, pg, existing).map(Some).map_err(bad);
    }
    let mut pg = pg.clone();
    let level = pg.as_object_mut().and_then(|o| o.remove("level"));
    let prog: RoomProgram = serde_json::from_value(pg).map_err(|e| bad(e.to_string()))?;
    let l = layout_program(&prog).map_err(|e| bad(e.to_string()))?;
    if !l.unmet.is_empty() {
        let pairs: Vec<String> = l.unmet.iter().map(|(x, y)| format!("{x}/{y}")).collect();
        return Err(bad(format!(
            "these cannot share a wall with a door in one rectangle: {}",
            pairs.join(", ")
        )));
    }
    let mut out = a.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove("program");
    }
    let mut rooms: Vec<J> = a["rooms"].as_array().cloned().unwrap_or_default();
    for r in outline_rooms(&l) {
        let mut v = serde_json::json!({
            "name": r.name,
            "polygon": r.polygon.iter().map(|p| [p.0, p.1]).collect::<Vec<_>>(),
            "doors": r.doors.iter().map(|&(e, o)| serde_json::json!({ "edge": e, "offset": o })).collect::<Vec<_>>(),
        });
        if let Some(lv) = &level {
            v["level"] = lv.clone();
        }
        rooms.push(v);
    }
    out["rooms"] = J::from(rooms);
    Ok(Some((out, l.warnings, vec![])))
}

/// `program.storeys`: a whole house ([`ddc_model::house_program`]) merged into the scene's lists.
/// `program.variants` n: the n variants compared, the asked one (or the best) built.
fn with_house(
    a: &J,
    pg: &J,
    existing: &[(String, f64)],
) -> Result<(J, Vec<String>, Vec<String>), String> {
    use ddc_model::house_program::{plan_series, scene_args, summary, HouseProgram};
    let mut pg = pg.clone();
    let n = match pg.as_object_mut().and_then(|o| o.remove("variants")) {
        None | Some(J::Null) => 1,
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= 99)
            .ok_or("variants: needs a whole number")? as u32,
    };
    let hp: HouseProgram = serde_json::from_value(pg).map_err(|e| e.to_string())?;
    let (plans, best) = plan_series(&hp, n.max(1)).map_err(|e| e.to_string())?;
    let pick = match hp.variant {
        Some(v) if n > 1 && v >= n => {
            return Err(format!("variant {v}: the series has 0 to {}", n - 1))
        }
        Some(v) if n > 1 => v as usize,
        _ => best,
    };
    let h = &plans[pick];
    let house = scene_args(h, existing, 0.0);
    let mut out = a.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove("program");
    }
    for k in ["levels", "rooms", "slabs", "roofs"] {
        let mut v: Vec<J> = a[k].as_array().cloned().unwrap_or_default();
        v.extend(house[k].as_array().cloned().unwrap_or_default());
        out[k] = J::from(v);
    }
    let lines: Vec<String> = if n > 1 {
        plans
            .iter()
            .enumerate()
            .map(|(i, p)| format!("{}{}", summary(p), if i == pick { " (built)" } else { "" }))
            .collect()
    } else {
        vec![]
    };
    // the plan card shows why: the comparison stays readable there after the chat scrolls away
    let why = [
        a["why"].as_str().unwrap_or_default().trim().to_string(),
        summary(h),
    ]
    .iter()
    .filter(|s| !s.is_empty())
    .cloned()
    .collect::<Vec<_>>()
    .join(" | ");
    out["why"] = J::from(why);
    Ok((out, h.warnings.clone(), lines))
}

pub fn author_scene(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let existing: Vec<(String, f64)> = levels(&c.ed.model)
        .map(|v| v.into_iter().map(|l| (l.1, l.2)).collect())
        .unwrap_or_default();
    let program = match super::plan_rooms::with_layout(c, a, &existing) {
        Some(r) => r.map(Some),
        None => with_program(a, &existing),
    };
    let program = program.map_err(|p| refusal::wire(&refusal_of(&[p])))?;
    let (a, warnings, variants): (&J, &[String], &[String]) = match &program {
        Some((x, w, v)) => (x, w, v),
        None => (a, &[], &[]),
    };
    // storeys written once and repeated are spelled out, then read like any other
    let spelled = super::scene_repeat::spelled(a).map_err(|p| refusal::wire(&refusal_of(&[p])))?;
    let a = spelled.as_ref().map_or(a, |s| &s.args);
    let refused = |p: Vec<Problem>| {
        let p = match &spelled {
            Some(s) => s.problems(p),
            None => p,
        };
        refusal::wire(&refusal_of(&p))
    };
    // a dry read first: the slot numbers are only reserved once the scene is sound
    let probe = scene_of(c, a, c.plan.next_slot + 1).map_err(&refused)?;
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(probe.items.len() as u32, item);
    let (scene, mut notes) = read_scene(c, a, slot0).map_err(&refused)?;
    if let Some(s) = &spelled {
        notes.iter_mut().for_each(|n| *n = s.named(n));
    }
    // the model's roofs the scene's storeys rise through and its own roof covers: compile deletes them
    let replaced_roofs: Vec<String> = {
        let m = &c.ed.model;
        let all = levels(m).unwrap_or_default();
        let elevation = |id: i64| match id {
            id if id < 0 => scene
                .new_levels
                .get((-1 - id) as usize)
                .map_or(0.0, |l| l.1),
            id => all.iter().find(|l| l.0 == id).map_or(0.0, |l| l.2),
        };
        let (walls, tops) = walls_and_roofs(&scene.items, elevation);
        buried_roofs(m, &walls, &tops)
            .into_iter()
            .filter(|r| r.3 && !scene.replace.contains(&r.1))
            .map(|r| format!("roof:{} (deleted: the new storeys rise through it at {:.2} m, the scene's roof takes its place)", r.0, r.2))
            .collect()
    };
    let mut created: Vec<String> = (0..scene.new_levels.len())
        .map(|k| format!("level:new{}", k + 1))
        .collect();
    created.extend(
        scene
            .items
            .iter()
            .enumerate()
            .map(|(i, e)| format!("{}:n{}", e.cat(), slot0 + i as u32)),
    );
    let r = c.add_item(
        title_of(a),
        why_of(a),
        PlanOp::Tool(ToolAct::AuthorScene(Box::new(scene.clone()))),
        cx.actor,
    )?;
    let item_id = r.0;
    let mut done = reply(c, &added_of(r, created));
    done.reply.text = with_list(&done.reply.text, "warnings", warnings);
    done.reply.text = with_list(&done.reply.text, "variants", variants);
    done.reply.text = with_list(
        &done.reply.text,
        "repeated",
        spelled.as_ref().map_or(&[][..], |s| &s.made[..]),
    );
    done.reply.text = with_list(&done.reply.text, "replaced", &replaced_roofs);
    let diffs = differences(&c.ed.model, &scene, &c.plan.slots);
    if let Some((field, _)) = diffs.first() {
        let text: Vec<String> = diffs
            .iter()
            .take(PROBLEMS_MOST)
            .map(|(f, w)| format!("{f}: {w}"))
            .collect();
        let r = refusal::of(RefusalCode::NoEffect)
            .arg("path", field.clone())
            .arg("n", diffs.len().to_string())
            .detail(format!("not achieved: {}", text.join("; ")));
        done.reply.text = super::achieved::flag(&done.reply.text, &r);
    }
    // design faults only once the building is whole: a missing door or stair also reads as no egress
    if notes.is_empty() {
        let made: HashSet<(String, i64)> = (0..scene.items.len())
            .filter_map(|i| {
                let id = *c.plan.slots.get(&(slot0 + i as u32))?;
                let cat = scene.items[i].cat();
                // the plan's names against the tables findings name
                let table = match cat {
                    "door" | "window" => "opening",
                    "floor" => "slab",
                    "column" => "col",
                    other => other,
                };
                Some((table.to_string(), id))
            })
            .collect();
        notes = super::design_check::notes(&c.ed.model, &made);
    }
    if program.is_some() {
        if let Some(it) = c.plan.items.iter_mut().find(|i| i.id == item_id) {
            it.why = why_with_checks(&it.why, &notes);
        }
    }
    done.reply.text = with_lacks(&done.reply.text, &notes);
    Ok(done)
}

/// The card's why with the design checks of a laid-out program, so they are read before Apply.
pub fn why_with_checks(why: &str, notes: &[String]) -> String {
    let checks = if notes.is_empty() {
        "checks: none open".to_string()
    } else {
        format!("checks: {}", notes.join("; "))
    };
    // checks first: the card clips the reason, and they matter more than the variant summary
    let joined = if why.trim().is_empty() {
        checks
    } else {
        format!("{checks} | {}", why.trim())
    };
    super::fmt::clip(&joined, ddc_ai::catalog::MAX_WHY_CHARS)
}

/// The items with every new-level placeholder replaced by the level made for it.
pub fn with_levels(items: &[NewElem], ids: &[i64]) -> Vec<NewElem> {
    let fix = |l: &mut i64| {
        if *l < 0 {
            if let Some(id) = ids.get((-1 - *l) as usize) {
                *l = *id;
            }
        }
    };
    let mut out = items.to_vec();
    for e in &mut out {
        match e {
            NewElem::Wall { level, .. }
            | NewElem::Slab { level, .. }
            | NewElem::Room { level, .. }
            | NewElem::Beam { level, .. }
            | NewElem::Roof { level, .. }
            | NewElem::Comp { level, .. } => fix(level),
            NewElem::Column {
                level, top_level, ..
            } => {
                fix(level);
                if let Some(t) = top_level {
                    fix(t);
                }
            }
            NewElem::GenStair {
                level, top_level, ..
            }
            | NewElem::Shaft {
                level, top_level, ..
            } => {
                fix(level);
                fix(top_level);
            }
            _ => {}
        }
    }
    out
}

/// Columns of the scene that would stand in one of its walls move off it, into the building,
/// until their section clears the wall's thickness: a column in a wall is a clash in the model.
/// One note per moved column.
fn clear_columns(m: &Model, items: &mut [NewElem]) -> Vec<String> {
    let q = |sql: &str| {
        m.sql()
            .query_row(sql, [], |r| r.get::<_, Option<f64>>(0))
            .ok()
            .flatten()
    };
    let half_wall = q(
        "SELECT sum(thickness) FROM wall_type_layer WHERE wtype=(SELECT min(id) FROM wall_type)",
    )
    .unwrap_or(0.25)
        / 2.0;
    let shape: Option<String> = m
        .sql()
        .query_row(
            "SELECT shape FROM member_type ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .ok();
    let (cw, ch) = shape
        .and_then(|s| ddc_geom::member::Shape::parse(&s))
        .map_or_else(|| ddc_model::standard_member_type().1.size(), |s| s.size());
    let half_col = cw.max(ch) / 2.0;
    let walls: Vec<(i64, P2, P2)> = items
        .iter()
        .filter_map(|e| match e {
            NewElem::Wall {
                level,
                a,
                b,
                bulge,
                wtype: None,
                ..
            } if bulge.abs() < 1e-9 && dist(*a, *b) > 1e-6 => Some((*level, *a, *b)),
            _ => None,
        })
        .collect();
    let mut notes = vec![];
    let mut moves: Vec<(P2, P2)> = vec![];
    for e in items.iter_mut() {
        let NewElem::Column { level, at, .. } = e else {
            continue;
        };
        let mine: Vec<&(i64, P2, P2)> = walls.iter().filter(|w| w.0 == *level).collect();
        if mine.is_empty() {
            continue;
        }
        // the inside of the storey: where the middle of its walls is
        let n = mine.len() as f64;
        let mid = (
            mine.iter().map(|w| w.1 .0 + w.2 .0).sum::<f64>() / (2.0 * n),
            mine.iter().map(|w| w.1 .1 + w.2 .1).sum::<f64>() / (2.0 * n),
        );
        let need = half_wall + half_col + 0.01;
        let was = *at;
        // a corner column clears two walls: a few passes settle it
        for _ in 0..3 {
            let mut moved = false;
            for (_, a, b) in &mine {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = (dx * dx + dy * dy).sqrt();
                let (ux, uy) = (dx / len, dy / len);
                let t = (at.0 - a.0) * ux + (at.1 - a.1) * uy;
                // past the wall's end by more than the section: free of it
                if t < -half_col || t > len + half_col {
                    continue;
                }
                let mut nrm = (-uy, ux);
                if (mid.0 - a.0) * nrm.0 + (mid.1 - a.1) * nrm.1 < 0.0 {
                    nrm = (uy, -ux);
                }
                let side = (at.0 - a.0) * nrm.0 + (at.1 - a.1) * nrm.1;
                if side.abs() < need - 1e-6 {
                    let by = need - side;
                    *at = (at.0 + nrm.0 * by, at.1 + nrm.1 * by);
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        if dist(was, *at) > 1e-6 {
            moves.push((was, *at));
            notes.push(format!(
                "column at ({:.2}, {:.2}) stood in a wall: moved {:.2} m into the building to ({:.2}, {:.2}), clear of the wall",
                was.0, was.1, dist(was, *at), at.0, at.1
            ));
        }
    }
    // the beams the column carried keep their ends on it
    for e in items.iter_mut() {
        let NewElem::Beam { a, b, .. } = e else {
            continue;
        };
        for end in [a, b] {
            if let Some((_, to)) = moves
                .iter()
                .find(|(was, _)| dist(*was, (end.0, end.1)) < 1e-6)
            {
                (end.0, end.1) = *to;
            }
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{LayerSpec, MemberShape, OpeningSpec, WallSpec};

    fn wall(m: &mut Model, lv: i64, wt: i64, a: P2, b: P2) -> i64 {
        m.add_wall(&WallSpec {
            a,
            b,
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap()
    }

    #[test]
    fn a_door_between_curved_walls_does_not_open_into_the_air() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let l1 = m.add_level("L1", 3.0).unwrap();
        let wt = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "Brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        wall(&mut m, l0, wt, (0.0, 0.0), (4.0, 0.0));
        // a straight wall inside two curved ones, a door in it
        let straight = wall(&mut m, l1, wt, (0.0, 0.0), (4.0, 0.0));
        for y in [1.0, -1.0] {
            let spec = WallSpec {
                a: (-1.0, y),
                b: (5.0, y),
                level: l1,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            };
            m.add_arc_wall(&spec, 0.3).unwrap();
        }
        m.add_opening(
            straight,
            &OpeningSpec {
                along: 1.5,
                width: 1.0,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
        )
        .unwrap();
        assert!(
            copy_up_notes(&m, 0, 0)
                .iter()
                .all(|n| !n.contains("into the air")),
            "{:?}",
            copy_up_notes(&m, 0, 0)
        );
        // without the curved walls the same door does open into the air
        let mut open = Model::open(":memory:").unwrap();
        let (a0, a1) = (
            open.add_level("L0", 0.0).unwrap(),
            open.add_level("L1", 3.0).unwrap(),
        );
        let wt = open
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "Brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        wall(&mut open, a0, wt, (0.0, 0.0), (4.0, 0.0));
        let w = wall(&mut open, a1, wt, (0.0, 0.0), (4.0, 0.0));
        open.add_opening(
            w,
            &OpeningSpec {
                along: 1.5,
                width: 1.0,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
        )
        .unwrap();
        assert!(copy_up_notes(&open, 0, 0)
            .iter()
            .any(|n| n.contains("into the air")));
    }

    #[test]
    fn floor_and_beam_depth_follow_the_models_first_types() {
        let mut m = Model::open(":memory:").unwrap();
        assert_eq!(
            floor_and_beam_depth(&m).0,
            ddc_model::standard_slab_type()
                .1
                .iter()
                .map(|l| l.thickness)
                .sum::<f64>()
        );
        m.add_slab_type(
            "Thick",
            &[LayerSpec {
                material: "Concrete".into(),
                thickness: 0.45,
            }],
        )
        .unwrap();
        m.add_member_type("Deep", &MemberShape::Rect { b: 0.3, h: 0.9 }, "Concrete")
            .unwrap();
        let (f, b) = floor_and_beam_depth(&m);
        assert!((f - 0.45).abs() < 1e-9 && (b - 0.9).abs() < 1e-9, "{f} {b}");
    }

    #[test]
    fn a_column_that_rises_nowhere_carries_no_roof() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let mt = m
            .add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete")
            .unwrap();
        let spec = |top_offset| ddc_model::ColumnSpec {
            level: l0,
            top_level: None,
            member_type: mt,
            structural: true,
            at: (0.0, 0.0),
            base_offset: 0.0,
            top_offset,
            rotation: 0.0,
            top_at: None,
        };
        let id = m.add_column(&spec(3.0)).unwrap();
        assert_eq!(supports_top(&m, l0), Some(3.0));
        // a converted member can arrive with no top level and no height
        m.sql()
            .execute("UPDATE col SET top_offset=0 WHERE id=?1", [id])
            .unwrap();
        assert_eq!(supports_top(&m, l0), None);
    }

    /// A grid column on an outer wall and one at its corner move inside, clear of the walls by
    /// half the wall and half the column; a column in the open stays where it was put.
    #[test]
    fn columns_on_walls_move_clear_of_them_into_the_building() {
        let mut m = Model::open(":memory:").unwrap();
        m.add_member_type("C", &MemberShape::Rect { b: 0.4, h: 0.4 }, "Concrete")
            .unwrap();
        let wall = |a, b| NewElem::Wall {
            level: 1,
            a,
            b,
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            wtype: None,
        };
        let col = |at| NewElem::Column {
            level: 1,
            top_level: None,
            mtype: None,
            at,
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            structural: true,
            top_at: None,
        };
        let mut items = vec![
            wall((0.0, 0.0), (10.0, 0.0)),
            wall((10.0, 0.0), (10.0, 8.0)),
            wall((10.0, 8.0), (0.0, 8.0)),
            wall((0.0, 8.0), (0.0, 0.0)),
            col((5.0, 0.0)),
            col((0.0, 0.0)),
            col((5.0, 4.0)),
        ];
        let notes = clear_columns(&m, &mut items);
        assert_eq!(notes.len(), 2, "{notes:?}");
        let at = |i: usize| match &items[i] {
            NewElem::Column { at, .. } => *at,
            _ => unreachable!(),
        };
        // half the column and at least a thin wall's half
        let need = 0.2 + 0.05;
        assert!(
            (at(4).0 - 5.0).abs() < 1e-9 && at(4).1 >= need,
            "{:?}",
            at(4)
        );
        assert!(at(5).0 >= need && at(5).1 >= need, "{:?}", at(5));
        assert_eq!(at(6), (5.0, 4.0));
    }
}
