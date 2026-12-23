// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The project's money limit in the AI panel: the meter with its quick edit, and the card shown
//! when a turn was not sent because the limit leaves no room for it.

use crate::off_why::Why as _;
use super::kit::{self, space, Button};
use super::{Action, Cx, PanelUi};
use crate::ai::cost_guard::{self, Stop};
use ddc_ui::theme::Role;
use ddc_ui::Catalog;
use egui::Ui;

fn money(cat: &Catalog, v: f64) -> String {
    crate::units::fmt_num_lang(v, 2, cat.lang)
}

/// "1.20 of 5.00 spent", or the spending alone when the person turned the limit off.
pub fn meter_text(cat: &Catalog, spent: f64, cap: Option<f64>) -> String {
    let spent = money(cat, spent);
    match cap {
        Some(c) => cat.tf("ai.cost_limit.meter", &[("spent", &spent), ("cap", &money(cat, c))]),
        None => cat.tf("ai.cost_limit.meter_off", &[("spent", &spent)]),
    }
}

/// Calm until four fifths of the limit are used, then a warning, then an error.
pub fn meter_color(spent: f64, cap: Option<f64>) -> &'static str {
    match cap {
        Some(c) if spent >= c => "error",
        Some(c) if spent >= 0.8 * c => "warning",
        _ => "text.secondary",
    }
}

/// The text of the stop card: what was spent, the limit and, when known, what the turn costs.
pub fn stop_text(cat: &Catalog, s: &Stop) -> String {
    let (spent, cap) = (money(cat, s.spent), money(cat, s.cap));
    match s.estimate {
        Some(e) => cat.tf("ai.cost_limit.stop_est", &[("spent", &spent), ("cap", &cap), ("est", &money(cat, e))]),
        None => cat.tf("ai.cost_limit.stop", &[("spent", &spent), ("cap", &cap)]),
    }
}

fn busy() -> bool {
    super::with_session(|s| s.as_ref().is_some_and(|u| u.is_busy()))
}

/// Spent and the limit when the project meter has something to say: nothing spent and no stop
/// leaves it out, so an empty panel keeps its height for the conversation.
fn reading(st: &PanelUi, cx: &Cx<'_>) -> Option<(f64, Option<f64>)> {
    let m = &cx.ed.model;
    let spent = super::connect::spent_of(m) + st.spent_pending;
    (spent > 0.0 || st.cost_stop.is_some()).then(|| (spent, cost_guard::effective_cap(m)))
}

pub fn shows(st: &PanelUi, cx: &Cx<'_>) -> bool {
    reading(st, cx).is_some()
}

/// Past four fifths of the limit (or stopped): the meter shows even with the cost detail off.
pub fn near_limit(st: &PanelUi, cx: &Cx<'_>) -> bool {
    reading(st, cx).is_some_and(|(spent, cap)| meter_color(spent, cap) != "text.secondary")
}

/// The project meter on its own row.
pub fn meter(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    if shows(st, cx) {
        kit::row_wrapped(ui, |ui| meter_items(ui, st, cx, acts));
    }
}

/// The spending of this project against its limit and the button that changes the limit, in
/// the row of the caller; true when drawn.
pub fn meter_items(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) -> bool {
    let Some((spent, cap)) = reading(st, cx) else {
        return false;
    };
    let (th, cat) = (cx.th, cx.cat);
    let r = kit::say(ui, th, &meter_text(cat, spent, cap), Role::Numeric, meter_color(spent, cap));
    r.on_hover_text(cat.t("ai.cost_limit.meter_tip"));
    let b = Button::quiet(&cat.t("ai.cost_limit.change"))
        .small()
        .tooltip(&cat.t("ai.cost_limit.change_tip"), "")
        .show(ui, th);
    let id = egui::Id::new("ddc.ai.cost_cap.edit");
    if b.clicked() {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    egui::Popup::menu(&b).id(id).show(|ui| {
        ui.set_width(260.0_f32.min(ui.ctx().screen_rect().width() - 2.0 * space::MD));
        edit(ui, cx, cap, id, acts);
    });
    true
}

/// The field and its Set button; zero is "no limit".
fn edit(ui: &mut Ui, cx: &Cx<'_>, cap: Option<f64>, id: egui::Id, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    let mark = crate::units::ui_decimal_mark();
    let mut text = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| cap.map(|c| super::settings::amount_text(c, mark)).unwrap_or_else(|| "0".into()));
    kit::caption(ui, th, &cat.t("ai.cost_limit.field"));
    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
    r.clone().on_hover_text(cat.t("ai.cost_limit.field_tip"));
    let parsed = super::settings::parse_amount(&text, mark);
    let (value, reason) = match parsed {
        Ok(Some(v)) => (Some(v), String::new()),
        Ok(None) => (None, cat.t("ai.cost_limit.set_empty")),
        Err(k) => (None, cat.t(k)),
    };
    ui.data_mut(|d| d.insert_temp(id, text));
    kit::caption(ui, th, &cat.t("ai.cost_limit.field_hint"));
    let b = ui
        .add_enabled_ui(value.is_some(), |ui| {
            Button::secondary(&cat.t("ai.cost_limit.set"))
                .small()
                .tooltip(&cat.t("ai.cost_limit.set_tip"), "")
                .show(ui, th)
        })
        .inner;
    let b = if value.is_none() { b.why_hover(reason) } else { b };
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if let Some(v) = value.filter(|_| b.clicked() || enter) {
        acts.push(Action::SetCostCap(v));
        ui.data_mut(|d| d.remove::<String>(id));
        ui.close();
    }
}

