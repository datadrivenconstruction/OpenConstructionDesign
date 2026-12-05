// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `edit_roof`, `place_foundation`, `create_views` and `build_state`: the roof, foundation, section,
//! elevation and sheet commands of the ribbon as assistant tools. Every write is one plan item
//! that calls the same model function, with the same defaults, as the ribbon command
//! (`roof_edge_tools`, `tools::structx`, `editor::sec`, `sheet_view`), so one Ctrl+Z takes it
//! back. Lengths are metres, angles degrees.

use super::fmt::{self, Out};
use super::gen_import::{prop, WALL_ROLE};
use super::modify_cmds::{add_op, bad, finite, level_arg, name_arg, pair};
use super::modify_plan::{Made, ToolAct, P2};
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_geom::roof_shape::Preset;
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::sweep::SweepKind;
use ddc_geom::v2;
use ddc_model::{
    Error, Model, OpeningHost, RaftSpec, RoofKind, SectionSpec, SheetDef, SkylightSpec, SweepHost, SweepSpec,
};
use serde_json::{json, Value as J};

/// One resolved step: every value is fixed when the item is added, so Apply replays the preview.
#[derive(Clone, Debug, PartialEq)]
pub enum BuildStep {
    RoofPreset { roof: i64, preset: Preset, slope: f64, upper: Option<f64>, brk: f64 },
    RoofJoin { roof: i64, target: i64 },
    RoofUnjoin { roof: i64 },
    Skylight(SkylightSpec),
    /// A cut of the roof by an outline; `dormer` makes it a dormer.
    RoofCut { roof: i64, ring: Vec<P2>, dormer: bool },
    Sweep(SweepSpec),
    Strip { walls: Vec<i64>, width: f64, depth: f64 },
    Raft(RaftSpec),
    Elevations { margin: f64 },
    Section(SectionSpec),
    LevelSheets { levels: Vec<i64>, tpl: SheetDef, scale: f64, center: P2, set: String },
    DuplicateSheet { sheet: i64, with_views: bool, copy: String },
}

impl BuildStep {
    /// What a step that makes nothing says: those that must make something are not empty items.
    pub fn nothing_made(&self) -> Option<&'static str> {
        match self {
            BuildStep::Strip { .. } => Some("every wall has a strip footing already"),
            BuildStep::Elevations { .. } => {
                Some("the four elevations exist already, or the model has no walls to look at")
            }
            BuildStep::LevelSheets { .. } => Some("every level has a plan on a sheet already"),
            _ => None,
        }
    }

    /// The roof the step changes, which the plan announces.
    pub fn roof(&self) -> Option<i64> {
        match self {
            BuildStep::RoofPreset { roof, .. }
            | BuildStep::RoofJoin { roof, .. }
            | BuildStep::RoofUnjoin { roof } => Some(*roof),
            _ => None,
        }
    }
}

/// Runs a step's model call; the rows it created.
pub fn run(m: &mut Model, s: &BuildStep) -> Result<Made, Error> {
    Ok(match s {
        BuildStep::RoofPreset { roof, preset, slope, upper, brk } => {
            m.apply_roof_preset(*roof, *preset, *slope, *upper, *brk)?;
            vec![]
        }
        BuildStep::RoofJoin { roof, target } => {
            m.join_roof(*roof, *target)?;
            vec![]
        }
        BuildStep::RoofUnjoin { roof } => {
            m.unjoin_roof(*roof)?;
            vec![]
        }
        BuildStep::Skylight(k) => vec![("skylight", m.add_skylight(k)?)],
        BuildStep::RoofCut { roof, ring, dormer } => {
            vec![("host_opening", m.add_host_opening(OpeningHost::Roof(*roof), &ring_sketch(ring), *dormer)?)]
        }
        BuildStep::Sweep(s) => vec![("sweep", m.add_sweep(s)?)],
        BuildStep::Strip { walls, width, depth } => m
            .strip_footings_under_walls(walls, *width, *depth, crate::tools::structx::CONCRETE)?
            .into_iter()
            .map(|id| ("strip_footing", id))
            .collect(),
        BuildStep::Raft(s) => vec![("raft", m.add_raft(s)?)],
        BuildStep::Elevations { margin } => {
            m.add_compass_elevations(*margin)?.into_iter().map(|id| ("view_def", id)).collect()
        }
        BuildStep::Section(s) => vec![("view_def", m.add_view_def(s)?)],
        BuildStep::LevelSheets { levels, tpl, scale, center, set } => m
            .add_plan_sheet_set(set, tpl, levels, *scale, *center)?
            .1
            .into_iter()
            .map(|id| ("sheet", id))
            .collect(),
        BuildStep::DuplicateSheet { sheet, with_views, copy } => {
            vec![("sheet", m.duplicate_sheet(*sheet, *with_views, copy)?)]
        }
    })
}

