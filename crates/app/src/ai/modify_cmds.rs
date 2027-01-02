// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Handlers of the modify, level and room commands: they check the arguments, add one plan item
//! (`modify_plan`) and answer what it created. Lengths are metres, angles degrees
//! counter-clockwise.

use super::exec::ModelStep;
use super::modify_plan::{cat_of_table, levels, JoinMode, LoadChange, ModifyAct, ToolAct, P2};
use super::plan::{ElRef, PlanOp, Targets};
use super::session::{Core, Done};
use super::tools_write::{added_of, note_skips, reply, target_of, title_of, why_of};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::{LoadPlace, LoadSet, TagCat};
use serde_json::{json, Value as J};

/// Most copies one call makes (`limits::COPIES`, a setting).
pub fn max_copies() -> usize {
    ddc_ai::limits::COPIES.get_us()
}

pub(super) fn bad(path: &str, why: &str) -> String {
    format!("args.{path}: {why}")
}

pub(super) fn finite(v: &J) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

fn numbers(v: &J) -> Option<Vec<f64>> {
    v.as_array()?.iter().map(finite).collect()
}

/// A word of `words` in any case, or a near miss a model writes (`near`: "gabled" for gable),
/// so the call is not refused for its spelling.
pub(crate) fn word_of<'a>(s: &str, words: &[&'a str], near: &[(&str, &'a str)]) -> Option<&'a str> {
    let s = s.trim().to_lowercase().replace(['_', '-'], " ");
    let s = s.strip_suffix(" roof").unwrap_or(s.as_str());
    words.iter().copied().find(|w| *w == s).or_else(|| near.iter().find(|n| n.0 == s).map(|n| n.1))
}

pub(super) fn pair(v: &J) -> Option<P2> {
    match numbers(v)?.as_slice() {
        [x, y] => Some((*x, *y)),
        _ => None,
    }
}

pub(super) fn point(a: &J, k: &str) -> Result<P2, String> {
    pair(&a[k]).ok_or_else(|| bad(k, "needs [x, y] in metres"))
}

pub(super) fn number(a: &J, k: &str, unit: &str) -> Result<f64, String> {
    finite(&a[k]).ok_or_else(|| bad(k, &format!("needs a number in {unit}")))
}

pub(super) fn flag(a: &J, k: &str, default: bool) -> Result<bool, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => v.as_bool().ok_or_else(|| bad(k, "needs true or false")),
    }
}

fn count(a: &J) -> Result<usize, String> {
    match a["count"].as_u64() {
        Some(n) if (2..=max_copies() as u64 + 1).contains(&n) => Ok(n as usize),
        Some(n) if n > max_copies() as u64 + 1 => Err(bad("count", &ddc_ai::limits::COPIES.refusal(format!("{} copies", n - 1)))),
        _ => Err(bad("count", &format!("needs a whole number 2..={}", max_copies() + 1))),
    }
}

/// Detached dimensions an answer names; their count is always whole.
const DETACHED_MAX: usize = ddc_ai::limits::DETACHED_REFS.us();

/// Adds the item; the answer names every element it created, such as `wall:12`.
pub(super) fn add_op(c: &mut Core, a: &J, cx: &CallCx<'_>, op: PlanOp) -> Result<Done, String> {
    ddc_model::take_loose_railings();
    ddc_model::take_left_open();
    // kept per thread: only the problems of this call are reported
    ddc_model::take_follow_problems();
    let before = crate::comp_host_ui::detached(&c.ed.model);
    let r = c.add_item(title_of(a), why_of(a), op, cx.actor)?;
    let lost: Vec<i64> = crate::comp_host_ui::detached(&c.ed.model).into_iter().filter(|d| !before.contains(d)).collect();
    let loose = crate::status::loose_text(ddc_model::take_loose_railings().len());
    let corners = crate::status::left_open_text(&ddc_model::take_left_open());
    let created = c
        .plan
        .steps
        .iter()
        .filter(|s| s.0 == r.0)
        .flat_map(|s| s.1.iter())
        .filter_map(|s| match s {
            ModelStep::Tool { expect, .. } => Some(expect),
            _ => None,
        })
        .flatten()
        .map(|(table, id)| format!("{}:{id}", cat_of_table(table)))
        .collect();
    let mut out = added_of(r, created);
    note_skips(c, &mut out);
    let mut done = reply(c, &out);
    if let Some(t) = loose {
        done.reply.text = with_field(&done.reply.text, "railings", &t);
    }
    if let Some(t) = corners {
        done.reply.text = with_field(&done.reply.text, "corners", &t);
    }
    if let Some(t) = crate::mep_follow::status_text(&ddc_model::take_follow_problems()) {
        done.reply.text = with_field(&done.reply.text, "network", &t);
    }
    if !lost.is_empty() {
        let refs: Vec<String> = lost.iter().take(DETACHED_MAX).map(|d| format!("dim:{d}")).collect();
        let note = "these dimensions lost what they measure and stay detached; undo of this step attaches them again";
        done.reply.text = with_json(&done.reply.text, "detached_dimensions", &json!({"count": lost.len(), "refs": refs, "note": note}));
    }
    Ok(done)
}

/// [`add_op`] with what the copy step had to tell besides its elements.
pub(super) fn add_noted(c: &mut Core, a: &J, cx: &CallCx<'_>, op: PlanOp) -> Result<Done, String> {
    super::paste_skips::take_note();
    let mut done = add_op(c, a, cx, op)?;
    if let Some((key, v)) = super::paste_skips::take_note() {
        done.reply.text = with_json(&done.reply.text, key, &v);
    }
    Ok(done)
}

fn add(c: &mut Core, a: &J, cx: &CallCx<'_>, act: ModifyAct) -> Result<Done, String> {
    let target = target_of(c, &a["target"]).map_err(|e| bad("target", &e))?;
    super::modify_plan::take_load_answer();
    let mut done = add_noted(c, a, cx, PlanOp::Modify { target, act })?;
    if let Some(t) = super::modify_plan::take_load_answer() {
        done.reply.text = with_field(&done.reply.text, "loads", &t);
    }
    Ok(done)
}

/// The JSON answer `text` with one more field at its end.
pub(super) fn with_field(text: &str, key: &str, value: &str) -> String {
    with_json(text, key, &J::from(value))
}

pub(super) fn with_json(text: &str, key: &str, value: &J) -> String {
    match text.trim_end().strip_suffix('}') {
        Some(head) => format!("{head},\"{key}\":{value}}}"),
        None => text.to_string(),
    }
}

/// A level argument: its id (`3` or `level:3`) or the exact name.
pub(super) fn level_arg(c: &Core, a: &J, k: &str) -> Result<i64, String> {
    let all = levels(&c.ed.model).map_err(|e| e.to_string())?;
    if let Some(n) = a[k].as_i64() {
        return all.iter().find(|l| l.0 == n).map(|l| l.0).ok_or_else(|| {
            CmdError::wire(ErrorCode::NotFound, format!("no level {n}; list_levels shows them"))
        });
    }
    let s = a[k].as_str().map(str::trim).ok_or_else(|| bad(k, "needs a level id, level:ID or a name"))?;
    let id = match s.strip_prefix("level:") {
        Some(n) => n.trim().parse::<i64>().ok().filter(|id| all.iter().any(|l| l.0 == *id)),
        // a name first; a bare number that names no level is its id, as list_levels shows it
        None => all.iter().find(|l| l.1 == s).map(|l| l.0).or_else(|| {
            s.parse::<i64>().ok().filter(|id| all.iter().any(|l| l.0 == *id))
        }),
    };
    id.ok_or_else(|| {
        let why = format!("no level {}; list_levels shows them", super::fmt::text(s));
        CmdError::wire(ErrorCode::NotFound, why)
    })
}

pub(super) fn name_arg(a: &J, k: &str) -> Result<Option<String>, String> {
    match &a[k] {
        J::Null => Ok(None),
        v => match v.as_str().map(str::trim) {
            Some(s) if !s.is_empty() && s.chars().count() <= 80 => Ok(Some(s.to_string())),
            _ => Err(bad(k, "needs a name of 1..=80 characters")),
        },
    }
}

pub fn flip_openings(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if !a["each"].is_null() || !a["hinge"].is_null() || !a["opens_into"].is_null() {
        return set_hands(c, a, cx);
    }
    let hand = match a["flip"].as_str() {
        Some("hand") => true,
        Some("facing") => false,
        _ => return Err(bad("flip", "needs hand or facing, or give hinge / opens_into")),
    };
    let done = add(c, a, cx, ModifyAct::Flip { hand })?;
    let ids = hand_rows(c, &[target_of(c, &a["target"]).map_err(|e| bad("target", &e))?]);
    Ok(super::hand::with_hands(done, &super::hand::lines(&c.ed.model, &ids)))
}

/// `flip_openings` by words: one hinge / opens_into for the target, or one per entry of `each`.
fn set_hands(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if !a["flip"].is_null() {
        return Err(bad("flip", "toggles; leave it out when hinge, opens_into or each say what is wanted"));
    }
    let ask = |o: &J, path: &str| super::hand::Hand::of(o).map_err(|e| bad(path, &e))?.ok_or_else(|| bad(path, "needs hinge or opens_into"));
    let mut asks = vec![];
    if let Some(list) = a["each"].as_array() {
        for (i, o) in list.iter().enumerate() {
            let t = target_of(c, &serde_json::json!({ "refs": [o["ref"]] })).map_err(|e| bad("each", &e))?;
            asks.push((t, ask(o, &format!("each[{i}]"))?));
        }
    } else {
        asks.push((target_of(c, &a["target"]).map_err(|e| bad("target", &e))?, ask(a, "hinge")?));
    }
    let targets: Vec<Targets> = asks.iter().map(|x| x.0.clone()).collect();
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Hand(asks)))?;
    let ids = hand_rows(c, &targets);
    Ok(super::hand::with_hands(done, &super::hand::lines(&c.ed.model, &ids)))
}

