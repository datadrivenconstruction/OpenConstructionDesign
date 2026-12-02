// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Batch build tools: walls along an outline, a slab from walls, doors or windows along walls and
//! a storey copied onto other levels. Each call is one plan item, so one undo step, and its
//! answer names every element it made. Geometry is read from the draft copy, so elements planned
//! earlier in the chat (`wall:n3`) count. Lengths are metres.

use super::create_more::level_named;
use super::modify_cmds::{add_op, bad, flag, level_arg, name_arg, number, storey_height};
use super::modify_plan::{levels, StoreyTo, ToolAct, P2, STOREY_TABLES};
use super::plan::{ElRef, IdOrNew, NewElem, PlanOp};
use super::session::{Core, Done};
use super::tools_write::{added_of, reply, title_of, type_ref, why_of};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use serde_json::Value as J;

const MAX_POINTS: usize = ddc_ai::limits::BATCH_POINTS.us();
const MAX_WALLS: usize = ddc_ai::limits::BATCH_WALLS.us();
const MAX_OPENINGS: usize = ddc_ai::limits::BATCH_OPENINGS.us();
const MAX_STOREYS: u64 = ddc_ai::limits::BATCH_STOREYS.value;
/// Endpoints closer than this are one point (a millimetre).
const JOIN: f64 = 1e-3;

fn near(p: P2, q: P2) -> bool {
    (p.0 - q.0).hypot(p.1 - q.1) < JOIN
}

fn not_found(why: String) -> String {
    CmdError::wire(ErrorCode::NotFound, why)
}

/// An optional number: `default` when absent, else at least `min` (above it when `strict`).
fn opt_num(a: &J, k: &str, default: f64, min: f64, strict: bool) -> Result<f64, String> {
    if a[k].is_null() {
        return Ok(default);
    }
    let v = number(a, k, "metres")?;
    if v < min || (strict && v <= min) {
        let what = if strict { "above" } else { "at least" };
        return Err(bad(k, &format!("needs a number {what} {min}")));
    }
    Ok(v)
}

/// One create item of `items`; the answer names them as `wall:n5`.
fn create(c: &mut Core, a: &J, cx: &CallCx<'_>, items: Vec<NewElem>) -> Result<Done, String> {
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(items.len() as u32, item);
    let created = items
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}:n{}", e.cat(), slot0 + i as u32))
        .collect();
    let added = c.add_item(title_of(a), why_of(a), PlanOp::Create { slot0, items }, cx.actor)?;
    Ok(reply(c, &added_of(added, created)))
}

/// A reference and the id its row has on the draft copy.
fn row_of(c: &Core, s: &str, cats: &[&str]) -> Result<(ElRef, i64), String> {
    let r = ElRef::parse(s).map_err(|e| e.0)?;
    if !cats.contains(&r.cat.as_str()) {
        return Err(format!("{} is not a {}", super::fmt::text(s), cats.join(" or ")));
    }
    let id = match &r.id {
        IdOrNew::Id(id) => *id,
        IdOrNew::New(k) => *c
            .plan
            .slots
            .get(k)
            .ok_or_else(|| not_found(format!("{} is not in the plan", super::fmt::text(s))))?,
    };
    Ok((r, id))
}

struct WallRow {
    level: i64,
    a: P2,
    b: P2,
    bulge: f64,
}

fn wall_row(c: &Core, id: i64) -> Result<WallRow, String> {
    let q = "SELECT level, ax, ay, bx, by, COALESCE(bulge, 0) FROM wall WHERE id=?1";
    c.ed.model
        .sql()
        .query_row(q, [id], |r| {
            Ok(WallRow {
                level: r.get(0)?,
                a: (r.get(1)?, r.get(2)?),
                b: (r.get(3)?, r.get(4)?),
                bulge: r.get(5)?,
            })
        })
        .map_err(|_| not_found(format!("no wall {id}")))
}

fn points(v: &J) -> Result<Vec<P2>, String> {
    let list = v.as_array().ok_or_else(|| bad("points", "needs a list of [x, y] in metres"))?;
    list.iter()
        .map(|p| match p.as_array().map(|x| x.iter().map(J::as_f64).collect::<Vec<_>>()) {
            Some(x) if x.len() == 2 && x.iter().all(|v| v.is_some_and(f64::is_finite)) => {
                Ok((x[0].unwrap(), x[1].unwrap()))
            }
            _ => Err(bad("points", "every point needs [x, y] in metres")),
        })
        .collect()
}