fn ring_sketch(ring: &[P2]) -> Sketch {
    let n = ring.len();
    Sketch {
        curves: (0..n)
            .map(|i| SketchCurve::Line {
                a: v2(ring[i].0, ring[i].1),
                b: v2(ring[(i + 1) % n].0, ring[(i + 1) % n].1),
            })
            .collect(),
    }
}

// ---------------------------------------------------------------- arguments

fn quoted(s: &str) -> String {
    fmt::text(&format!("{s:?}"))
}

/// One of `allowed`, case and edge spaces aside; the error names every allowed value.
fn word(a: &J, k: &str, allowed: &[&str]) -> Result<String, String> {
    let got = match &a[k] {
        J::Null => String::new(),
        J::String(s) => format!(", not {}", quoted(s)),
        v => format!(", not {}", quoted(&v.to_string())),
    };
    a[k].as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| allowed.contains(&s.as_str()))
        .ok_or_else(|| bad(k, &format!("needs one of {}{got}", allowed.join(", "))))
}

/// An id given as 12, "12" or "roof:12".
fn ref_id(v: &J, k: &str, word: &str) -> Result<i64, String> {
    let id = v.as_i64().or_else(|| {
        let s = v.as_str()?.trim();
        s.strip_prefix(&format!("{word}:")).unwrap_or(s).trim().parse().ok()
    });
    id.ok_or_else(|| bad(k, &format!("needs {word}:ID such as {word}:3")))
}

fn not_found(what: &str, id: impl std::fmt::Display, hint: &str) -> String {
    CmdError::wire(ErrorCode::NotFound, format!("no {what} {id}; {hint}"))
}

fn roof_arg(c: &Core, a: &J, k: &str) -> Result<(i64, RoofKind), String> {
    let id = ref_id(&a[k], k, "roof")?;
    let s = c.ed.model.roof(id).map_err(|_| not_found("roof", id, "query_elements with cat roof lists them"))?;
    Ok((id, s.kind))
}

/// A number above zero in `unit`, or `default` when left out.
fn positive(a: &J, k: &str, unit: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v).filter(|x| *x > 0.0).ok_or_else(|| bad(k, &format!("needs a number above zero in {unit}"))),
    }
}

/// A number of any sign in `unit`, or `default` when left out.
fn signed(a: &J, k: &str, unit: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v).ok_or_else(|| bad(k, &format!("needs a number in {unit}"))),
    }
}

fn degrees(a: &J, k: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v)
            .filter(|x| *x > 0.0 && *x <= 85.0)
            .ok_or_else(|| bad(k, "needs a slope in degrees above 0, up to 85")),
    }
}

fn point(a: &J, k: &str) -> Result<P2, String> {
    pair(&a[k]).ok_or_else(|| bad(k, "needs [x, y] in metres"))
}

fn ring(a: &J, k: &str) -> Result<Vec<P2>, String> {
    let r: Option<Vec<P2>> = a[k].as_array().and_then(|r| r.iter().map(pair).collect());
    match r {
        Some(r) if r.len() >= 3 => Ok(r),
        _ => Err(bad(k, "needs three or more [x, y] points in metres")),
    }
}

fn flag(a: &J, k: &str, default: bool) -> Result<bool, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => v.as_bool().ok_or_else(|| bad(k, "needs true or false")),
    }
}

fn plan(c: &mut Core, a: &J, cx: &CallCx<'_>, s: BuildStep) -> Result<Done, String> {
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Build(s)))
}

// ---------------------------------------------------------------- edit_roof

const ROOF_ACTIONS: [&str; 8] = ["preset", "join", "unjoin", "skylight", "dormer", "opening", "fascia", "gutter"];

