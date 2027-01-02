// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The line under a project whose figures another version computed or a later one saved, and the
//! list of what the recompute that replaced old figures changed.

use std::sync::Arc;

use ddc_model::{Model, QtyChange, QtyMeasure, QtyTotal, Refigured};
use ddc_ui::Catalog;

use super::{message, primary, right_to_left};
use crate::editor::OpFn;
use crate::shell::EditorApp;
use crate::units::DecimalMark;

/// The list on screen; closed until asked for.
pub(super) struct Said {
    done: Refigured,
    listed: bool,
}

thread_local! {
    static RECALC: OpFn = OpFn(Arc::new(|m: &mut Model| m.recalculate()));
}

/// Whether a history step is the recalculation: it has a title of its own.
pub(crate) fn is_recalc(f: &OpFn) -> bool {
    RECALC.with(|r| std::ptr::addr_eq(Arc::as_ptr(&r.0), Arc::as_ptr(&f.0)))
}

fn recalculate(a: &mut EditorApp) {
    let op = RECALC.with(OpFn::clone);
    crate::ai::apply_job::start_op(
        &mut a.ed,
        "job.stage.requant",
        op,
        Box::new(|ed, r| {
            if let Err(e) = r {
                ed.status = Some(crate::said(&e));
            }
        }),
    );
}

/// Layout probe seam: the list of changed figures, opened on `first`; whether it is still shown.
#[cfg(test)]
pub(crate) fn layout_figures(a: &mut EditorApp, ctx: &egui::Context, first: bool, listed: bool) -> bool {
    if first {
        let change = |kind: &str, id, measure, old, new| QtyChange { kind: kind.into(), id, measure, old, new };
        let mut changes = vec![
            change("wall", 1204, QtyMeasure::Area, 12.4, 12.9),
            change("wall", 1204, QtyMeasure::Volume, 3.72, 3.87),
            change("room", 87, QtyMeasure::Perimeter, 18.25, 18.4),
        ];
        let total = |kind: &str, measure, old, new| QtyTotal { kind: kind.into(), measure, old, new };
        let mut totals = vec![
            total("wall", QtyMeasure::Area, 812.4, 812.9),
            total("wall", QtyMeasure::Volume, 243.72, 243.87),
            total("curtain_wall", QtyMeasure::Doors, 12.0, 11.0),
        ];
        // both lists longer than their place
        changes.extend((1..40).map(|id| change("beam", id, QtyMeasure::Volume, 0.2331, 0.2354)));
        totals.extend(["room", "slab", "roof", "ceiling", "col", "beam"].map(|k| total(k, QtyMeasure::Volume, 90.1, 91.2)));
        let done = Refigured { changes, totals, moved: vec![("stair".into(), 9)] };
        a.project_ui.figures = Some(Said { done, listed });
    }
    if let Some(said) = a.project_ui.figures.take() {
        window(a, ctx, said);
    }
    a.project_ui.figures.is_some()
}

pub(super) fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let old = a.ed.model.old_figures();
    crate::file_pick::set_old_figures(old);
    if let Some(done) = a.ed.model.take_refigured().and_then(|d| worth(&a.sh.cat, d)) {
        a.project_ui.figures = Some(Said { done, listed: false });
    }
    if let Some(said) = a.project_ui.figures.take() {
        window(a, ctx, said);
    }
    let newer = a.ed.model.newer_file();
    // nothing is said while the check of a model just opened may still find the figures right
    if (!old || a.ed.model.derived_awaits()) && !newer {
        return;
    }
    let weights = if newer {
        None
    } else if a.ed.model.weights_refigured() {
        Some(true)
    } else {
        a.ed.model.weights_kept().then_some(false)
    };
    if line(ctx, &a.sh.cat, newer, !newer && a.ed.model.curtains_refigured(), weights) {
        recalculate(a);
    }
}

/// The bar itself; true when the recalculation was asked for. `curtains`: curtain walls show new
/// figures already; `weights`: steel members do too (true) or were not counted (false).
fn line(ctx: &egui::Context, c: &Catalog, newer: bool, curtains: bool, weights: Option<bool>) -> bool {
    let mut text = c.t(if newer { "requant.newer" } else { "requant.old.warn" }).to_string();
    if curtains {
        text = format!("{text} {}", c.t("requant.old.curtain"));
    }
    if let Some(shown) = weights {
        let key = if shown { "requant.old.steel" } else { "requant.old.steel_kept" };
        text = format!("{text} {}", c.t(key));
    }
    let mut go = false;
    egui::Area::new(egui::Id::new("f1.figures_line"))
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -40.0])
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                // the button has a line of its own: beside a long sentence it was cut
                ui.set_max_width((ctx.screen_rect().width() - 32.0).min(560.0));
                ui.vertical_centered(|ui| {
                    ui.label(text);
                    go = !newer && crate::ui_kit::secondary_button(ui, c.t("requant.recalc")).clicked();
                });
            });
        });
    go
}

