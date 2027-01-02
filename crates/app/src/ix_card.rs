// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The hint card of the interaction spine at the bottom-left corner of the view,
//! with the fixes of the last refusal as buttons.
//! Rows come from `Interaction::hint_rows`; the widget is `ddc_ui::hint_card`.
use crate::interact::hints::{ESC_CANCEL, ESC_EXIT};
use crate::interact::{Chord, Hint, Scope};
use ddc_ui::hint_card::HintRow;
use crate::refusals::{fix_label, run_fix};
use crate::shell::EditorApp;
use egui;

/// Opacity of the card while the pointer works under it.
const PALE: f32 = 0.25;

/// The line of the current step of the running tool (`hint.<tool>.<step>`) in the UI language.
pub fn step_line(app: &EditorApp) -> Option<String> {
    app.step_hint_text()
}

/// Rows of the tools the editor's scope does not know: the picking tools of the 3D view, the
/// plan's own annotation and modify tools and "Level". None: the scope's rows are the card.
pub(crate) fn app_rows(app: &EditorApp) -> Option<Vec<Hint>> {
    let click = |k| Hint::new(Chord::Click, k);
    let esc = |started: bool| if started { ESC_CANCEL } else { ESC_EXIT };
    if app.view3d {
        let (key, started) = app.view.e3.pick_hint()?;
        return Some(vec![click(key), esc(started)]);
    }
    if *app.ed.ix.scope() != Scope::Idle {
        return None;
    }
    // Move and Copy of a section's drawing run in the view, not in the editor
    if let Some((_, step)) = app.typed_view().shift_hint() {
        return Some(match step.as_str() {
            "select" => vec![click("ix.hint.select"), ESC_CANCEL],
            "first" => vec![click("ix.hint.pick_point"), ESC_CANCEL],
            _ => vec![click("ix.hint.drop"), Hint::new(Chord::Digits, "ix.hint.distance"), ESC_CANCEL],
        });
    }
    let b = &app.plan.b;
    let (mut v, started) = if let Some(d) = &b.dim {
        use crate::modify_tools::dims::DimMode;
        let mut v = match d.mode {
            DimMode::Linear => vec![click("ix.hint.pick_reference")],
            DimMode::Angular | DimMode::Radial => vec![click("ix.hint.pick_wall")],
        };
        if d.step() == "place" {
            v.push(click("ix.hint.place_line"));
        }
        (v, d.step() != "first")
    } else if let Some(d) = &b.dist {
        if d.step_key() == "pick" {
            (vec![click("ix.hint.pick_opening")], false)
        } else {
            let apply = Hint::new(Chord::Enter, "ix.hint.apply");
            (vec![Hint::new(Chord::Digits, "ix.hint.value"), apply], true)
        }
    } else if let Some(m) = &b.mt {
        let mut v = vec![click("ix.hint.pick_element")];
        let source = m.step_key() == "apply";
        if source {
            v.push(Hint::new(Chord::Drag, "ix.hint.box_select"));
        }
        (v, source)
    } else if b.ann.is_some() {
        (vec![click("ix.hint.pick_element")], false)
    } else if let Some(m) = &b.ms {
        use crate::edit3d::measure_saved::Mode;
        let started = !m.picks.anchors.is_empty();
        let key = match m.mode {
            Mode::Distance if started => "ix.hint.next_point",
            Mode::Distance => "ix.hint.first_point",
            _ => "ix.hint.pick_wall",
        };
        (vec![click(key)], started)
    } else if app.active_command() == Some("arch.level") {
        let apply = Hint::new(Chord::Enter, "ix.hint.apply");
        (vec![click("ix.hint.pick_point"), Hint::new(Chord::Digits, "ix.hint.value"), apply], false)
    } else {
        return None;
    };
    v.push(esc(started));
    Some(v)
}

impl EditorApp {
    /// Action keys of the rows the hint card has to show now; empty: no card.
    pub fn card_keys(&self) -> Vec<&'static str> {
        let rows = app_rows(self).unwrap_or_else(|| match self.ed.ix.scope() {
            Scope::Idle => vec![],
            _ => self.ed.ix.hints(&self.ed),
        });
        rows.iter().map(|h| h.action_key).collect()
    }
}

/// Draw the card while a tool runs and the preference is on. The card takes no pointer input
/// and turns pale under the pointer, so the drawing under it is seen and worked; only the fix
/// buttons of a refusal, above it, are pressed.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context) {
    let ed = &app.ed;
    let offer = ed.ix.offer().cloned();
    let own = app_rows(app);
    if !app.prefs.hint_card || (own.is_none() && *ed.ix.scope() == Scope::Idle && offer.is_none()) {
        return;
    }
    let step = step_line(app);
    let ed = &app.ed;
    let rows = match own {
        Some(own) => own
            .iter()
            .map(|h| HintRow { chord_label: h.chord.label(), text: crate::tr(h.action_key, &[]), idle: false })
            .collect(),
        None => ed.ix.hint_rows(ed),
    };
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
    taken.extend(crate::help::first_card::shown(ctx));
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
