// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The legend of a DIN 277 area plan: the categories in their fill colours with the storey's
//! areas, NRF, KGF and BGF under them. A click on a category gives it to the selected rooms.
use crate::editor::Editor;
use crate::ui_kit::Tokens;
use ddc_model::Din277;
use egui::{Color32, Sense};

const SWATCH: f32 = 12.0;
const CARD_W: f32 = 300.0;
/// Room kept for the area at the end of a row; a longer name is cut short.
const VALUE_W: f32 = 88.0;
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
    let mut draw = false;
    egui::Area::new(ui.id().with("area_plan.legend"))
        .order(ddc_ui::z::Z::Canvas.order())
        .pivot(egui::Align2::RIGHT_TOP)
        .fixed_pos(rect.right_top() + egui::vec2(-EDGE, EDGE))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(CARD_W);
                ui.strong(crate::tr("area_plan.title", &[]));
                let hint = if picked == 0 {
                    crate::tr("area_plan.pick_rooms", &[])
                } else {
                    crate::tr("area_plan.give_hint", &[("n", &picked.to_string())])
                };
                ui.label(egui::RichText::new(hint).color(t.text_dim).small());
                ui.add_space(ddc_ui::sem::space::XS);
                for c in Din277::ALL {
                    let v = a.totals.by_cat[c.index()];
                    let row = ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(SWATCH, SWATCH), Sense::hover());
                        let [cr, cg, cb] = c.rgb();
                        ui.painter().rect_filled(r, 2.0, Color32::from_rgb(cr, cg, cb));
                        name(ui, crate::tr(&c.label_key(), &[]));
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
                if picked > 0 && ddc_ui::widgets::Button::quiet(&crate::tr("area_plan.clear", &[])).small().show(ui, &ddc_ui::theme::of(ui.ctx())).clicked() {
                    give = Some(None);
                }
                // a room separator on an area plan: what it cuts off becomes an area of its own
                if ddc_ui::widgets::Button::quiet(&crate::tr("area_plan.boundary", &[])).small().show(ui, &ddc_ui::theme::of(ui.ctx())).clicked() {
                    draw = true;
                }
                ui.separator();
                let l = &a.totals;
                for (k, v) in [
                    ("area_plan.sum.nuf", Some(l.nuf())),
                    ("area_plan.sum.nrf", Some(l.nrf())),
                    ("area_plan.sum.kgf", l.kgf()),
                    ("area_plan.sum.bgf", l.bgf),
                ] {
                    ui.horizontal(|ui| {
                        name(ui, crate::tr(k, &[]));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(v.map(area).unwrap_or_else(|| "-".into()));
                        });
                    });
                }
                if l.guessed > 0 {
                    let n = l.guessed.to_string();
                    ui.label(egui::RichText::new(crate::tr("area_plan.guessed", &[("n", &n)])).color(t.text_dim).small());
                }
            });
        });
    if draw {
        crate::tools::arm(ed, crate::tools::Kind::RoomSep, ddc_ui::i18n::current());
    }
    if let Some(cat) = give {
        if let Err(e) = ed.set_area_category(cat) {
            ed.status = Some(e.to_string());
        }
    }
}

/// A row's name in the room the area leaves, cut short with its full text on hover.
fn name(ui: &mut egui::Ui, text: String) {
    let w = (ui.available_width() - VALUE_W).max(SWATCH);
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(egui::vec2(w, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_width(w);
        ui.add(egui::Label::new(text).truncate());
    });
}