fn foot_id() -> egui::Id {
    egui::Id::new("ddc.ai.cost_stop.foot")
}

/// The stop card above the input it holds back, out of the conversation's scroll: a low panel
/// would show only a slice of it there. True when it was drawn.
pub fn foot(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) -> bool {
    if st.cost_stop.is_none() {
        return false;
    }
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|d| d.insert_temp(foot_id(), pass));
    draw(ui, st, cx, acts);
    true
}

/// The card of a turn that was not sent, in the conversation when the input is not drawn. True
/// when the stop is shown, here or above the input (nothing else is said then).
pub fn card(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) -> bool {
    if st.cost_stop.is_none() {
        return false;
    }
    let pass = ui.ctx().cumulative_pass_nr();
    if ui.ctx().data(|d| d.get_temp::<u64>(foot_id())) != Some(pass) {
        ui.add_space(space::SM);
        draw(ui, st, cx, acts);
    }
    true
}

fn draw(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let Some(s) = st.cost_stop else {
        return;
    };
    let (th, cat) = (cx.th, cx.cat);
    kit::error_frame(ui, th, |ui| {
        kit::say(ui, th, &cat.t("ai.cost_limit.stop_title"), Role::BodyStrong, "error");
        kit::say(ui, th, &stop_text(cat, &s), Role::Label, "text.primary");
        ui.add_space(space::XS);
        let waiting = busy();
        ui.horizontal_wrapped(|ui| {
            let to = money(cat, s.raise_to);
            let label = cat.tf("ai.cost_limit.raise", &[("to", &to)]);
            let tip = cat.tf("ai.cost_limit.raise_tip", &[("to", &to)]);
            let b = ui
                .add_enabled_ui(!waiting, |ui| Button::secondary(&label).small().tooltip(&tip, "").show(ui, th))
                .inner;
            let b = if waiting { b.why_hover(cat.t("ai.cost_limit.raise_busy")) } else { b };
            if !waiting && b.clicked() {
                acts.push(Action::RaiseCostCap);
            }
            let o = Button::quiet(&cat.t("ai.cost_limit.open"))
                .small()
                .tooltip(&cat.t("ai.cost_limit.open_tip"), "")
                .show(ui, th);
            if o.clicked() {
                acts.push(Action::OpenSettings);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meter_names_spent_and_limit_and_warns_near_it() {
        let cat = Catalog::new(ddc_ui::Lang::En);
        assert_eq!(meter_text(&cat, 1.2, Some(5.0)), "AI assistant spend in this project: 1.20 of 5.00");
        assert!(meter_text(&cat, 1.2, None).contains("no limit"));
        assert_eq!(meter_color(1.0, Some(5.0)), "text.secondary");
        assert_eq!(meter_color(4.0, Some(5.0)), "warning");
        assert_eq!(meter_color(5.0, Some(5.0)), "error");
        assert_eq!(meter_color(9.0, None), "text.secondary");
    }

    #[test]
    fn the_stop_text_has_the_three_numbers() {
        let cat = Catalog::new(ddc_ui::Lang::En);
        let s = Stop { spent: 4.9, cap: 5.0, estimate: Some(0.8), raise_to: 10.0 };
        let t = stop_text(&cat, &s);
        assert!(t.contains("4.90") && t.contains("5.00") && t.contains("0.80"), "{t}");
        let t = stop_text(&cat, &Stop { estimate: None, ..s });
        assert!(t.contains("4.90") && t.contains("5.00") && !t.contains("0.80"), "{t}");
    }

    fn app() -> crate::shell::EditorApp {
        crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into())
    }

    #[test]
    fn the_panel_holds_a_question_back_at_the_limit_and_the_card_offers_the_raise() {
        let mut app = app();
        super::super::connect::add_spent(&app.ed.model, 5.5);
        let mut st = PanelUi::default();
        st.profiles = vec![ddc_ai::fake::profile()];
        st.pending = Some(("draw a wall".into(), ddc_ai::Mode::Propose));
        st.dispatch(&mut app);
        let s = st.cost_stop.expect("held back before anything is sent");
        assert_eq!((s.spent, s.cap, s.raise_to), (5.5, 5.0, 10.0));
        assert!(st.pending.is_none() && st.error.is_none(), "the question waits behind the card");
        let cat = Catalog::new(ddc_ui::Lang::En);
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let cx = Cx { th: &th, cat: &cat, ed: &app.ed, view3d: false, palette_open: false };
        let p = crate::layout_contract::probe("ai.cost_stop", |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(card(ui, &st, &cx, &mut Vec::new()));
            });
        });
        assert!(p.text.iter().any(|t| t == "Raise to 10.00 and continue"), "{:?}", p.text);
        assert!(p.text.iter().any(|t| t.contains("5.50") && t.contains("5.00")), "{:?}", p.text);
    }

    #[test]
    fn the_meter_row_shows_spent_against_the_limit() {
        let app = app();
        super::super::connect::add_spent(&app.ed.model, 1.2);
        let st = PanelUi::default();
        let cat = Catalog::new(ddc_ui::Lang::En);
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let cx = Cx { th: &th, cat: &cat, ed: &app.ed, view3d: false, palette_open: false };
        let p = crate::layout_contract::probe("ai.cost_meter", |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| meter(ui, &st, &cx, &mut Vec::new()));
        });
        assert!(p.text.iter().any(|t| t == "AI assistant spend in this project: 1.20 of 5.00"), "{:?}", p.text);
        assert!(p.text.iter().any(|t| t == "Limit"), "{:?}", p.text);
    }

    #[test]
    fn a_project_with_nothing_spent_draws_no_meter_row() {
        let app = app();
        let st = PanelUi::default();
        let cat = Catalog::new(ddc_ui::Lang::En);
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let cx = Cx { th: &th, cat: &cat, ed: &app.ed, view3d: false, palette_open: false };
        let p = crate::layout_contract::probe("ai.cost_meter_empty", |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| meter(ui, &st, &cx, &mut Vec::new()));
        });
        assert!(p.text.is_empty(), "{:?}", p.text);
    }

    #[test]
    fn every_text_exists_in_every_shipped_language() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De, ddc_ui::Lang::Es, ddc_ui::Lang::Ar, ddc_ui::Lang::Ja] {
            let cat = Catalog::new(lang);
            for k in KEYS {
                assert_ne!(cat.t(k), *k, "{k} in {lang:?}");
            }
            let t = stop_text(&cat, &Stop { spent: 4.9, cap: 5.0, estimate: Some(0.8), raise_to: 10.0 });
            assert!(!t.contains('{'), "{t}");
        }
    }

    pub(super) const KEYS: &[&str] = &[
        "ai.cost_limit.meter",
        "ai.cost_limit.meter_off",
        "ai.cost_limit.meter_tip",
        "ai.cost_limit.change",
        "ai.cost_limit.change_tip",
        "ai.cost_limit.field",
        "ai.cost_limit.field_tip",
        "ai.cost_limit.field_hint",
        "ai.cost_limit.set",
        "ai.cost_limit.set_tip",
        "ai.cost_limit.set_empty",
        "ai.cost_limit.stop_title",
        "ai.cost_limit.stop",
        "ai.cost_limit.stop_est",
        "ai.cost_limit.raise",
        "ai.cost_limit.raise_tip",
        "ai.cost_limit.raise_busy",
        "ai.cost_limit.open",
        "ai.cost_limit.open_tip",
    ];
}
