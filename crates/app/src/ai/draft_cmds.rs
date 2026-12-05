// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tools for the drafting and editing commands that only the pointer reached: dimensions, tags and
//! marks, text notes, leaders, regions and spot marks, distributing openings, matching
//! properties, groups, paste (also onto other levels), cutting geometry and demolishing. Each is
//! one plan item that calls the model function the ribbon command calls (`tools/dims.rs`,
//! `tools/tags.rs`, `tools/distribute.rs`, `annot_text.rs`, `clip_tools.rs`, `phase_ui.rs`), so
//! the tool and the hand cannot drift apart. Lengths are metres, angles degrees.

use super::modify_cmds::{add_op, bad, flag, level_arg, number, pair, point};
use super::modify_plan::{ToolAct, P2};
use super::plan::{resolve_change, CompileCx, ElRef, PlanError, PlanOp, Targets};
use super::session::{Core, Done};
use super::tools_write::target_of;
use ddc_ai::CallCx;
use ddc_geom::v2;
use ddc_model::{
    AnnoShape, AnnoView, DimRef, DimSpec, DistMode, Leader, LeaderHead, Model, PasteOpts,
    PlaceLevel, RegionFill, SpotKind, TagCat, TagHost, Target, TextAlign, TextNote, ViewKey,
};
use serde_json::{json, Value as J};
use std::cell::RefCell;

type Made = super::modify_plan::Made;

/// Where a linear dimension takes hold of a wall: an end of its axis or of one of its faces.
#[derive(Clone, Debug, PartialEq)]
pub enum RefReq {
    Point(P2),
    Wall { wall: ElRef, end: u8, face: Option<u8> },
}

/// What a tool asks for; targets are named, not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub enum DraftAct {
    DimLinear { level: i64, refs: Vec<RefReq>, at: P2 },
    DimAngular { level: i64, walls: Vec<ElRef> },
    DimRadial { level: i64, wall: ElRef },
    /// Walls empty: the whole level.
    DimAuto { level: i64, walls: Vec<ElRef> },
    DimChain { level: i64, walls: Vec<ElRef> },
    Tag { level: i64, target: Targets, leader: bool },
    TagAll { level: i64, cats: Vec<TagCat>, leader: bool },
    Mark { target: Targets, text: String },
    Anno { level: i64, shape: AnnoShape },
    Distribute { opening: ElRef, count: usize, mode: DistMode, link: bool },
    Match { sample: ElRef, target: Targets },
    GroupCreate { name: String, target: Targets },
    GroupPlace { group: i64, level: i64, at: P2 },
    GroupDelete { group: i64 },
    GroupUpdate { inst: i64, add: Option<Targets>, remove: Option<Targets> },
    Paste { target: Targets, level: i64, levels: Vec<i64>, by: P2 },
    Cut { cutter: ElRef, target: ElRef },
    Demolish { target: Targets, phase: i64 },
}

/// A resolved step: every id fixed on the copy, so Apply replays exactly the preview.
#[derive(Clone, Debug)]
pub enum DraftStep {
    Dims(Vec<DimSpec>),
    AutoDims { level: i64 },
    ChainDims { level: i64, walls: Vec<i64> },
    Tags { level: i64, hosts: Vec<TagHost>, leader: bool },
    TagAll { level: i64, cats: Vec<TagCat>, leader: bool },
    Marks { marks: Vec<(TagHost, String)> },
    Anno { level: i64, shape: AnnoShape },
    Distribute { src: i64, count: usize, mode: DistMode, link: bool, rule: Option<i64> },
    Match { sample: (&'static str, i64), targets: Vec<(&'static str, i64)> },
    GroupCreate { name: String, items: Vec<(String, i64)> },
    GroupPlace { group: i64, level: i64, at: P2 },
    GroupDelete(i64),
    GroupUpdate { inst: i64, add: Vec<(String, i64)>, remove: Vec<(String, i64)> },
    Paste { items: Vec<(String, i64)>, level: i64, levels: Vec<i64>, by: P2 },
    Cut { cutter: (&'static str, i64), target: (&'static str, i64) },
    Demolish { items: Vec<(&'static str, i64)>, phase: i64 },
}

thread_local! {
    /// What the last paste could not place: (table, id, reason); read by the compile that ran it.
    static PASTE_SKIPS: RefCell<Vec<(String, i64, String)>> = const { RefCell::new(Vec::new()) };
}

/// A table name as a `'static` word; the set of tables is small and fixed.
fn intern(s: &str) -> &'static str {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut g = SEEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    match g.get(s) {
        Some(x) => x,
        None => {
            let x: &'static str = Box::leak(s.to_string().into_boxed_str());
            g.insert(x);
            x
        }
    }
}

// ---------- handlers ----------

