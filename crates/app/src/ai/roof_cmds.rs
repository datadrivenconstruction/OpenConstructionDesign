// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Handler of `edit_roof`: a roof preset, join or unjoin through the `Model` calls of the roof
//! commands (`roof_edge_tools`), with the preset buttons' slopes as defaults. One plan item;
//! Apply is one undo step. Slopes are degrees, heights metres.

use super::modify_cmds::{add_op, bad, finite};
use super::modify_plan::ToolAct;
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_geom::roof_shape::{self, Preset};
use ddc_geom::v2;
use ddc_model::{Error, Model, RoofKind};
use serde_json::Value as J;

/// Steepest slope a call may ask, degrees.
const MAX_SLOPE: f64 = 85.0;

/// One roof command with every value fixed, as the model call takes it.
#[derive(Clone, Debug, PartialEq)]
pub enum RoofStep {
    Preset { roof: i64, preset: Preset, slope: f64, upper: Option<f64>, brk: f64 },
    Join { roof: i64, target: i64 },
    Unjoin { roof: i64 },
}

impl RoofStep {
    /// The roof the step changes.
    pub fn roof(&self) -> i64 {
        match self {
            RoofStep::Preset { roof, .. } | RoofStep::Join { roof, .. } | RoofStep::Unjoin { roof } => *roof,
        }
    }

    /// The roof command's model call: a preset button, the join click, the unjoin button.
    pub fn run(&self, m: &mut Model) -> Result<(), Error> {
        match self {
            RoofStep::Preset { roof, preset, slope, upper, brk } => {
                m.apply_roof_preset(*roof, *preset, *slope, *upper, *brk)
            }
            RoofStep::Join { roof, target } => m.join_roof(*roof, *target),
            RoofStep::Unjoin { roof } => m.unjoin_roof(*roof),
        }
    }
}

fn no_effect(why: String) -> String {
    CmdError::wire(ErrorCode::NoEffect, why)
}

/// `roof:ID` (or the bare id) of a roof in the model, with its kind.
fn roof_arg(c: &Core, a: &J, k: &str) -> Result<(i64, RoofKind), String> {
    let id = a[k].as_i64().or_else(|| {
        let s = a[k].as_str()?.trim();
        s.strip_prefix("roof:").unwrap_or(s).trim().parse().ok()
    });
    let id = id.ok_or_else(|| bad(k, "needs roof:ID such as roof:3"))?;
    let spec = c.ed.model.roof(id).map_err(|_| {
        CmdError::wire(ErrorCode::NotFound, format!("no roof {id}; query_elements with cat roof lists them"))
    })?;
    Ok((id, spec.kind))
}

/// A slope in degrees above 0 up to `MAX_SLOPE`, or `default` when left out.
fn degrees(a: &J, k: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v)
            .filter(|x| *x > 0.0 && *x <= MAX_SLOPE)
            .ok_or_else(|| bad(k, &format!("needs a slope in degrees above 0, up to {MAX_SLOPE}"))),
    }
}

/// Fields that only some actions take are refused elsewhere, so none is silently dropped.
fn only_for(a: &J, fields: &[&str], what: &str) -> Result<(), String> {
    match fields.iter().find(|f| !a[**f].is_null()) {
        Some(f) => Err(bad(f, &format!("only {what} takes it"))),
        None => Ok(()),
    }
}

fn preset_step(a: &J, roof: i64, kind: &RoofKind) -> Result<RoofStep, String> {
    let preset = a["preset"]
        .as_str()
        .and_then(|s| Preset::parse(&s.trim().to_lowercase()))
        .ok_or_else(|| bad("preset", &format!("needs one of {}", ddc_ai::catalog::ROOF_PRESETS.join(", "))))?;
    let RoofKind::Footprint { ring, slopes, mansard } = kind else {
        let why = format!("roof:{roof} is not drawn by its outline; a preset sets the edge slopes of an outline roof");
        return Err(bad("roof", &why));
    };
    let (slope, upper, brk) = crate::roof_edge_tools::preset_defaults(preset);
    let slope = degrees(a, "slope", slope)?;
    let (upper, brk) = if matches!(preset, Preset::Mansard | Preset::Gambrel) {
        let upper = match &a["upper_slope"] {
            J::Null => upper,
            _ => Some(degrees(a, "upper_slope", 0.0)?),
        };
        let brk = match &a["break_height"] {
            J::Null => brk,
            v => finite(v).filter(|x| *x > 0.0).ok_or_else(|| bad("break_height", "needs a height above zero in metres"))?,
        };
        (upper, brk)
    } else {
        only_for(a, &["upper_slope", "break_height"], "a mansard or gambrel preset")?;
        (upper, brk)
    };
    let pts: Vec<_> = ring.iter().map(|p| v2(p.0, p.1)).collect();
    if roof_shape::preset(&pts, preset, slope, upper, brk) == (slopes.clone(), *mansard) {
        return Err(no_effect(format!("roof:{roof} has these {} slopes already", preset.name())));
    }
    Ok(RoofStep::Preset { roof, preset, slope, upper, brk })
}

/// The step `a` asks, checked against the model as it is; the item resolves again on the copy.
fn step_of(c: &Core, a: &J) -> Result<RoofStep, String> {
    let action = a["action"].as_str().map(|s| s.trim().to_lowercase()).unwrap_or_default();
    if !["preset", "join", "unjoin"].contains(&action.as_str()) {
        return Err(bad("action", "needs preset, join or unjoin"));
    }
    let (roof, kind) = roof_arg(c, a, "roof")?;
    if action == "preset" {
        only_for(a, &["target"], "join")?;
        return preset_step(a, roof, &kind);
    }
    only_for(a, &["preset", "slope", "upper_slope", "break_height"], "preset")?;
    if !matches!(kind, RoofKind::Extrusion { .. }) {
        let why = format!("roof:{roof} is not an extruded roof; only an extruded roof's far end joins another roof");
        return Err(bad("roof", &why));
    }
    let joined = c.ed.model.roof_ext(roof).map_err(|e| e.to_string())?.and_then(|e| e.2);
    if action == "unjoin" {
        only_for(a, &["target"], "join")?;
        return match joined {
            Some(_) => Ok(RoofStep::Unjoin { roof }),
            None => Err(no_effect(format!("roof:{roof} is not joined to another roof"))),
        };
    }
    if a["target"].is_null() {
        return Err(bad("target", "needs roof:ID of the roof the far end follows"));
    }
    let (target, _) = roof_arg(c, a, "target")?;
    if target == roof {
        return Err(bad("target", "needs another roof than roof"));
    }
    if joined == Some(target) {
        return Err(no_effect(format!("roof:{roof} is joined to roof:{target} already")));
    }
    Ok(RoofStep::Join { roof, target })
}

/// One roof command on an existing roof.
pub fn edit_roof(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let _ = (c, a, cx, step_of, add_op, PlanOp::Tool, ToolAct::RoofEdit);
    Err(bad("roof", "stub"))
}
