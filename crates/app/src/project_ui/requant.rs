// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an open did about figures of other rules: the message with its list, the lasting line
//! while the stored figures are kept, and the question before they leave the editor.

use std::sync::Arc;

use ddc_model::{Model, QtyChange, QtyMeasure, Refreshed};
use ddc_ui::Catalog;

use super::{message, primary, right_to_left, Notice};
use crate::editor::OpFn;
use crate::shell::EditorApp;
use crate::units::DecimalMark;

/// The list is closed until asked for.
pub(super) struct Requant {
    pub(super) done: Refreshed,
    pub(super) listed: bool,
}

impl Requant {
    pub(super) fn new(done: Refreshed) -> Self {
        Self { done, listed: false }
    }
}

/// What the person asked for when the question about old figures came up.
pub(crate) enum Again {
    Command(String),
    Call(fn(&mut EditorApp)),
}

/// After a model was taken over: shows what the open did.
pub(crate) fn opened(a: &mut EditorApp, done: Option<Refreshed>) {
    a.project_ui.figures = done.clone();
    if let Some(done) = done.filter(|d| !d.changes.is_empty() || !d.moved.is_empty()) {
        a.project_ui.notice = Some(Notice::Requant(Requant::new(done)));
    }
}

/// True: the stored figures are kept and the person is asked first; `again` runs on Continue.
pub(crate) fn asks_first(a: &mut EditorApp, again: Again) -> bool {
    if !a.ed.model.figures_kept() || std::mem::take(&mut a.project_ui.figures_ack) {
        return false;
    }
    a.project_ui.notice = Some(Notice::OldFigures(again));
    true
}

pub(super) fn confirm(a: &mut EditorApp, ctx: &egui::Context, again: Again) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let (mut go, mut stop) = (false, false);
    let resp = egui::Modal::new(egui::Id::new("f1.old_figures")).show(ctx, |ui| {
        message(ui, th, &c.t("requant.old.title"), &c.t("requant.old.warn"));
        right_to_left(ui, |ui| {
            go = primary(ui, th, c.t("requant.continue")).clicked();
            stop = crate::ui_kit::cancel_button(ui, c.t("project.btn.cancel")).clicked();
        });
    });
    if go {
        a.project_ui.figures_ack = true;
        match again {
            Again::Command(id) => {
                a.run(&id);
            }
            Again::Call(f) => f(a),
        }
        a.project_ui.figures_ack = false;
    } else if !stop && !resp.should_close() {
        a.project_ui.notice = Some(Notice::OldFigures(again));
    }
}

/// Stays on screen for as long as the model keeps figures these rules did not compute.
pub(super) fn line(a: &mut EditorApp, ctx: &egui::Context) {
    if !a.ed.model.figures_kept() {
        return;
    }
    let done = a.project_ui.figures.as_ref();
    let moved = done.map(|d| d.moved.clone()).unwrap_or_default();
    let c = &a.sh.cat;
    let text = if done.is_some_and(|d| d.newer) {
        c.t("requant.newer")
    } else if moved.is_empty() {
        c.t("requant.old.line")
    } else {
        c.plural("requant.moved", moved.len() as u64)
    };
    let (mut list, mut apply) = (false, false);
    egui::Area::new(egui::Id::new("f1.figures_line"))
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -40.0])
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(text);
                    if !moved.is_empty() {
                        list = crate::ui_kit::secondary_button(ui, c.t("requant.show")).clicked();
                        apply = crate::ui_kit::secondary_button(ui, c.t("requant.apply")).clicked();
                    }
                });
            });
        });
    if list {
        if let Some(mut r) = a.project_ui.figures.clone().map(Requant::new) {
            r.listed = true;
            a.project_ui.notice = Some(Notice::Requant(r));
        }
    }
    if apply {
        let op = OpFn(Arc::new(move |m: &mut Model| m.apply_moves(&moved)));
        if let Err(e) = a.ed.run_op(op) {
            a.sh.toasts.push(ddc_ui::notify::Level::Error, e.to_string(), None);
        }
    }
}

/// Element kinds that have a name in the history.
const NAMED: [&str; 12] =
    ["wall", "room", "slab", "roof", "ceiling", "col", "beam", "stair", "railing", "comp", "mass", "member"];

fn kind_name(c: &Catalog, kind: &str) -> String {
    let kind = if NAMED.contains(&kind) { kind } else { "other" };
    c.t(&format!("history.kind.{kind}"))
}

fn row_text(c: &Catalog, q: &QtyChange) -> String {
    let u = crate::units::active_units();
    let value = |v: f64| match q.measure {
        QtyMeasure::Area | QtyMeasure::Surface => crate::units::fmt_area_in(v, u),
        QtyMeasure::Volume => crate::units::fmt_volume_in(v, u),
        QtyMeasure::Length | QtyMeasure::Perimeter => crate::ui_kit::len_text(v, u, DecimalMark::for_lang(c.lang)),
        QtyMeasure::Count => format!("{v:.0}"),
    };
    let measure = c.t(match q.measure {
        QtyMeasure::Area => "requant.area",
        QtyMeasure::Volume => "requant.volume",
        QtyMeasure::Length => "requant.length",
        QtyMeasure::Surface => "requant.surface",
        QtyMeasure::Perimeter => "requant.perimeter",
        QtyMeasure::Count => "requant.count",
    });
    format!("{} {}, {measure}: {} \u{2192} {}", kind_name(c, &q.kind), q.id, value(q.old), value(q.new))
}

pub(super) fn window(a: &mut EditorApp, ctx: &egui::Context, mut r: Requant) {
    let read_only = a.ed.project.read_only();
    let c = &a.sh.cat;
    let th = &a.sh.theme;
    let mut keep = true;
    let mut save = false;
    let mut show = None;
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let resp = egui::Modal::new(egui::Id::new("f1.requant")).show(ctx, |ui| {
        let (n, moved) = (r.done.changes.len(), r.done.moved.len());
        let mut line = String::new();
        if n > 0 {
            line = c.plural("requant.line", n as u64);
        }
        if moved > 0 {
            line = format!("{line} {}", c.plural("requant.moved", moved as u64));
        }
        message(ui, th, &c.t("requant.title"), line.trim());
        if r.listed {
            let h = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().max_height(320.0).show_rows(ui, h, moved + n, |ui, rows| {
                for i in rows {
                    let (text, el) = match r.done.moved.get(i) {
                        Some((t, id)) => (format!("{} {id}", kind_name(c, t)), (t.clone(), *id)),
                        None => {
                            let q = &r.done.changes[i - moved];
                            (row_text(c, q), (q.kind.clone(), q.id))
                        }
                    };
                    if ui.add(egui::Button::selectable(false, text).truncate()).clicked() {
                        show = Some(el);
                    }
                }
            });
        }
        right_to_left(ui, |ui| {
            if primary(ui, th, c.t("project.btn.ok")).clicked() || enter {
                keep = false;
            }
            // never by itself: the file is written when the person says so
            let label = if read_only { "requant.save_copy" } else { "requant.save" };
            if n > 0 && crate::ui_kit::secondary_button(ui, c.t(label)).clicked() {
                save = true;
            }
            if !r.listed && crate::ui_kit::secondary_button(ui, c.t("requant.show")).clicked() {
                r.listed = true;
            }
        });
    });
    if save {
        a.run(if read_only { "file.save_as" } else { "file.save" });
    } else if let Some(el) = show {
        crate::erp_panel::show_elements(a, &[el]);
    } else if keep && !resp.should_close() {
        a.project_ui.notice = Some(Notice::Requant(r));
    }
}