/// Element kinds that have a name in the history.
const NAMED: [&str; 13] =
    ["wall", "curtain_wall", "room", "slab", "roof", "ceiling", "col", "beam", "stair", "railing", "comp", "mass", "member"];

fn kind_name(c: &Catalog, kind: &str) -> String {
    let kind = if NAMED.contains(&kind) { kind } else { "other" };
    c.t(&format!("history.kind.{kind}"))
}

/// The value as schedules show it, or with `more` decimals.
fn value(c: &Catalog, m: QtyMeasure, v: f64, more: usize) -> String {
    let u = crate::units::active_units();
    let (area, volume) = crate::units::precision();
    let mark = DecimalMark::for_lang(c.lang);
    match m {
        QtyMeasure::Area | QtyMeasure::Surface if more == 0 => crate::units::fmt_area_in(v, u),
        QtyMeasure::Area | QtyMeasure::Surface => crate::units::fmt_area_with(v, u, area + more, false),
        QtyMeasure::Volume => crate::units::fmt_volume_auto(v, u, volume + more, crate::ui_lang()),
        QtyMeasure::Length | QtyMeasure::Perimeter if more == 0 => crate::ui_kit::len_text(v, u, mark),
        QtyMeasure::Length | QtyMeasure::Perimeter => crate::ui_kit::len_text_prec(v, u, mark, more, 256),
        QtyMeasure::Count | QtyMeasure::Doors => format!("{v:.0}"),
    }
}

/// From this share of a value on, a change is named although the shown figure stays.
const SHARE: f64 = 0.005;

fn seen(c: &Catalog, m: QtyMeasure, old: f64, new: f64) -> bool {
    (old - new).abs() >= SHARE * old.abs().max(new.abs()) || value(c, m, old, 0) != value(c, m, new, 0)
}

/// What of the changes shows; `None`: nothing does.
fn worth(c: &Catalog, mut d: Refigured) -> Option<Refigured> {
    d.changes.retain(|q| seen(c, q.measure, q.old, q.new));
    d.totals.retain(|q| seen(c, q.measure, q.old, q.new));
    // these changed at opening already: they are among the sums shown at once
    d.totals.sort_by_key(|q| q.kind != "curtain_wall");
    (!d.changes.is_empty() || !d.totals.is_empty() || !d.moved.is_empty()).then_some(d)
}

/// "measure: old → new", with more decimals where the usual ones show no difference.
fn change_text(c: &Catalog, m: QtyMeasure, old: f64, new: f64) -> String {
    let more = if value(c, m, old, 0) == value(c, m, new, 0) { 2 } else { 0 };
    let measure = c.t(match m {
        QtyMeasure::Area => "requant.area",
        QtyMeasure::Volume => "requant.volume",
        QtyMeasure::Length => "requant.length",
        QtyMeasure::Surface => "requant.surface",
        QtyMeasure::Perimeter => "requant.perimeter",
        QtyMeasure::Count => "requant.count",
        QtyMeasure::Doors => "sched.col.doors",
    });
    format!("{measure}: {} \u{2192} {}", value(c, m, old, more), value(c, m, new, more))
}

fn row_text(c: &Catalog, q: &QtyChange) -> String {
    format!("{} {}, {}", kind_name(c, &q.kind), q.id, change_text(c, q.measure, q.old, q.new))
}

fn total_text(c: &Catalog, q: &QtyTotal) -> String {
    format!("{}, {}", kind_name(c, &q.kind), change_text(c, q.measure, q.old, q.new))
}

/// Sums the window shows before the list is opened.
const SUMS: usize = 6;

