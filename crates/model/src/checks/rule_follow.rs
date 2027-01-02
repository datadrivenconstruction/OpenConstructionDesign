// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a change leaves behind: a room higher than its storey, a stair that arrives over no
//! floor, a wall ending inside a door or window, a grid the building has left.

use ddc_geom::predicates::point_in_ring;
use ddc_geom::{v2, V2};

use super::util::{key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{Error, Model};

/// Tolerance of a level or a length, m.
const SAME: f64 = 1e-3;
/// How far past its last riser a stair has to find floor, m.
const STEP_OFF: f64 = 0.05;
/// A slab this close to the stair's top elevation is the floor it arrives on, m.
const FLOOR: f64 = 0.25;
/// A grid this far outside every wall and column no longer belongs to the building, m.
const REACH: f64 = 1.0;

fn rows<T>(m: &Model, sql: &str, f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>, Error> {
    let mut st = m.db.prepare(sql)?;
    let v = st.query_map([], f)?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn inside(p: V2, piece: &(Vec<V2>, Vec<Vec<V2>>)) -> bool {
    point_in_ring(p, &piece.0) >= 0 && !piece.1.iter().any(|h| point_in_ring(p, h) > 0)
}

fn to_segment(p: V2, a: V2, b: V2) -> f64 {
    let d = b - a;
    let l2 = d.dot(d);
    let t = if l2 > 0.0 { ((p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p - a - d * t).len()
}

pub(super) struct RoomAboveStorey;

impl CheckRule for RoomAboveStorey {
    fn id(&self) -> &'static str {
        "room_above_storey"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        // the storey ends at the next floor: a reference or split level without a slab is none
        let levels = rows(m, "SELECT id, elevation FROM level ORDER BY elevation", |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?;
        let list = rows(m, "SELECT id, level, height, px, py FROM room ORDER BY id", |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?, v2(r.get(3)?, r.get(4)?)))
        })?;
        let slabbed = rows(m, "SELECT DISTINCT level FROM slab", |r| r.get::<_, i64>(0))?;
        for (id, level, h, p) in list {
            let Some(z) = levels.iter().find(|l| l.0 == level).map(|l| l.1) else { continue };
            let Some(up) = levels.iter().find(|l| l.1 > z + SAME && slabbed.contains(&l.0)).copied() else { continue };
            let storey = up.1 - z;
            if !w.has("room", id) || h <= storey + SAME {
                continue;
            }
            // a floor above with a hole over the room: a double height room
            let mut floors = vec![];
            for slab in rows(m, &format!("SELECT id FROM slab WHERE level={}", up.0), |r| r.get::<_, i64>(0))? {
                if let Some(c) = crate::cuts::slab_cut(&m.db, slab)? {
                    floors.extend(c.pieces);
                }
            }
            if !floors.iter().any(|f| inside(p, f)) {
                continue;
            }
            s.add(
                Severity::Warning,
                vec![key("room", id)],
                Some([p.x, p.y, z]),
                "ai.check.room_above_storey",
                vec![("height", format!("{h:.3}")), ("storey", format!("{storey:.3}"))],
                Fix::None,
                Measure::new(h, storey, "m"),
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct StairNoArrival;

impl CheckRule for StairNoArrival {
    fn id(&self) -> &'static str {
        "stair_no_arrival"
    }
    /// The floor a stair climbs to may be drawn after it: only finished work is judged.
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let stairs = rows(
            m,
            "SELECT t.id, b.elevation + t.top_offset FROM stair t JOIN level b ON b.id=t.top_level ORDER BY t.id",
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)),
        )?;
        if stairs.is_empty() {
            s.done();
            return Ok(());
        }
        let slabs = rows(m, "SELECT id FROM slab ORDER BY id", |r| r.get::<_, i64>(0))?;
        for (id, z1) in stairs {
            if !w.has("stair", id) {
                continue;
            }
            let Ok(lay) = m.stair_layout(id) else { continue };
            // a spiral has no straight last flight to step off
            let Some(last) = lay.flights.iter().max_by(|a, b| a.z0.total_cmp(&b.z0)) else { continue };
            let run = lay.tread * last.treads() as f64 + STEP_OFF;
            let p = last.start + last.dir * run + last.right() * (last.width / 2.0);
            let mut floor = vec![];
            for &slab in &slabs {
                let (top, _) = crate::sketch::slab_top_t(&m.db, slab)?;
                if (top - z1).abs() <= FLOOR {
                    if let Some(c) = crate::cuts::slab_cut(&m.db, slab)? {
                        floor.extend(c.pieces);
                    }
                }
            }
            if floor.is_empty() || floor.iter().any(|f| inside(p, f)) {
                continue;
            }
            let gap = floor
                .iter()
                .flat_map(|f| std::iter::once(&f.0).chain(&f.1))
                .flat_map(|r| (0..r.len()).map(move |i| to_segment(p, r[i], r[(i + 1) % r.len()])))
                .fold(f64::INFINITY, f64::min)
                + STEP_OFF;
            s.add(
                Severity::Warning,
                vec![key("stair", id)],
                Some([p.x, p.y, z1]),
                "ai.check.stair_no_arrival",
                vec![("gap", format!("{gap:.3}"))],
                Fix::None,
                Measure::new(gap, 0.0, "m"),
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct StairHeadroomBlocked;

impl CheckRule for StairHeadroomBlocked {
    fn id(&self) -> &'static str {
        "stair_headroom_blocked"
    }
    /// The opening may follow the floor: only finished work is judged.
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let mut stairs = rows(m, "SELECT id FROM stair ORDER BY id", |r| r.get::<_, i64>(0))?;
        stairs.retain(|&id| w.has("stair", id));
        for (id, by) in m.stairs_blocked(&stairs)? {
            let names: Vec<String> = by.iter().map(|(t, i)| format!("{t}:{i}")).collect();
            let mut elements = vec![key("stair", id)];
            elements.extend(by.iter().map(|&(t, i)| key(t, i)));
            s.add(
                Severity::Warning,
                elements,
                None,
                "ai.check.stair_headroom_blocked",
                vec![("by", names.join(", "))],
                Fix::None,
                Measure::flag(),
            );
        }
        s.done();
        Ok(())
    }
}

struct WallLine {
    id: i64,
    level: i64,
    a: V2,
    b: V2,
    base: f64,
    height: f64,
    thickness: f64,
}

pub(super) struct WallInOpening;

impl CheckRule for WallInOpening {
    fn id(&self) -> &'static str {
        "wall_in_opening"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let walls = rows(
            m,
            "SELECT id, level, ax, ay, bx, by, base_offset, height, \
             (SELECT COALESCE(SUM(thickness),0) FROM wall_type_layer t WHERE t.wtype=wall.wtype) \
             FROM wall WHERE bulge=0 ORDER BY id",
            |r| {
                Ok(WallLine {
                    id: r.get(0)?,
                    level: r.get(1)?,
                    a: v2(r.get(2)?, r.get(3)?),
                    b: v2(r.get(4)?, r.get(5)?),
                    base: r.get(6)?,
                    height: r.get(7)?,
                    thickness: r.get(8)?,
                })
            },
        )?;
        let openings = rows(
            m,
            "SELECT id, wall, along, width, sill, height, kind FROM opening WHERE kind IN ('door','window') ORDER BY id",
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    [r.get::<_, f64>(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                    r.get::<_, String>(6)?,
                ))
            },
        )?;
        for (id, host, [along, width, sill, height], kind) in openings {
            let Some(h) = walls.iter().find(|x| x.id == host) else { continue };
            let len = (h.b - h.a).len();
            if len < SAME {
                continue;
            }
            let d = (h.b - h.a) * (1.0 / len);
            let (z0, z1) = (h.base + sill, h.base + sill + height);
            for other in walls.iter().filter(|x| x.id != host && x.level == h.level) {
                let dir = other.b - other.a;
                let l = dir.len();
                if l < SAME || (dir * (1.0 / l)).cross(d).abs() < 0.2 {
                    continue;
                }
                if other.base >= z1 - SAME || other.base + other.height <= z0 + SAME {
                    continue;
                }
                let meets = [other.a, other.b].iter().any(|&e| {
                    let u = (e - h.a).dot(d);
                    let half = other.thickness / 2.0;
                    (e - h.a).cross(d).abs() <= h.thickness + 0.02 && u + half > along + 0.01 && u - half < along + width - 0.01
                });
                if meets && (w.has("wall", other.id) || w.has("opening", id)) {
                    let at = h.a + d * (along + width / 2.0);
                    s.add(
                        Severity::Warning,
                        vec![key("wall", other.id), key("opening", id)],
                        Some([at.x, at.y, z0]),
                        "ai.check.wall_in_opening",
                        vec![("opening", format!("{kind}:{id}"))],
                        Fix::None,
                        Measure::flag(),
                    );
                }
            }
        }
        s.done();
        Ok(())
    }
}

pub(super) struct GridClear;

impl CheckRule for GridClear {
    fn id(&self) -> &'static str {
        "grid_clear"
    }
    /// Grids are drawn before the walls that stand on them: only finished work is judged.
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let points = rows(
            m,
            "SELECT ax, ay FROM wall UNION ALL SELECT bx, by FROM wall UNION ALL SELECT x, y FROM col",
            |r| Ok(v2(r.get(0)?, r.get(1)?)),
        )?;
        // an imported mesh may carry the walls a grid stands on: say so instead of judging
        if m.db.query_row("SELECT EXISTS(SELECT 1 FROM mesh) AND EXISTS(SELECT 1 FROM grid)", [], |r| r.get::<_, bool>(0))? {
            s.add(Severity::Info, vec![], None, "ai.check.grid_not_checked", vec![], Fix::None, Measure::flag());
            s.done();
            return Ok(());
        }
        let Some(first) = points.first().copied() else {
            s.done();
            return Ok(());
        };
        let (lo, hi) = points.iter().fold((first, first), |(lo, hi), p| {
            (v2(lo.x.min(p.x), lo.y.min(p.y)), v2(hi.x.max(p.x), hi.y.max(p.y)))
        });
        let (lo, hi) = (v2(lo.x - REACH, lo.y - REACH), v2(hi.x + REACH, hi.y + REACH));
        let grids = rows(m, "SELECT id, name, ax, ay, bx, by FROM grid WHERE bulge=0 ORDER BY id", |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, v2(r.get(2)?, r.get(3)?), v2(r.get(4)?, r.get(5)?)))
        })?;
        for (id, name, a, b) in grids {
            // the segment against the box, one axis at a time
            let (mut t0, mut t1) = (0.0f64, 1.0f64);
            for (from, step, min, max) in [(a.x, b.x - a.x, lo.x, hi.x), (a.y, b.y - a.y, lo.y, hi.y)] {
                if step.abs() < 1e-12 {
                    if from < min || from > max {
                        t1 = -1.0;
                    }
                    continue;
                }
                let (u, v) = ((min - from) / step, (max - from) / step);
                t0 = t0.max(u.min(v));
                t1 = t1.min(u.max(v));
            }
            if t0 > t1 && w.has("grid", id) {
                s.add(
                    Severity::Warning,
                    vec![key("grid", id)],
                    Some([a.x, a.y, 0.0]),
                    "ai.check.grid_clear",
                    vec![("grid", name)],
                    Fix::None,
                    Measure::flag(),
                );
            }
        }
        s.done();
        Ok(())
    }
}