/// The openings behind the references of `targets`, with whether each is a door.
fn hand_rows(c: &Core, targets: &[Targets]) -> Vec<(i64, bool)> {
    let refs = targets.iter().flat_map(|t| match t {
        Targets::Refs(r) => r.clone(),
        _ => vec![],
    });
    let all = super::hand::openings(&c.ed.model);
    refs.filter_map(|r| match r.id {
        super::plan::IdOrNew::Id(id) => all.iter().find(|o| o.0 == id).map(|o| (o.0, o.2)),
        super::plan::IdOrNew::New(s) => c.plan.slots.get(&s).and_then(|id| all.iter().find(|o| o.0 == *id)).map(|o| (o.0, o.2)),
    })
    .collect()
}

/// `distribute_openings`: copies of a door or window along its wall at equal spacing between
/// the end margins, or at a fixed spacing; the Distribute tool's step with its defaults.
pub fn distribute_openings(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let r = a["opening"].as_str().map(str::trim).ok_or_else(|| bad("opening", "needs a door or window, door:5"))?;
    let (cat, opening) = super::qspatial::parse_ref(r).map_err(|e| bad("opening", &e))?;
    if !matches!(cat, "door" | "window" | "opening") {
        return Err(bad("opening", "needs a door or window, door:5"));
    }
    let n = match a["count"].as_u64() {
        Some(n) if (1..=200).contains(&n) => n as usize,
        _ => return Err(bad("count", "needs a whole number 1..=200")),
    };
    let margin = match &a["margin"] {
        J::Null => 0.6,
        v => finite(v).filter(|x| *x >= 0.0).ok_or_else(|| bad("margin", "metres, 0 or more"))?,
    };
    let mode = match &a["spacing"] {
        J::Null => ddc_model::DistMode::Equal { margin },
        v => {
            let step = finite(v).filter(|x| *x > 0.0).ok_or_else(|| bad("spacing", "metres above 0"))?;
            ddc_model::DistMode::Step { margin, step }
        }
    };
    let link = flag(a, "linked", true)?;
    add_noted(c, a, cx, PlanOp::Tool(ToolAct::Distribute { opening, n, mode, link }))
}

pub fn join_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let mode = match a["action"].as_str() {
        Some("join") => JoinMode::Join,
        Some("unjoin") => JoinMode::Unjoin,
        Some("switch") => JoinMode::Switch,
        Some("one_wall") => JoinMode::OneWall,
        _ => return Err(bad("action", "needs join, unjoin, switch or one_wall")),
    };
    add(c, a, cx, ModifyAct::Join(mode))
}

/// `repeat_storey`: Paste to levels on `count` new levels `step` metres apart, one undo step.
pub fn repeat_storey(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let count = a["count"]
        .as_u64()
        .filter(|n| (1..=MAX_REPEAT).contains(n))
        .ok_or_else(|| bad("count", &format!("needs a whole number from 1 to {MAX_REPEAT}")))? as usize;
    let step = number(a, "step", "metres")?;
    if !step.is_finite() || step.abs() < 0.01 || step.abs() > 100.0 {
        return Err(bad("step", "needs the storey height in metres, 0.01 to 100 in size"));
    }
    let name = name_arg(a, "name")?.unwrap_or_else(|| "Storey {n}".to_string());
    if !name.contains("{n}") {
        return Err(bad("name", "needs {n}, the storey number, so every level gets its own name"));
    }
    let all = levels(&c.ed.model).map_err(|e| e.to_string())?;
    for k in 1..=count {
        let one = name.replace("{n}", &(k + 1).to_string());
        if all.iter().any(|l| l.1 == one) {
            return Err(bad("name", &format!("a level named {one} exists already")));
        }
    }
    let (walls, openings) = (top_id(c, "wall"), top_id(c, "opening"));
    let mut done = add(c, a, cx, ModifyAct::RepeatStorey { count, step, name })?;
    if step > 0.0 {
        let mut notes = super::scene_cmd::copy_up_notes(&c.ed.model, walls, openings);
        // thirty storeys say the same thirty times: the first ones and the count are enough
        if notes.len() > NOTES_MOST {
            let more = notes.len() - NOTES_MOST;
            notes.truncate(NOTES_MOST);
            notes.push(format!("and {more} more of the kind: check_layout lists them"));
        }
        done.reply.text = super::scene_cmd::with_list(&done.reply.text, "lacks", &notes);
    }
    Ok(done)
}

/// Most notes on what a repeated storey left wrong.
const NOTES_MOST: usize = 12;

/// The highest id in `table`, 0 when it is empty.
fn top_id(c: &Core, table: &str) -> i64 {
    c.ed.model.sql().query_row(&format!("SELECT COALESCE(max(id), 0) FROM {table}"), [], |r| r.get(0)).unwrap_or(0)
}

/// Most storeys one `repeat_storey` call adds.
pub const MAX_REPEAT: u64 = 200;

/// The ribbon's Make family (`family_make.rs`): the target becomes one instance of a new family.
pub fn make_family(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let name = match &a["name"] {
        J::Null => None,
        v => match v.as_str().map(str::trim) {
            Some(s) if !s.is_empty() && s.chars().count() <= ddc_ai::catalog::MAX_FAMILY_NAME => {
                Some(s.to_string())
            }
            _ => return Err(bad("name", "needs a family name")),
        },
    };
    add(c, a, cx, ModifyAct::MakeFamily { name })
}

pub fn create_level(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let name = name_arg(a, "name")?.ok_or_else(|| bad("name", "needs a name"))?;
    let elevation = number(a, "elevation", "metres")?;
    let all = levels(&c.ed.model).map_err(|e| e.to_string())?;
    if all.iter().any(|l| l.1 == name) {
        return Err(bad("name", "a level of that name exists already"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::AddLevel { name, elevation }))
}

/// Points of every run and cable as stored: what a moved level carries shows by their change.
fn service_points(m: &ddc_model::Model) -> std::collections::BTreeMap<(&'static str, i64), String> {
    let mut out = std::collections::BTreeMap::new();
    for (table, sql) in [("mep_run", "SELECT id, points FROM mep_run"), ("elec_cable", "SELECT id, points FROM elec_cable")] {
        let Ok(mut st) = m.sql().prepare(sql) else { continue };
        let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))) else { continue };
        out.extend(rows.flatten().map(|(id, pts)| ((table, id), pts)));
    }
    out
}

fn moved_services(m: &ddc_model::Model, before: &std::collections::BTreeMap<(&'static str, i64), String>) -> Option<String> {
    let now = service_points(m);
    let moved: Vec<&(&str, i64)> = before.iter().filter(|(k, p)| now.get(*k).is_some_and(|n| n != *p)).map(|x| x.0).collect();
    let names: Vec<String> = moved.iter().take(20).map(|(t, id)| format!("{}:{id}", cat_of_table(t))).collect();
    let more = moved.len().saturating_sub(names.len());
    let tail = if more > 0 { format!(", and {more} more") } else { String::new() };
    (!moved.is_empty()).then(|| format!("{} runs and cables moved or changed length with the levels: {}{tail}", moved.len(), names.join(", ")))
}

pub fn edit_level(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let id = level_arg(c, a, "level")?;
    let name = name_arg(a, "name")?;
    let elevation = match &a["elevation"] {
        J::Null => None,
        _ => Some(number(a, "elevation", "metres")?),
    };
    if name.is_none() && elevation.is_none() {
        return Err(bad("name", "give a new name, a new elevation or both"));
    }
    let said = format!(
        "level:{id} gets{}{} on Apply; a level is not an element, so changes counts it as 0",
        name.as_ref().map(|n| format!(" name {}", super::fmt::text(n))).unwrap_or_default(),
        elevation.map(|z| format!(" elevation {z} m")).unwrap_or_default()
    );
    let before = c.ed.model.level_elevations().map_err(|e| e.to_string())?;
    let services = service_points(&c.ed.model);
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::EditLevel { id, name, elevation }))?;
    done.reply.text = with_field(&done.reply.text, "level", &said);
    // a kept distance between levels carries others along
    let moved = super::project_tools::moved_levels(&c.ed.model, &before);
    if !moved.is_empty() {
        done.reply.text = with_json(&done.reply.text, "moved_levels", &J::from(moved));
    }
    if let Some(t) = moved_services(&c.ed.model, &services) {
        done.reply.text = with_field(&done.reply.text, "services", &t);
    }
    let left = c.ed.model.storey_leftovers(&before).map_err(|e| e.to_string())?;
    if !left.is_empty() {
        let names: Vec<String> = left
            .iter()
            .take(20)
            .map(|(table, id, h, storey)| format!("{}:{id} {h:.2} m in a {storey:.2} m storey", cat_of_table(table)))
            .collect();
        let more = left.len().saturating_sub(names.len());
        let tail = if more > 0 { format!(", and {more} more") } else { String::new() };
        done.reply.text = with_field(&done.reply.text, "did_not_follow", &format!("{}{tail}", names.join(", ")));
    }
    Ok(done)
}

