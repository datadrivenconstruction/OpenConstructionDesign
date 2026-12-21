// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall exterior flag: a wall is external when a point just off one face, at the middle of
//! the axis, lies outside every closed wall region of its level. An explicit
//! `Pset_WallCommon.IsExternal` property of the model wins over the computed value.

use std::collections::BTreeMap;

use ddc_geom::arc::edge_mid;
use ddc_geom::rooms::Region;
use ddc_geom::{v2, V2};
use ddc_model::Model;
use rusqlite::types::Value;

/// Probe distance beyond a wall face, metres.
const EPS: f64 = 0.02;

pub(super) const KEY: &str = ddc_model::WALL_IS_EXTERNAL_KEY;

#[cfg(test)]
thread_local! {
    /// Regions put into cells and looked at by probes on this thread.
    static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The wall regions of a level on a uniform grid: a probe point only meets the few regions whose
/// box covers its cell, so a level of N walls costs N probes of a handful of regions each.
pub(super) struct RegionIndex<'a> {
    regions: &'a [Region],
    boxes: Vec<[f64; 4]>,
    origin: V2,
    cell: V2,
    side: (usize, usize),
    cells: Vec<Vec<u32>>,
}

impl<'a> RegionIndex<'a> {
    pub(super) fn new(regions: &'a [Region]) -> Self {
        let boxes: Vec<[f64; 4]> = regions
            .iter()
            .map(|g| {
                g.outer.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
                    [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
                })
            })
            .collect();
        let all = boxes.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, x| {
            [b[0].min(x[0]), b[1].min(x[1]), b[2].max(x[2]), b[3].max(x[3])]
        });
        let g = ((regions.len() as f64).sqrt().ceil() as usize).clamp(1, 512);
        let live = all.iter().all(|v| v.is_finite());
        let origin = if live { v2(all[0], all[1]) } else { v2(0.0, 0.0) };
        let span = |lo: f64, hi: f64| if live { ((hi - lo) / g as f64).max(1e-6) } else { 1.0 };
        let mut ix = RegionIndex {
            regions,
            boxes,
            origin,
            cell: v2(span(all[0], all[2]), span(all[1], all[3])),
            side: (g, g),
            cells: vec![vec![]; g * g],
        };
        for k in 0..regions.len() {
            let b = ix.boxes[k];
            let (x0, y0) = ix.cell_of(v2(b[0], b[1]));
            let (x1, y1) = ix.cell_of(v2(b[2], b[3]));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    #[cfg(test)]
                    LOOKED.with(|n| n.set(n.get() + 1));
                    ix.cells[y * g + x].push(k as u32);
                }
            }
        }
        ix
    }

    fn cell_of(&self, p: V2) -> (usize, usize) {
        let at = |v: f64, o: f64, c: f64, n: usize| (((v - o) / c).floor().max(0.0) as usize).min(n - 1);
        (at(p.x, self.origin.x, self.cell.x, self.side.0), at(p.y, self.origin.y, self.cell.y, self.side.1))
    }

    /// Whether `p` lies strictly inside one of the regions.
    pub(super) fn contains(&self, p: V2) -> bool {
        let (x, y) = self.cell_of(p);
        self.cells[y * self.side.0 + x].iter().any(|&k| {
            #[cfg(test)]
            LOOKED.with(|n| n.set(n.get() + 1));
            let b = self.boxes[k as usize];
            p.x >= b[0] && p.x <= b[2] && p.y >= b[1] && p.y <= b[3] && self.regions[k as usize].contains(p)
        })
    }
}

/// Wall axis `a`-`b` (with `bulge`), layers spanning `offset0 .. offset0 + total` to the left.
pub(super) fn is_external(
    regions: &RegionIndex,
    a: V2,
    b: V2,
    bulge: f64,
    offset0: f64,
    total: f64,
) -> bool {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    if len < 1e-9 {
        return false;
    }
    let n = v2(-dy / len, dx / len);
    let mid = edge_mid(a, b, bulge);
    [offset0 + total + EPS, offset0 - EPS].iter().any(|y| {
        let p = v2(mid.x + n.x * y, mid.y + n.y * y);
        !regions.contains(p)
    })
}

/// Set and name of the marker our export writes next to a computed flag: an imported
/// `IsExternal` equal to it is still computed, so later geometry edits keep updating it.
pub(super) const COMPUTED_SET: &str = "DDC_Computed";
pub(super) const COMPUTED_NAME: &str = "WallIsExternal";
pub(super) const COMPUTED: &str = ddc_model::WALL_COMPUTED_MARKER;

