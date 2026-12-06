// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Project browser: the extra rows of a plan view's context menu (duplicate, properties).
//! Texts live in `ux_browser.json`.

use std::sync::Arc;

use crate::editor::{Editor, OpFn};

fn t(key: &str) -> String {
    crate::tr(&format!("ux_browser.{key}"), &[])
}

/// What a plan view's context menu asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlanAct {
    Duplicate,
    Properties,
}

/// Rows added to the context menu of a plan view: (action, icon, label key, hover key).
pub fn plan_menu_entries() -> Vec<(PlanAct, Option<&'static str>, &'static str, &'static str)> {
    vec![
        (PlanAct::Duplicate, Some("copy"), "dup", "dup_tip"),
        (PlanAct::Properties, None, "props", "props_tip"),
    ]
}

/// The two rows, drawn in the menu `ui`; the clicked one is returned.
pub fn plan_menu_rows(ui: &mut egui::Ui, th: &ddc_ui::Theme) -> Option<PlanAct> {
    let mut out = None;
    for (act, icon, label, tip) in plan_menu_entries() {
        let r = crate::ctx_menu::item_icon(ui, th, icon, &t(label), "").on_hover_text(t(tip));
        if r.clicked() {
            out = Some(act);
            ui.close();
        }
    }
    out
}

/// Duplicate of the plan view of `level`: a drafting view with its annotations under a unique
/// name, one undo step; the copy opens. `None` when refused.
pub fn duplicate_plan(ed: &mut Editor, level: i64) -> Option<i64> {
    let base = ed.levels().into_iter().find(|l| l.0 == level)?.1;
    let name = ed.model.drafting_free_name(&base).ok()?;
    let n = name.clone();
    let f = move |m: &mut ddc_model::Model| m.duplicate_plan_view(level, &n).map(|_| ());
    if ed.run_op(OpFn(Arc::new(f))).is_err() {
        return None;
    }
    let id = ed.model.draftings().ok()?.into_iter().find(|d| d.name == name)?.id;
    crate::drafting_view::open(id);
    ed.status = Some(crate::tr("ux_browser.dup_done", &[("name", &name)]));
    Some(id)
}

#[cfg(test)]
#[path = "browser_ux_tests.rs"]
mod tests;