/// `set_georef`: base point, true north, scale and coordinate system through `edit_georef`,
/// the function the project window uses. Only the values given change.
pub fn set_georef(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let num = |k: &str, unit: &str| match &a[k] {
        J::Null => Ok(None),
        _ => number(a, k, unit).map(Some),
    };
    let text = |k: &str| match &a[k] {
        J::Null => Ok(None),
        v => v.as_str().map(|t| Some(t.trim().to_string())).ok_or_else(|| bad(k, "needs text")),
    };
    let edit = ddc_model::GeoEdit {
        eastings: num("eastings", "metres")?,
        northings: num("northings", "metres")?,
        height: num("height", "metres")?,
        north_deg: num("rotation", "degrees")?,
        scale: num("scale", "a ratio above 0")?,
        crs_code: text("crs")?,
        crs_name: text("crs_name")?,
        crs_vertical: text("vertical_datum")?,
    };
    let cur = c.ed.model.site().map_err(|e| e.to_string())?;
    let new = edit.checked(&cur).map_err(|e| bad("crs", &e.to_string()))?;
    if new == cur {
        return Err(bad("eastings", "give a value that differs from the stored georeference"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Georef(edit)))
}

/// `set_project_units`: the project length unit through `set_project_length_unit`, the setter
/// the Project information window calls too. The metre is stored as no unit.
pub fn set_project_units(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let u = a["length_unit"].as_str().map(str::trim).ok_or_else(|| bad("length_unit", "needs m, mm, cm, ft or in"))?;
    if !ddc_model::LENGTH_UNITS.contains(&u) {
        return Err(bad("length_unit", "needs m, mm, cm, ft or in"));
    }
    let unit = (u != "m").then(|| u.to_string());
    if unit == c.ed.model.project_length_unit().map_err(|e| e.to_string())? {
        return Err(bad("length_unit", "the project already has this unit"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::LengthUnit(unit)))
}

/// `set_display_units`: metric or imperial as a project field the sheets, exports and the
/// command line read; the editor follows it when the plan is applied.
pub fn set_display_units(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let u = a["units"].as_str().map(str::trim).filter(|u| ["metric", "imperial"].contains(u));
    let u = u.ok_or_else(|| bad("units", "needs metric or imperial"))?;
    if c.ed.model.display_units().map_err(|e| e.to_string())?.as_deref() == Some(u) {
        return Err(bad("units", "the project already has these display units"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::DisplayUnits(u.to_string())))
}

/// `insert_mep_fitting`: a transition or an end cap on one run, as the "Insert fitting" window.
pub fn insert_mep_fitting(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use crate::fitting_insert::{other_dns, Kind};
    use ddc_geom::mep::{Domain, Shape};
    let r = a["run"].as_str().map(str::trim).ok_or_else(|| bad("run", "needs mep:ID"))?;
    let run = match super::qspatial::parse_ref(r) {
        Ok(("mep", id)) => id,
        _ => return Err(bad("run", "needs mep:ID")),
    };
    let s = c.ed.model.mep_run(run).map_err(|_| {
        CmdError::wire(ErrorCode::NotFound, format!("no run mep:{run}; {} lists them", super::advice::rows_call("mep")))
    })?;
    let kind = match a["kind"].as_str() {
        Some("transition") => Kind::Transition,
        Some("cap") => Kind::Cap,
        _ => return Err(bad("kind", "needs transition or cap")),
    };
    let end = match a["end"].as_str() {
        None | Some("end") => 1,
        Some("start") => 0,
        _ => return Err(bad("end", "needs start or end")),
    };
    let on = match &a["capped"] {
        J::Null => None,
        v => Some(v.as_bool().ok_or_else(|| bad("capped", "needs true or false"))?),
    };
    let (mut at, mut dn, mut w, mut h) = (0.0, None, 0.0, 0.0);
    if kind == Kind::Transition {
        at = number(a, "at", "metres from the run start")?;
        if s.section.domain == Domain::Pipe {
            let dns = other_dns(&s);
            let d = a["dn"].as_u64().map(|d| d as u32).filter(|d| dns.contains(d));
            dn = Some(d.ok_or_else(|| bad("dn", &format!("needs another catalog DN of this pipe, one of {dns:?}")))?);
        } else {
            let why = if matches!(s.section.shape, Shape::Round { .. }) { "metres, the new diameter" } else { "metres" };
            w = number(a, "width", why)?;
            h = match s.section.shape {
                Shape::Round { .. } => w,
                _ => number(a, "height", "metres")?,
            };
            if !(w > 0.0 && h > 0.0) {
                return Err(bad("width", "needs sizes above 0"));
            }
        }
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::MepFitting { run, kind, at, dn, w, h, end, on }))
}

/// `edit_circuit`: circuit properties as the circuits window edits them; a value left out stays.
pub fn edit_circuit(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let p = a["panel"].as_str().map(str::trim).ok_or_else(|| bad("panel", "needs comp:ID"))?;
    let panel = match super::qspatial::parse_ref(p) {
        Ok(("comp", id)) => id,
        _ => return Err(bad("panel", "needs comp:ID")),
    };
    let n = a["number"].as_u64().ok_or_else(|| bad("number", "needs the circuit number of panel_schedule"))?;
    let id = c
        .ed
        .model
        .circuits(Some(panel))
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|k| k.spec.number as u64 == n)
        .map(|k| k.id)
        .ok_or_else(|| CmdError::wire(ErrorCode::NotFound, format!("comp:{panel} has no circuit {n}; panel_schedule lists them")))?;
    let num = |k: &str, unit: &str| match &a[k] {
        J::Null => Ok(None),
        _ => number(a, k, unit).map(Some),
    };
    let whole = |k: &str| match &a[k] {
        J::Null => Ok(None),
        v => v.as_u64().map(|v| Some(v as u32)).ok_or_else(|| bad(k, "needs a whole number")),
    };
    let text = |k: &str| match &a[k] {
        J::Null => Ok(None),
        v => v.as_str().map(|t| Some(t.trim().to_string())).ok_or_else(|| bad(k, "needs text")),
    };
    let mut loads = vec![];
    for (k, v) in a["loads"].as_array().into_iter().flatten().enumerate() {
        let dev = v["device"].as_u64().ok_or_else(|| bad(&format!("loads.{k}.device"), "needs the device index"))?;
        let w = finite(&v["load_w"]).ok_or_else(|| bad(&format!("loads.{k}.load_w"), "needs watts"))?;
        loads.push((dev as usize, w));
    }
    let change = crate::circuit_edit::Change {
        name: name_arg(a, "name")?,
        poles: whole("poles")?,
        load_type: text("load_type")?,
        cos_phi: num("cos_phi", "0..1")?,
        breaker: num("breaker_a", "amperes")?,
        cable: num("cable_mm2", "mm2")?,
        max_drop: num("max_drop_pct", "percent")?,
        ambient_c: num("ambient_c", "degrees C")?,
        grouped: whole("grouped")?,
        rcd: text("rcd")?,
        loads,
    };
    let d = crate::circuit_edit::draft_in(&c.ed.model, id).map_err(|e| e.to_string())?;
    change.spec(d).map_err(|e| bad("circuit", &e))?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::EditCircuit { id, change }))
}

/// `set_value_source`: where a value comes from: link, page, quote, confidence, attachment.
pub fn set_value_source(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if !a["refs"].is_null() {
        if a["lock"].as_bool().is_none() {
            return Err(bad("refs", "goes with lock true or false; a source takes one ref"));
        }
        return super::cover_cmds::lock_param(c, a, cx);
    }
    let r = a["ref"].as_str().map(str::trim).ok_or_else(|| bad("ref", "needs table:id, wall:5"))?;
    let (table, id) = super::qspatial::parse_ref(r).map_err(|e| bad("ref", &e))?;
    let name = name_arg(a, "name")?.ok_or_else(|| bad("name", "needs the value name"))?;
    if let Some(on) = a.get("lock").filter(|v| !v.is_null()) {
        let on = on.as_bool().ok_or_else(|| bad("lock", "true or false"))?;
        let act = ToolAct::ParamLock { table: table.to_string(), id, name, on };
        return add_op(c, a, cx, PlanOp::Tool(act));
    }
    let text = |k: &str| a[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let src = if flag(a, "clear", false)? {
        None
    } else {
        let s = ddc_model::value_source::Source {
            url: text("url"),
            page: a["page"].as_u64().map(|p| p as u32),
            quote: text("quote"),
            confidence: finite(&a["confidence"]),
            attachment: a["attachment"].as_i64(),
        };
        s.check().map_err(|e| bad("source", &e))?;
        Some(s)
    };
    let act = ToolAct::SetValueSource { table: table.to_string(), id, name, src };
    add_op(c, a, cx, PlanOp::Tool(act))
}

pub fn delete_level(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let id = level_arg(c, a, "level")?;
    let name = levels(&c.ed.model).ok().and_then(|l| l.into_iter().find(|l| l.0 == id)).map_or_else(|| id.to_string(), |l| l.1);
    // the last level cannot go whatever it holds: moving its elements elsewhere would not help, so that refusal comes first
    let last = levels(&c.ed.model).is_ok_and(|l| l.len() <= 1);
    let held: Vec<String> =
        c.ed.model.level_contents(id).unwrap_or_default().into_iter().map(|(t, i)| format!("{}:{i}", cat_of_table(t))).collect();
    if !last && !held.is_empty() {
        return Err(held_refusal(&name, &held));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::DeleteLevel { id })).map_err(|e| still_held(&name, &e).unwrap_or(e))
}

/// Most references a refused level deletion lists.
const HELD_SHOWN: usize = 12;