pub fn edit_roof(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let action = word(a, "action", &ROOF_ACTIONS)?;
    let (roof, kind) = roof_arg(c, a, "roof")?;
    let step = match action.as_str() {
        "preset" => {
            let names: Vec<&str> = Preset::ALL.iter().map(|p| p.name()).collect();
            let name = word(a, "preset", &names)?;
            let preset = Preset::ALL.into_iter().find(|p| p.name() == name).unwrap_or(Preset::Gable);
            if !matches!(kind, RoofKind::Footprint { .. }) {
                return Err(bad("roof", &format!("roof:{roof} is not a footprint roof; a preset sets the slopes of a roof drawn by its outline")));
            }
            let (slope, upper, brk) = crate::roof_edge_tools::preset_defaults(preset);
            let slope = degrees(a, "slope", slope)?;
            let tall = matches!(preset, Preset::Mansard | Preset::Gambrel);
            let upper = match (tall, &a["upper_slope"]) {
                (false, _) => None,
                (true, J::Null) => upper,
                (true, _) => Some(degrees(a, "upper_slope", 25.0)?),
            };
            let brk = if tall { positive(a, "break_height", "metres", brk)? } else { 0.0 };
            if c.ed.model.roof_preset_is_current(roof, preset, slope, upper, brk).map_err(|e| e.to_string())? {
                return Err(CmdError::wire(ErrorCode::NoEffect, format!("roof:{roof} is a {name} roof with these slopes already")));
            }
            BuildStep::RoofPreset { roof, preset, slope, upper, brk }
        }
        "join" => {
            let target = ref_id(&a["target"], "target", "roof")?;
            if target == roof {
                return Err(bad("target", "needs another roof than roof"));
            }
            if c.ed.model.roof(target).is_err() {
                return Err(not_found("roof", target, "query_elements with cat roof lists them"));
            }
            BuildStep::RoofJoin { roof, target }
        }
        "unjoin" => {
            if c.ed.model.roof_ext(roof).map_err(|e| e.to_string())?.and_then(|e| e.2).is_none() {
                return Err(CmdError::wire(ErrorCode::NoEffect, format!("roof:{roof} is not joined to another roof")));
            }
            BuildStep::RoofUnjoin { roof }
        }
        "skylight" => {
            let sky = crate::roof_edge_tools::Params::default().sky;
            let size = (positive(a, "width", "metres", sky.0)?, positive(a, "length", "metres", sky.1)?, positive(a, "curb", "metres", sky.2)?);
            BuildStep::Skylight(crate::roof_edge_tools::skylight_spec(roof, point(a, "at")?, size))
        }
        "dormer" | "opening" => BuildStep::RoofCut { roof, ring: ring(a, "ring")?, dormer: action == "dormer" },
        _ => {
            let (kind, slot) = if action == "fascia" { (SweepKind::Fascia, 0) } else { (SweepKind::Gutter, 1) };
            let mut sp = crate::roof_edge_tools::Params::default().sweeps[slot].clone();
            if !a["profile"].is_null() {
                let have: Vec<String> = c
                    .ed
                    .model
                    .sweep_profiles()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .filter(|p| p.1 == kind)
                    .map(|p| p.0)
                    .collect();
                let want = a["profile"].as_str().map(str::trim).unwrap_or_default();
                if !have.iter().any(|h| h == want) {
                    return Err(bad("profile", &format!("needs one of {}, not {}", have.join(", "), quoted(want))));
                }
                sp.profile = want.to_string();
            }
            let rakes = flag(a, "rakes", sp.rakes)?;
            let host = SweepHost::Roof { roof, rakes };
            sp.dx = signed(a, "dx", "metres", sp.dx)?;
            sp.dy = signed(a, "dy", "metres", sp.dy)?;
            let z = signed(a, "z", "metres", sp.z)?;
            BuildStep::Sweep(crate::roof_edge_tools::sweep_spec(kind, &sp, host, z, -1))
        }
    };
    plan(c, a, cx, step)
}

// ---------------------------------------------------------------- place_foundation