fn level_or_current(c: &Core, a: &J) -> Result<i64, String> {
    if a["level"].is_null() {
        Ok(c.ed.level)
    } else {
        level_arg(c, a, "level")
    }
}

fn el(a: &J, k: &str, what: &str) -> Result<ElRef, String> {
    let s = a[k].as_str().ok_or_else(|| bad(k, &format!("needs a reference such as {what}")))?;
    ElRef::parse(s).map_err(|e| bad(k, &e.0))
}

fn els(a: &J, k: &str, what: &str) -> Result<Vec<ElRef>, String> {
    let list = a[k].as_array().ok_or_else(|| bad(k, &format!("needs a list of references such as {what}")))?;
    list.iter()
        .enumerate()
        .map(|(i, v)| {
            let s = v.as_str().ok_or_else(|| bad(&format!("{k}[{i}]"), &format!("needs a reference such as {what}")))?;
            ElRef::parse(s).map_err(|e| bad(&format!("{k}[{i}]"), &e.0))
        })
        .collect()
}

fn target(c: &Core, a: &J, k: &str) -> Result<Targets, String> {
    target_of(c, &a[k]).map_err(|e| bad(k, &e))
}

fn word<'a>(a: &'a J, k: &str, allowed: &[&'a str], default: Option<&'a str>) -> Result<&'a str, String> {
    let w = match (a[k].as_str(), default) {
        (Some(w), _) => w.trim(),
        (None, Some(d)) => d,
        (None, None) => return Err(bad(k, &format!("needs one of {}", allowed.join(", ")))),
    };
    allowed
        .iter()
        .find(|x| **x == w)
        .copied()
        .ok_or_else(|| bad(k, &format!("{} is not one of {}", super::fmt::text(w), allowed.join(", "))))
}

fn done_with(c: &Core, done: Done, key: &str, value: J) -> Done {
    let mut done = done;
    let _ = c;
    // the list goes in as JSON, not as a string of JSON
    if let Ok(J::Object(mut o)) = serde_json::from_str::<J>(&done.reply.text) {
        o.insert(key.to_string(), value);
        done.reply.text = J::Object(o).to_string();
    }
    done
}

/// `add_dims`: linear, angular and radial dimensions, wall chains and automatic dimensions.
pub fn add_dims(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const MODES: [&str; 5] = ["linear", "angular", "radial", "auto", "chain"];
    let level = level_or_current(c, a)?;
    let walls = |c: &Core, need: std::ops::RangeInclusive<usize>| -> Result<Vec<ElRef>, String> {
        let _ = c;
        let w = els(a, "walls", "wall:3")?;
        if !need.contains(&w.len()) {
            let (lo, hi) = (need.start(), need.end());
            let n = if lo == hi { format!("exactly {lo}") } else { format!("{lo} or more") };
            return Err(bad("walls", &format!("needs {n} wall(s), got {}", w.len())));
        }
        Ok(w)
    };
    let act = match word(a, "mode", &MODES, None)? {
        "linear" => {
            let list = a["refs"].as_array().ok_or_else(|| {
                bad("refs", "needs 2 or more of [x, y] in metres or {\"wall\": \"wall:3\", \"end\": \"start|end\", \"face\": \"axis|left|right\"}")
            })?;
            if list.len() < 2 || list.len() > 50 {
                return Err(bad("refs", &format!("needs 2..=50 references, got {}", list.len())));
            }
            let mut refs = Vec::with_capacity(list.len());
            for (i, r) in list.iter().enumerate() {
                let path = format!("refs[{i}]");
                if let Some(p) = pair(r) {
                    refs.push(RefReq::Point(p));
                    continue;
                }
                let wall = r["wall"]
                    .as_str()
                    .ok_or_else(|| bad(&path, "needs [x, y] in metres or an object with wall"))?;
                let wall = ElRef::parse(wall).map_err(|e| bad(&path, &e.0))?;
                let end = match word(r, "end", &["start", "end"], None) {
                    Ok("start") => 0,
                    Ok(_) => 1,
                    Err(e) => return Err(e.replace("args.end", &format!("args.{path}.end"))),
                };
                let face = match word(r, "face", &["axis", "left", "right"], Some("axis"))
                    .map_err(|e| e.replace("args.face", &format!("args.{path}.face")))?
                {
                    "axis" => None,
                    "left" => Some(1),
                    _ => Some(0),
                };
                refs.push(RefReq::Wall { wall, end, face });
            }
            let at = point(a, "at")?;
            DraftAct::DimLinear { level, refs, at }
        }
        "angular" => DraftAct::DimAngular { level, walls: walls(c, 2..=2)? },
        "radial" => {
            let w = walls(c, 1..=1)?;
            DraftAct::DimRadial { level, wall: w[0].clone() }
        }
        "auto" => DraftAct::DimAuto {
            level,
            walls: if a["walls"].is_null() { vec![] } else { walls(c, 1..=500)? },
        },
        _ => DraftAct::DimChain { level, walls: walls(c, 1..=500)? },
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))?;
    let made = created_of(&done);
    let list: Vec<J> = c
        .ed
        .model
        .dims(level)
        .unwrap_or_default()
        .into_iter()
        .filter(|d| made.contains(&format!("dim:{}", d.id)))
        .map(|d| {
            let angular = matches!(d.geom, ddc_model::DimGeom::Angular { .. });
            json!({"ref": format!("dim:{}", d.id), "value": (d.geom.value() * 1e4).round() / 1e4,
                   "unit": if angular { "deg" } else { "m" }})
        })
        .collect();
    Ok(done_with(c, done, "dims", J::from(list)))
}