/// The model's "level 3 is still referenced by wall 1, slab 2" as a refusal that names the
/// elements as references and the way out.
fn still_held(level: &str, e: &str) -> Option<String> {
    let (_, by) = e.split_once(" is still referenced by ")?;
    let refs: Vec<String> = by
        .split(", ")
        .filter_map(|r| r.trim().split_once(' '))
        .map(|(t, i)| format!("{}:{i}", cat_of_table(t)))
        .collect();
    Some(held_refusal(level, &refs))
}

fn held_refusal(level: &str, refs: &[String]) -> String {
    let more = refs.len().saturating_sub(HELD_SHOWN);
    let shown = refs.iter().take(HELD_SHOWN).cloned().collect::<Vec<_>>().join(", ");
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    CmdError::wire(
        ErrorCode::InvalidArgs,
        format!(
            "level {} still holds {} element(s): {shown}{more}. Move them to another level (update_elements with set level) or delete them (delete_elements with target filter level=\"{}\") first, then delete the level",
            super::fmt::text(level),
            refs.len(),
            super::fmt::text(level)
        ),
    )
}

/// The height of `level`'s storey: up to the next level above it, else the editor's storey
/// height. The editor's height alone let rooms of a low storey reach through the roof.
pub(super) fn storey_height(c: &Core, level: i64) -> Result<f64, String> {
    let all = levels(&c.ed.model).map_err(|e| e.to_string())?;
    let z = all.iter().find(|l| l.0 == level).map_or(0.0, |l| l.2);
    let next = all.iter().map(|l| l.2).filter(|&e| e > z + 1e-6).fold(f64::INFINITY, f64::min);
    Ok(if next.is_finite() { next - z } else { c.ed.height })
}

pub fn place_rooms(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let level = level_arg(c, a, "level")?;
    let height = match &a["height"] {
        J::Null => storey_height(c, level)?,
        _ => number(a, "height", "metres")?,
    };
    if height <= 0.0 {
        return Err(bad("height", "needs a height above zero"));
    }
    let name = name_arg(a, "name")?.unwrap_or_default();
    let kind = super::gen_import::kind_arg(a, "kind")?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::PlaceRooms { level, height, name, kind }))
}

/// Heating and cooling loads of the listed rooms, or of every room, as room parameters.
pub fn room_loads(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let rooms = match &a["rooms"] {
        J::Null => None,
        v => {
            let ids: Option<Vec<i64>> = v.as_array().and_then(|r| r.iter().map(|x| x.as_i64()).collect());
            let ids = ids.filter(|r| !r.is_empty()).ok_or_else(|| bad("rooms", "needs room ids"))?;
            for id in &ids {
                let n: i64 = c.ed.model.sql().query_row("SELECT COUNT(*) FROM room WHERE id = ?1", [id], |r| r.get(0)).unwrap_or(0);
                if n == 0 {
                    return Err(bad("rooms", &format!("no room {id}")));
                }
            }
            Some(ids)
        }
    };
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::RoomLoads { rooms }))?;
    done.reply.text = super::review_reply::with_field(&done.reply.text, &super::review_reply::fresh());
    // a run that cannot start says why itself; this one is about what it assumed
    if let Some(note) = c.ed.model.load_basis().ok().and_then(|b| crate::room_loads::assumed_note(&b.assumed)) {
        if let Some(head) = done.reply.text.trim_end().strip_suffix('}') {
            done.reply.text = format!("{head},\"assumed_values\":{}}}", J::from(note));
        }
    }
    Ok(done)
}

/// Pa, N/m or N per unit, with the kind of load the unit fits.
const LOAD_UNITS: [(&str, &str, f64); 6] = [
    ("kN/m2", "area", 1000.0),
    ("psf", "area", 47.880_259),
    ("kN/m", "line", 1000.0),
    ("plf", "line", 14.593_903),
    ("kN", "point", 1000.0),
    ("lbf", "point", 4.448_221_6),
];

fn load_change(a: &J) -> Result<LoadChange, String> {
    let text = |k: &str| a[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let kind = text("kind");
    match a["action"].as_str() {
        Some("delete") => return Ok(LoadChange::Delete { case: text("case"), kind }),
        Some("set") => {}
        _ => return Err(bad("action", "needs set or delete")),
    }
    let kind = kind.ok_or_else(|| bad("kind", "needs area, line or point"))?;
    let value = a["value"].as_f64().ok_or_else(|| {
        bad("value", "no load value is filled in by the program: ask the person, or give yours with `assumption`")
    })?;
    let unit = text("unit").ok_or_else(|| bad("unit", "name the unit of the value"))?;
    let (_, fits, to_si) = LOAD_UNITS
        .iter()
        .find(|u| u.0 == unit)
        .ok_or_else(|| bad("unit", "use kN/m2 or psf, kN/m or plf, kN or lbf"))?;
    if *fits != kind {
        return Err(bad("unit", &format!("{unit} is a unit of {fits} loads, not of {kind} loads")));
    }
    let place = match kind.as_str() {
        "area" => LoadPlace::Area,
        "line" => match (a["from"].as_f64(), a["to"].as_f64()) {
            (None, None) => LoadPlace::Line { span: None },
            (Some(f), Some(t)) => LoadPlace::Line { span: Some((f, t)) },
            _ => return Err(bad("from", "give both from and to, or neither for the whole length")),
        },
        _ => LoadPlace::Point { x: a["at"].as_f64().ok_or_else(|| bad("at", "metres from the start of the element"))? },
    };
    let why = text("assumption");
    Ok(LoadChange::Set(Box::new(LoadSet {
        targets: vec![],
        case: text("case").ok_or_else(|| bad("case", "name the load case"))?,
        category: text("category"),
        place,
        value: value * to_si,
        src: if why.is_some() { "ai:assumption".into() } else { "manual".into() },
        why,
        add: a["add_on_top"].as_bool().unwrap_or(false),
        filters: vec![],
    })))
}

/// Gravity loads of a target's elements: set or delete, all or nothing, one undo step.
pub fn set_loads(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let target = target_of(c, &a["target"]).map_err(|e| bad("target", &e))?;
    let change = load_change(a)?;
    super::modify_plan::take_load_answer();
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Loads { target, change }))?;
    if let Some(t) = super::modify_plan::take_load_answer() {
        done.reply.text = with_field(&done.reply.text, "loads", &t);
    }
    Ok(done)
}

pub fn place_footings(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let level = level_arg(c, a, "level")?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::FootingsUnderColumns { level }))
}

/// Plans dimensioned and tagged as the Annotate tab's Auto dimensions and Tag all do: the same
/// model calls, so the person and the assistant get the same chains and the same tag places.
pub fn annotate_plans(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let levels = match &a["levels"] {
        J::Null => {
            let all = levels(&c.ed.model).map_err(|e| e.to_string())?;
            let walls = |lv: i64| {
                c.ed.model
                    .sql()
                    .query_row("SELECT count(*) FROM wall WHERE level=?1", [lv], |r| r.get::<_, i64>(0))
                    .unwrap_or(0)
            };
            // a frame-only level has grid axes to dimension
            let axes = |lv: i64| c.ed.model.plan_grid_axes(lv).is_ok_and(|g| !g.is_empty());
            all.into_iter().map(|l| l.0).filter(|lv| walls(*lv) > 0 || axes(*lv)).collect()
        }
        J::Array(v) => {
            let mut out = vec![];
            for l in v {
                let id = level_arg(c, &serde_json::json!({ "level": l }), "level")?;
                if !out.contains(&id) {
                    out.push(id);
                }
            }
            out
        }
        _ => return Err(bad("levels", "needs a list of level:ID or names")),
    };
    if levels.is_empty() {
        return Err(bad("levels", "no level has walls or grid axes to dimension or tag"));
    }
    let flag = |k: &str, default: bool| match &a[k] {
        J::Null => Ok(default),
        J::Bool(b) => Ok(*b),
        _ => Err(bad(k, "needs true or false")),
    };
    let dims = flag("dimensions", true)?;
    let leader = flag("leader", false)?;
    let cats = match &a["tags"] {
        // the Tag all window's order, so both give the same tag rows
        J::Null => vec![TagCat::Door, TagCat::Window, TagCat::Room],
        J::Array(v) => {
            let mut out = vec![];
            for t in v {
                let cat = match t.as_str() {
                    Some("room") => TagCat::Room,
                    Some("door") => TagCat::Door,
                    Some("window") => TagCat::Window,
                    _ => return Err(bad("tags", "needs room, door or window")),
                };
                if !out.contains(&cat) {
                    out.push(cat);
                }
            }
            out
        }
        _ => return Err(bad("tags", "needs a list of room, door, window")),
    };
    if !dims && cats.is_empty() {
        return Err(bad("tags", "nothing asked: give tags or dimensions"));
    }
    let openings = cats.iter().any(|c| matches!(c, TagCat::Door | TagCat::Window));
    let number = flag("number", false)?.then(|| crate::sheet_view::mark_prefix(crate::doc_lang::doc_lang(&c.ed.model)));
    let on = levels.clone();
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Annotate { levels, dims, cats, leader, number }))?;
    let m = &c.ed.model;
    // a tag of a door without a mark prints a question mark: the caller is told what helps
    let blank = if openings { m.unmarked_openings(&on).unwrap_or(0) } else { 0 };
    if blank > 0 {
        let note = format!("{blank} doors and windows have no mark, their tags print ?; number: true gives them one");
        super::sheet_tools::with_json(&mut done, "unmarked", &J::from(note));
    }
    c.show_sheet = m.sheets().ok().and_then(|all| {
        all.into_iter().map(|s| s.0).find(|id| {
            let shows = |v: &ddc_model::ViewportDef| matches!(v.view, ddc_model::ViewRef::Plan { level, .. } if on.contains(&level));
            m.viewports(*id).is_ok_and(|l| l.iter().any(|(_, v)| shows(v)))
        })
    });
    Ok(done)
}