fn flag(v: &Value) -> Option<bool> {
    match v {
        Value::Integer(i) => Some(*i != 0),
        Value::Text(t) => match t.to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        Value::Real(x) => Some(*x != 0.0),
        _ => None,
    }
}

/// Explicit model value of the flag, if any (a value equal to the computed marker is not).
pub fn explicit(model: &Model, wall: i64) -> Option<bool> {
    let p = model.props("wall", wall).ok()?;
    let get = |k: &str| p.iter().find(|x| x.0 == k).and_then(|x| flag(&x.1));
    let v = get(KEY)?;
    (get(COMPUTED) != Some(v)).then_some(v)
}

/// Wall of a level: id, axis ends, bulge, first layer offset, total thickness.
pub(super) type WallGeom = (i64, V2, V2, f64, f64, f64);

/// Explicit flags of all walls that carry the key: one query instead of one per wall.
/// (explicit value, computed marker) per wall id.
fn explicit_all(model: &Model) -> Option<std::collections::HashMap<i64, (Option<bool>, Option<bool>)>> {
    let mut st = model
        .sql()
        .prepare("SELECT ref, key, value FROM prop WHERE kind='wall' AND key IN (?1, ?2)")
        .ok()?;
    let rows = st
        .query_map([KEY, COMPUTED], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Value>(2)?)))
        .ok()?;
    let mut out: std::collections::HashMap<i64, (Option<bool>, Option<bool>)> = Default::default();
    for r in rows {
        let (id, key, v) = r.ok()?;
        let e = out.entry(id).or_default();
        if key == KEY {
            e.0 = flag(&v);
        } else {
            e.1 = flag(&v);
        }
    }
    Some(out)
}

/// Final flag per wall id: explicit value, else computed.
pub(super) fn resolve(model: &Model, regions: &[Region], walls: &[WallGeom]) -> BTreeMap<i64, bool> {
    let regions = RegionIndex::new(regions);
    let all = explicit_all(model);
    walls
        .iter()
        .map(|(id, a, b, bulge, o0, total)| {
            let given = match &all {
                Some(m) => m.get(id).and_then(|(v, c)| {
                    let v = (*v)?;
                    (*c != Some(v)).then_some(v)
                }),
                None => explicit(model, *id),
            };
            let v = given.unwrap_or_else(|| is_external(&regions, *a, *b, *bulge, *o0, *total));
            (*id, v)
        })
        .collect()
}

/// The flag of every wall of the model, as the IFC export writes it: an explicit
/// `Pset_WallCommon.IsExternal` property, else the computed value. Walls without a wall type
/// are left out.
pub fn wall_flags(model: &Model) -> Result<BTreeMap<i64, bool>, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let sql = model.sql();
    let levels: Vec<i64> = {
        let mut st = sql.prepare("SELECT id FROM level ORDER BY id").map_err(e)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)?
    };
    // the walls of all levels in one pass: a query per level would pass over every wall each time
    let mut geoms = wall_geoms(model, None, None)?;
    let levels: Vec<i64> = levels.into_iter().filter(|l| geoms.contains_key(l)).collect();
    let mut out = BTreeMap::new();
    for (lid, regions) in levels.iter().zip(model.wall_regions_each(&levels)) {
        let geoms = geoms.remove(lid).unwrap_or_default();
        out.extend(resolve(model, &regions.unwrap_or_default(), &geoms));
    }
    Ok(out)
}

/// How far from a face the side probes of [`wall_outward`] reach, metres.
const SIDE_PROBE: f64 = 0.5;
/// Where along a wall the probes are taken: a joint at one spot hides a side, not at five.
/// Most the wall thickness around a yard may be, metres.
const YARD_WALL: f64 = 0.6;
const PROBE_AT: [f64; 5] = [0.5, 0.25, 0.75, 0.12, 0.88];

fn ring_box(r: &[V2]) -> [f64; 4] {
    r.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
        [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
    })
}

fn ring_area(r: &[V2]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i].x * r[(i + 1) % n].y - r[(i + 1) % n].x * r[i].y).sum::<f64>().abs() / 2.0
}