/// The refs a reply lists under `created`.
fn created_of(d: &Done) -> Vec<String> {
    serde_json::from_str::<J>(&d.reply.text)
        .ok()
        .and_then(|j| j["created"].as_array().cloned())
        .map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn tag_cat(w: &str) -> Option<TagCat> {
    Some(match w {
        "door" => TagCat::Door,
        "window" => TagCat::Window,
        "room" => TagCat::Room,
        "wall" => TagCat::Wall,
        "comp" => TagCat::Comp,
        _ => return None,
    })
}

/// `tag_elements`: tag one or more elements, tag every untagged one of some categories, or number
/// doors, windows and rooms.
pub fn tag_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const MODES: [&str; 3] = ["tag", "tag_all", "number"];
    const CATS: [&str; 5] = ["door", "window", "room", "wall", "comp"];
    let level = level_or_current(c, a)?;
    let leader = flag(a, "leader", false)?;
    let mode = word(a, "mode", &MODES, None)?;
    let act = match mode {
        "tag" => DraftAct::Tag { level, target: target(c, a, "target")?, leader },
        "tag_all" => {
            let list = a["categories"]
                .as_array()
                .ok_or_else(|| bad("categories", &format!("needs a list of {}", CATS.join(", "))))?;
            let mut cats = vec![];
            for (i, w) in list.iter().enumerate() {
                let w = w.as_str().unwrap_or("");
                cats.push(tag_cat(w).ok_or_else(|| {
                    bad(&format!("categories[{i}]"), &format!("{} is not one of {}", super::fmt::text(w), CATS.join(", ")))
                })?);
            }
            if cats.is_empty() {
                return Err(bad("categories", &format!("needs at least one of {}", CATS.join(", "))));
            }
            DraftAct::TagAll { level, cats, leader }
        }
        _ => {
            let text = a["text"].as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= 20);
            let text = text.ok_or_else(|| bad("text", "needs a mark of 1..=20 characters, such as D1; the next targets get D2, D3"))?;
            DraftAct::Mark { target: target(c, a, "target")?, text: text.to_string() }
        }
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))?;
    let made = created_of(&done);
    let tags: Vec<J> = c
        .ed
        .model
        .tags(level)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| made.contains(&format!("dim:{}", t.id)))
        .map(|t| {
            let host = match t.spec.host {
                TagHost::Wall(i) => format!("wall:{i}"),
                TagHost::Opening(i) => format!("opening:{i}"),
                TagHost::Room(i) => format!("room:{i}"),
                TagHost::Comp(i) => format!("comp:{i}"),
            };
            json!({"ref": format!("dim:{}", t.id), "host": host, "mark": t.text.mark, "name": t.text.name})
        })
        .collect();
    if mode == "number" {
        // the marks as the model now holds them, in the order of the targets
        let marks = marks_now(c, &done);
        return Ok(done_with(c, done, "marks", J::from(marks)));
    }
    Ok(done_with(c, done, "tags", J::from(tags)))
}

/// `host: mark` of the numbered elements, read back from the copy.
fn marks_now(c: &Core, done: &Done) -> Vec<J> {
    let _ = done;
    let Some(last) = c.plan.steps.last() else { return vec![] };
    let mut out = vec![];
    for s in &last.1 {
        if let super::exec::ModelStep::Tool { step: super::modify_plan::ToolStep::Draft(DraftStep::Marks { marks }), .. } = s {
            for (h, _) in marks {
                let word = match h {
                    TagHost::Opening(i) => format!("opening:{i}"),
                    TagHost::Room(i) => format!("room:{i}"),
                    TagHost::Wall(i) => format!("wall:{i}"),
                    TagHost::Comp(i) => format!("comp:{i}"),
                };
                out.push(json!({"ref": word, "mark": c.ed.model.mark(*h).unwrap_or_default()}));
            }
        }
    }
    out
}

fn opt_point(a: &J, k: &str) -> Result<Option<P2>, String> {
    if a[k].is_null() {
        Ok(None)
    } else {
        point(a, k).map(Some)
    }
}

