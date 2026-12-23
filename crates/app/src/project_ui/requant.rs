// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "N quantities changed" after an open, with the list on click.

use ddc_model::{QtyChange, QtyMeasure};
use ddc_ui::Catalog;
use egui;

use super::{message, primary, right_to_left, Notice};
use crate::shell::EditorApp;
use crate::units::DecimalMark;

/// Largest first; the list is closed until asked for.
pub(super) struct Requant {
    pub(super) changes: Vec<QtyChange>,
    pub(super) listed: bool,
}

impl Requant {
    pub(super) fn new(changes: Vec<QtyChange>) -> Self {
        Self { changes, listed: false }
    }
}

/// Element kinds that have a name in the history.
const NAMED: [&str; 12] =
    ["wall", "room", "slab", "roof", "ceiling", "col", "beam", "stair", "railing", "comp", "mass", "member"];

fn row_text(c: &Catalog, q: &QtyChange) -> String {
    let u = crate::units::active_units();
    let value = |v: f64| match q.measure {
        QtyMeasure::Area | QtyMeasure::Surface => crate::units::fmt_area_in(v, u),
        QtyMeasure::Volume => crate::units::fmt_volume_in(v, u),
        QtyMeasure::Length | QtyMeasure::Perimeter => crate::ui_kit::len_text(v, u, DecimalMark::for_lang(c.lang)),
    };
    let measure = c.t(match q.measure {
        QtyMeasure::Area => "requant.area",
        QtyMeasure::Volume => "requant.volume",
        QtyMeasure::Length => "requant.length",
        QtyMeasure::Surface => "requant.surface",
        QtyMeasure::Perimeter => "requant.perimeter",
    });
    let kind = if NAMED.contains(&q.kind.as_str()) { q.kind.as_str() } else { "other" };
    let kind = c.t(&format!("history.kind.{kind}"));
    format!("{kind} {}, {measure}: {} \u{2192} {}", q.id, value(q.old), value(q.new))
}

pub(super) fn window(a: &mut EditorApp, ctx: &egui::Context, mut r: Requant) {
    let c = &a.sh.cat;
    let th = &a.sh.theme;
    let mut keep = true;
    let mut show = None;
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let resp = egui::Modal::new(egui::Id::new("f1.requant")).show(ctx, |ui| {
        let line = c.plural("requant.line", r.changes.len() as u64);
        message(ui, th, &c.t("requant.title"), &line);
        if r.listed {
            let h = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().max_height(320.0).show_rows(ui, h, r.changes.len(), |ui, rows| {
                for q in &r.changes[rows] {
                    if ui.add(egui::Button::selectable(false, row_text(c, q)).truncate()).clicked() {
                        show = Some((q.kind.clone(), q.id));
                    }
                }
            });
        }
        right_to_left(ui, |ui| {
            if primary(ui, th, c.t("project.btn.ok")).clicked() || enter {
                keep = false;
            }
            if !r.listed && crate::ui_kit::secondary_button(ui, c.t("requant.show")).clicked() {
                r.listed = true;
            }
        });
    });
    if let Some(el) = show {
        crate::erp_panel::show_elements(a, &[el]);
    } else if keep && !resp.should_close() {
        a.project_ui.notice = Some(Notice::Requant(r));
    }
}
