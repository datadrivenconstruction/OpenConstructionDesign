// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Project browser: the extra rows of a plan view's context menu (duplicate, properties) and the
//! list of underlays (show/hide, halftone, remove). Texts live in `ux_browser.json`.

use std::sync::Arc;

use crate::drawing::Drawings;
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

/// One underlay as the browser and the Manage tab list it.
#[derive(Clone, Debug, PartialEq)]
pub struct UnderRow {
    pub id: u64,
    pub name: String,
    pub level: i64,
    pub visible: bool,
    pub halftone: bool,
}

/// All underlays, in list order.
pub fn underlays(ds: &Drawings) -> Vec<UnderRow> {
    ds.list
        .iter()
        .map(|d| UnderRow {
            id: d.id,
            name: d.name.clone(),
            level: d.level,
            visible: d.visible,
            halftone: d.halftone,
        })
        .collect()
}

/// Show or hide underlay `id`: one undo step. `false` when nothing changed.
pub fn set_visible(ds: &mut Drawings, id: u64, on: bool) -> bool {
    let Some(h) = ds.list.iter().find(|d| d.id == id).map(|d| d.halftone) else {
        return false;
    };
    ds.set_display(id, on, h)
}

/// Halftone on or off for underlay `id`: one undo step. `false` when nothing changed.
pub fn set_halftone(ds: &mut Drawings, id: u64, on: bool) -> bool {
    let Some(v) = ds.list.iter().find(|d| d.id == id).map(|d| d.visible) else {
        return false;
    };
    ds.set_display(id, v, on)
}

/// Remove underlay `id` from the project: one undo step.
pub fn remove(ds: &mut Drawings, id: u64) -> bool {
    match ds.list.iter().position(|d| d.id == id) {
        Some(k) => {
            ds.remove(k);
            true
        }
        None => false,
    }
}

type RowFn<'a> = dyn FnMut(&mut egui::Ui, &str, &str, &str, bool) -> egui::Response + 'a;

/// Browser section "Underlays": a click makes the underlay current on its level, a double click
/// opens its layers; the context menu shows/hides it, sets halftone or removes it.
/// Rows filtered by `keep`; returns how many were shown.
pub fn browser_rows(
    ui: &mut egui::Ui,
    ds: &mut Drawings,
    ed: &mut Editor,
    keep: &dyn Fn(&str) -> bool,
    th: &ddc_ui::Theme,
    row: &mut RowFn<'_>,
) -> usize {
    let list: Vec<UnderRow> = underlays(ds).into_iter().filter(|u| keep(&u.name)).collect();
    if list.is_empty() {
        return 0;
    }
    let head = t("title");
    let n = list.len();
    if !crate::shell::panels::browser_sec::section(ui, th, &head, &head, Some(n), None).open {
        return n;
    }
    let levels = ed.levels();
    let mut go: Option<(u64, i64, bool)> = None;
    let mut visible: Option<(u64, bool)> = None;
    let mut half: Option<(u64, bool)> = None;
    let mut gone: Option<u64> = None;
    for u in &list {
        let lv = levels.iter().find(|l| l.0 == u.level).map_or("", |l| l.1.as_str());
        let right = if u.visible { lv.to_string() } else { format!("{lv} ({})", t("hidden")) };
        let on = ds.list.get(ds.sel).is_some_and(|d| d.id == u.id);
        let r = row(ui, "underlay", &u.name, &right, on);
        let r = r.on_hover_text(format!("{}\n{}", u.name, t("row_tip")));
        if r.clicked() || r.double_clicked() {
            go = Some((u.id, u.level, r.double_clicked()));
        }
        r.context_menu(|ui| {
            let label = if u.visible { "hide" } else { "show" };
            let row_ = crate::ctx_menu::item_icon(ui, th, None, &t(label), "").on_hover_text(t("vis_tip"));
            if row_.clicked() {
                visible = Some((u.id, !u.visible));
                ui.close();
            }
            let mark = if u.halftone { "\u{2713} " } else { "   " };
            let hl = format!("{mark}{}", t("half"));
            if crate::ctx_menu::item_icon(ui, th, None, &hl, "").on_hover_text(t("half_tip")).clicked() {
                half = Some((u.id, !u.halftone));
                ui.close();
            }
            ddc_ui::widgets::menu_divider(ui, th);
            let del = crate::ctx_menu::item_icon(ui, th, Some("delete"), &t("remove"), crate::ctx_menu::DELETE);
            if del.on_hover_text(t("remove_tip")).clicked() {
                gone = Some(u.id);
                ui.close();
            }
        });
    }
    if let Some((id, level, open)) = go {
        if let Some(k) = ds.list.iter().position(|d| d.id == id) {
            ds.sel = k;
            if open {
                ds.layers_open = true;
            }
        }
        if ed.level != level {
            ed.set_level(level);
        }
    }
    if let Some((id, on)) = visible {
        set_visible(ds, id, on);
    }
    if let Some((id, on)) = half {
        set_halftone(ds, id, on);
    }
    if let Some(id) = gone {
        remove(ds, id);
    }
    n
}

#[cfg(test)]
#[path = "browser_ux_tests.rs"]
mod tests;