/// `add_annotation`: a text note, leader, filled region or spot mark on a plan.
pub fn add_annotation(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const KINDS: [&str; 5] = ["text", "leader", "region", "spot_elevation", "spot_coordinate"];
    let level = level_or_current(c, a)?;
    let kind = word(a, "kind", &KINDS, None)?;
    let note = |a: &J| -> Result<String, String> {
        match a["text"].as_str() {
            Some(t) if !t.trim().is_empty() && t.chars().count() <= 2000 => Ok(t.to_string()),
            _ => Err(bad("text", "needs the note's text, 1..=2000 characters")),
        }
    };
    let shape = match kind {
        "text" | "leader" => {
            let mut n = TextNote::new(point(a, "at")?, &note(a)?);
            n.align = match word(a, "align", &["left", "center", "right"], Some("left"))? {
                "center" => TextAlign::Center,
                "right" => TextAlign::Right,
                _ => TextAlign::Left,
            };
            n.head = match word(a, "head", &["arrow", "dot", "tick", "none"], Some("arrow"))? {
                "dot" => LeaderHead::Dot,
                "tick" => LeaderHead::Tick,
                "none" => LeaderHead::None,
                _ => LeaderHead::Arrow,
            };
            if !a["rotation"].is_null() {
                n.rot_deg = number(a, "rotation", "degrees")?;
            }
            if kind == "leader" {
                let to = point(a, "to")?;
                n.leaders.push(Leader { to, elbow: opt_point(a, "elbow")? });
            } else if !a["to"].is_null() {
                return Err(bad("to", "only a leader has a tip; use kind leader"));
            }
            AnnoShape::Text(n)
        }
        "region" => {
            let ring: Option<Vec<P2>> = a["ring"].as_array().and_then(|r| r.iter().map(pair).collect());
            let ring = ring
                .filter(|r| r.len() >= 3)
                .ok_or_else(|| bad("ring", "needs 3 or more [x, y] points in metres"))?;
            let fill = match word(a, "fill", &["solid", "mask", "hatch"], Some("solid"))? {
                "mask" => RegionFill::Mask,
                "hatch" => RegionFill::Hatch {
                    deg: if a["angle"].is_null() { 45.0 } else { number(a, "angle", "degrees")? },
                    step_mm: if a["spacing_mm"].is_null() { 2.0 } else { number(a, "spacing_mm", "millimetres on the sheet")? },
                    cross: false,
                },
                _ => {
                    let g = if a["gray"].is_null() { 128 } else { a["gray"].as_u64().unwrap_or(256) };
                    let gray = u8::try_from(g).map_err(|_| bad("gray", "needs a whole number 0 (black) to 255 (white)"))?;
                    RegionFill::Solid { gray }
                }
            };
            AnnoShape::Region { rings: vec![ring], fill, boundary: flag(a, "boundary", true)? }
        }
        _ => AnnoShape::Spot {
            kind: if kind == "spot_elevation" { SpotKind::Elevation } else { SpotKind::Coordinate },
            at: point(a, "at")?,
            head: point(a, "label_at")?,
        },
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(DraftAct::Anno { level, shape })))?;
    let made = created_of(&done);
    let notes: Vec<J> = c
        .ed
        .model
        .annos(AnnoView::Plan(level))
        .unwrap_or_default()
        .into_iter()
        .filter(|n| made.contains(&format!("anno:{}", n.id)))
        .map(|n| {
            let text = match &n.shape {
                AnnoShape::Text(t) => J::from(t.text.clone()),
                _ => J::Null,
            };
            json!({"ref": format!("anno:{}", n.id), "kind": kind, "text": text})
        })
        .collect();
    Ok(done_with(c, done, "annotations", J::from(notes)))
}

/// `distribute_openings`: n openings equally or at a pitch along their wall, as the distribute tool.
pub fn distribute_openings(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let opening = el(a, "opening", "door:5")?;
    let count = match a["count"].as_u64() {
        Some(n @ 1..=200) => n as usize,
        _ => return Err(bad("count", "needs a whole number 1..=200")),
    };
    let margin = if a["margin"].is_null() { 0.6 } else { number(a, "margin", "metres")? };
    if margin < 0.0 {
        return Err(bad("margin", "needs 0 or more metres"));
    }
    let mode = match word(a, "mode", &["equal", "step"], Some("equal"))? {
        "step" => {
            let step = if a["step"].is_null() { 1.5 } else { number(a, "step", "metres")? };
            if step <= 0.0 {
                return Err(bad("step", "needs a pitch above zero metres between centres"));
            }
            DistMode::Step { margin, step }
        }
        _ => DistMode::Equal { margin },
    };
    let link = flag(a, "link", true)?;
    let act = DraftAct::Distribute { opening, count, mode, link };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))?;
    let n = c.ed.model.sql().query_row("SELECT count(*) FROM opening", [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    Ok(done_with(c, done, "openings_in_model", json!(n)))
}

/// `match_properties`: copy type and parameters of a sample onto targets of the same category.
pub fn match_properties(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let sample = el(a, "sample", "wall:3")?;
    let act = DraftAct::Match { sample, target: target(c, a, "target")? };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))
}