/// Most survey points one call may carry (`limits::TERRAIN_POINTS`, a setting).
pub fn max_terrain_points() -> usize {
    ddc_ai::limits::TERRAIN_POINTS.get_us()
}

fn ring_arg(a: &J, k: &str) -> Result<Vec<P2>, String> {
    match &a[k] {
        J::Null => Ok(vec![]),
        v => {
            let ring: Option<Vec<P2>> = v.as_array().and_then(|r| r.iter().map(pair).collect());
            match ring {
                Some(r) if r.len() >= 3 => Ok(r),
                _ => Err(bad(k, "needs three or more [x, y] points in metres")),
            }
        }
    }
}

/// The terrain's survey points: as given, or the boundary's corners on a plane through `z` at
/// the boundary's centre that falls `slope` % towards `downhill` (degrees from +x).
fn terrain_points(a: &J, boundary: &[P2]) -> Result<Vec<(f64, f64, f64)>, String> {
    if !a["points"].is_null() {
        let pts: Option<Vec<(f64, f64, f64)>> = a["points"].as_array().and_then(|r| {
            r.iter()
                .map(|p| match numbers(p)?.as_slice() {
                    [x, y, z] => Some((*x, *y, *z)),
                    _ => None,
                })
                .collect()
        });
        return match pts {
            Some(p) if (3..=max_terrain_points()).contains(&p.len()) => Ok(p),
            Some(p) if p.len() > max_terrain_points() => Err(bad("points", &ddc_ai::limits::TERRAIN_POINTS.refusal(format!("{} points", p.len())))),
            _ => Err(bad("points", &format!("needs 3..={} [x, y, z] points in metres", max_terrain_points()))),
        };
    }
    if boundary.is_empty() {
        return Err(bad("points", "give survey points, or a boundary with z and an optional slope"));
    }
    let z = match &a["z"] {
        J::Null => 0.0,
        _ => number(a, "z", "metres")?,
    };
    let slope = match &a["slope"] {
        J::Null => 0.0,
        _ => number(a, "slope", "percent")?,
    };
    if !(0.0..=100.0).contains(&slope) {
        return Err(bad("slope", "needs 0..=100 percent"));
    }
    let dir = match &a["downhill"] {
        J::Null => 0.0,
        _ => number(a, "downhill", "degrees")?,
    }
    .to_radians();
    let n = boundary.len() as f64;
    let c = boundary.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
    let fall = slope / 100.0;
    Ok(boundary
        .iter()
        .map(|p| (p.0, p.1, z - fall * ((p.0 - c.0) * dir.cos() + (p.1 - c.1) * dir.sin())))
        .collect())
}

/// A toposolid as the terrain tool makes it: earth, the tool's thickness and name.
pub fn create_terrain(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let boundary = ring_arg(a, "boundary")?;
    let points = terrain_points(a, &boundary)?;
    let thickness = match &a["thickness"] {
        J::Null => c.ed.topo.opts.thickness,
        _ => number(a, "thickness", "metres")?,
    };
    if thickness <= 0.0 {
        return Err(bad("thickness", "needs a thickness above zero"));
    }
    let name = match name_arg(a, "name")? {
        Some(n) => n,
        None => {
            let n = c.ed.model.toposolids().map(|l| l.len()).unwrap_or(0) + 1;
            format!("{} {n}", c.ed.topo.t("topo.default_name"))
        }
    };
    let spec = ddc_model::TopoSpec {
        name,
        thickness,
        material: crate::topo::EARTH.to_string(),
        points,
        breaklines: vec![],
        boundary,
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Terrain(spec)))
}

/// `set_material`: the look of a project material by name (a new name becomes a material).
pub fn set_material(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let name = name_arg(a, "name")?.ok_or_else(|| bad("name", "needs a material name"))?;
    let name = super::materials::canon(&super::materials::names(&c.ed.model), &name);
    let look = a["look"].as_str().map(|s| s.trim().to_ascii_lowercase());
    let color = match &a["color"] {
        J::Null => None,
        v => Some(
            v.as_str()
                .and_then(|s| s.trim().strip_prefix('#'))
                .filter(|h| h.len() == 6)
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .ok_or_else(|| bad("color", "needs #RRGGBB"))?,
        ),
    };
    let texture = match a["texture"].as_str() {
        None => None,
        Some(k) => {
            let tile = match &a["tile"] {
                J::Null => None,
                _ => Some(number(a, "tile", "metres")?).filter(|t| *t > 0.0),
            };
            Some((k.trim().to_ascii_lowercase(), tile))
        }
    };
    let opt = |key: &str, what: &str| match &a[key] {
        J::Null => Ok(None),
        _ => number(a, key, what).map(Some),
    };
    let surface = ddc_model::MaterialSurface {
        roughness: opt("roughness", "0 to 1")?,
        metallic: opt("metallic", "0 to 1")?,
        opacity: opt("opacity", "0 to 1")?,
        ior: opt("ior", "1 to 3")?,
    };
    surface.check().map_err(|e| bad("surface", &e.to_string()))?;
    let rate = match (&a["rate"], a["rate_unit"].as_str()) {
        (J::Null, None) => None,
        (J::Null, Some(_)) => return Err(bad("rate", "rate_unit needs a rate")),
        (_, None) => return Err(bad("rate_unit", &format!("needs one of {}", ddc_model::RATE_UNITS.join(", ")))),
        (_, Some(u)) => {
            let r = ddc_model::MaterialRate { value: number(a, "rate", "a price per rate_unit")?, unit: u.trim().to_ascii_lowercase() };
            r.check().map_err(|e| bad("rate", &e.to_string()))?;
            Some(r)
        }
    };
    let piece_m3 = match &a["unit_size"] {
        J::Null => None,
        v => {
            let d = numbers(v).filter(|d| d.len() == 3 && d.iter().all(|x| x.is_finite() && *x > 0.0));
            let d = d.ok_or_else(|| bad("unit_size", "needs [length, width, height] in metres, each above 0"))?;
            let joint = match &a["joint"] {
                J::Null => 0.0,
                _ => number(a, "joint", "metres")?,
            };
            if !(joint.is_finite() && (0.0..=1.0).contains(&joint)) {
                return Err(bad("joint", "needs 0 to 1 metre"));
            }
            Some((d[0] + joint) * (d[1] + joint) * (d[2] + joint))
        }
    };
    let priced = rate.is_some() || piece_m3.is_some();
    if !priced && look.is_none() && color.is_none() && texture.is_none() && surface.is_default() && ddc_model::material_look::look_of(&name).is_none() {
        return Err(bad("look", "give look, color, texture, a surface value, rate with rate_unit or unit_size (or a name that names a library look)"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::SetMaterial { name, look, color, texture, surface, rate, piece_m3 }))
}

/// A shift beyond the unit limit, or not a finite number, is refused.
fn too_far(by: (f64, f64, f64)) -> bool {
    !(by.0.hypot(by.1).hypot(by.2) <= crate::units::MAX_LEN)
}

/// `left`/`right` of a door or window as seen from outside, facing its wall, as an offset.
fn side_step(c: &mut Core, a: &J) -> Result<Option<(f64, f64, f64)>, String> {
    let (k, d, sign) = match (a["left"].as_f64(), a["right"].as_f64()) {
        (Some(d), None) => ("left", d, 1.0),
        (None, Some(d)) => ("right", d, -1.0),
        (None, None) => return Ok(None),
        _ => return Err(bad("right", "give left or right, not both")),
    };
    if !a["by"].is_null() {
        return Err(bad(k, "does not go with by"));
    }
    let target = target_of(c, &a["target"])?;
    let keys = c.resolve_target(&target).map_err(|e| e.0)?;
    let [one] = keys.as_slice() else { return Err(bad(k, "moves one door or window; give by for more")) };
    let n = matches!(one.cat, "door" | "window" | "opening").then(|| super::rows::outward_of(&c.ed, one.id)).flatten();
    let n = n.ok_or_else(|| bad(k, "is defined for a door or window in an outer wall; give by [dx, dy] here"))?;
    // the viewer looks along -n, so their left is n turned a quarter clockwise
    Ok(Some((n.1 * d * sign, -n.0 * d * sign, 0.0)))
}

pub fn move_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let side = side_step(c, a)?;
    let by = match side.map(|s| vec![s.0, s.1, s.2]).or_else(|| numbers(&a["by"])).as_deref() {
        Some([x, y]) => (*x, *y, 0.0),
        Some([x, y, z]) => (*x, *y, *z),
        _ => return Err(bad("by", "needs [dx, dy] or [dx, dy, dz] in metres, or left/right for a door or window")),
    };
    if by.0.hypot(by.1).hypot(by.2) < 1e-9 {
        return Err(bad("by", "a move by zero changes nothing"));
    }
    if too_far(by) {
        return Err(bad("by", &format!("a move further than {} m is refused (metres, not millimetres)", crate::units::MAX_LEN)));
    }
    let carried = carried_by_stairs(c, a, by);
    let mut done = add(c, a, cx, ModifyAct::Move { by })?;
    if !carried.is_empty() {
        done.reply.text = with_json(&done.reply.text, "carried", &J::from(carried));
    }
    Ok(done)
}

