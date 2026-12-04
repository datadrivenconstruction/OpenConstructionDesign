// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `review_design`: fills the pure review (`design_review.rs`) from the open model and answers
//! the tool call. Read-only; the numbers come from the scratch copy, the norm values from the
//! project's country.

use super::design_review::{self as dr, Input};
use super::fmt::Out;
use super::layout_check as lc;
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_model::checks::norm_kinds::PlanFacts;
use ddc_model::checks::norm_pack::PackSet;
use serde_json::{json, Value as J};

/// Country fields the review reads.
const KEYS: [&str; 9] = [
    "room.area_min",
    "room.width_min",
    "room.height_min",
    "room.window_ratio_min",
    "door.width_min",
    "door.height_min",
    "stair.riser_max",
    "stair.tread_min",
    "stair.headroom_min",
];

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 50;

fn sql(e: rusqlite::Error) -> String {
    e.to_string()
}

fn norms_of(c: &Core) -> Result<dr::Norms, String> {
    let m = &c.ed.model;
    let mut n = dr::Norms { country: m.project_country().map_err(|e| e.to_string())?, ..dr::Norms::default() };
    for k in KEYS {
        let f = m.country_field(k).map_err(|e| e.to_string())?;
        let mut vals = vec![];
        for v in &f.values {
            // a value that holds only in a zone, a typology or a condition is not judged here
            if !(v.applies.is_empty() && v.zone.is_empty() && v.typology.is_empty()) {
                continue;
            }
            let Some(x) = v.value.as_num() else { continue };
            let title = v.source.as_ref().map(|s| s.title.as_str()).unwrap_or("");
            let origin = if v.origin.is_empty() { "project value" } else { v.origin.as_str() };
            let source = format!("{origin} {title} {}", v.clause).split_whitespace().collect::<Vec<_>>().join(" ");
            vals.push(dr::NormVal { value: x, kinds: v.room_kind.clone(), source });
        }
        if !vals.is_empty() {
            n.vals.insert(k.to_string(), vals);
        }
    }
    Ok(n)
}