/// A group by `group:3`, its id or its name.
fn group_arg(c: &Core, a: &J, k: &str) -> Result<i64, String> {
    let all = c.ed.model.groups().map_err(|e| e.to_string())?;
    let names = || all.iter().map(|g| g.name.clone()).collect::<Vec<_>>().join(", ");
    let s = a[k].as_str().map(str::trim).ok_or_else(|| bad(k, "needs group:ID or the group's name"))?;
    let id = match s.strip_prefix("group:") {
        Some(n) => n.trim().parse::<i64>().ok().filter(|id| all.iter().any(|g| g.id == *id)),
        None => all.iter().find(|g| g.name == s).map(|g| g.id),
    };
    id.ok_or_else(|| bad(k, &format!("no group {}; the groups are: {}", super::fmt::text(s), if all.is_empty() { "none yet".into() } else { names() })))
}

/// `edit_groups`: make a group of elements, place it, change an instance or delete a definition.
pub fn edit_groups(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const ACTIONS: [&str; 4] = ["create", "place", "update", "delete"];
    let act = match word(a, "action", &ACTIONS, None)? {
        "create" => {
            let name = super::modify_cmds::name_arg(a, "name")?.ok_or_else(|| bad("name", "needs the group's name"))?;
            DraftAct::GroupCreate { name, target: target(c, a, "target")? }
        }
        "place" => {
            let group = group_arg(c, a, "group")?;
            DraftAct::GroupPlace { group, level: level_or_current(c, a)?, at: point(a, "at")? }
        }
        "delete" => DraftAct::GroupDelete { group: group_arg(c, a, "group")? },
        _ => {
            let inst = a["instance"]
                .as_str()
                .and_then(|s| s.trim().strip_prefix("group_inst:").unwrap_or(s.trim()).parse::<i64>().ok())
                .or_else(|| a["instance"].as_i64())
                .ok_or_else(|| bad("instance", "needs the instance id, such as group_inst:4 (listed when the group is placed or created)"))?;
            let part = |k: &str| -> Result<Option<Targets>, String> {
                if a[k].is_null() { Ok(None) } else { target(c, a, k).map(Some) }
            };
            let (add, remove) = (part("add")?, part("remove")?);
            if add.is_none() && remove.is_none() {
                return Err(bad("add", "give add, remove or both: the elements to take into or out of the group"));
            }
            DraftAct::GroupUpdate { inst, add, remove }
        }
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))?;
    let groups: Vec<J> = c
        .ed
        .model
        .groups()
        .unwrap_or_default()
        .into_iter()
        .map(|g| json!({"ref": format!("group:{}", g.id), "name": g.name, "instances": g.instances}))
        .collect();
    Ok(done_with(c, done, "groups", J::from(groups)))
}

/// `paste_elements`: copy elements and paste them in place, offset, or onto other levels.
pub fn paste_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let t = target(c, a, "target")?;
    let level = level_or_current(c, a)?;
    let mut levels = vec![];
    if !a["levels"].is_null() {
        let list = a["levels"].as_array().ok_or_else(|| bad("levels", "needs a list of level:ID or names"))?;
        if list.is_empty() || list.len() > 200 {
            return Err(bad("levels", "needs 1..=200 levels"));
        }
        for (i, l) in list.iter().enumerate() {
            let one = json!({ "l": l });
            let id = level_arg(c, &one, "l").map_err(|e| e.replace("args.l", &format!("args.levels[{i}]")))?;
            if !levels.contains(&id) {
                levels.push(id);
            }
        }
    }
    let by = if a["by"].is_null() {
        (0.0, 0.0)
    } else {
        pair(&a["by"]).ok_or_else(|| bad("by", "needs [dx, dy] in metres"))?
    };
    if !levels.is_empty() && (by.0 != 0.0 || by.1 != 0.0) {
        return Err(bad("by", "give levels or by, not both: levels paste in the same position"));
    }
    let act = DraftAct::Paste { target: t, level, levels, by };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))
}

/// `cut_geometry`: a cutter (usually a void form) cuts the geometry of a target.
pub fn cut_geometry(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let act = DraftAct::Cut { cutter: el(a, "cutter", "mass:3")?, target: el(a, "target", "wall:5")? };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))
}