/// What the stairs of a move take along (railings, shafts, the floor hole above), named for the
/// reply; the plan compiles the same list.
fn carried_by_stairs(c: &mut Core, a: &J, by: (f64, f64, f64)) -> Vec<String> {
    if by.0.hypot(by.1) < 1e-12 {
        return vec![];
    }
    let Ok(target) = target_of(c, &a["target"]) else { return vec![] };
    let Ok(keys) = c.resolve_target(&target) else { return vec![] };
    let mut out = vec![];
    for k in keys.iter().filter(|k| k.table() == "stair") {
        let m = &c.ed.model;
        for f in super::modify_plan::stair_followers(m, k.id).unwrap_or_default() {
            if let Some((cat, _, id)) = super::modify_plan::key_of(f) {
                let r = format!("{cat}:{id}");
                if !keys.iter().any(|x| x.text() == r) && !out.contains(&r) {
                    out.push(r);
                }
            }
        }
        for (slab, _) in super::modify_plan::stair_holes(m, k.id).unwrap_or_default() {
            let r = format!("floor:{slab} (the hole the stair rises through)");
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

pub fn copy_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let list = a["offsets"].as_array().ok_or_else(|| bad("offsets", "needs [[dx, dy], ...]"))?;
    if list.len() > max_copies() {
        return Err(bad("offsets", &ddc_ai::limits::COPIES.refusal(format!("{} offsets", list.len()))));
    }
    if list.is_empty() {
        return Err(bad("offsets", "needs at least one offset"));
    }
    let mut by = Vec::with_capacity(list.len());
    for (i, o) in list.iter().enumerate() {
        let p = match numbers(o).as_deref() {
            Some([x, y]) => (*x, *y, 0.0),
            Some([x, y, z]) => (*x, *y, *z),
            _ => return Err(bad(&format!("offsets[{i}]"), "needs [dx, dy] or [dx, dy, dz] in metres")),
        };
        if p.0.hypot(p.1).hypot(p.2) < 1e-9 {
            return Err(bad(&format!("offsets[{i}]"), "a copy in place would overlap"));
        }
        if too_far(p) {
            return Err(bad(&format!("offsets[{i}]"), &format!("a copy further than {} m away is refused (metres, not millimetres)", crate::units::MAX_LEN)));
        }
        by.push(p);
    }
    let up = by.iter().any(|v| v.2.abs() > 1e-9);
    let (walls, openings) = (top_id(c, "wall"), top_id(c, "opening"));
    let mut done = add(c, a, cx, ModifyAct::Copy { by })?;
    if up {
        // a whole storey copied up brings its entrance and meets the roof: say so, do not guess
        let notes = super::scene_cmd::copy_up_notes(&c.ed.model, walls, openings);
        done.reply.text = super::scene_cmd::with_list(&done.reply.text, "lacks", &notes);
    }
    Ok(done)
}

pub fn rotate_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let center = point(a, "center")?;
    let deg = number(a, "angle", "degrees")?;
    let turn = deg.rem_euclid(360.0);
    if turn < 1e-9 || 360.0 - turn < 1e-9 {
        return Err(bad("angle", "a whole turn changes nothing"));
    }
    let copy = flag(a, "copy", false)?;
    add(c, a, cx, ModifyAct::Rotate { center, deg, copy })
}

pub fn mirror_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (p, q) = (point(a, "a")?, point(a, "b")?);
    if (p.0 - q.0).hypot(p.1 - q.1) < 1e-6 {
        return Err(bad("b", "the axis needs two distinct points"));
    }
    let copy = flag(a, "copy", false)?;
    add(c, a, cx, ModifyAct::Mirror { a: p, b: q, copy })
}

pub fn scale_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let center = point(a, "center")?;
    let factor = number(a, "factor", "times")?;
    if factor <= 0.0 || (factor - 1.0).abs() < 1e-9 {
        return Err(bad("factor", "needs a factor above zero other than 1"));
    }
    let copy = flag(a, "copy", false)?;
    add(c, a, cx, ModifyAct::Scale { center, factor, copy })
}

pub fn array_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let n = count(a)?;
    let act = match a["mode"].as_str() {
        Some("linear") => {
            let step = point(a, "step")?;
            if step.0.hypot(step.1) < 1e-9 {
                return Err(bad("step", "needs a step other than zero"));
            }
            ModifyAct::ArrayLinear { count: n, step, fit: flag(a, "fit", false)? }
        }
        Some("radial") => {
            let center = point(a, "center")?;
            let deg = number(a, "angle", "degrees")?;
            if deg.abs() < 1e-9 || deg.abs() > 360.0 {
                return Err(bad("angle", "needs a total angle in 0..360 degrees, not 0"));
            }
            ModifyAct::ArrayRadial { count: n, center, deg }
        }
        _ => return Err(bad("mode", "needs linear or radial")),
    };
    add(c, a, cx, act)
}

pub fn offset_wall(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let dist = number(a, "distance", "metres")?;
    if dist <= 0.0 {
        return Err(bad("distance", "needs a distance above zero"));
    }
    let left = match a["side"].as_str() {
        Some("left") => true,
        Some("right") => false,
        _ => return Err(bad("side", "needs left or right of the wall's start-to-end axis")),
    };
    add(c, a, cx, ModifyAct::Offset { dist, left })
}

pub fn split_wall(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if a.get("to").is_some_and(|v| !v.is_null()) {
        if a.get("parts").is_some_and(|v| !v.is_null()) {
            return Err(bad("parts", "a slab splits by the line from at to to, not into parts"));
        }
        let (p, q) = (point(a, "at")?, point(a, "to")?);
        return add(c, a, cx, ModifyAct::SplitSlab { a: p, b: q });
    }
    match (a.get("at"), a.get("parts")) {
        (Some(_), Some(_)) => Err(bad("parts", "give either at or parts, not both")),
        (None, Some(p)) => match p.as_u64() {
            Some(n @ 2..=100) => add(c, a, cx, ModifyAct::Divide { parts: n as usize }),
            _ => Err(bad("parts", "needs a whole number 2..=100")),
        },
        _ => {
            let at = point(a, "at")?;
            add(c, a, cx, ModifyAct::Split { at })
        }
    }
}

/// Two lines by reference and a point on each; without a second point the first one serves both.
fn two_lines(
    c: &mut Core,
    a: &J,
    cx: &CallCx<'_>,
    (one, two): (&str, &str),
    act: fn((P2, P2)) -> ModifyAct,
) -> Result<Done, String> {
    let mut refs = Vec::with_capacity(2);
    for k in [one, two] {
        let s = a[k].as_str().ok_or_else(|| bad(k, "needs a reference such as beam:3"))?;
        refs.push(ElRef::parse(s).map_err(|e| bad(k, &e.0))?);
    }
    let at = |k: &str| format!("{k}_at");
    let p = point(a, &at(one))?;
    let q = match a.get(at(two)) {
        None | Some(J::Null) => p,
        Some(_) => point(a, &at(two))?,
    };
    add_op(c, a, cx, PlanOp::Modify { target: Targets::Refs(refs), act: act((p, q)) })
}

pub fn trim_lines(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    two_lines(c, a, cx, ("a", "b"), |at| ModifyAct::Trim { at })
}

pub fn extend_line(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    two_lines(c, a, cx, ("line", "to"), |at| ModifyAct::Extend { at })
}

pub fn align_line(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    two_lines(c, a, cx, ("line", "to"), |at| ModifyAct::Align { at })
}

pub fn pin_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let on = a["pinned"].as_bool().ok_or_else(|| bad("pinned", "needs true or false"))?;
    add(c, a, cx, ModifyAct::Pin(on))
}

/// `demolish_elements`: the Demolish command's model call; `phase` (id or name) defaults to the
/// phase of the active plan view, as the command takes it.
pub fn demolish_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let phase = match a["phase"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        None => c.ed.model.view_phase(ddc_model::ViewKey::Plan(c.ed.level)).map_err(|e| e.to_string())?.phase,
        Some(s) => {
            let all = c.ed.model.phases().map_err(|e| e.to_string())?;
            let id = s.parse::<i64>().ok().filter(|i| all.iter().any(|p| p.id == *i));
            let by_name = all.iter().find(|p| ddc_ai::names::same(&p.name, s)).map(|p| p.id);
            id.or(by_name).ok_or_else(|| {
                let names: Vec<&str> = all.iter().map(|p| p.name.as_str()).collect();
                bad("phase", &format!("no such phase {}; the phases are {}", super::fmt::text(s), names.join(", ")))
            })?
        }
    };
    add(c, a, cx, ModifyAct::Demolish { phase })
}

/// `add_revision_cloud`: the cloud of the Annotate tab around `ring` in a view, marked with a
/// revision of the project's list (`Model::add_revision_cloud`); an unknown one is refused by name.
pub fn add_revision_cloud(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let name = a["revision"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("revision", "needs a revision mark or description of the project's list"))?;
    let rev = c.ed.model.find_revision(name).map_err(|e| CmdError::wire(ErrorCode::NotFound, e.to_string()))?;
    let ring = super::tools_write::ring(&a["ring"], "ring")?;
    if ring.len() < 3 {
        return Err(bad("ring", "needs 3 or more points [[x, y], ...] around the change"));
    }
    let view = match a["view"].as_str().map(str::trim) {
        None | Some("") => ddc_model::AnnoView::Plan(super::tools_write::level_of(c, a, "level", c.view.level)?),
        Some(v) => {
            let (k, id) = v.split_once(':').ok_or_else(|| bad("view", "needs section:ID or drafting:ID"))?;
            let id: i64 = id.trim().parse().map_err(|_| bad("view", "needs section:ID or drafting:ID"))?;
            match k.trim() {
                "section" | "elevation" => ddc_model::AnnoView::Section(id),
                "drafting" => ddc_model::AnnoView::Drafting(id),
                _ => return Err(bad("view", "needs section:ID or drafting:ID; a plan is given by level")),
            }
        }
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::RevisionCloud { view, ring, revision: rev.mark }))
}