/// The model as plain data.
pub fn input_of(c: &Core) -> Result<Input, String> {
    let ed = &c.ed;
    let plan = lc::plan_of(ed)?;
    let db = ed.model.sql();
    let mut i = Input { norms: norms_of(c)?, ..Input::default() };
    let mut st = db.prepare("SELECT id, name FROM level ORDER BY elevation, id").map_err(sql)?;
    i.levels = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    // the pack that names the room kinds and measures the stairs; without one the names decide
    let set = PackSet::embedded();
    let facts = ed
        .model
        .effective_norm_pack(&set, "en", None)
        .ok()
        .and_then(|id| set.resolve(&id).ok())
        .and_then(|pack| PlanFacts::from_model(&ed.model, &pack).ok());
    let mut st = db.prepare("SELECT id, level, name, height FROM room ORDER BY id").map_err(sql)?;
    let rows: Vec<(i64, i64, String, f64)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    for (id, level, name, height) in rows {
        let Some(sp) = plan.space.rooms.iter().find(|r| r.id == id) else { continue };
        let Some(ring) = sp.rings.first().cloned().filter(|r| r.len() >= 3) else { continue };
        let area = ed.model.room_quantities(id).map_err(|e| e.to_string())?.map_or_else(|| dr::shoelace(&ring), |q| q.area);
        let kind = facts
            .as_ref()
            .and_then(|f| f.rooms.iter().find(|r| r.key.1 == id).map(|r| r.kind.clone()))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| dr::kind_from_name(&name));
        i.rooms.push(dr::Room { id, level, name, kind, ring, area, height });
    }
    i.walls = plan.walls.iter().map(|w| dr::Wall { id: w.id, level: w.level, a: w.a, b: w.b, thick: w.thick }).collect();
    let mut st = db.prepare("SELECT id, wall, along, width, sill, height, kind FROM opening ORDER BY id").map_err(sql)?;
    let rows = st
        .query_map([], |r| {
            let kind: String = r.get(6)?;
            Ok(dr::Opening {
                id: r.get(0)?,
                wall: r.get(1)?,
                window: kind == "window",
                void: kind != "window" && kind != "door",
                along: r.get(2)?,
                width: r.get(3)?,
                sill: r.get(4)?,
                height: r.get(5)?,
            })
        })
        .map_err(sql)?;
    i.openings = rows.collect::<Result<_, _>>().map_err(sql)?;
    let mut st = db
        .prepare("SELECT s.id, s.level, s.max_riser, q.risers, q.riser, q.tread FROM stair s JOIN stair_qty q ON q.stair=s.id ORDER BY s.id")
        .map_err(sql)?;
    let rows: Vec<(i64, i64, f64, i64, f64, f64)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    for (id, level, max_riser, risers, riser, tread) in rows {
        let headroom = facts.as_ref().and_then(|f| f.stairs.iter().find(|s| s.key.1 == id)).and_then(|s| s.vals.get("headroom").copied());
        i.stairs.push(dr::Stair { id, level, rise: risers as f64 * riser, max_riser, tread, riser, headroom });
    }
    let mut st = db.prepare("SELECT id, level, ax, ay, bx, by FROM beam ORDER BY id").map_err(sql)?;
    let rows = st.query_map([], |r| Ok(dr::Beam { id: r.get(0)?, level: r.get(1)?, a: (r.get(2)?, r.get(3)?), b: (r.get(4)?, r.get(5)?) })).map_err(sql)?;
    i.beams = rows.collect::<Result<_, _>>().map_err(sql)?;
    let mut st = db.prepare("SELECT id, level, x, y FROM col ORDER BY id").map_err(sql)?;
    let rows = st.query_map([], |r| Ok(dr::Column { id: r.get(0)?, level: r.get(1)?, at: (r.get(2)?, r.get(3)?) })).map_err(sql)?;
    i.columns = rows.collect::<Result<_, _>>().map_err(sql)?;
    let mut st = db
        .prepare("SELECT c.id, f.name FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family ORDER BY c.id")
        .map_err(sql)?;
    let names: std::collections::BTreeMap<i64, String> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    for e in plan.space.els.iter().filter(|e| e.cat == "comp" && !plan.hosted.contains(&e.id)) {
        i.pieces.push(dr::Piece { id: e.id, level: e.level, name: names.get(&e.id).cloned().unwrap_or_default(), lo: e.lo, hi: e.hi });
    }
    Ok(i)
}

pub fn review_design(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let level = a["level"].as_i64();
    if let Some(l) = level.filter(|l| !c.ed.levels().iter().any(|x| x.0 == *l)) {
        return Err(format!("no level {l}"));
    }
    let limit = match a.get("limit") {
        None | Some(J::Null) => DEFAULT_LIMIT,
        Some(v) => v.as_u64().filter(|n| (1..=MAX_LIMIT as u64).contains(n)).ok_or("limit must be 1 to 50")? as usize,
    };
    let input = input_of(c)?;
    let found = dr::review(&input, level);
    let mut o = Out::new(c.max_chars);
    o.put("units", &json!({"length": "m", "area": "m2"}));
    o.put("country", &json!(if input.norms.country.is_empty() { "none chosen: generic practice" } else { input.norms.country.as_str() }));
    o.put("rules_ran", &json!(dr::RULES));
    o.put("total", &json!(found.len()));
    o.put("by_severity", &dr::by_severity(&found));
    o.put("rooms_reviewed", &json!(input.rooms.len()));
    // findings are this program's own text: written whole, as many as the budget holds
    let budget = o.left().saturating_sub(900);
    let (mut shown, mut used) = (vec![], 0usize);
    for (n, f) in found.iter().take(limit).enumerate() {
        let j = f.json(n + 1);
        let cost = j.to_string().chars().count() + 1;
        if used + cost > budget {
            break;
        }
        used += cost;
        shown.push(j);
    }
    let left = found.len() - shown.len();
    o.put_own("findings", &J::Array(shown));
    if left > 0 {
        o.put_own("findings_more", &json!(left));
    }
    let note = if found.is_empty() {
        "no findings; this covers room size and proportion, daylight, door size and access, stair rise and run, wet stacking, long beams and furniture clearance, not code compliance"
    } else {
        "blocker and major findings first. Apply each fix.calls in order (they are complete calls), then run review_design again; say what is left and why before the person applies"
    };
    o.put_own("note", &json!(note));
    Ok(o.finish().into())
}
