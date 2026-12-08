// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's dimensions, tags and notes: `add_dims`, `tag_elements` and `add_annotation`.
//! Each is one plan item that calls the model function the Annotate tab's tool calls
//! (`tools/dims.rs`, `Model::tag_element`, `Model::tag_all`, `Model::set_mark`, `Model::add_anno`), so the tool and
//! the hand cannot drift apart. Lengths are metres, angles degrees.

use super::modify_cmds::{add_op, bad, flag, level_arg, number, pair, point};
use super::exec::ModelStep;
use super::modify_plan::{Made, ToolAct, ToolStep, P2};
use super::plan::{resolve_change, CompileCx, ElRef, PlanError, PlanOp, Targets};
use super::session::{Core, Done};
use super::sets::Key;
use super::tools_write::target_of;
use crate::modify_tools::dims::DimTool;
use crate::modify_tools::tags::next_free;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_geom::v2;
use ddc_model::{
    AnnoShape, AnnoView, DimGeom, DimRef, DimSpec, Leader, LeaderHead, Model, RegionFill,
    TagCat, TagHost, TextAlign, TextNote,
};
use serde_json::{json, Value as J};

/// Where a linear dimension takes hold: a plan point, or an end of a wall's axis or of a face.
#[derive(Clone, Debug, PartialEq)]
pub enum RefReq {
    Point(P2),
    Wall { wall: ElRef, end: u8, face: Option<u8> },
}

/// What a call asks for; elements are named, not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub enum DraftAct {
    DimLinear { level: i64, refs: Vec<RefReq>, at: P2 },
    DimAngular { level: i64, walls: Vec<ElRef> },
    DimRadial { level: i64, wall: ElRef },
    /// Walls empty: every wall of the level.
    DimAuto { level: i64, walls: Vec<ElRef> },
    DimChain { level: i64, walls: Vec<ElRef> },
    Tag { level: i64, target: Targets, leader: bool },
    TagAll { level: i64, cats: Vec<TagCat>, leader: bool },
    /// Doors, windows and rooms numbered from `start`, as the Number tool clicks them.
    Number { target: Targets, start: String },
    Anno { level: i64, shape: AnnoShape },
}

/// A resolved step: every id fixed on the copy, so Apply replays exactly the preview.
#[derive(Clone, Debug)]
pub enum DraftStep {
    Dims(Vec<DimSpec>),
    AutoDims { level: i64 },
    ChainDims { level: i64, walls: Vec<i64> },
    Tags { level: i64, hosts: Vec<TagHost>, leader: bool },
    TagAll { level: i64, cats: Vec<TagCat>, leader: bool },
    Marks { hosts: Vec<TagHost>, start: String },
    Anno { level: i64, shape: AnnoShape },
}

pub(super) fn level_or_current(c: &Core, a: &J) -> Result<i64, String> {
    if a["level"].is_null() {
        Ok(c.ed.level)
    } else {
        level_arg(c, a, "level")
    }
}

fn els(a: &J, k: &str) -> Result<Vec<ElRef>, String> {
    let list = a[k].as_array().ok_or_else(|| bad(k, "needs a list of walls such as wall:3"))?;
    list.iter()
        .enumerate()
        .map(|(i, v)| {
            let path = format!("{k}[{i}]");
            let s = v.as_str().ok_or_else(|| bad(&path, "needs a wall such as wall:3"))?;
            ElRef::parse(s).map_err(|e| bad(&path, &e.0))
        })
        .collect()
}

/// `a[k]` as one of `allowed`; `default` when it is left out.
pub(super) fn word<'a>(a: &'a J, k: &str, allowed: &[&'a str], default: Option<&'a str>) -> Result<&'a str, String> {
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