fn window(a: &mut EditorApp, ctx: &egui::Context, mut r: Said) {
    let c = &a.sh.cat;
    let th = &a.sh.theme;
    let mut keep = true;
    let mut show = None;
    let enter = crate::ui_kit::free_enter(ctx);
    let resp = crate::ui_kit::dialog::modal_dialog("f1.requant", ctx, |ui| {
        let (n, moved) = (r.done.changes.len(), r.done.moved.len());
        let mut line = if n > 0 { c.plural("requant.line", n as u64) } else { String::new() };
        if moved > 0 {
            line = format!("{line} {}", c.tf("requant.moved", &[("n", &moved.to_string())]));
        }
        message(ui, th, &c.t("requant.title"), line.trim());
        if !r.done.totals.is_empty() {
            ui.label(c.t("requant.totals"));
            let row = |ui: &mut egui::Ui, q: &QtyTotal| ui.add(egui::Label::new(total_text(c, q)).truncate());
            if r.listed {
                let h = ui.spacing().interact_size.y;
                let rows = egui::ScrollArea::vertical().id_salt("totals").max_height(140.0);
                rows.show_rows(ui, h, r.done.totals.len(), |ui, rows| {
                    for q in &r.done.totals[rows] {
                        row(ui, q);
                    }
                });
            } else {
                // no scrolling here: a scroll bar takes the Tab key before the buttons
                let some = if r.done.totals.len() > SUMS { SUMS - 1 } else { SUMS };
                for q in r.done.totals.iter().take(some) {
                    row(ui, q);
                }
                if some < r.done.totals.len() {
                    ui.label(format!("… +{}", r.done.totals.len() - some));
                }
            }
        }
        if r.listed {
            let h = ui.spacing().interact_size.y;
            // with the sums above it the window still fits a low screen
            let tall = if r.done.totals.is_empty() { 320.0 } else { 150.0 };
            egui::ScrollArea::vertical().id_salt("list").max_height(tall).show_rows(ui, h, moved + n, |ui, rows| {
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
            if !r.listed && crate::ui_kit::secondary_button(ui, c.t("requant.show")).clicked() {
                r.listed = true;
            }
        });
    });
    if let Some(el) = show {
        crate::erp_panel::show_elements(a, &[el]);
    } else if keep && !resp.should_close() {
        a.project_ui.figures = Some(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;

    fn texts(shape: &egui::Shape, out: &mut Vec<(String, bool, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.galley.elided, t.visual_bounding_rect())),
            _ => {}
        }
    }

    /// Bills are made from these sums: 1 % of a beam is named, and so are many small changes together.
    #[test]
    fn small_changes_are_named_by_share_and_by_total() {
        let c = Catalog::new(Lang::En);
        let volume = |old: f64, new: f64| seen(&c, QtyMeasure::Volume, old, new);
        assert!(volume(0.2331034807, 0.2353534807));
        assert!(volume(0.1, 0.1006), "0.6 %");
        assert!(!volume(1000.0, 1000.0001));
        let small = QtyChange { kind: "beam".into(), id: 1, measure: QtyMeasure::Volume, old: 1000.0, new: 1000.0001 };
        let total = QtyTotal { kind: "beam".into(), measure: QtyMeasure::Volume, old: 90_000.0, new: 90_009.0 };
        let said = Refigured { changes: vec![small.clone()], totals: vec![total.clone()], moved: vec![] };
        let said = worth(&c, said).unwrap();
        assert!(said.changes.is_empty() && said.totals == [total]);
        assert!(worth(&c, Refigured { changes: vec![small], ..Refigured::default() }).is_none());
        // what is named is seen to differ
        for (m, old, new) in [
            (QtyMeasure::Volume, 0.2331034807, 0.2353534807),
            (QtyMeasure::Area, 0.301, 0.3026),
            (QtyMeasure::Length, 0.05, 0.0503),
            (QtyMeasure::Doors, 2.0, 1.0),
        ] {
            let text = change_text(&c, m, old, new);
            let (a, b) = text.split_once(": ").unwrap().1.split_once(" \u{2192} ").unwrap();
            assert!(a != b, "{text}");
        }
    }

    #[test]
    fn the_recalculate_button_is_whole_in_every_language() {
        for &lang in Lang::ALL {
            let c = Catalog::new(lang);
            let label = c.t("requant.recalc");
            for (w, h) in [(800.0, 520.0), (1366.0, 768.0), (1440.0, 900.0)] {
                let (ctx, mut th) = crate::layout_contract::driven_ctx();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
                let mut seen = vec![];
                for _ in 0..4 {
                    let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                    let out = ctx.run(raw, |ctx| {
                        let _ = th.apply(ctx);
                        line(ctx, &c, false, true, Some(true));
                    });
                    seen.clear();
                    // what the frame and the screen leave visible of each text
                    for s in &out.shapes {
                        let from = seen.len();
                        texts(&s.shape, &mut seen);
                        let shown = s.clip_rect.intersect(screen);
                        seen[from..].iter_mut().for_each(|t| t.1 |= !shown.expand(0.5).contains_rect(t.2));
                    }
                }
                // right-to-left text reaches the galley already shaped and reordered
                let drawn = if ddc_ui::rtl::contains_rtl(&label) {
                    ddc_ui::rtl::reorder_line(&ddc_ui::rtl::shape_arabic(&label), true)
                } else {
                    label.to_string()
                };
                // Hebrew lines also carry an invisible mark at each end
                let found = seen.iter().find(|t| t.0 == label || t.0.trim_matches('\u{2063}') == drawn);
                assert!(
                    found.is_some_and(|t| !t.1),
                    "{lang:?} {w}x{h}: {label:?} cut or missing: {seen:?}"
                );
            }
        }
    }
}
