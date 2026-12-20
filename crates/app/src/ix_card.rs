// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The hint card of the interaction spine at the bottom-left corner of the view,
//! with the fixes of the last refusal as buttons.
//! Rows come from `Interaction::hint_rows`; the widget is `ddc_ui::hint_card`.
use crate::interact::Scope;
use crate::refusals::{fix_label, run_fix};
use crate::shell::EditorApp;
use egui;

/// Opacity of the card while the pointer works under it.
const PALE: f32 = 0.25;

/// The line of the current step of the running tool (`hint.<tool>.<step>`) in the UI language.
pub fn step_line(app: &EditorApp) -> Option<String> {
    app.step_hint_text()
}

/// Draw the card while a tool runs and the preference is on. The card takes no pointer input
/// and turns pale under the pointer, so the drawing under it is seen and worked; only the fix
/// buttons of a refusal, above it, are pressed.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context) {
    let ed = &app.ed;
    let offer = ed.ix.offer().cloned();
    if !app.prefs.hint_card || (*ed.ix.scope() == Scope::Idle && offer.is_none()) {
        return;
    }
    let step = step_line(app);
    let ed = &app.ed;
    let rows = ed.ix.hint_rows(ed);
    let vals = ed.ix.value_rows(ed);
    let refusal = ed.ix.refusal_text().or_else(|| {
        offer.as_ref().map(|r| crate::refusals::RefusalText::text(r, &app.sh.cat))
    });
    let labels: Vec<String> =
        offer.as_ref().map(|o| o.fixes.iter().map(|f| fix_label(f, &app.sh.cat)).collect()).unwrap_or_default();
    let mut chosen = None;
    let id = egui::Id::new("ix_hint_card");
    // in the corner of the view, above its bottom row and the recent commands
    let canvas = app.chrome.tasks.canvas.filter(|r| r.is_positive()).unwrap_or(ctx.screen_rect());
    let seen = ddc_ui::z::on_view_rect(ctx, id);
    let last = seen.map_or(egui::vec2(ddc_ui::hint_card::MAX_W, 0.0), |r| r.size());
    let at = canvas.left_bottom() + egui::vec2(crate::quick::hud::EDGE, -crate::quick::hud::EDGE);
    let mut taken = crate::foot::rects(ctx);
    taken.extend(app.sbar.recent.rect());
    let want = egui::Rect::from_min_size(at - egui::vec2(0.0, last.y), last);
    let bottom = crate::foot::bottom_for(want, &taken);
    let under = seen.is_some_and(|r| ctx.pointer_latest_pos().is_some_and(|p| r.contains(p)));
    let card = ddc_ui::z::on_view(ctx, id, egui::Align2::LEFT_BOTTOM, egui::pos2(at.x, bottom), canvas, |ui| {
        if under {
            ui.set_opacity(PALE);
        }
        ddc_ui::hint_card::draw_step(ui, step.as_deref(), &rows, &vals, refusal.as_deref());
    });
    if let Some(o) = &offer {
        egui::Area::new(id.with("fixes"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(card.left_top() - egui::vec2(0.0, crate::foot::STEP))
            .constrain_to(canvas)
            .show(ctx, |ui| {
                ui.set_max_width(ddc_ui::hint_card::MAX_W);
                ui.horizontal_wrapped(|ui| {
                    for (f, l) in o.fixes.iter().zip(&labels) {
                        if ddc_ui::widgets::Button::secondary(l).show(ui, &app.sh.theme).clicked() {
                            chosen = Some(f.clone());
                        }
                    }
                });
            });
    }
    if let Some(f) = chosen {
        run_fix(app, &f);
    }
}