/// The refs the answer lists under `created`.
fn created_of(d: &Done) -> Vec<String> {
    serde_json::from_str::<J>(&d.reply.text)
        .ok()
        .and_then(|j| j["created"].as_array().cloned())
        .map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// The answer with `key` read back from the copy, as JSON (not as a string).
fn answer(done: Done, key: &str, value: Vec<J>) -> Done {
    let mut done = done;
    if let Some(head) = done.reply.text.trim_end().strip_suffix('}') {
        done.reply.text = format!("{head},\"{key}\":{}}}", J::from(value));
    }
    done
}

fn opt_point(a: &J, k: &str) -> Result<Option<P2>, String> {
    if a[k].is_null() {
        Ok(None)
    } else {
        point(a, k).map(Some)
    }
}

/// `add_dims`: linear, angular and radial dimensions, wall chains and automatic dimensions.
pub fn add_dims(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const MODES: [&str; 5] = ["linear", "angular", "radial", "auto", "chain"];
    let level = level_or_current(c, a)?;
    let walls = |need: std::ops::RangeInclusive<usize>| -> Result<Vec<ElRef>, String> {
        let w = els(a, "walls")?;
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
                let wall = r["wall"].as_str().ok_or_else(|| bad(&path, "needs [x, y] in metres or an object with wall"))?;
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
            DraftAct::DimLinear { level, refs, at: point(a, "at")? }
        }
        "angular" => DraftAct::DimAngular { level, walls: walls(2..=2)? },
        "radial" => DraftAct::DimRadial { level, wall: walls(1..=1)?.remove(0) },
        "auto" => DraftAct::DimAuto { level, walls: if a["walls"].is_null() { vec![] } else { walls(1..=500)? } },
        _ => DraftAct::DimChain { level, walls: walls(1..=500)? },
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
            let unit = if matches!(d.geom, DimGeom::Angular { .. }) { "deg" } else { "m" };
            json!({"ref": format!("dim:{}", d.id), "value": (d.geom.value() * 1e4).round() / 1e4, "unit": unit})
        })
        .collect();
    Ok(answer(done, "dims", list))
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

fn host_ref(h: TagHost) -> String {
    match h {
        TagHost::Wall(i) => format!("wall:{i}"),
        TagHost::Opening(i) => format!("opening:{i}"),
        TagHost::Room(i) => format!("room:{i}"),
        TagHost::Comp(i) => format!("comp:{i}"),
    }
}

