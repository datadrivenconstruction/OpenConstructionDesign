// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Family" row of a component or door/window: pick another family of the same category (loaded
//! or from the library); the element keeps its host and place, one undo step. Below it one row
//! per nested part (a door's handle or leaf) swaps that part on this element only.

use crate::off_why::Why as _;
use crate::editor::family_swap::comp_of;
use crate::editor::Editor;
use crate::ui_kit;

/// Name of the family `comp` is made of.
pub(crate) fn family_of(m: &ddc_model::Model, comp: i64) -> Option<String> {
    let ctype = m.component(comp).ok()?.ctype;
    let q = "SELECT f.name FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE t.id=?1";
    m.sql().query_row(q, [ctype], |r| r.get(0)).ok()
}

/// Current family name and the families it can swap to (label, family name), read once per revision.
fn choices(ui: &egui::Ui, ed: &Editor, comp: i64) -> (String, Vec<(String, String)>) {
    let key = egui::Id::new(("fam_swap.choices", comp));
    let rk = ed.cache_key();
    if let Some(hit) = ui.data(|d| d.get_temp::<((u64, u64), (String, Vec<(String, String)>))>(key)) {
        if hit.0 == rk {
            return hit.1;
        }
    }
    let m = &ed.model;
    let own = family_of(m, comp).unwrap_or_default();
    let lib = crate::tr("fam_swap.lib", &[]);
    let list: Vec<(String, String)> = m
        .swap_family_choices(comp)
        .unwrap_or_default()
        .into_iter()
        .map(|(n, loaded)| (if loaded { n.clone() } else { format!("{n} ({lib})") }, n))
        .collect();
    let v = (own, list);
    ui.data_mut(|d| d.insert_temp(key, (rk, v.clone())));
    v
}

/// The row under the type of `table:id`; nothing for an element without a component.
pub fn row(ui: &mut egui::Ui, ed: &mut Editor, table: &str, id: i64) {
    let Some(comp) = comp_of(&ed.model, table, id) else { return };
    let (own, list) = choices(ui, ed, comp);
    let mut items: Vec<&str> = vec![own.as_str()];
    items.extend(list.iter().map(|x| x.0.as_str()));
    let mut sel = 0usize;
    let label = crate::tr("fam_swap.row", &[]);
    let tip = if list.is_empty() { crate::tr("fam_swap.none_tip", &[]) } else { crate::tr("fam_swap.tip", &[]) };
    let mut picked = None;
    ui_kit::props(ui, &format!("fam_swap.{table}.{id}"), |ui| {
        if list.is_empty() {
            ui.disable();
        }
        ui_kit::kv_dropdown(ui, &label, ("fam_swap.pick", table, id), &mut sel, &items)
            .on_hover_text(tip.clone())
            .why_hover(tip);
        if sel > 0 {
            picked = list.get(sel - 1).map(|x| x.1.clone());
        }
    });
    if let Some(f) = picked {
        if let Err(e) = ed.swap_family(table, id, &f) {
            ed.status = Some(crate::tr("edst.not_changed", &[("e", &e)]));
        }
        return;
    }
    nest_rows(ui, ed, table, id, comp);
}

/// A nested part's row: what it shows now, then (label, swap target or `None` = back to the type).
type NestRow = (String, String, Vec<(String, Option<String>)>);

/// Nested parts of `comp` with their choices, read once per revision.
fn nest_choices(ui: &egui::Ui, ed: &Editor, comp: i64) -> Vec<NestRow> {
    let key = egui::Id::new(("fam_swap.nests", comp));
    let rk = ed.cache_key();
    if let Some(hit) = ui.data(|d| d.get_temp::<((u64, u64), Vec<NestRow>)>(key)) {
        if hit.0 == rk {
            return hit.1;
        }
    }
    let m = &ed.model;
    let new = crate::tr("fam_swap.nest_new", &[]);
    let rows: Vec<NestRow> = m
        .nest_parts(comp)
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let mut list: Vec<(String, Option<String>)> = m
                .nest_swap_choices(comp, &p.name)
                .unwrap_or_default()
                .into_iter()
                .map(|(t, nested)| (if nested { t.clone() } else { format!("{t} ({new})") }, Some(t)))
                .collect();
            let own = match p.swapped {
                true => {
                    list.push((crate::tr("fam_swap.nest_reset", &[]), None));
                    crate::tr("fam_swap.nest_own", &[("target", &p.target)])
                }
                false => p.target.clone(),
            };
            (p.name, own, list)
        })
        .collect();
    ui.data_mut(|d| d.insert_temp(key, (rk, rows.clone())));
    rows
}

/// One row per nested part: swap it on this element only (the type stays), one undo step.
fn nest_rows(ui: &mut egui::Ui, ed: &mut Editor, table: &str, id: i64, comp: i64) {
    let mut picked: Option<(String, Option<String>)> = None;
    for (name, own, list) in nest_choices(ui, ed, comp) {
        let mut items: Vec<&str> = vec![own.as_str()];
        items.extend(list.iter().map(|x| x.0.as_str()));
        let mut sel = 0usize;
        let label = crate::tr("fam_swap.nest_row", &[("name", &name)]);
        let tip = if list.is_empty() { crate::tr("fam_swap.nest_none_tip", &[]) } else { crate::tr("fam_swap.nest_tip", &[]) };
        ui_kit::props(ui, &format!("fam_swap.nest.{table}.{id}.{name}"), |ui| {
            if list.is_empty() {
                ui.disable();
            }
            ui_kit::kv_dropdown(ui, &label, ("fam_swap.nest", table, id, name.as_str()), &mut sel, &items)
                .on_hover_text(tip.clone())
                .why_hover(tip);
            if sel > 0 {
                picked = list.get(sel - 1).map(|x| (name.clone(), x.1.clone()));
            }
        });
    }
    if let Some((nest, to)) = picked {
        if let Err(e) = ed.swap_nested(table, id, &nest, to.as_deref()) {
            ed.status = Some(crate::tr("edst.not_changed", &[("e", &e)]));
        }
    }
}
