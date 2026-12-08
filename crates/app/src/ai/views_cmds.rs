// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Handler of `create_views`: the compass elevations and a sheet copy through the `Model` calls
//! of the view commands (`Editor::add_compass`, `sheet_view::duplicate`). One plan item; Apply
//! is one undo step.

use super::modify_cmds::{add_op, bad};
use super::modify_plan::{Made, ToolAct};
use super::plan::PlanOp;
use super::session::{Core, Done};
use crate::editor::sec::COMPASS_MARGIN;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::{Error, Model, ViewKind};
use serde_json::Value as J;

/// One view command with every value fixed, as the model call takes it.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewsStep {
    Elevations,
    DuplicateSheet { sheet: i64, views: bool, copy: String },
}

impl ViewsStep {
    /// The view command's model call; the new view_defs or the new sheet.
    pub fn run(&self, m: &mut Model) -> Result<Made, Error> {
        match self {
            ViewsStep::Elevations => {
                Ok(m.add_compass_elevations(COMPASS_MARGIN)?.into_iter().map(|id| ("view_def", id)).collect())
            }
            ViewsStep::DuplicateSheet { sheet, views, copy } => Ok(vec![("sheet", m.duplicate_sheet(*sheet, *views, copy)?)]),
        }
    }
}

fn no_effect(why: &str) -> String {
    CmdError::wire(ErrorCode::NoEffect, why.to_string())
}

/// Compass elevations that `add_compass_elevations` would add now.
fn missing_elevations(m: &Model) -> Result<usize, String> {
    let have: Vec<String> = m
        .view_defs()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|(_, s)| s.kind == ViewKind::Elevation)
        .map(|(_, s)| s.name)
        .collect();
    let specs = m.compass_elevation_specs(COMPASS_MARGIN).map_err(|e| e.to_string())?;
    Ok(specs.iter().filter(|s| !have.contains(&s.name)).count())
}

fn step_of(c: &Core, a: &J) -> Result<ViewsStep, String> {
    let m = &c.ed.model;
    match a["action"].as_str().map(|s| s.trim().to_lowercase()).as_deref() {
        Some("elevations") => {
            if let Some(k) = ["sheet", "views"].iter().find(|k| !a[**k].is_null()) {
                return Err(bad(k, "only duplicate_sheet takes it"));
            }
            if missing_elevations(m)? == 0 {
                return Err(no_effect("every compass elevation exists already, or there are no walls to look at"));
            }
            Ok(ViewsStep::Elevations)
        }
        Some("duplicate_sheet") => {
            let sheets: Vec<(i64, String, String)> = m
                .sheets()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(id, d)| (id, d.number, d.name))
                .collect();
            let only_sheet = serde_json::json!({ "sheet": a["sheet"] });
            let sheet = super::render_req::parse_sheet(&only_sheet, &sheets).map_err(|e| bad("sheet", &e))?.sheet;
            let views = match &a["views"] {
                J::Null => true,
                v => v.as_bool().ok_or_else(|| bad("views", "needs true or false"))?,
            };
            Ok(ViewsStep::DuplicateSheet { sheet, views, copy: crate::sheet_view::dup_copy_word(crate::ui_is_ru()) })
        }
        _ => Err(bad("action", "needs elevations or duplicate_sheet")),
    }
}

/// One view command.
pub fn create_views(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let _ = (c, a, cx, step_of, add_op, PlanOp::Tool, ToolAct::Views);
    Err(bad("action", "stub"))
}