/// `view` of a view tool: `level:ID` or a level name (its plan), `section:ID`, or `3d`.
fn view_arg(c: &Core, a: &J) -> Result<ddc_model::ViewKey, String> {
    use ddc_model::ViewKey;
    let s = a["view"].as_str().map(str::trim).unwrap_or_default();
    if s.eq_ignore_ascii_case("3d") {
        return Ok(ViewKey::ThreeD);
    }
    if let Some(n) = s.strip_prefix("section:").or_else(|| s.strip_prefix("view_def:")) {
        let defs = c.ed.model.view_defs().map_err(|e| e.to_string())?;
        return n
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|id| defs.iter().any(|d| d.0 == *id))
            .map(ViewKey::Section)
            .ok_or_else(|| CmdError::wire(ErrorCode::NotFound, format!("no section {}", super::fmt::text(s))).into());
    }
    level_arg(c, a, "view").map(ViewKey::Plan)
}

/// `set_view_props`: the Properties panel's view fields, applied by `view_props::write`.
pub fn set_view_props(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let view = view_arg(c, a)?;
    let num = |k: &str, unit: &str| match &a[k] {
        J::Null => Ok(None),
        _ => number(a, k, unit).map(Some),
    };
    let detail = match &a["detail"] {
        J::Null => None,
        v => Some(
            v.as_str()
                .and_then(ddc_model::DetailLevel::from_key)
                .ok_or_else(|| bad("detail", "needs coarse, medium or fine"))?,
        ),
    };
    let template = match &a["template"] {
        J::Null => None,
        J::String(s) if s.trim().eq_ignore_ascii_case("none") => Some(None),
        v => {
            let all = c.ed.model.view_templates().map_err(|e| e.to_string())?;
            let found = match v {
                J::Number(n) => n.as_i64().and_then(|id| all.iter().find(|t| t.id == id)),
                J::String(s) => all.iter().find(|t| t.name == s.trim()),
                _ => None,
            };
            let t = found.ok_or_else(|| CmdError::wire(ErrorCode::NotFound, "no such view template".to_string()))?;
            Some(Some(t.id))
        }
    };
    let far_clip = match &a["far_clip"] {
        J::Null => None,
        _ => Some(flag(a, "far_clip", false)?),
    };
    let patch = crate::view_props::Patch {
        scale: num("scale", "1:n denominator")?,
        detail,
        cut: num("cut", "metres")?,
        bottom: num("bottom", "metres")?,
        depth: num("depth", "metres")?,
        far_clip,
        far_depth: num("far_depth", "metres")?,
        template,
        dims: None,
    };
    if patch.is_empty() {
        return Err(CmdError::wire(ErrorCode::NoEffect, "give at least one property to change".to_string()).into());
    }
    crate::view_props::check(view, &patch).map_err(|why| bad("view", &why))?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::SetViewProps { view, patch }))
}

/// The jogs of `create_section` on a line `len` m long; one that would not be drawn is refused.
fn section_steps(a: &J, len: f64) -> Result<Vec<P2>, String> {
    if a["steps"].is_null() {
        return Ok(vec![]);
    }
    let list = a["steps"].as_array().ok_or_else(|| bad("steps", "needs a list of [s, d] in metres, such as [[4, 1.5]]"))?;
    let steps: Vec<P2> = list
        .iter()
        .enumerate()
        .map(|(i, v)| pair(v).ok_or_else(|| bad(&format!("steps[{i}]"), "needs [s, d] in metres")))
        .collect::<Result<_, _>>()?;
    match ddc_model::section_steps::fault(&steps, len) {
        Some((i, why)) => Err(bad(&format!("steps[{i}]"), &why)),
        None => Ok(steps),
    }
}

/// `create_section`: the plan's two-click section tool, on the current level.
pub fn create_section(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (pa, pb) = (point(a, "a")?, point(a, "b")?);
    if (pb.0 - pa.0).hypot(pb.1 - pa.1) < 1e-3 {
        return Err(bad("b", "the line needs a length"));
    }
    let flip = flag(a, "flip", false)?;
    let depth = match &a["depth"] {
        J::Null => crate::editor::sec::DEFAULT_DEPTH,
        _ => number(a, "depth", "metres")?,
    };
    if depth.is_nan() || depth <= 0.0 {
        return Err(bad("depth", "needs a positive depth in metres"));
    }
    let steps = section_steps(a, (pb.0 - pa.0).hypot(pb.1 - pa.1))?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::CreateSection { a: pa, b: pb, flip, depth, steps }))
}

/// `clean_outline`: the clean-up of a slab, ceiling or shaft outline the context menu offers.
pub fn clean_outline(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let s = a["element"].as_str().ok_or_else(|| bad("element", "needs slab:3, ceiling:2 or shaft:1"))?;
    let r = ElRef::parse(s).map_err(|e| bad("element", &e.0))?;
    let super::plan::IdOrNew::Id(id) = r.id else {
        return Err(bad("element", "needs an element that is in the model"));
    };
    let table = super::sets::table_of(&r.cat);
    if !matches!(table, "slab" | "ceiling" | "shaft") {
        return Err(bad("element", "needs a slab, ceiling or shaft such as slab:3"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::CleanOutline { table: table.to_string(), id }))
}

/// `join_geometry`: the 3D tools' join, unjoin and cut of two elements and the mass tools' commit.
pub fn join_geometry(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use super::modify_plan::GeomOp;
    let op = match a["action"].as_str() {
        Some("join") => GeomOp::Join,
        Some("unjoin") => GeomOp::Unjoin,
        Some("cut") => GeomOp::Cut,
        _ => return Err(bad("action", "needs join, unjoin or cut")),
    };
    let one = |k: &str| -> Result<(String, i64), String> {
        let s = a[k].as_str().ok_or_else(|| bad(k, "needs an element such as slab:3"))?;
        let r = ElRef::parse(s).map_err(|e| bad(k, &e.0))?;
        let super::plan::IdOrNew::Id(id) = r.id else {
            return Err(bad(k, "needs an element that is in the model, such as slab:3"));
        };
        let table = super::sets::table_of(&r.cat);
        if table.is_empty() {
            return Err(bad(k, &format!("{} is not an element kind", r.cat)));
        }
        Ok((table.to_string(), id))
    };
    let (first, second) = (one("first")?, one("second")?);
    if first == second {
        return Err(bad("second", "needs another element than first"));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::JoinGeometry { op, first, second }))
}

/// `rename_view`: Rename on the browser row of a section or elevation.
pub fn rename_view(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let id = match view_arg(c, a)? {
        ddc_model::ViewKey::Section(id) => id,
        _ => return Err(bad("view", "needs section:ID or view_def:ID; a level is renamed by edit_level")),
    };
    let name = name_arg(a, "name")?.ok_or_else(|| bad("name", "needs a name"))?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::RenameView { id, name }))
}

/// `convert_meshes`: the mesh conversion window's Convert on the meshes named, or on every mesh of a
/// level or of the model.
pub fn convert_meshes(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let level = match &a["level"] {
        J::Null => None,
        _ => Some(level_arg(c, a, "level")?),
    };
    let have: Vec<i64> = c.ed.model.mesh_rows(level, None).map_err(|e| e.to_string())?.iter().map(|r| r.id).collect();
    let meshes: Vec<i64> = match &a["meshes"] {
        J::Null => have,
        J::Array(l) => {
            let all: Vec<i64> = c.ed.model.mesh_rows(None, None).map_err(|e| e.to_string())?.iter().map(|r| r.id).collect();
            let mut ids = Vec::with_capacity(l.len());
            for v in l {
                let id = v.as_i64().or_else(|| {
                    let s = v.as_str()?.trim();
                    s.strip_prefix("mesh:").unwrap_or(s).trim().parse::<i64>().ok()
                });
                let id = id.filter(|id| all.contains(id)).ok_or_else(|| {
                    CmdError::wire(ErrorCode::NotFound, format!("{}: no such mesh; give mesh:ID", bad("meshes", &v.to_string())))
                })?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            ids
        }
        _ => return Err(bad("meshes", "needs a list of mesh:ID")),
    };
    if meshes.is_empty() {
        return Err(CmdError::wire(ErrorCode::NoEffect, "the model has no mesh to convert".to_string()).into());
    }
    if meshes.len() > 200 {
        return Err(bad("meshes", "at most 200 meshes in one call; name a level or a list"));
    }
    let min_conf = match &a["min_confidence"] {
        J::Null => 0.6,
        _ => number(a, "min_confidence", "0.3 to 1")?,
    };
    if !(0.3..=1.0).contains(&min_conf) {
        return Err(bad("min_confidence", "needs a number from 0.3 to 1"));
    }
    let keep = flag(a, "keep_source", true)?;
    let asked = meshes.len();
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::ConvertMeshes { meshes, min_conf, keep }))?;
    // a mesh with no fit stays a mesh: say how many
    let made = serde_json::from_str::<J>(&done.reply.text)
        .ok()
        .and_then(|v| v["created"].as_array().map(Vec::len))
        .unwrap_or(asked);
    if made < asked {
        let why = format!("{} of {asked} meshes could not be converted and stay meshes", asked - made);
        done.reply.text = with_field(&done.reply.text, "warnings", &why);
    }
    Ok(done)
}