/// The outer ring of a floor or a room on the copy.
fn outline_of(c: &Core, s: &str) -> Result<Vec<P2>, String> {
    let (r, id) = row_of(c, s, &["floor", "room"])?;
    let m = &c.ed.model;
    let ring = if r.cat == "floor" {
        m.slab_rings(id).map_err(|e| e.to_string())?.into_iter().next()
    } else {
        match m.room_outline(id).map_err(|e| e.to_string())? {
            Some(o) => Some(o),
            None => m.room_quantities(id).map_err(|e| e.to_string())?.and_then(|q| q.rings.into_iter().next()),
        }
    };
    ring.filter(|r| r.len() >= 3)
        .ok_or_else(|| bad("from", &format!("{} has no outline", super::fmt::text(s))))
}

pub fn walls_along_outline(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let level = level_arg(c, a, "level")?;
    let closed = flag(a, "closed", true)?;
    let mut pts = match (&a["points"], &a["from"]) {
        (J::Null, J::Null) => return Err(bad("points", "give points or from")),
        (J::Null, f) => outline_of(c, f.as_str().ok_or_else(|| bad("from", "needs floor:ID or room:ID"))?)?,
        (p, J::Null) => points(p)?,
        _ => return Err(bad("from", "give either points or from, not both")),
    };
    if closed && pts.len() > 3 && near(pts[0], pts[pts.len() - 1]) {
        pts.pop();
    }
    let min = if closed { 3 } else { 2 };
    if pts.len() < min || pts.len() > MAX_POINTS {
        return Err(bad("points", &format!("needs {min}..={MAX_POINTS} points")));
    }
    let n = if closed { pts.len() } else { pts.len() - 1 };
    let segs: Vec<(P2, P2)> = (0..n).map(|i| (pts[i], pts[(i + 1) % pts.len()])).collect();
    if let Some(i) = segs.iter().position(|s| near(s.0, s.1)) {
        return Err(bad("points", &format!("point {i} repeats the next one")));
    }
    let height = match &a["height"] {
        J::Null => storey_height(c, level)?,
        _ => opt_num(a, "height", 0.0, 0.0, true)?,
    };
    let base_offset = opt_num(a, "base_offset", 0.0, f64::MIN, false)?;
    let wtype = type_ref(c, a, "wall_type")?;
    let items = segs
        .into_iter()
        .map(|(p, q)| NewElem::Wall { level, a: p, b: q, base_offset, height, wtype: wtype.clone(), bulge: 0.0 })
        .collect();
    create(c, a, cx, items)
}

/// The closed ring the wall axes make, walked from the first wall.
fn chain(walls: &[(String, WallRow)]) -> Result<Vec<P2>, String> {
    if let Some((s, _)) = walls.iter().find(|w| w.1.bulge.abs() > 1e-9) {
        return Err(bad("walls", &format!("{s} is an arc wall; give the outline with create_elements")));
    }
    let mut used = vec![false; walls.len()];
    used[0] = true;
    let start = walls[0].1.a;
    let mut ring = vec![start];
    let mut cur = walls[0].1.b;
    while !near(cur, start) {
        let next = (0..walls.len()).filter(|i| !used[*i]).find_map(|i| {
            let w = &walls[i].1;
            if near(w.a, cur) {
                Some((i, w.b))
            } else if near(w.b, cur) {
                Some((i, w.a))
            } else {
                None
            }
        });
        let Some((i, end)) = next else {
            let why = format!("no wall goes on from ({:.3}, {:.3}): the walls do not close a loop", cur.0, cur.1);
            return Err(bad("walls", &why));
        };
        used[i] = true;
        ring.push(cur);
        cur = end;
    }
    if let Some(i) = used.iter().position(|u| !u) {
        return Err(bad("walls", &format!("{} is not on the loop the others close", walls[i].0)));
    }
    if ring.len() < 3 {
        return Err(bad("walls", "needs three or more walls closing a loop"));
    }
    Ok(ring)
}