/// `demolish_elements`: demolish in a phase; the element stays, with what is built into it.
pub fn demolish_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let t = target(c, a, "target")?;
    let phases = c.ed.model.phases().map_err(|e| e.to_string())?;
    let phase = match a["phase"].as_str().map(str::trim) {
        None => {
            let level = level_or_current(c, a)?;
            c.ed.model.view_phase(ViewKey::Plan(level)).map_err(|e| e.to_string())?.phase
        }
        Some(s) => phases
            .iter()
            .find(|p| p.name == s || format!("phase:{}", p.id) == s)
            .map(|p| p.id)
            .ok_or_else(|| {
                let names: Vec<&str> = phases.iter().map(|p| p.name.as_str()).collect();
                bad("phase", &format!("no phase {}; the phases are: {}", super::fmt::text(s), names.join(", ")))
            })?,
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(DraftAct::Demolish { target: t, phase })))
}

// ---------- compile and run ----------

fn one(cx: &mut CompileCx<'_>, r: &ElRef, what: &str) -> Result<super::sets::Key, PlanError> {
    let keys = resolve_change(cx, &Targets::Refs(vec![r.clone()]))?;
    match keys.as_slice() {
        [k] => Ok(*k),
        _ => Err(PlanError(format!("{what}: needs exactly one element, got {}", keys.len()))),
    }
}

fn wall_of(cx: &mut CompileCx<'_>, r: &ElRef, what: &str) -> Result<i64, PlanError> {
    let k = one(cx, r, what)?;
    if k.cat != "wall" {
        return Err(PlanError(format!("{what}: {} is not a wall; give wall:ID", k.text())));
    }
    Ok(k.id)
}

fn rows_of(cx: &mut CompileCx<'_>, t: &Targets) -> Result<Vec<super::sets::Key>, PlanError> {
    let keys = resolve_change(cx, t)?;
    if keys.is_empty() {
        return Err(PlanError("nothing matches the target".into()));
    }
    Ok(keys)
}

fn host_of(k: &super::sets::Key) -> Result<TagHost, PlanError> {
    Ok(match k.cat {
        "wall" => TagHost::Wall(k.id),
        "door" | "window" | "opening" => TagHost::Opening(k.id),
        "room" => TagHost::Room(k.id),
        "comp" => TagHost::Comp(k.id),
        _ => {
            return Err(PlanError(format!(
                "{} cannot be tagged: tags go on wall, door, window, room or comp",
                k.text()
            )))
        }
    })
}

fn face_of(model: &Model, wall: i64, end: u8, face: Option<u8>) -> Result<DimRef, PlanError> {
    let _ = model;
    Ok(match face {
        None => DimRef::AxisEnd { wall, end },
        Some(face) => DimRef::WallEnd { wall, face, end },
    })
}