/// `tag_elements`: tag the target, every untagged element of some categories, or number doors,
/// windows and rooms.
pub fn tag_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const CATS: [&str; 5] = ["door", "window", "room", "wall", "comp"];
    let level = level_or_current(c, a)?;
    let leader = flag(a, "leader", false)?;
    let mode = word(a, "mode", &["tag", "tag_all", "number"], None)?;
    let act = match mode {
        "tag" => DraftAct::Tag { level, target: target_of(c, &a["target"]).map_err(|e| bad("target", &e))?, leader },
        "number" => {
            let start = match a["start"].as_str().map(str::trim) {
                Some(s) if !s.is_empty() && s.chars().count() <= 20 => s.to_string(),
                _ => return Err(bad("start", "needs the first number or mark, 1..=20 characters, e.g. D1 or 101")),
            };
            DraftAct::Number { target: target_of(c, &a["target"]).map_err(|e| bad("target", &e))?, start }
        }
        _ => {
            let list = a["categories"]
                .as_array()
                .ok_or_else(|| bad("categories", &format!("needs a list of {}", CATS.join(", "))))?;
            let mut cats = vec![];
            for (i, w) in list.iter().enumerate() {
                let w = w.as_str().unwrap_or("");
                let cat = tag_cat(w).ok_or_else(|| {
                    bad(&format!("categories[{i}]"), &format!("{} is not one of {}", super::fmt::text(w), CATS.join(", ")))
                })?;
                cats.push(cat);
            }
            if cats.is_empty() {
                return Err(bad("categories", &format!("needs at least one of {}", CATS.join(", "))));
            }
            DraftAct::TagAll { level, cats, leader }
        }
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Draft(act)))?;
    if mode == "number" {
        let hosts: Vec<TagHost> = c
            .plan
            .steps
            .last()
            .into_iter()
            .flat_map(|s| s.1.iter())
            .filter_map(|s| match s {
                ModelStep::Tool { step: ToolStep::Draft(DraftStep::Marks { hosts, .. }), .. } => Some(hosts.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        let marks: Vec<J> = hosts
            .into_iter()
            .map(|h| json!({"host": host_ref(h), "mark": c.ed.model.mark(h).unwrap_or_default()}))
            .collect();
        return Ok(answer(done, "marks", marks));
    }
    let made = created_of(&done);
    let tags: Vec<J> = c
        .ed
        .model
        .tags(level)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| made.contains(&format!("dim:{}", t.id)))
        .map(|t| json!({"ref": format!("dim:{}", t.id), "host": host_ref(t.spec.host), "mark": t.text.mark, "name": t.text.name}))
        .collect();
    Ok(answer(done, "tags", tags))
}

/// `add_annotation`: a text note, leader, detail line or filled region on a level's plan.
pub fn add_annotation(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const KINDS: [&str; 4] = ["text", "leader", "line", "region"];
    let level = level_or_current(c, a)?;
    let kind = word(a, "kind", &KINDS, None)?;
    let shape = match kind {
        "text" | "leader" => {
            let text = match a["text"].as_str() {
                Some(t) if !t.trim().is_empty() && t.chars().count() <= 2000 => t,
                _ => return Err(bad("text", "needs the note's text, 1..=2000 characters")),
            };
            let mut n = TextNote::new(point(a, "at")?, text);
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
                n.leaders.push(Leader { to: point(a, "to")?, elbow: opt_point(a, "elbow")? });
            } else if !a["to"].is_null() {
                return Err(bad("to", "only a leader has a tip; use kind leader"));
            }
            AnnoShape::Text(n)
        }
        "line" => {
            let closed = flag(a, "closed", false)?;
            let need = 2 + usize::from(closed);
            let pts: Option<Vec<P2>> = a["points"].as_array().and_then(|r| r.iter().map(pair).collect());
            let pts = pts.filter(|p| p.len() >= need).ok_or_else(|| {
                bad("points", &format!("needs {need} or more [x, y] points in metres{}", if closed { " for a closed line" } else { "" }))
            })?;
            AnnoShape::Line { pts, closed }
        }
        _ => {
            let ring: Option<Vec<P2>> = a["ring"].as_array().and_then(|r| r.iter().map(pair).collect());
            let ring = ring.filter(|r| r.len() >= 3).ok_or_else(|| bad("ring", "needs 3 or more [x, y] points in metres"))?;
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
    Ok(answer(done, "annotations", notes))
}

fn wall_of(cx: &mut CompileCx<'_>, r: &ElRef, what: &str) -> Result<i64, PlanError> {
    let keys = resolve_change(cx, &Targets::Refs(vec![r.clone()]))?;
    match keys.as_slice() {
        [k] if k.cat == "wall" => Ok(k.id),
        [k] => Err(PlanError(format!("{what}: {} is not a wall; give wall:ID", k.text()))),
        _ => Err(PlanError(format!("{what}: needs exactly one wall, got {}", keys.len()))),
    }
}

fn host_of(k: &Key) -> Result<TagHost, PlanError> {
    Ok(match k.cat {
        "wall" => TagHost::Wall(k.id),
        "door" | "window" | "opening" => TagHost::Opening(k.id),
        "room" => TagHost::Room(k.id),
        "comp" => TagHost::Comp(k.id),
        _ => return Err(PlanError(format!("{} cannot be tagged: tags go on wall, door, window, room or comp", k.text()))),
    })
}

/// Resolves a call's request on the copy.
pub fn resolve(cx: &mut CompileCx<'_>, act: &DraftAct) -> Result<DraftStep, PlanError> {
    Ok(match act {
        DraftAct::DimLinear { level, refs, at } => {
            let mut tool = DimTool::new(crate::modify_tools::dims::DimMode::Linear);
            for r in refs {
                let dim_ref = match r {
                    RefReq::Point(p) => DimRef::Point(*p),
                    RefReq::Wall { wall, end, face } => {
                        let wall = wall_of(cx, wall, "refs")?;
                        match face {
                            None => DimRef::AxisEnd { wall, end: *end },
                            Some(face) => DimRef::WallEnd { wall, face: *face, end: *end },
                        }
                    }
                };
                let p = cx.ed.model.dim_ref_point(&dim_ref)?.ok_or_else(|| PlanError("refs: the wall has no such end".into()))?;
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
            DraftStep::Dims(vec![DimTool::angular_spec(*level, DimRef::AxisLine { wall: a }, DimRef::AxisLine { wall: b })])
        }
        DraftAct::DimRadial { level, wall } => {
            let id = wall_of(cx, wall, "walls")?;
            DraftStep::Dims(vec![DimTool::radial_spec(*level, id)])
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
            let keys = resolve_change(cx, target)?;
            if keys.is_empty() {
                return Err(PlanError("nothing matches the target".into()));
            }
            let hosts = keys.iter().map(host_of).collect::<Result<Vec<_>, _>>()?;
            let have: Vec<TagHost> = cx.ed.model.tags(*level)?.into_iter().map(|t| t.spec.host).collect();
            if let Some(h) = hosts.iter().find(|h| have.contains(h)) {
                return Err(PlanError(format!("target: {} is tagged already", host_ref(*h))));
            }
            DraftStep::Tags { level: *level, hosts, leader: *leader }
        }
        DraftAct::TagAll { level, cats, leader } => {
            if cx.ed.model.untagged(*level, cats)?.is_empty() {
                let why = "nothing to change: every element of those categories is tagged already";
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why.to_string())));
            }
            DraftStep::TagAll { level: *level, cats: cats.clone(), leader: *leader }
        }
        DraftAct::Number { target, start } => {
            let keys = resolve_change(cx, target)?;
            if keys.is_empty() {
                return Err(PlanError("nothing matches the target".into()));
            }
            let mut hosts = vec![];
            for k in &keys {
                match host_of(k) {
                    Ok(h @ (TagHost::Opening(_) | TagHost::Room(_))) => hosts.push(h),
                    _ => return Err(PlanError(format!("target: {} is not numbered; numbers go on doors, windows and rooms", k.text()))),
                }
            }
            DraftStep::Marks { hosts, start: start.clone() }
        }
        DraftAct::Anno { level, shape } => DraftStep::Anno { level: *level, shape: shape.clone() },
    })
}