/// The regions without the walled yards: a region that fills the hole of another and holds no
/// room point is open to the sky, so the walls around it face outward.
fn without_yards(regions: Vec<Region>, rooms: &[(f64, f64)]) -> Vec<Region> {
    let holes: Vec<([f64; 4], f64)> = regions.iter().flat_map(|g| g.holes.iter()).map(|h| (ring_box(h), ring_area(h))).collect();
    regions
        .into_iter()
        .filter(|g| {
            let (b, a) = (ring_box(&g.outer), ring_area(&g.outer));
            // the hole runs along the outer faces of the yard's walls, the yard along the inner ones
            let fills = holes.iter().any(|(hb, ha)| {
                (0..2).all(|i| b[i] >= hb[i] - 1e-6 && hb[i] - b[i] <= YARD_WALL)
                    && (2..4).all(|i| b[i] <= hb[i] + 1e-6 && b[i] - hb[i] >= -YARD_WALL)
                    && *ha > 0.0
                    && a / ha > 0.5
                    && a <= ha + 1e-6
            });
            !fills || rooms.iter().any(|p| g.contains(v2(p.0, p.1)))
        })
        .collect()
}

/// The unit normal (plan, y up) pointing to the side of each wall that lies outside every
/// closed wall region of its level, whichever way the wall was drawn. Walls with both sides
/// outside (free-standing) or both inside (interior) are left out.
pub fn wall_outward(model: &Model) -> Result<BTreeMap<i64, (f64, f64)>, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let levels: Vec<i64> = {
        let mut st = model.sql().prepare("SELECT id FROM level ORDER BY id").map_err(e)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)?
    };
    let mut out = BTreeMap::new();
    for lid in levels {
        let geoms = level_geoms(model, lid, None)?;
        if geoms.is_empty() {
            continue;
        }
        let rooms: Vec<(f64, f64)> = {
            let mut st = model.sql().prepare("SELECT px, py FROM room WHERE level=?1").map_err(e)?;
            let rows = st.query_map([lid], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)?
        };
        let regions = without_yards(model.wall_regions(lid).unwrap_or_default(), &rooms);
        let ix = RegionIndex::new(&regions);
        for (id, a, b, bulge, o0, total) in geoms {
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len = dx.hypot(dy);
            if len < 1e-9 {
                continue;
            }
            let n = v2(-dy / len, dx / len);
            let (mut left, mut right) = (0, 0);
            for t in PROBE_AT {
                // a bulged wall is probed at its middle only
                let at_t = if bulge == 0.0 { v2(a.x + dx * t, a.y + dy * t) } else { edge_mid(a, b, bulge) };
                let outside = |y: f64| !ix.contains(v2(at_t.x + n.x * y, at_t.y + n.y * y));
                match (outside(o0 + total + SIDE_PROBE), outside(o0 - SIDE_PROBE)) {
                    (true, false) => left += 1,
                    (false, true) => right += 1,
                    _ => {}
                }
            }
            if left > right {
                out.insert(id, (n.x, n.y));
            } else if right > left {
                out.insert(id, (-n.x, -n.y));
            }
        }
    }
    Ok(out)
}

/// Walls of a level that have a wall type, or the one wall `only` of it.
fn level_geoms(model: &Model, level: i64, only: Option<i64>) -> Result<Vec<WallGeom>, String> {
    Ok(wall_geoms(model, Some(level), only)?.remove(&level).unwrap_or_default())
}

/// [`level_geoms`] of one level or of all, by level.
fn wall_geoms(model: &Model, level: Option<i64>, only: Option<i64>) -> Result<BTreeMap<i64, Vec<WallGeom>>, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let mut st = model
        .sql()
        .prepare(
            "SELECT w.id,w.ax,w.ay,w.bx,w.by,w.bulge,w.offset0, (SELECT COALESCE(SUM(thickness),0) FROM wall_type_layer WHERE wtype=w.wtype), w.level FROM wall w WHERE (?1 IS NULL OR w.level=?1) AND w.wtype IN (SELECT id FROM wall_type) AND (?2 IS NULL OR w.id=?2) ORDER BY w.id",
        )
        .map_err(e)?;
    let rows = st
        .query_map(rusqlite::params![level, only], |r| {
            let total: f64 = r.get(7)?;
            let o0: Option<f64> = r.get(6)?;
            let g: WallGeom = (
                r.get(0)?,
                v2(r.get(1)?, r.get(2)?),
                v2(r.get(3)?, r.get(4)?),
                r.get(5)?,
                o0.unwrap_or(-total / 2.0),
                total,
            );
            Ok((r.get::<_, i64>(8)?, g))
        })
        .map_err(e)?;
    let mut out: BTreeMap<i64, Vec<WallGeom>> = BTreeMap::new();
    for row in rows {
        let (level, g) = row.map_err(e)?;
        out.entry(level).or_default().push(g);
    }
    Ok(out)
}