/// Resolves a tool's request on the copy.
pub fn resolve(cx: &mut CompileCx<'_>, act: &DraftAct) -> Result<DraftStep, PlanError> {
    Ok(match act {
        DraftAct::DimLinear { level, refs, at } => {
            let mut tool = crate::modify_tools::dims::DimTool::new(crate::modify_tools::dims::DimMode::Linear);
            for r in refs {
                let dim_ref = match r {
                    RefReq::Point(p) => DimRef::Point(*p),
                    RefReq::Wall { wall, end, face } => {
                        let id = wall_of(cx, wall, "refs")?;
                        face_of(&cx.ed.model, id, *end, *face)?
                    }
                };
                let p = cx
                    .ed
                    .model
                    .dim_ref_point(&dim_ref)?
                    .ok_or_else(|| PlanError("refs: the wall has no such end".into()))?;
                tool.refs.push((dim_ref, v2(p.0, p.1)));
            }
            let specs = tool.chain(*level, v2(at.0, at.1));
            if specs.is_empty() {
                return Err(PlanError("refs: the references lie on one spot; nothing to measure".into()));
            }
            DraftStep::Dims(specs)
        }
        DraftAct::DimAngular { level, walls } => {
            let a = wall_of(cx, &walls[0], "walls")?;
            let b = wall_of(cx, &walls[1], "walls")?;
            if a == b {
                return Err(PlanError("walls: an angle needs two different walls".into()));
            }
            DraftStep::Dims(vec![crate::modify_tools::dims::DimTool::angular_spec(
                *level,
                DimRef::AxisLine { wall: a },
                DimRef::AxisLine { wall: b },
            )])
        }
        DraftAct::DimRadial { level, wall } => {
            let id = wall_of(cx, wall, "walls")?;
            DraftStep::Dims(vec![crate::modify_tools::dims::DimTool::radial_spec(*level, id)])
        }
        DraftAct::DimAuto { level, walls } if walls.is_empty() => DraftStep::AutoDims { level: *level },
        DraftAct::DimAuto { level, walls } | DraftAct::DimChain { level, walls } => {
            let mut ids = vec![];
            for w in walls {
                ids.push(wall_of(cx, w, "walls")?);
            }
            // the ribbon's check: a chain needs a straight wall
            if cx.ed.model.chain_skipped(&ids).is_ok_and(|n| n == ids.len()) {
                return Err(PlanError("walls: no straight wall to dimension; arc walls take a radial dimension".into()));
            }
            DraftStep::ChainDims { level: *level, walls: ids }
        }
        DraftAct::Tag { level, target, leader } => {
            let hosts = rows_of(cx, target)?.iter().map(host_of).collect::<Result<Vec<_>, _>>()?;
            let have: Vec<TagHost> = cx.ed.model.tags(*level)?.into_iter().map(|t| t.spec.host).collect();
            if let Some(h) = hosts.iter().find(|h| have.contains(h)) {
                return Err(PlanError(format!("target: {:?} is tagged already", h)));
            }
            DraftStep::Tags { level: *level, hosts, leader: *leader }
        }
        DraftAct::TagAll { level, cats, leader } => {
            if cx.ed.model.untagged(*level, cats)?.is_empty() {
                return Err(PlanError(ddc_ai::registry::CmdError::wire(
                    ddc_ai::registry::ErrorCode::NoEffect,
                    "nothing to change: every element of those categories is tagged already".to_string(),
                )));
            }
            DraftStep::TagAll { level: *level, cats: cats.clone(), leader: *leader }
        }
        DraftAct::Mark { target, text } => {
            let keys = rows_of(cx, target)?;
            let mut marks = vec![];
            let mut next = text.clone();
            for k in &keys {
                let h = host_of(k)?;
                if !matches!(h, TagHost::Opening(_) | TagHost::Room(_)) {
                    return Err(PlanError(format!("target: {} is not numbered; marks go on door, window or room", k.text())));
                }
                marks.push((h, next.clone()));
                next = ddc_model::next_mark(&next);
            }
            DraftStep::Marks { marks }
        }
        DraftAct::Anno { level, shape } => DraftStep::Anno { level: *level, shape: shape.clone() },
        DraftAct::Distribute { opening, count, mode, link } => {
            let k = one(cx, opening, "opening")?;
            if !matches!(k.cat, "door" | "window" | "opening") {
                return Err(PlanError(format!("opening: {} is not a door or window", k.text())));
            }
            let rule = cx.ed.model.distribution_of(Target::Opening(k.id))?.map(|r| r.id);
            DraftStep::Distribute { src: k.id, count: *count, mode: *mode, link: *link, rule }
        }
        DraftAct::Match { sample, target } => {
            let s = one(cx, sample, "sample")?;
            let list = rows_of(cx, target)?;
            let targets: Vec<(&'static str, i64)> =
                list.iter().filter(|k| k.table() == s.table() && k.id != s.id).map(|k| (k.table(), k.id)).collect();
            if targets.is_empty() {
                return Err(PlanError(format!(
                    "target: needs elements of the sample's category ({}) other than the sample itself",
                    s.cat
                )));
            }
            for t in &targets {
                cx.declared.insert((t.0.to_string(), t.1));
            }
            DraftStep::Match { sample: (s.table(), s.id), targets }
        }
        DraftAct::GroupCreate { name, target } => {
            let keys = rows_of(cx, target)?;
            let refs: Vec<(&str, i64)> = keys.iter().map(|k| (k.table(), k.id)).collect();
            let items = cx.ed.model.group_expand(&refs)?;
            DraftStep::GroupCreate { name: name.clone(), items }
        }
        DraftAct::GroupPlace { group, level, at } => DraftStep::GroupPlace { group: *group, level: *level, at: *at },
        DraftAct::GroupDelete { group } => DraftStep::GroupDelete(*group),
        DraftAct::GroupUpdate { inst, add, remove } => {
            let mut list = |t: &Option<Targets>| -> Result<Vec<(String, i64)>, PlanError> {
                match t {
                    None => Ok(vec![]),
                    Some(t) => Ok(rows_of(cx, t)?.iter().map(|k| (k.table().to_string(), k.id)).collect()),
                }
            };
            let (add, remove) = (list(add)?, list(remove)?);
            DraftStep::GroupUpdate { inst: *inst, add, remove }
        }
        DraftAct::Paste { target, level, levels, by } => {
            let keys = rows_of(cx, target)?;
            let refs: Vec<(&str, i64)> = keys.iter().map(|k| (k.table(), k.id)).collect();
            let items = cx.ed.model.group_expand(&refs)?;
            DraftStep::Paste { items, level: *level, levels: levels.clone(), by: *by }
        }
        DraftAct::Cut { cutter, target } => {
            let (c, t) = (one(cx, cutter, "cutter")?, one(cx, target, "target")?);
            cx.declared.insert((t.table().to_string(), t.id));
            DraftStep::Cut { cutter: (c.table(), c.id), target: (t.table(), t.id) }
        }
        DraftAct::Demolish { target, phase } => {
            let keys = rows_of(cx, target)?;
            for k in &keys {
                cx.declared.insert((k.table().to_string(), k.id));
            }
            DraftStep::Demolish { items: keys.iter().map(|k| (k.table(), k.id)).collect(), phase: *phase }
        }
    })
}

/// What the step ran left out, for the item's skip list.
pub fn take_skips() -> Vec<super::rel_value::Skip> {
    PASTE_SKIPS.with(|s| {
        s.take()
            .into_iter()
            .map(|(t, id, why)| super::rel_value::Skip { cat: super::modify_plan::cat_of_table(&t).to_string(), id, why })
            .collect()
    })
}

fn rows(table: &'static str, ids: Vec<i64>) -> Made {
    ids.into_iter().map(|i| (table, i)).collect()
}

fn refs_of<'a>(v: &'a [(String, i64)]) -> Vec<(&'a str, i64)> {
    v.iter().map(|x| (x.0.as_str(), x.1)).collect()
}

