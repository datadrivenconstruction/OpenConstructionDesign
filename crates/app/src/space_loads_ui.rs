// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The services block of a room's properties: its own people, lighting, equipment, set points
//! and supply air (the fields `elem_set` writes), and the loads `compute_loads` reports; a
//! zone shows the totals of its rooms.

use crate::editor::Editor;
use crate::space_loads::{self as sl, Param, RoomLoad, Totals};
use crate::{tr, ui_kit};
use ddc_model::Model;

/// Label key of each room value, in the order of `sl::PARAMS`.
const LABELS: [&str; 6] = [
    "space_loads.people",
    "space_loads.lighting",
    "space_loads.equipment",
    "space_loads.heating_set",
    "space_loads.cooling_set",
    "space_loads.airflow",
];

fn watts(v: f64) -> String {
    format!("{} W", ddc_model::PVal::Num(v.round()).text())
}

fn air(v: f64) -> String {
    format!("{} m³/h", ddc_model::PVal::Num(v.round()).text())
}

/// The loads of room `id` while the model is unchanged; computed again after an edit.
fn room_load(ui: &egui::Ui, m: &Model, id: i64) -> Option<RoomLoad> {
    let key = egui::Id::new(("space_loads.room", id));
    let head = m.change_head();
    if let Some((h, l)) = ui.data(|d| d.get_temp::<(u64, Option<RoomLoad>)>(key)) {
        if h == head {
            return l;
        }
    }
    let l = sl::compute(m, Some(&[id])).ok().and_then(|r| r.of(id).cloned());
    ui.data_mut(|d| d.insert_temp(key, (head, l.clone())));
    l
}

fn zone_totals(ui: &egui::Ui, m: &Model, id: i64) -> Option<Totals> {
    let key = egui::Id::new(("space_loads.zone", id));
    let head = m.change_head();
    if let Some((h, t)) = ui.data(|d| d.get_temp::<(u64, Option<Totals>)>(key)) {
        if h == head {
            return t;
        }
    }
    let t = sl::zone_totals(m, id).ok().filter(|t| t.rooms > 0);
    ui.data_mut(|d| d.insert_temp(key, (head, t)));
    t
}

/// One value of the room: a number in its unit, or empty for the norm value (`auto`).
fn param_row(ui: &mut egui::Ui, ed: &Editor, id: i64, p: &'static Param, label: &str) -> Option<(&'static str, String)> {
    let key = egui::Id::new(("space_loads.edit", p.name, id));
    let now = sl::get_text(&ed.model, id, p).ok()?;
    let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| now.clone());
    let mut done = false;
    let title = match p.unit {
        "" => tr(label, &[]),
        u => format!("{}, {u}", tr(label, &[])),
    };
    ui_kit::kv_widget(ui, &title, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(sl::AUTO).id(key.with("edit")));
        done = r.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape));
        r.on_hover_text(tr("space_loads.tip", &[]));
    });
    if done {
        ui.data_mut(|d| d.remove::<String>(key));
        return (text.trim() != now).then(|| (p.name, text));
    }
    ui.data_mut(|d| d.insert_temp(key, text));
    None
}

/// The services block of room `id`.
pub fn room_block(ui: &mut egui::Ui, ed: &mut Editor, id: i64) {
    let kw = ui_kit::shared_key_w(ui);
    ui_kit::group_title(ui, &tr("space_loads.title", &[]));
    let mut pending = None;
    let shown: &Editor = ed;
    ui_kit::props_at(ui, &format!("space_loads.{id}"), kw, |ui| {
        for (p, label) in sl::PARAMS.iter().zip(LABELS) {
            if let Some(e) = param_row(ui, shown, id, p, label) {
                pending = Some(e);
            }
        }
    });
    if let Some(l) = room_load(ui, &ed.model, id) {
        ui_kit::figures(
            ui,
            &[
                (tr("space_loads.heating", &[]), watts(l.heating())),
                (tr("space_loads.cooling", &[]), watts(l.sensible() + l.latent)),
                (tr("space_loads.supply", &[]), air(l.supply)),
            ],
        );
    }
    if let Some((name, text)) = pending {
        if let Some(f) = crate::elem::fields::of("room").find(|f| f.name == name) {
            crate::geom_props::commit_text(ed, f, id, text);
        }
    }
}

/// The totals rows of zone `id` (nothing for a zone without conditioned rooms).
pub fn zone_rows(ui: &mut egui::Ui, m: &Model, id: i64) {
    let Some(t) = zone_totals(ui, m, id) else { return };
    ui_kit::kv_num(ui, &tr("space_loads.heating", &[]), watts(t.heating));
    ui_kit::kv_num(ui, &tr("space_loads.cooling", &[]), watts(t.sensible + t.latent));
    ui_kit::kv_num(ui, &tr("space_loads.supply", &[]), air(t.supply));
    ui_kit::kv_num(ui, &tr("space_loads.people_total", &[]), ddc_model::PVal::Num(t.people.round()).text());
}