pub fn place_foundation(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let kind = word(a, "kind", &["strip", "raft"])?;
    let level = level_arg(c, a, "level")?;
    let step = if kind == "strip" {
        let all: Vec<i64> = {
            let mut st = c.ed.model.sql().prepare("SELECT id FROM wall WHERE level=?1 ORDER BY id").map_err(|e| e.to_string())?;
            let rows = st.query_map([level], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
            rows.flatten().collect()
        };
        let walls: Vec<i64> = match &a["walls"] {
            J::Null => all.clone(),
            J::String(s) if s.trim().eq_ignore_ascii_case("all") => all.clone(),
            J::String(s) if s.trim().eq_ignore_ascii_case("exterior") => all
                .iter()
                .copied()
                .filter(|w| prop(&c.ed.model, "wall", *w, WALL_ROLE).is_some_and(|r| r == "exterior"))
                .collect(),
            J::Array(list) => {
                let mut out = vec![];
                for v in list {
                    let id = ref_id(v, "walls", "wall")?;
                    if !all.contains(&id) {
                        return Err(not_found("wall", id, "it is not on that level; query_elements with cat wall lists them"));
                    }
                    out.push(id);
                }
                out
            }
            _ => return Err(bad("walls", "needs all, exterior or a list of wall:ID")),
        };
        if walls.is_empty() {
            let why = if matches!(&a["walls"], J::String(s) if s.trim().eq_ignore_ascii_case("exterior")) {
                "no wall of that level has the WallRole property exterior; give wall refs or walls \"all\""
            } else {
                "that level has no walls"
            };
            return Err(CmdError::wire(ErrorCode::NoEffect, why));
        }
        let todo = crate::tools::structx::walls_without_strip(&c.ed, &walls);
        let (w0, d0) = crate::tools::structx::default_strip();
        BuildStep::Strip {
            walls: todo,
            width: positive(a, "width", "metres", w0)?,
            depth: positive(a, "depth", "metres", d0)?,
        }
    } else {
        let pts: Vec<ddc_geom::V2> = ring(a, "ring")?.into_iter().map(|p| v2(p.0, p.1)).collect();
        let edge = (not_negative(a, "edge_width", 0.0)?, not_negative(a, "edge_depth", 0.0)?);
        BuildStep::Raft(crate::tools::structx::raft_spec(
            level,
            &pts,
            positive(a, "thickness", "metres", 0.3)?,
            edge,
            signed(a, "top_offset", "metres", 0.0)?,
        ))
    };
    plan(c, a, cx, step)
}

/// A size of zero or more metres (0: none), or `default` when left out.
fn not_negative(a: &J, k: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v).filter(|x| *x >= 0.0).ok_or_else(|| bad(k, "needs a number of metres, 0 for none")),
    }
}

// ---------------------------------------------------------------- create_views

const VIEW_KINDS: [&str; 4] = ["elevations", "section", "level_sheets", "sheet_duplicate"];

pub fn create_views(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use crate::editor::sec::{spec_from, COMPASS_MARGIN, DEFAULT_DEPTH, MIN_DEPTH};
    let step = match word(a, "kind", &VIEW_KINDS)?.as_str() {
        "elevations" => BuildStep::Elevations { margin: signed(a, "margin", "metres", COMPASS_MARGIN)?.max(0.0) },
        "section" => {
            let (pa, pb) = (point(a, "a")?, point(a, "b")?);
            let name = name_arg(a, "name")?.unwrap_or_else(|| c.ed.next_section_name());
            let mut s = spec_from(&name, v2(pa.0, pa.1), v2(pb.0, pb.1), None)
                .ok_or_else(|| bad("b", "needs a point at least 1 mm from a"))?;
            if !a["side"].is_null() && word(a, "side", &["left", "right"])? == "right" {
                s = s.flipped();
            }
            s.depth = match &a["depth"] {
                J::Null => DEFAULT_DEPTH,
                v => finite(v)
                    .filter(|d| *d >= MIN_DEPTH)
                    .ok_or_else(|| bad("depth", &format!("needs a view depth of at least {MIN_DEPTH} metres")))?,
            };
            BuildStep::Section(s)
        }
        "level_sheets" => {
            let only = match &a["levels"] {
                J::Null => None,
                J::Array(list) if !list.is_empty() => {
                    let mut ids = vec![];
                    for v in list {
                        ids.push(level_arg(c, &json!({ "level": v }), "level")?);
                    }
                    Some(ids)
                }
                _ => return Err(bad("levels", "needs a list of level:ID or level names")),
            };
            let levels = crate::sheet_view::levels_without_sheet(&c.ed, only.as_deref());
            if levels.is_empty() {
                return Err(CmdError::wire(ErrorCode::NoEffect, "every level has a plan on a sheet already"));
            }
            let ru = crate::ui_lang_now();
            let s = crate::sheet_view::level_sheets(&c.ed, ru, crate::sheet_view::active(), levels);
            BuildStep::LevelSheets { levels: s.levels, tpl: s.tpl, scale: s.scale, center: s.center, set: s.set_name }
        }
        _ => {
            let sheets: Vec<(i64, String, String)> = c
                .ed
                .model
                .sheets()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(id, d)| (id, d.number, d.name))
                .collect();
            let req = super::render_req::parse_sheet(a, &sheets).map_err(|e| CmdError::wire(ErrorCode::NotFound, e))?;
            let ru = crate::ui_lang_now();
            BuildStep::DuplicateSheet {
                sheet: req.sheet,
                with_views: flag(a, "with_views", true)?,
                copy: crate::sheet_view::sheet_copy_word(ru),
            }
        }
    };
    plan(c, a, cx, step)
}

