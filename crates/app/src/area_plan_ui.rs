// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The legend of a DIN 277 area plan: the categories in their fill colours with the storey's
//! areas, NRF, KGF and BGF under them. A click on a category gives it to the selected rooms.
use crate::editor::Editor;
use crate::ui_kit::Tokens;
use ddc_model::Din277;
use egui::{Color32, Sense};

const SWATCH: f32 = 12.0;
const CARD_W: f32 = 250.0;
const EDGE: f32 = 10.0;

/// Draws the legend at the top right of `rect` while the level is an area plan.
pub fn legend(ui: &egui::Ui, ed: &mut Editor, rect: egui::Rect, t: &Tokens) {
    let Some(a) = ed.area_plan.clone() else {
        return;
    };
    let units = ed.tool.units;
    let area = |v: f64| crate::units::fmt_area_in(v, units);
    let picked = ed.selected_rooms().len();
    let mut give: Option<Option<Din277>> = None;
    egui::Area::new(ui.id().with("din277.legend"))
        .order(ddc_ui::z::Z::Canvas.order())
        .pivot(egui::Align2::RIGHT_TOP)
        .fixed_pos(rect.right_top() + egui::vec2(-EDGE, EDGE))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(CARD_W);
                ui.strong(crate::tr("din277.title", &[]));
                let hint = if picked == 0 {
                    crate::tr("din277.pick_rooms", &[])
                } else {
                    crate::tr("din277.give_hint", &[("n", &picked.to_string())])
                };
                ui.label(egui::RichText::new(hint).color(t.text_dim).small());
                ui.add_space(4.0);
                for c in Din277::ALL {
                    let v = a.totals.by_cat[c.index()];
                    let row = ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(SWATCH, SWATCH), Sense::hover());
                        let [cr, cg, cb] = c.rgb();
                        ui.painter().rect_filled(r, 2.0, Color32::from_rgb(cr, cg, cb));
                        ui.label(crate::tr(&c.label_key(), &[]));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(area(v));
                        });
                    });
                    let resp = ui.interact(row.response.rect, ui.id().with(c.key()), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, picked > 0, crate::tr(&c.label_key(), &[]))
                    });
                    if resp.hovered() && picked > 0 {
                        ui.painter().rect_stroke(row.response.rect, 2.0, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
                    }
                    if resp.clicked() {
                        give = Some(Some(c));
                    }
                }
                if picked > 0 && ui.small_button(crate::tr("din277.clear", &[])).clicked() {
                    give = Some(None);
                }
                ui.separator();
                let l = &a.totals;
                for (k, v) in [
                    ("din277.sum.nuf", Some(l.nuf())),
                    ("din277.sum.nrf", Some(l.nrf())),
                    ("din277.sum.kgf", l.kgf()),
                    ("din277.sum.bgf", l.bgf),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(crate::tr(k, &[]));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(v.map(area).unwrap_or_else(|| "-".into()));
                        });
                    });
                }
                if l.guessed > 0 {
                    let n = l.guessed.to_string();
                    ui.label(egui::RichText::new(crate::tr("din277.guessed", &[("n", &n)])).color(t.text_dim).small());
                }
            });
        });
    if let Some(cat) = give {
        if let Err(e) = ed.set_area_category(cat) {
            ed.status = Some(e.to_string());
        }
    }
}