fn opening_ids(m: &Model) -> Result<Vec<i64>, ddc_model::Error> {
    let mut st = m.sql().prepare("SELECT id FROM opening ORDER BY id")?;
    let ids = st.query_map([], |r| r.get(0))?.collect::<Result<Vec<i64>, _>>()?;
    Ok(ids)
}

/// Runs the step's model call, the one the ribbon command calls; the rows it created.
pub fn run(m: &mut Model, s: &DraftStep) -> Result<Made, ddc_model::Error> {
    use ddc_model::Error;
    Ok(match s {
        DraftStep::Dims(specs) => rows("dim", m.add_dims(specs)?),
        DraftStep::AutoDims { level } => rows("dim", m.auto_dimension(*level)?),
        DraftStep::ChainDims { level, walls } => rows("dim", m.auto_dimension_chain(*level, walls)?),
        DraftStep::Tags { level, hosts, leader } => {
            let mut ids = vec![];
            for h in hosts {
                ids.push(m.tag_element(*level, *h, *leader)?);
            }
            rows("dim", ids)
        }
        DraftStep::TagAll { level, cats, leader } => rows("dim", m.tag_all(*level, cats, *leader)?),
        DraftStep::Marks { marks } => {
            for (h, text) in marks {
                if matches!(h, TagHost::Opening(_)) && m.other_marks(*h, text)? > 0 {
                    return Err(Error::Invalid(format!("mark {text} is used by another door or window already; give a free mark")));
                }
                m.set_mark(*h, text)?;
            }
            vec![]
        }
        DraftStep::Anno { level, shape } => vec![("anno", m.add_anno(AnnoView::Plan(*level), shape, None, None)?)],
        DraftStep::Distribute { src, count, mode, link, rule } => {
            let before = opening_ids(m)?;
            match rule {
                Some(r) => m.set_distribution(*r, *count, *mode)?,
                None => {
                    m.distribute(Target::Opening(*src), *count, *mode, *link)?;
                }
            }
            let after = opening_ids(m)?;
            rows("opening", after.into_iter().filter(|i| !before.contains(i)).collect())
        }
        DraftStep::Match { sample, targets } => {
            m.match_properties(*sample, targets)?;
            vec![]
        }
        DraftStep::GroupCreate { name, items } => {
            let (g, i) = m.group_create(name, &refs_of(items))?;
            vec![("el_group", g), ("group_inst", i)]
        }
        DraftStep::GroupPlace { group, level, at } => vec![("group_inst", m.group_place(*group, *level, at.0, at.1)?)],
        DraftStep::GroupDelete(g) => {
            m.group_delete(*g)?;
            vec![]
        }
        DraftStep::GroupUpdate { inst, add, remove } => {
            m.group_finish_edit(*inst, &refs_of(add), &refs_of(remove))?;
            vec![]
        }
        DraftStep::Paste { items, level, levels, by } => {
            let clip = m.clip_copy_at(&refs_of(items), *level)?;
            let rep = if levels.is_empty() {
                let o = PasteOpts {
                    dx: by.0,
                    dy: by.1,
                    level: if by.0 == 0.0 && by.1 == 0.0 { PlaceLevel::Same } else { PlaceLevel::Base(*level) },
                };
                m.clip_paste(&clip, &o)?
            } else {
                m.clip_paste_levels(&clip, levels)?
            };
            PASTE_SKIPS.with(|s| *s.borrow_mut() = rep.skipped.clone());
            rep.created.iter().map(|(t, id)| (intern(t), *id)).collect()
        }
        DraftStep::Cut { cutter, target } => {
            m.cut_geometry(*cutter, *target)?;
            vec![]
        }
        DraftStep::Demolish { items, phase } => {
            m.demolish(items, *phase)?;
            vec![]
        }
    })
}