fn rows(ids: Vec<i64>) -> Made {
    ids.into_iter().map(|i| ("dim", i)).collect()
}

/// Runs the step's model call, the one the Annotate tab's tool calls; the rows it created.
pub fn run(m: &mut Model, s: &DraftStep) -> Result<Made, ddc_model::Error> {
    Ok(match s {
        DraftStep::Dims(specs) => rows(m.add_dims(specs)?),
        DraftStep::AutoDims { level } => rows(m.auto_dimension(*level)?),
        DraftStep::ChainDims { level, walls } => rows(m.auto_dimension_chain(*level, walls)?),
        DraftStep::Tags { level, hosts, leader } => {
            let mut ids = vec![];
            for h in hosts {
                ids.push(m.tag_element(*level, *h, *leader)?);
            }
            rows(ids)
        }
        DraftStep::TagAll { level, cats, leader } => rows(m.tag_all(*level, cats, *leader)?),
        // the Number tool's clicks in order: each takes the next free mark of its group
        DraftStep::Marks { hosts, start } => {
            let mut cur = start.clone();
            for h in hosts {
                m.set_mark(*h, &cur)?;
                cur = next_free(m, *h, &cur);
            }
            vec![]
        }
        DraftStep::Anno { level, shape } => vec![("anno", m.add_anno(AnnoView::Plan(*level), shape, None, None)?)],
    })
}