/// The flag [`wall_flags`] gives `wall`, from the regions of its level alone
/// (`Model::wall_regions`). `None`: no such wall on the level, or it has no wall type.
pub fn wall_flag_in(model: &Model, level: i64, wall: i64, regions: &[Region]) -> Option<bool> {
    let geoms = level_geoms(model, level, Some(wall)).ok()?;
    resolve(model, regions, &geoms).get(&wall).copied()
}

#[cfg(test)]
mod tests {
    use crate::ifc::{export_ifc, import_ifc};
    use ddc_model::{LayerSpec, Model, RoomSpec, WallSpec};
    use rusqlite::types::Value;

    /// One wall asked alone gets the flag it has in the list of all walls.
    #[test]
    fn one_wall_has_the_flag_of_the_whole_list() {
        let (mut m, walls) = box_model();
        let lv: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [walls[0]], |r| r.get(0)).unwrap();
        let t: i64 = m.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [walls[0]], |r| r.get(0)).unwrap();
        let up = m.add_level("L2", 3.0).unwrap();
        let mut more = vec![];
        for (level, a, b) in [(lv, (3.0, 0.0), (3.0, 4.0)), (up, (0.0, 0.0), (6.0, 0.0))] {
            let w = WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
            more.push(m.add_wall(&w).unwrap());
        }
        // a value set by hand wins in both ways
        m.set_prop("wall", walls[1], super::KEY, Some((Value::Integer(0), ""))).unwrap();
        let all = super::wall_flags(&m).unwrap();
        assert!(all.values().any(|v| *v) && all.values().any(|v| !*v), "{all:?}");
        for (level, id) in walls.iter().chain(&more[..1]).map(|w| (lv, *w)).chain([(up, more[1])]) {
            let regions = m.wall_regions(level).unwrap_or_default();
            assert_eq!(super::wall_flag_in(&m, level, id, &regions), all.get(&id).copied(), "wall {id}");
        }
        assert_eq!(super::wall_flag_in(&m, up, walls[0], &[]), None);
        assert_eq!(super::wall_flag_in(&m, lv, -1, &[]), None);
    }

    /// A grid of `n` x `n+1` cells of walls on each of `levels` levels.
    fn grid_model(levels: usize, n: usize) -> (Model, usize) {
        let mut m = Model::open(":memory:").unwrap();
        let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let mut ws = vec![];
        for l in 0..levels {
            let level = m.add_level(&format!("L{l}"), 3.0 * l as f64).unwrap();
            let wall = |a: (f64, f64), b: (f64, f64)| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
            for j in 0..=n + 1 {
                for i in 0..n {
                    ws.push(wall((4.0 * i as f64, 4.0 * j as f64), (4.0 * (i + 1) as f64, 4.0 * j as f64)));
                }
            }
            for i in 0..=n {
                for j in 0..=n {
                    ws.push(wall((4.0 * i as f64, 4.0 * j as f64), (4.0 * i as f64, 4.0 * (j + 1) as f64)));
                }
            }
        }
        let count = ws.len();
        m.add_walls(&ws).unwrap();
        (m, count)
    }

    /// `wall_flags` as the assistant's reads call it must grow in step with the model: a wall
    /// looks at a few regions, a level takes the same few statements with 220 walls as with 10 000.
    /// Work is counted; the time, which a busy machine stretches, is a report of
    /// tools/perf_gate.py. The work of the wall regions themselves: `ddc_geom::rooms`.
    #[test]
    fn wall_flags_grow_in_step_with_the_walls() {
        use ddc_model::sql_count;
        let mut small = None;
        for (levels, n) in [(1, 10), (1, 40), (1, 70), (10, 22)] {
            let (mut m, count) = grid_model(levels, n);
            let t = web_time::Instant::now();
            super::wall_flags(&m).unwrap();
            eprintln!("report wall_flags of {levels} x {} walls: {:.3} ms", count / levels, t.elapsed().as_secs_f64() * 1e3);
            m.count_sql().unwrap();
            sql_count::take();
            super::LOOKED.with(|c| c.set(0));
            let all = super::wall_flags(&m).unwrap();
            let looked = super::LOOKED.with(|c| c.get());
            let sql = sql_count::take();
            assert_eq!(all.len(), count);
            // the outer ring of the grid is exterior, every inner wall is interior
            let outside = all.values().filter(|v| **v).count();
            assert_eq!(outside, levels * 4 * n + levels * 2, "{n} cells wide");
            eprintln!("WALLFLAGS {levels} levels, {count} walls: {looked} regions, {sql:?}");
            assert!(looked >= count, "every wall is probed: {looked} for {count}");
            assert!(looked <= 16 * count, "{levels} levels, {count} walls looked at {looked} regions");
            // a level takes a few statements whatever its number of walls; steps go by the wall
            let steps = sql.steps as f64 / count as f64;
            assert!(sql.statements > 0 && steps >= 1.0, "nothing was counted: {sql:?}");
            assert!(sql.statements <= 16 * levels as i64, "{levels} levels, {count} walls: {sql:?}");
            assert!(steps <= 2000.0, "{levels} levels, {count} walls: {steps} steps per wall");
            let first = *small.get_or_insert((sql.statements, steps));
            assert!(levels > 1 || sql.statements == first.0, "{count} walls: {sql:?}, {} statements on a small level", first.0);
            assert!(
                steps <= 1.25 * first.1,
                "{levels} levels, {count} walls: {steps} steps per wall, {} on a small level", first.1
            );
        }
    }

    /// 6 x 4 box of 0.2 m walls, ids in order bottom, right, top, left; one room inside.
    fn box_model() -> (Model, Vec<i64>) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "w",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let pts = [(0., 0.), (6., 0.), (6., 4.), (0., 4.), (0., 0.)];
        let mut ids = vec![];
        for k in 0..4 {
            ids.push(
                m.add_wall(&WallSpec {
                    a: pts[k],
                    b: pts[k + 1],
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: t,
                    offset0: None,
                })
                .unwrap(),
            );
        }
        m.add_room(&RoomSpec {
            level: lv,
            name: "R".into(),
            number: "1".into(),
            point: (3.0, 2.0),
            height: 3.0,
        })
        .unwrap();
        (m, ids)
    }

    fn add_partition(m: &mut Model) -> i64 {
        let lv: i64 = m
            .sql()
            .query_row("SELECT id FROM level", [], |x| x.get(0))
            .unwrap();
        let t: i64 = m
            .sql()
            .query_row("SELECT id FROM wall_type", [], |x| x.get(0))
            .unwrap();
        m.add_wall(&WallSpec {
            a: (3.0, 0.0),
            b: (3.0, 4.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap()
    }

    /// `IsExternal` values in file order (walls export in id order).
    fn flags_of(text: &str) -> Vec<bool> {
        text.lines()
            .filter(|l| l.contains("'IsExternal'"))
            .map(|l| l.contains("IFCBOOLEAN(.T.)"))
            .collect()
    }

    fn pset_count(text: &str) -> usize {
        text.matches("'Pset_WallCommon'").count()
    }

    #[test]
    fn box_plan_outer_walls_is_external_true_inner_false() {
        let (mut m, _) = box_model();
        add_partition(&mut m);
        let t = export_ifc(&m).unwrap();
        let f = flags_of(&t);
        assert_eq!(f, [true, true, true, true, false], "{f:?}");
    }

    #[test]
    fn space_boundary_of_facade_wall_is_external() {
        let (m, _) = box_model();
        let t = export_ifc(&m).unwrap();
        let b: Vec<&str> = t
            .lines()
            .filter(|l| l.contains("IFCRELSPACEBOUNDARY"))
            .collect();
        assert_eq!(b.len(), 4);
        assert!(b.iter().all(|l| l.contains(",.PHYSICAL.,.EXTERNAL.)")), "{b:?}");
    }

    #[test]
    fn reimport_keeps_is_external_value() {
        let (mut m, _) = box_model();
        add_partition(&mut m);
        let t = export_ifc(&m).unwrap();
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let ids: Vec<i64> = {
            let mut st = d.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
            let rows = st.query_map([], |x| x.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        };
        let vals: Vec<i64> = ids
            .iter()
            .map(|id| {
                let p = d.props("wall", *id).unwrap();
                match p.into_iter().find(|x| x.0 == super::KEY).map(|x| x.1) {
                    Some(Value::Integer(i)) => i,
                    o => panic!("{o:?}"),
                }
            })
            .collect();
        assert_eq!(vals.iter().filter(|v| **v == 1).count(), 4, "{vals:?}");
        assert_eq!(vals.iter().filter(|v| **v == 0).count(), 1, "{vals:?}");
        let t2 = export_ifc(&d).unwrap();
        assert_eq!(flags_of(&t2).iter().filter(|x| **x).count(), 4);
        assert_eq!(pset_count(&t2), 5);
    }

    #[test]
    fn round_tripped_computed_flag_follows_geometry() {
        let (mut m, _) = box_model();
        add_partition(&mut m);
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        let part: i64 = d
            .sql()
            .query_row(
                "SELECT ref FROM prop WHERE kind='wall' AND key=?1 AND value=0",
                [super::KEY],
                |x| x.get(0),
            )
            .unwrap();
        assert_eq!(super::explicit(&d, part), None, "own computed value stays computed");
        // the partition moved out of the box: now a free-standing, external wall
        d.set_wall_axis(part, (10.0, 0.0), (10.0, 4.0)).unwrap();
        let f = flags_of(&export_ifc(&d).unwrap());
        assert_eq!(f.iter().filter(|x| **x).count(), 5, "{f:?}");
        // a value other than the exported one is explicit again
        d.set_prop("wall", part, super::KEY, Some((Value::Integer(1), "")))
            .unwrap();
        assert_eq!(super::explicit(&d, part), Some(true));
    }

    #[test]
    fn user_set_equal_to_computed_stays_explicit() {
        let (mut m, _) = box_model();
        add_partition(&mut m);
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        let part: i64 = d
            .sql()
            .query_row(
                "SELECT ref FROM prop WHERE kind='wall' AND key=?1 AND value=0",
                [super::KEY],
                |x| x.get(0),
            )
            .unwrap();
        assert_eq!(super::explicit(&d, part), None);
        d.set_prop("wall", part, super::KEY, Some((Value::Integer(0), "")))
            .unwrap();
        assert_eq!(super::explicit(&d, part), Some(false));
    }

    #[test]
    fn pinned_flag_survives_geometry_edit_and_export() {
        let (mut m, _) = box_model();
        add_partition(&mut m);
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        let part: i64 = d
            .sql()
            .query_row(
                "SELECT ref FROM prop WHERE kind='wall' AND key=?1 AND value=0",
                [super::KEY],
                |x| x.get(0),
            )
            .unwrap();
        d.set_prop("wall", part, super::KEY, Some((Value::Integer(0), "")))
            .unwrap();
        d.set_wall_axis(part, (10.0, 0.0), (10.0, 4.0)).unwrap();
        let f = flags_of(&export_ifc(&d).unwrap());
        assert_eq!(f.iter().filter(|x| **x).count(), 4, "{f:?}");
    }

    #[test]
    fn reimport_untouched_marker_stays_computed() {
        let (mut m, _) = box_model();
        add_partition(&mut m);
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        let mut e = Model::open(":memory:").unwrap();
        import_ifc(&mut e, export_ifc(&d).unwrap().as_bytes()).unwrap();
        let ids: Vec<i64> = {
            let mut st = e.sql().prepare("SELECT id FROM wall").unwrap();
            let rows = st.query_map([], |x| x.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        };
        assert!(ids.iter().all(|id| super::explicit(&e, *id).is_none()));
    }

    #[test]
    fn explicit_source_value_wins() {
        let (mut m, ids) = box_model();
        m.set_prop("wall", ids[0], super::KEY, Some((Value::Integer(0), "")))
            .unwrap();
        let t = export_ifc(&m).unwrap();
        let f = flags_of(&t);
        assert_eq!(f, [false, true, true, true], "{f:?}");
        let n = t
            .lines()
            .filter(|l| l.contains("IFCRELSPACEBOUNDARY") && l.contains(",.INTERNAL.)"))
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn single_pset_wallcommon_per_wall() {
        let (mut m, ids) = box_model();
        let fire = Value::Text("EI60".into());
        m.set_prop("wall", ids[1], "Pset_WallCommon.FireRating", Some((fire, "")))
            .unwrap();
        m.set_prop("wall", ids[1], super::KEY, Some((Value::Integer(0), "")))
            .unwrap();
        let t = export_ifc(&m).unwrap();
        assert_eq!(pset_count(&t), 4, "one set per wall");
        assert_eq!(t.matches("'IsExternal'").count(), 4);
        assert!(t.contains("'FireRating'"));
    }
}