pub fn slab_from_walls(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let stype = type_ref(c, a, "slab_type")?;
    let offset = opt_num(a, "offset", 0.0, f64::MIN, false)?;
    let given_level = if a["level"].is_null() { None } else { Some(level_arg(c, a, "level")?) };
    // (outer ring, holes) per slab
    let (level, shapes): (i64, Vec<(Vec<P2>, Vec<Vec<P2>>)>) = match (&a["walls"], &a["room"]) {
        (J::Null, J::Null) => {
            let level = given_level.ok_or_else(|| bad("level", "give level, walls or room"))?;
            let rings = c.ed.model.wall_outlines(level).map_err(|e| e.to_string())?;
            if rings.is_empty() {
                let why = "nothing to lay: no wall group on this level".to_string();
                return Err(CmdError::wire(ErrorCode::NoEffect, why));
            }
            (level, rings.into_iter().map(|r| (r, vec![])).collect())
        }
        (w, J::Null) => {
            let list = w.as_array().filter(|l| !l.is_empty() && l.len() <= MAX_WALLS);
            let list = list.ok_or_else(|| bad("walls", &format!("needs 1..={MAX_WALLS} wall references")))?;
            let mut walls = vec![];
            for v in list {
                let s = v.as_str().ok_or_else(|| bad("walls", "needs wall references"))?;
                let (_, id) = row_of(c, s, &["wall"])?;
                walls.push((s.to_string(), wall_row(c, id)?));
            }
            let level = given_level.unwrap_or(walls[0].1.level);
            (level, vec![(chain(&walls)?, vec![])])
        }
        (J::Null, r) => {
            let s = r.as_str().ok_or_else(|| bad("room", "needs room:ID"))?;
            let (_, id) = row_of(c, s, &["room"])?;
            let m = &c.ed.model;
            let room_level: i64 = m
                .sql()
                .query_row("SELECT level FROM room WHERE id=?1", [id], |r| r.get(0))
                .map_err(|_| not_found(format!("no room {id}")))?;
            let q = m.room_quantities(id).map_err(|e| e.to_string())?;
            let mut rings = q.map(|q| q.rings).unwrap_or_default();
            if rings.is_empty() {
                return Err(bad("room", &format!("{} is not enclosed", super::fmt::text(s))));
            }
            let outer = rings.remove(0);
            (given_level.unwrap_or(room_level), vec![(outer, rings)])
        }
        _ => return Err(bad("room", "give either walls or room, not both")),
    };
    let items = shapes
        .into_iter()
        .map(|(outer, holes)| NewElem::Slab { level, stype: stype.clone(), offset, outer, holes })
        .collect();
    create(c, a, cx, items)
}

pub fn openings_along(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let kind = match a["kind"].as_str() {
        Some(k @ ("door" | "window")) => k,
        _ => return Err(bad("kind", "needs door or window")),
    };
    let door = kind == "door";
    let width = opt_num(a, "width", if door { 0.9 } else { 1.2 }, 0.0, true)?;
    let height = opt_num(a, "height", if door { 2.1 } else { 1.4 }, 0.0, true)?;
    let sill = opt_num(a, "sill", if door { 0.0 } else { 0.9 }, 0.0, false)?;
    let margin = opt_num(a, "margin", 0.6, 0.0, false)?;
    let per_wall = match (&a["count"], &a["spacing"]) {
        (J::Null, _) => None,
        (n, J::Null) => match n.as_u64() {
            Some(n @ 1..=50) => Some(n as usize),
            _ => return Err(bad("count", "needs a whole number 1..=50 per wall")),
        },
        _ => return Err(bad("count", "give either count or spacing, not both")),
    };
    let spacing = match per_wall {
        Some(_) => 0.0,
        None if a["spacing"].is_null() => return Err(bad("spacing", "give count or spacing")),
        None => opt_num(a, "spacing", 0.0, width, false)?,
    };
    let list = a["walls"].as_array().filter(|l| !l.is_empty() && l.len() <= MAX_WALLS);
    let list = list.ok_or_else(|| bad("walls", &format!("needs 1..={MAX_WALLS} wall references")))?;
    let mut items = vec![];
    let mut skipped = vec![];
    for v in list {
        let s = v.as_str().ok_or_else(|| bad("walls", "needs wall references"))?;
        let (r, id) = row_of(c, s, &["wall"])?;
        let w = wall_row(c, id)?;
        if w.bulge.abs() > 1e-9 {
            skipped.push(format!("{s}: an arc wall; place its openings with create_elements"));
            continue;
        }
        let len = (w.b.0 - w.a.0).hypot(w.b.1 - w.a.1);
        let room = len - 2.0 * margin - width;
        if room < -1e-9 {
            skipped.push(format!("{s}: {len:.2} m is too short"));
            continue;
        }
        let centres: Vec<f64> = match per_wall {
            Some(n) => (0..n).map(|i| len * (i + 1) as f64 / (n + 1) as f64).collect(),
            None => {
                let n = (room / spacing + 1e-9).floor() as usize + 1;
                (0..n).map(|i| len / 2.0 + (i as f64 - (n - 1) as f64 / 2.0) * spacing).collect()
            }
        };
        let q = "SELECT along, width FROM opening WHERE wall=?1";
        let mut taken: Vec<(f64, f64)> = {
            let mut st = c.ed.model.sql().prepare(q).map_err(|e| e.to_string())?;
            let rows = st.query_map([id], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)));
            let v: Vec<(f64, f64)> = rows.map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
            v
        };
        for x in centres {
            let along = x - width / 2.0;
            let fits = along >= margin - 1e-9 && along + width <= len - margin + 1e-9;
            let clash = taken.iter().any(|t| along < t.0 + t.1 - 1e-9 && t.0 < along + width - 1e-9);
            if !fits || clash {
                let why = if fits { "meets another opening" } else { "does not fit inside the margins" };
                skipped.push(format!("{s}: the {kind} at {x:.2} m {why}"));
                continue;
            }
            taken.push((along, width));
            items.push(NewElem::Opening { wall: r.clone(), along, width, height, sill, kind: kind.to_string() });
        }
    }
    if items.is_empty() {
        let why = format!("nothing to place: {}", skipped.join("; "));
        return Err(CmdError::wire(ErrorCode::NoEffect, why));
    }
    if items.len() > MAX_OPENINGS {
        return Err(bad("walls", &format!("{} openings in one call; at most {MAX_OPENINGS}", items.len())));
    }
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(items.len() as u32, item);
    let created = (0..items.len()).map(|i| format!("{kind}:n{}", slot0 + i as u32)).collect();
    let added = c.add_item(title_of(a), why_of(a), PlanOp::Create { slot0, items }, cx.actor)?;
    let mut out = added_of(added, created);
    out.skipped = skipped;
    Ok(reply(c, &out))
}

