// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rules that judge a finished build, run by the editor on what an Apply wrote and by the Checks
//! tab: wall ends joined to nothing, enclosed rooms without a door, wall-hosted components away
//! from their wall, plan sheets without a dimension, rooms of one level that overlap, storeys
//! above the ground one that no stair reaches. All of them only report; a person decides.

use std::collections::HashMap;

use super::norm_kinds::PlanFacts;
use super::norm_pack::PackSet;
use super::util::{key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{Error, Model};

/// Extra distance, m, past half the thicker wall at which an end still counts as joined.
const JOIN_GAP: f64 = 0.05;
/// How far, m, a wall-hosted component may stand off the wall face (a basin, a radiator).
const HOST_GAP: f64 = 0.3;
/// Rooms smaller than this, m², are shafts and ducts: no door is expected.
const ROOM_MIN_AREA: f64 = 2.0;
/// Shared area, m², under which two rooms only touch along a common edge.
const OVERLAP_MIN: f64 = 0.05;
/// Grid cell of the end lookup, m.
const CELL: f64 = 4.0;
/// A wall spanning more cells than this is checked against every end instead.
const CELLS_MAX: i64 = 4096;

struct Seg {
    id: i64,
    level: i64,
    a: (f64, f64),
    b: (f64, f64),
    half: f64,
    z: f64,
}

fn dist_to_seg(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 < 1e-12 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (x, y) = (a.0 + dx * t, a.1 + dy * t);
    ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt()
}

fn cell(v: f64) -> i64 {
    (v / CELL).floor() as i64
}

fn walls(m: &Model, w: &Within) -> Result<Vec<Seg>, Error> {
    let sql = format!(
        "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, \
         COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0.2), \
         l.elevation + w.base_offset \
         FROM wall w JOIN level l ON l.id=w.level WHERE 1=1{} ORDER BY w.id",
        w.level_sql("w.level")
    );
    let mut st = m.db.prepare(&sql)?;
    let v = st
        .query_map([], |r| {
            Ok(Seg {
                id: r.get(0)?,
                level: r.get(1)?,
                a: (r.get(2)?, r.get(3)?),
                b: (r.get(4)?, r.get(5)?),
                half: r.get::<_, f64>(6)?.max(0.0) / 2.0,
                z: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// The ends of a wall that touch no other wall of its level: 0 for the start, 1 for the end.
fn free_ends(segs: &[Seg]) -> Vec<(usize, Vec<usize>)> {
    let reach = segs.iter().map(|s| s.half).fold(0.0, f64::max) * 2.0 + JOIN_GAP;
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    let mut wide: Vec<usize> = vec![];
    for (i, s) in segs.iter().enumerate() {
        let (x0, x1) = (cell(s.a.0.min(s.b.0) - reach), cell(s.a.0.max(s.b.0) + reach));
        let (y0, y1) = (cell(s.a.1.min(s.b.1) - reach), cell(s.a.1.max(s.b.1) + reach));
        if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) > CELLS_MAX {
            wide.push(i);
            continue;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                grid.entry((s.level, x, y)).or_default().push(i);
            }
        }
    }
    let mut out = vec![];
    for (i, s) in segs.iter().enumerate() {
        if (s.b.0 - s.a.0).hypot(s.b.1 - s.a.1) < 1e-6 {
            continue;
        }
        let mut free = vec![];
        for (end, p) in [(0, s.a), (1, s.b)] {
            let mut near = grid.get(&(s.level, cell(p.0), cell(p.1))).into_iter().flatten().chain(&wide);
            let joined = near.any(|&j| {
                let o = &segs[j];
                j != i && o.level == s.level && dist_to_seg(p, o.a, o.b) <= s.half.max(o.half) + JOIN_GAP
            });
            if !joined {
                free.push(end);
            }
        }
        if !free.is_empty() {
            out.push((i, free));
        }
    }
    out
}

pub(super) struct WallFreeEnd;

impl CheckRule for WallFreeEnd {
    fn id(&self) -> &'static str {
        "wall_free_end"
    }
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let segs = walls(m, &w)?;
        for (i, ends) in free_ends(&segs) {
            let g = &segs[i];
            if !w.has("wall", g.id) {
                continue;
            }
            let p = if ends[0] == 0 { g.a } else { g.b };
            s.add(
                Severity::Warning,
                vec![key("wall", g.id)],
                Some([p.0, p.1, g.z]),
                "ai.check.wall_free_end",
                vec![("n", ends.len().to_string())],
                Fix::None,
                Measure::count(ends.len(), 0),
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct RoomNoDoor;

impl CheckRule for RoomNoDoor {
    fn id(&self) -> &'static str {
        "room_no_door"
    }
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let any: bool = m.db.query_row("SELECT EXISTS(SELECT 1 FROM room)", [], |r| r.get(0))?;
        if !any {
            return Ok(());
        }
        let mut s = Sink::new(out, self.id());
        // the pack only names room kinds; which rooms a door joins is geometry
        let pack = PackSet::embedded().resolve("generic")?;
        let f = PlanFacts::from_model(m, &pack)?;
        for (i, r) in f.rooms.iter().enumerate() {
            if r.area < ROOM_MIN_AREA || !w.has("room", r.key.1) || w.level.is_some_and(|l| l != r.level) {
                continue;
            }
            if f.doors.iter().any(|d| d.rooms.contains(&i)) {
                continue;
            }
            s.add(
                Severity::Warning,
                vec![r.key.clone()],
                None,
                "ai.check.room_no_door",
                vec![("room", r.name.clone())],
                Fix::None,
                Measure::count(0, 1),
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct CompOffHost;

impl CheckRule for CompOffHost {
    fn id(&self) -> &'static str {
        "comp_off_host"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        // a wall host keeps x along the axis from the start and y to the left of it
        let sql = format!(
            "SELECT c.id, c.host_wall, c.x, c.y, \
             COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=h.wtype), 0.2) \
             FROM comp c JOIN wall h ON h.id=c.host_wall WHERE 1=1{} ORDER BY c.id",
            w.level_sql("c.level")
        );
        let rows: Vec<(i64, i64, f64, f64, f64)> = {
            let mut st = m.db.prepare(&sql)?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        let mut lens: HashMap<i64, f64> = HashMap::new();
        for (id, wall, along, side, t) in rows {
            if !w.has("comp", id) {
                continue;
            }
            let len = match lens.get(&wall) {
                Some(l) => *l,
                None => {
                    let l = m.wall_length(wall)?;
                    lens.insert(wall, l);
                    l
                }
            };
            let off_along = (-along).max(along - len).max(0.0);
            let off_side = (side.abs() - t / 2.0 - HOST_GAP).max(0.0);
            let off = off_along.max(off_side);
            if off <= 1e-6 {
                continue;
            }
            s.add(
                Severity::Warning,
                vec![key("comp", id), key("wall", wall)],
                None,
                "ai.check.comp_off_host",
                vec![],
                Fix::None,
                Measure::new(off, 0.0, "m"),
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct SheetNoDims;

impl CheckRule for SheetNoDims {
    fn id(&self) -> &'static str {
        "sheet_no_dims"
    }
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let has_vp: bool = m.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='viewport')",
            [],
            |r| r.get(0),
        )?;
        if !has_vp {
            return Ok(());
        }
        let mut s = Sink::new(out, self.id());
        // a plan viewport shows its level: the level's dimensions are what the sheet shows
        let sql = format!(
            "SELECT s.id, s.number, v.id, v.level FROM viewport v JOIN sheet s ON s.id=v.sheet \
             WHERE v.level IS NOT NULL AND v.view_def IS NULL{} \
             AND NOT EXISTS(SELECT 1 FROM dim d WHERE d.level=v.level) ORDER BY s.id, v.id",
            w.level_sql("v.level")
        );
        let rows: Vec<(i64, String, i64, i64)> = {
            let mut st = m.db.prepare(&sql)?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        let mut said: Vec<i64> = vec![];
        for (sheet, number, vp, level) in rows {
            if said.contains(&sheet) || !(w.has("sheet", sheet) || w.has("viewport", vp) || w.has("level", level)) {
                continue;
            }
            said.push(sheet);
            s.add(
                Severity::Info,
                vec![key("sheet", sheet)],
                None,
                "ai.check.sheet_no_dims",
                vec![("sheet", number)],
                Fix::None,
                Measure::count(0, 1),
            );
        }
        s.done();
        Ok(())
    }
}

#[allow(dead_code)]
pub(super) struct RoomsOverlap;

impl CheckRule for RoomsOverlap {
    fn id(&self) -> &'static str {
        "rooms_overlap"
    }
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        use ddc_geom::{poly, v2, V2};
        let w = Within::new(scope);
        let rows: Vec<(i64, i64, String)> = {
            let mut st = m.db.prepare("SELECT id, level, name FROM room ORDER BY id")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<Vec<_>, _>>()?;
            v
        };
        let mut rooms: Vec<(i64, i64, String, Vec<V2>)> = vec![];
        for (id, level, name) in rows {
            if w.level.is_some_and(|l| l != level) {
                continue;
            }
            let Some(q) = m.room_quantities(id)? else { continue };
            let Some(outer) = q.rings.first() else { continue };
            rooms.push((id, level, name, outer.iter().map(|p| v2(p.0, p.1)).collect()));
        }
        let mut s = Sink::new(out, self.id());
        for (i, a) in rooms.iter().enumerate() {
            let pieces = poly::convex_pieces(&a.3);
            for b in rooms[i + 1..].iter().filter(|b| b.1 == a.1) {
                if !(w.has("room", a.0) || w.has("room", b.0)) {
                    continue;
                }
                let shared = poly::overlap_area(&b.3, &pieces).abs();
                if shared < OVERLAP_MIN {
                    continue;
                }
                s.add(
                    Severity::Error,
                    vec![key("room", a.0), key("room", b.0)],
                    None,
                    "ai.check.rooms_overlap",
                    vec![("a", a.2.clone()), ("b", b.2.clone()), ("area", format!("{shared:.2}"))],
                    Fix::None,
                    Measure::new(shared, 0.0, "m2"),
                );
            }
        }
        s.done();
        Ok(())
    }
}

#[allow(dead_code)]
pub(super) struct StoreyNoStair;

impl CheckRule for StoreyNoStair {
    fn id(&self) -> &'static str {
        "storey_no_stair"
    }
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        // levels with rooms, lowest first; the lowest is entered from the ground
        let levels: Vec<(i64, String)> = {
            let mut st = m.db.prepare(
                "SELECT l.id, l.name FROM level l WHERE EXISTS(SELECT 1 FROM room r WHERE r.level=l.id)                  ORDER BY l.elevation, l.id",
            )?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
            v
        };
        let mut s = Sink::new(out, self.id());
        for (id, name) in levels.iter().skip(1) {
            if w.level.is_some_and(|l| l != *id) {
                continue;
            }
            let served: bool = m.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM stair WHERE level=?1 OR top_level=?1)",
                [id],
                |r| r.get(0),
            )?;
            if served {
                continue;
            }
            let rooms: Vec<i64> = {
                let mut st = m.db.prepare("SELECT id FROM room WHERE level=?1 ORDER BY id")?;
                let v = st.query_map([id], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
                v
            };
            if !rooms.iter().any(|r| w.has("room", *r)) {
                continue;
            }
            s.add(
                Severity::Warning,
                rooms.iter().map(|r| key("room", *r)).collect(),
                None,
                "ai.check.storey_no_stair",
                vec![("level", name.clone())],
                Fix::None,
                Measure::count(0, 1),
            );
        }
        s.done();
        Ok(())
    }
}