/// A group by `group:ID` or its exact name.
pub(super) fn group_arg(c: &Core, a: &J) -> Result<i64, String> {
    let s = a["group"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| bad("group", "needs group:ID or a name"))?;
    let all = c.ed.model.groups().map_err(|e| e.to_string())?;
    let id = match s.strip_prefix("group:") {
        Some(n) => n.trim().parse::<i64>().ok().filter(|id| all.iter().any(|g| g.id == *id)),
        None => all.iter().find(|g| g.name == s).map(|g| g.id),
    };
    id.ok_or_else(|| {
        let names: Vec<String> = all.iter().map(|g| format!("group:{} {}", g.id, g.name)).collect();
        let known = if names.is_empty() { "none".to_string() } else { names.join(", ") };
        bad("group", &format!("no group {}; the groups are {known}", super::fmt::text(s)))
    })
}

/// `edit_groups`: the Group, Place group, Ungroup, Finish group edit and Delete group commands.
pub fn edit_groups(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let action = a["action"].as_str().unwrap_or_default();
    match action {
        "create" => {
            let name = name_arg(a, "name")?;
            if let Some(n) = &name {
                if c.ed.model.groups().map_err(|e| e.to_string())?.iter().any(|g| &g.name == n) {
                    return Err(bad("name", &format!("a group named {} exists", super::fmt::text(n))));
                }
            }
            add(c, a, cx, ModifyAct::Group { name })
        }
        "ungroup" => add(c, a, cx, ModifyAct::Ungroup),
        "members" => {
            let s = a["instance"].as_str().map(str::trim).unwrap_or_default();
            let inst = s
                .strip_prefix("group_inst:")
                .and_then(|n| n.trim().parse::<i64>().ok())
                .filter(|i| c.ed.model.sql().query_row("SELECT count(*) FROM group_inst WHERE id=?1", [i], |r| r.get::<_, i64>(0)).unwrap_or(0) > 0)
                .ok_or_else(|| bad("instance", "needs group_inst:ID of an existing instance, from list_groups"))?;
            let add_it = !flag(a, "remove", false)?;
            add(c, a, cx, ModifyAct::GroupMembers { inst, add: add_it })
        }
        "place" => {
            let group = group_arg(c, a)?;
            let level = if a["level"].is_null() { c.ed.level } else { level_arg(c, a, "level")? };
            let at = numbers(&a["at"]).filter(|v| v.len() == 2).ok_or_else(|| bad("at", "needs [x, y] in metres"))?;
            let deg = match &a["angle"] {
                J::Null => 0.0,
                v => finite(v).ok_or_else(|| bad("angle", "needs degrees"))?,
            };
            add_op(c, a, cx, PlanOp::Tool(ToolAct::GroupPlace { group, level, x: at[0], y: at[1], deg }))
        }
        "delete" => {
            let group = group_arg(c, a)?;
            add_op(c, a, cx, PlanOp::Tool(ToolAct::GroupDelete { group }))
        }
        _ => Err(bad("action", "one of create, place, ungroup, members, delete")),
    }
}

/// A floor, roof, ceiling or shaft whose outline sketch can follow walls.
pub(super) fn sketch_host_arg(c: &Core, a: &J) -> Result<ddc_model::SketchHost, String> {
    use ddc_model::SketchHost;
    let s = a["host"].as_str().map(str::trim).unwrap_or_default();
    let (cat, id) = super::qspatial::parse_ref(s).map_err(|e| bad("host", &e))?;
    let (table, host) = match cat {
        "floor" | "slab" => ("slab", SketchHost::Slab(id)),
        "roof" => ("roof", SketchHost::Roof(id)),
        "ceiling" => ("ceiling", SketchHost::Ceiling(id)),
        "shaft" => ("shaft", SketchHost::Shaft(id)),
        _ => return Err(bad("host", "needs floor:ID, roof:ID, ceiling:ID or shaft:ID")),
    };
    let n: i64 = c.ed.model.sql().query_row(&format!("SELECT count(*) FROM {table} WHERE id=?1"), [id], |r| r.get(0)).unwrap_or(0);
    if n == 0 {
        return Err(bad("host", &format!("no {cat}:{id}")));
    }
    Ok(host)
}

/// `edit_boundary_links`: Pick walls, Whole loop, Re-pick and Unlink edge of the sketch, and the
/// floor's Unlink and Accept lost, on the stored outline.
pub fn edit_boundary_links(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use super::modify_plan::LinkAct;
    let host = sketch_host_arg(c, a)?;
    let edges: Vec<usize> = match &a["edges"] {
        J::Null => vec![],
        v => v
            .as_array()
            .and_then(|l| l.iter().map(|x| x.as_u64().map(|n| n as usize)).collect::<Option<Vec<_>>>())
            .ok_or_else(|| bad("edges", "needs edge indices from list_boundary_links"))?,
    };
    let act = match a["action"].as_str().unwrap_or_default() {
        "unlink" => LinkAct::Unlink(edges),
        "accept_lost" => LinkAct::AcceptLost,
        "link_walls" => LinkAct::OnWalls,
        "link" => {
            let sk = c
                .ed
                .model
                .sketch_of(host)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| bad("host", "its outline has no sketch yet: edit the outline once, then link"))?;
            let mut ids = vec![];
            for w in a["walls"].as_array().map(Vec::as_slice).unwrap_or_default() {
                let r = w.as_str().unwrap_or_default();
                match super::qspatial::parse_ref(r) {
                    Ok(("wall", id)) => ids.push(id),
                    _ => return Err(bad("walls", "needs wall:ID references")),
                }
            }
            if ids.is_empty() {
                return Err(bad("walls", "link needs the walls to follow"));
            }
            // read from the model: the draft's copy has no editor wall cache
            let walls: Vec<(i64, ddc_geom::V2, ddc_geom::V2)> = {
                let mut st = c.ed.model.sql().prepare("SELECT id, ax, ay, bx, by FROM wall WHERE bulge=0").map_err(|e| e.to_string())?;
                let rows = st
                    .query_map([], |r| Ok((r.get(0)?, ddc_geom::v2(r.get(1)?, r.get(2)?), ddc_geom::v2(r.get(3)?, r.get(4)?))))
                    .map_err(|e| e.to_string())?;
                rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
            };
            if let Some(id) = ids.iter().find(|id| !walls.iter().any(|w| w.0 == **id)) {
                return Err(bad("walls", &format!("wall:{id} is not a straight wall of the model")));
            }
            let mut links = crate::boundary_link_ui::links_for(&sk.curves, 0, &ids, &walls);
            if !edges.is_empty() {
                links.retain(|l| edges.contains(&l.edge));
            }
            LinkAct::Link(links)
        }
        _ => return Err(bad("action", "one of link, unlink, accept_lost, link_walls")),
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::BoundaryLinks { host, act }))
}

/// `tag_elements`: the Tag tool's click on each element, or the Number tool's clicks in order.
pub fn tag_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use ddc_model::TagHost;
    let refs: Vec<&str> = a["refs"].as_array().map(|l| l.iter().filter_map(J::as_str).collect()).unwrap_or_default();
    if refs.is_empty() {
        return Err(bad("refs", "needs the elements, as door:3"));
    }
    let number = match a["action"].as_str().unwrap_or_default() {
        "tag" => false,
        "number" => true,
        _ => return Err(bad("action", "tag or number")),
    };
    let m = &c.ed.model;
    let mut hosts = vec![];
    for r in &refs {
        let (cat, id) = super::qspatial::parse_ref(r).map_err(|e| bad("refs", &e))?;
        let (host, table) = match cat {
            "door" | "window" | "opening" => (TagHost::Opening(id), "opening"),
            "room" => (TagHost::Room(id), "room"),
            "wall" if !number => (TagHost::Wall(id), "wall"),
            "comp" if !number => (TagHost::Comp(id), "comp"),
            _ => {
                let what = if number { "doors, windows and rooms" } else { "walls, doors, windows, rooms and components" };
                return Err(bad("refs", &format!("{r}: {} takes {what}", if number { "number" } else { "tag" })));
            }
        };
        let level: Option<i64> =
            m.sql().query_row(&format!("SELECT level FROM {table} WHERE id=?1"), [id], |r| r.get(0)).ok().flatten();
        let level = match (table, level) {
            (_, Some(l)) => l,
            ("opening", None) => m
                .sql()
                .query_row("SELECT w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1", [id], |r| r.get(0))
                .map_err(|_| bad("refs", &format!("no element {r}")))?,
            _ => return Err(bad("refs", &format!("no element {r}"))),
        };
        if hosts.iter().any(|(h, _)| *h == host) {
            return Err(bad("refs", &format!("{r} is named twice")));
        }
        hosts.push((host, level));
    }
    if !number {
        let tagged: Vec<String> = hosts
            .iter()
            .zip(&refs)
            .filter(|((h, lv), _)| m.tags(*lv).unwrap_or_default().iter().any(|t| t.spec.host == *h))
            .map(|(_, r)| r.to_string())
            .collect();
        if !tagged.is_empty() {
            return Err(bad("refs", &format!("already tagged, as the Tag tool refuses: {}", tagged.join(", "))));
        }
        let leader = flag(a, "leader", false)?;
        return add_op(c, a, cx, PlanOp::Tool(ToolAct::Tags { hosts, leader }));
    }
    let start = a["start"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| bad("start", "needs the first mark, as D01"))?;
    let mut list: Vec<(TagHost, String)> = vec![];
    let mut next = start.to_string();
    for (h, _) in &hosts {
        let taken = crate::modify_tools::tags::taken_marks(&c.ed, *h);
        if !list.is_empty() {
            for _ in 0..10_000 {
                if !taken.contains(&next) && !list.iter().any(|x| x.1 == next) {
                    break;
                }
                next = ddc_model::next_mark(&next);
            }
        }
        list.push((*h, next.clone()));
        next = ddc_model::next_mark(&next);
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Marks(list)))
}