// ---------------------------------------------------------------- build_state

fn r1(x: f64) -> J {
    fmt::num((x * 10.0).round() / 10.0)
}

/// Read-back of what the tools above make: roof slopes in degrees, the views, the sheets.
pub fn build_state(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let what = word(a, "what", &["roofs", "views", "sheets"])?;
    let m = &c.ed.model;
    let mut o = Out::new(c.max_chars);
    match what.as_str() {
        "roofs" => {
            let ids: Vec<i64> = {
                let mut st = m.sql().prepare("SELECT id FROM roof ORDER BY id").map_err(|e| e.to_string())?;
                let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
                rows.flatten().collect()
            };
            let sweeps: Vec<(i64, SweepSpec)> =
                m.sweeps(None).map_err(|e| e.to_string())?.into_iter().filter_map(|i| Some((i, m.sweep(i).ok()?))).collect();
            let list: Vec<J> = ids
                .iter()
                .filter_map(|id| {
                    let s = m.roof(*id).ok()?;
                    let joined = m.roof_ext(*id).ok().flatten().and_then(|e| e.2);
                    let on_roof = |sp: &SweepSpec, k: SweepKind| {
                        sp.kind == k && matches!(&sp.host, SweepHost::Roof { roof, .. } if roof == id)
                    };
                    let (shape, slopes, mansard) = match &s.kind {
                        RoofKind::Footprint { slopes, mansard, .. } => (
                            "footprint",
                            json!(slopes.iter().map(|x| x.map(r1)).collect::<Vec<_>>()),
                            json!(mansard.map(|(h, up)| json!({"break_height_m": r1(h), "upper_slope_deg": up.map(r1)}))),
                        ),
                        RoofKind::Extrusion { .. } => ("extrusion", J::Null, J::Null),
                        RoofKind::Arrow { tail, head, rise, .. } => {
                            let run = ((head.0 - tail.0).powi(2) + (head.1 - tail.1).powi(2)).sqrt().max(1e-9);
                            ("arrow", json!([r1((rise / run).atan().to_degrees())]), J::Null)
                        }
                    };
                    Some(json!({
                        "ref": format!("roof:{id}"),
                        "shape": shape,
                        "edge_slopes_deg": slopes,
                        "gable_edges": "null slope: a gable end",
                        "mansard": mansard,
                        "overhang_m": r1(s.overhang),
                        "joined_to": joined.map(|t| format!("roof:{t}")),
                        "skylights": m.skylights(*id).map(|v| v.len()).unwrap_or(0),
                        "fascias": sweeps.iter().filter(|(_, sp)| on_roof(sp, SweepKind::Fascia)).count(),
                        "gutters": sweeps.iter().filter(|(_, sp)| on_roof(sp, SweepKind::Gutter)).count(),
                    }))
                })
                .collect();
            o.put("roofs", &J::Array(list));
        }
        "views" => {
            let list: Vec<J> = m
                .view_defs()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(id, s)| {
                    json!({
                        "ref": format!("view:{id}"),
                        "kind": if s.kind == ddc_model::ViewKind::Section { "section" } else { "elevation" },
                        "name": s.name,
                        "a": [fmt::num(s.a.0), fmt::num(s.a.1)],
                        "b": [fmt::num(s.b.0), fmt::num(s.b.1)],
                        "depth_m": fmt::num(s.depth),
                    })
                })
                .collect();
            o.put("views", &J::Array(list));
        }
        _ => {
            let levels = c.ed.levels();
            let list: Vec<J> = m
                .sheets()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(id, d)| {
                    let vps = m.viewports(id).unwrap_or_default();
                    let plans: Vec<String> = vps
                        .iter()
                        .filter_map(|(_, v)| match v.view {
                            ddc_model::ViewRef::Plan { level, .. } => {
                                levels.iter().find(|l| l.0 == level).map(|l| format!("level:{level} {}", l.1))
                            }
                            ddc_model::ViewRef::View(_) => None,
                        })
                        .collect();
                    json!({
                        "id": id,
                        "number": d.number,
                        "name": d.name,
                        "paper": d.paper,
                        "views": vps.len(),
                        "plans": plans,
                    })
                })
                .collect();
            o.put("sheets", &J::Array(list));
        }
    }
    Ok(Done { reply: o.finish(), images: vec![] })
}
