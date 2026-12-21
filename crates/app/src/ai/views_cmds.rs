// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Handler of `create_views`: the compass elevations, a sheet copy, the plan sheets per level, a
//! drafting view and the sheet list through the `Model` calls of the view commands
//! (`Editor::add_compass`, `sheet_view::duplicate`, `sheet_view::level_sheets`,
//! `drafting_view::create`, Place sheet list). One plan item; Apply is one undo step.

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
    LevelSheets(crate::sheet_view::LevelSheets),
    Drafting { name: String },
    SheetList(ddc_model::SchedulePlace),
    /// Elements and what `plan_assembly` was asked; words and units as the project has them.
    Assembly { keys: Vec<(String, i64)>, paper: Option<String>, scale: Option<f64>, lang: ddc_ui::Lang, units: ddc_io::sheets::LengthUnits },
}

impl ViewsStep {
    /// The view command's model call; the new view_defs or the new sheet.
    pub fn run(&self, m: &mut Model) -> Result<Made, Error> {
        match self {
            ViewsStep::Elevations => {
                Ok(m.add_compass_elevations(COMPASS_MARGIN)?.into_iter().map(|id| ("view_def", id)).collect())
            }
            ViewsStep::DuplicateSheet { sheet, views, copy } => Ok(vec![("sheet", m.duplicate_sheet(*sheet, *views, copy)?)]),
            ViewsStep::LevelSheets(p) => Ok(p.add_in(m)?.into_iter().map(|id| ("sheet", id)).collect()),
            ViewsStep::Assembly { keys, paper, scale, lang, units } => {
                let (id, _) = crate::sheet_view::assembly_in(m, keys, paper.clone(), *scale, *lang, *units).map_err(Error::Invalid)?;
                Ok(vec![("sheet", id)])
            }
            ViewsStep::SheetList(p) => Ok(vec![("schedule_place", m.add_schedule_place(p)?)]),
            ViewsStep::Drafting { name } => {
                Ok(vec![("drafting", m.add_drafting(name, crate::drafting_view::DEFAULT_SCALE)?)])
            }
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

/// `sheet` by id, number or name; the only sheet when it is left out.
fn sheet_of(c: &Core, a: &J) -> Result<i64, String> {
    let sheets: Vec<(i64, String, String)> = c
        .ed
        .model
        .sheets()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(id, d)| (id, d.number, d.name))
        .collect();
    let only_sheet = serde_json::json!({ "sheet": a["sheet"] });
    Ok(super::render_req::parse_sheet(&only_sheet, &sheets).map_err(|e| bad("sheet", &e))?.sheet)
}

/// `wall:3` or `family:Name` for each of the elements the sheet is about.
fn elements_of(m: &Model, v: &J) -> Result<Vec<(String, i64)>, String> {
    let list = v.as_array().filter(|l| !l.is_empty()).ok_or_else(|| bad("elements", "needs a list such as [\"wall:3\"] or [\"family:Name\"]"))?;
    let mut out = vec![];
    for e in list {
        let s = e.as_str().ok_or_else(|| bad("elements", "each needs text such as wall:3"))?;
        if let Some(name) = s.strip_prefix("family:") {
            out.extend(m.family_instances(name).map_err(|e| e.to_string())?);
            continue;
        }
        let r = super::plan::ElRef::parse(s).map_err(|e| bad("elements", &e.0))?;
        let super::plan::IdOrNew::Id(id) = r.id else {
            return Err(bad("elements", "needs elements that are in the model, such as wall:3"));
        };
        out.push((super::sets::table_of(&r.cat).to_string(), id));
    }
    Ok(out)
}

fn step_of(c: &Core, a: &J) -> Result<ViewsStep, String> {
    let m = &c.ed.model;
    let action = a["action"].as_str().map(|s| s.trim().to_lowercase());
    if !a["name"].is_null() && action.as_deref() != Some("drafting") {
        return Err(bad("name", "only drafting takes it"));
    }
    match action.as_deref() {
        Some("elevations") => {
            if let Some(k) = ["sheet", "views"].iter().find(|k| !a[**k].is_null()) {
                return Err(bad(k, "elevations takes neither sheet nor views"));
            }
            if missing_elevations(m)? == 0 {
                return Err(no_effect("every compass elevation exists already, or there are no walls to look at"));
            }
            Ok(ViewsStep::Elevations)
        }
        Some("drafting") => {
            if let Some(k) = ["sheet", "views"].iter().find(|k| !a[**k].is_null()) {
                return Err(bad(k, "drafting takes neither sheet nor views"));
            }
            let base = match &a["name"] {
                J::Null => crate::tr("drafting_view.default_name", &[]),
                v => v.as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| bad("name", "needs text"))?.to_string(),
            };
            let name = m.drafting_free_name(&base).map_err(|e| e.to_string())?;
            Ok(ViewsStep::Drafting { name })
        }
        Some("assembly") => {
            if let Some(k) = ["sheet", "views"].iter().find(|k| !a[**k].is_null()) {
                return Err(bad(k, "assembly takes elements only"));
            }
            let keys = elements_of(m, &a["elements"])?;
            let (lang, units) = crate::sheet_view::assembly_words(&c.ed);
            crate::sheet_view::assembly_plan(&c.ed, &keys, None, None).map_err(|e| bad("elements", &e))?;
            Ok(ViewsStep::Assembly { keys, paper: None, scale: None, lang, units })
        }
        Some("sheet_list") => {
            if !a["views"].is_null() {
                return Err(bad("views", "only duplicate_sheet takes it"));
            }
            let sheet = sheet_of(c, a)?;
            let pos = crate::sheet_view::sheet_list_spot(&c.ed, sheet);
            let schedule = ddc_io::sheets::SHEET_LIST.to_string();
            Ok(ViewsStep::SheetList(ddc_model::SchedulePlace { sheet, schedule, pos }))
        }
        Some("level_sheets") => {
            if !a["views"].is_null() {
                return Err(bad("views", "only duplicate_sheet takes it"));
            }
            let model = match a["sheet"] {
                J::Null => None,
                _ => Some(sheet_of(c, a)?),
            };
            crate::sheet_view::level_sheets(&c.ed, crate::ui_is_ru(), model)
                .map(ViewsStep::LevelSheets)
                .ok_or_else(|| no_effect("every level's plan is on a sheet already"))
        }
        Some("duplicate_sheet") => {
            let sheet = sheet_of(c, a)?;
            let views = match &a["views"] {
                J::Null => true,
                v => v.as_bool().ok_or_else(|| bad("views", "needs true or false"))?,
            };
            Ok(ViewsStep::DuplicateSheet { sheet, views, copy: crate::sheet_view::dup_copy_word(crate::ui_is_ru()) })
        }
        _ => Err(bad("action", "needs elevations, duplicate_sheet, level_sheets, drafting, sheet_list or assembly")),
    }
}

/// One view command.
pub fn create_views(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let step = step_of(c, a)?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Views(step)))
}
