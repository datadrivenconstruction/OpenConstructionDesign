// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Family" row of a component or door/window: pick another family of the same category (loaded
//! or from the library); the element keeps its host and place, one undo step.

use crate::editor::family_swap::comp_of;
use crate::editor::Editor;
use crate::ui_kit;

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
    let own = m
        .component(comp)
        .ok()
        .and_then(|s| m.sql().query_row(
            "SELECT f.name FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE t.id=?1",
            [s.ctype],
            |r| r.get::<_, String>(0),
        ).ok())
        .unwrap_or_default();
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
            .on_disabled_hover_text(tip);
        if sel > 0 {
            picked = list.get(sel - 1).map(|x| x.1.clone());
        }
    });
    if let Some(f) = picked {
        if let Err(e) = ed.swap_family(table, id, &f) {
            ed.status = Some(crate::tr("edst.not_changed", &[("e", &e)]));
        }
    }
}