/// The category words a copy takes: every table but roofs unless `include` names them.
fn storey_tables(a: &J) -> Result<Vec<&'static str>, String> {
    let Some(list) = a["include"].as_array() else {
        if a["include"].is_null() {
            return Ok(STOREY_TABLES.iter().filter(|t| t.0 != "roof").map(|t| t.1).collect());
        }
        return Err(bad("include", "needs a list of categories"));
    };
    let words: Vec<&str> = STOREY_TABLES.iter().map(|t| t.0).collect();
    let mut out = vec![];
    for v in list {
        let w = v.as_str().unwrap_or_default();
        if matches!(w, "door" | "window") {
            return Err(bad("include", "doors and windows come with their walls; include wall"));
        }
        let t = STOREY_TABLES.iter().find(|t| t.0 == w);
        let t = t.ok_or_else(|| bad("include", &format!("needs words of {}", words.join(", "))))?;
        if !out.contains(&t.1) {
            out.push(t.1);
        }
    }
    if out.is_empty() {
        return Err(bad("include", "needs one category or more"));
    }
    Ok(out)
}

pub fn copy_storey(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let from = level_arg(c, a, "from_level")?;
    let tables = storey_tables(a)?;
    let all = levels(&c.ed.model).map_err(|e| e.to_string())?;
    let z0 = all.iter().find(|l| l.0 == from).map_or(0.0, |l| l.2);
    let to = match (&a["to_levels"], &a["count"]) {
        (J::Null, J::Null) => return Err(bad("count", "give to_levels or count")),
        (J::Null, n) => {
            let n = n.as_u64().filter(|n| (1..=MAX_STOREYS).contains(n));
            let n = n.ok_or_else(|| bad("count", &format!("needs a whole number 1..={MAX_STOREYS}")))?;
            let step = match &a["elevation_step"] {
                J::Null => storey_height(c, from)?,
                _ => opt_num(a, "elevation_step", 0.0, 0.0, true)?,
            };
            let prefix = name_arg(a, "name_prefix")?.unwrap_or_else(|| "Level".to_string());
            let mut names: Vec<String> = all.iter().map(|l| l.1.clone()).collect();
            let mut k = all.len();
            let mut to = vec![];
            for i in 1..=n {
                let z = z0 + i as f64 * step;
                if let Some(l) = all.iter().find(|l| (l.2 - z).abs() < JOIN) {
                    to.push(StoreyTo::Level(l.0));
                    continue;
                }
                let name = loop {
                    k += 1;
                    let s = format!("{prefix} {k}");
                    if !names.contains(&s) {
                        break s;
                    }
                };
                names.push(name.clone());
                to.push(StoreyTo::New { name, elevation: z });
            }
            to
        }
        (list, J::Null) => {
            let list = list.as_array().filter(|l| !l.is_empty() && l.len() as u64 <= MAX_STOREYS);
            let list = list.ok_or_else(|| bad("to_levels", &format!("needs 1..={MAX_STOREYS} levels")))?;
            let mut to = vec![];
            for v in list {
                let s = v.as_str().ok_or_else(|| bad("to_levels", "needs level:ID or names"))?;
                let id = level_named(c, s)?;
                if id == from {
                    return Err(bad("to_levels", "a level cannot take a copy of itself"));
                }
                if !to.contains(&StoreyTo::Level(id)) {
                    to.push(StoreyTo::Level(id));
                }
            }
            to
        }
        _ => return Err(bad("count", "give either to_levels or count, not both")),
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::CopyStorey { from, to, tables }))
}
