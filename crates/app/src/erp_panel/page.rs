// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing of the ERP page. It reads the state and collects what was pressed; the acts run after
//! the drawing, so nothing is written while the page is on its way to the screen.

use ddc_model::checks::Fix;
use ddc_model::ElKey;
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Button};

use super::ready::{Lack, Report};
use super::State;
use crate::shell::{dock_ui, fold, EditorApp};
use crate::ui_kit;

/// Rows of one list shown at a time; "Show more" adds as many.
pub const ROWS: usize = 50;

/// True in a build that can send by itself: the desktop program with the link.
const CAN_SEND: bool = cfg!(all(feature = "link", not(target_arch = "wasm32")));

#[derive(Debug, PartialEq)]
pub(super) enum Act {
    Props,
    Fold,
    HelloClose,
    #[cfg(feature = "link")]
    OpenLink,
    Check,
    Show(Vec<ElKey>),
    Fix(usize),
    More,
    Review,
    Back,
    Send,
}

/// Draws the page into the right dock and does what was pressed.
pub fn draw(a: &mut EditorApp, ui: &mut egui::Ui) {
    let mut acts = vec![];
    ui.push_id("erp.page", |ui| {
        head(a, ui, &mut acts);
        if !a.prefs.erp_hello_closed {
            hello(a, ui, &mut acts);
        }
        if part(a, ui, "link", "erp.title") {
            link_part(a, ui, &mut acts);
        }
        if part(a, ui, "ready", "erp_panel.sec.ready") {
            ready_part(a, ui, &mut acts);
        }
        if CAN_SEND && part(a, ui, "changed", "erp_panel.sec.changed") {
            changed_part(a, ui);
        }
        if part(a, ui, "send", "erp_panel.sec.send") {
            send_part(a, ui, &mut acts);
        }
        for s in a.erp_page.sections.clone() {
            ui.push_id(s.id, |ui| (s.draw)(ui, a));
        }
        ui.add_space(space::MD);
    });
    a.erp_page.focus = None;
    for act in acts {
        run(a, act);
    }
}

pub(super) fn run(a: &mut EditorApp, act: Act) {
    match act {
        Act::Props => a.erp_page.shown = false,
        Act::Fold => a.fold_props(),
        Act::HelloClose => {
            a.prefs.erp_hello_closed = true;
            a.prefs.save();
        }
        #[cfg(feature = "link")]
        Act::OpenLink => {
            a.run("file.open");
        }
        Act::Check => super::start_check(a),
        Act::Show(els) => super::show_elements(a, &els),
        Act::Fix(i) => super::fix(a, i),
        Act::More => a.erp_page.more += 1,
        Act::Review => review_or_check(a),
        Act::Back => a.erp_page.review = false,
        Act::Send => {
            if a.erp_page.review && super::fresh(a).is_some() && send_block(a).is_none() {
                a.erp_page.review = false;
                send(a);
            }
        }
    }
}

/// Review opens the list at once when the check is fresh; otherwise it checks first and the list
/// opens by itself when that check ends clean: one press, whatever the state of the check.
fn review_or_check(a: &mut EditorApp) {
    if send_block(a).is_none() {
        a.erp_page.review = true;
    } else if review_block(a).is_none() {
        if !a.erp_page.checking() {
            super::start_check(a);
        }
        a.erp_page.review_next = a.erp_page.checking();
    }
}

#[cfg(feature = "link")]
fn send(a: &mut EditorApp) {
    if crate::project_ui::requant::asks_first(a, crate::project_ui::requant::Again::Call(send)) {
        return;
    }
    crate::link::panel::send(a);
}

#[cfg(not(feature = "link"))]
fn send(_: &mut EditorApp) {}

/// Wrapped text in reading order, also for scripts written from right to left.
pub(crate) fn say(ui: &mut egui::Ui, th: &ddc_ui::Theme, role: Role, text: &str, color: Option<egui::Color32>) {
    if !ddc_ui::rtl::contains_rtl(text) {
        let t = th.rich(role, text);
        ui.label(match color {
            Some(c) => t.color(c),
            None => t,
        });
        return;
    }
    let (font, w) = (th.font(role), ui.available_width());
    let color = color.unwrap_or_else(|| th.c(role.spec().color));
    let shaped = ddc_ui::rtl::display_wrapped(text, ddc_ui::i18n::rtl(), w, |t| {
        ui.fonts(|f| f.layout_no_wrap(t.to_owned(), font.clone(), color).size().x)
    });
    ui.with_layout(egui::Layout::top_down(ddc_ui::i18n::text_align()), |ui| {
        ui.add(egui::Label::new(egui::RichText::new(shaped).font(font).color(color)).extend());
    });
}

fn part(a: &EditorApp, ui: &mut egui::Ui, id: &str, title: &str) -> bool {
    ui_kit::heading_keyed(ui, &format!("erp.page.{id}"), &a.sh.cat.t(title), None)
}

fn head(a: &EditorApp, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let (th, c) = (&a.sh.theme, &a.sh.cat);
    let keys = a.fold_keys(fold::CMD_PROPS);
    dock_ui::head(ui, |ui| {
        ui.label(th.rich(Role::PanelHeader, &c.t("erp_panel.title")));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::shell::panel_fold::chevron(ui, th, c, &keys, "props", None) {
                acts.push(Act::Fold);
            }
            let (label, tip) = (c.t("props.title"), c.t("erp_panel.to_props"));
            let keys = a.fold_keys(super::CMD_PANEL);
            if Button::quiet(&label).small().tooltip(&tip, &keys).show(ui, th).clicked() {
                acts.push(Act::Props);
            }
        });
    });
}

/// First look: what the link gives and how to start. Closed once, closed for good.
fn hello(a: &EditorApp, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let (th, c) = (&a.sh.theme, &a.sh.cat);
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        say(ui, th, Role::BodyStrong, &c.t("erp_panel.hello.title"), None);
        for k in ["erp_panel.hello.one", "erp_panel.hello.two", "erp_panel.hello.three"] {
            ui.add_space(space::XS);
            say(ui, th, Role::Body, &c.t(k), None);
        }
        ui.add_space(space::SM);
        let (label, tip) = (c.t("erp_panel.hello.close"), c.t("erp_panel.hello.close_tip"));
        if Button::secondary(&label).small().tooltip(&tip, "").show(ui, th).clicked() {
            acts.push(Act::HelloClose);
        }
    });
}

#[cfg(feature = "link")]
fn link_part(a: &mut EditorApp, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    if !CAN_SEND {
        note(a, ui, "erp_panel.link.web");
        return;
    }
    crate::link::panel::section(a, ui);
    if crate::link::panel::linked(a) || crate::link::panel::busy(a) {
        return;
    }
    let (label, tip) = (a.sh.cat.t("erp_panel.link.open"), a.sh.cat.t("erp_panel.link.open_tip"));
    if Button::secondary(&label).tooltip(&tip, "").show(ui, &a.sh.theme).clicked() {
        acts.push(Act::OpenLink);
    }
}

#[cfg(not(feature = "link"))]
fn link_part(a: &mut EditorApp, ui: &mut egui::Ui, _: &mut Vec<Act>) {
    note(a, ui, "erp_panel.link.off");
}

fn note(a: &EditorApp, ui: &mut egui::Ui, key: &str) {
    let th = &a.sh.theme;
    say(ui, th, Role::Body, &a.sh.cat.t(key), Some(th.c("text.secondary")));
}

fn ready_part(a: &EditorApp, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let (th, c, p) = (&a.sh.theme, &a.sh.cat, &a.erp_page);
    if let Some(why) = &p.failed {
        say(ui, th, Role::Body, &c.tf("erp_panel.failed", &[("detail", why)]), Some(th.c("error")));
    }
    let stale = p.stale();
    match &p.report {
        None if p.checking() => {}
        None => note(a, ui, "erp_panel.unchecked"),
        Some(r) if r.total == 0 => note(a, ui, "erp_panel.empty"),
        Some(r) => {
            let (n, m) = (r.ready.to_string(), r.total.to_string());
            let text = c.tf("erp_panel.ready", &[("ready", &n), ("total", &m)]);
            say(ui, th, Role::BodyStrong, &text, stale.then(|| th.c("text.secondary")));
            widgets::progress(ui, th, Some(r.ready as f32 / r.total as f32), "");
        }
    }
    if stale {
        say(ui, th, Role::Body, &c.t("erp_panel.stale"), Some(th.c("warning")));
    }
    if p.checking() {
        ui.horizontal(|ui| {
            widgets::surface::spinner(ui, th);
            ui.label(th.rich(Role::Body, &c.t("erp_panel.checking")));
        });
    }
    ui.add_space(space::XS);
    ui.horizontal_wrapped(|ui| {
        let first = p.report.is_none();
        let label = c.t(if first { "erp_panel.check" } else { "erp_panel.check_again" });
        let busy = p.checking().then(|| c.t("erp_panel.checking"));
        let tip = c.t("erp_panel.check_tip");
        if first || stale {
            if ui_kit::primary_click_tip(ui, label, busy.as_deref(), &tip) {
                acts.push(Act::Check);
            }
        } else if busy.is_none() && Button::secondary(&label).tooltip(&tip, "").show(ui, th).clicked() {
            acts.push(Act::Check);
        }
        let open = p.report.as_ref().map(Report::not_ready).unwrap_or_default();
        let (show, tip) = (c.t("erp_panel.show_them"), c.t("erp_panel.show_them_tip"));
        if !open.is_empty() && Button::secondary(&show).tooltip(&tip, "").show(ui, th).clicked() {
            acts.push(Act::Show(open));
        }
    });
    let Some(r) = &p.report else { return };
    lists(a, r, stale, ui, acts);
}

fn lists(a: &EditorApp, r: &Report, stale: bool, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let (th, c, p) = (&a.sh.theme, &a.sh.cat, &a.erp_page);
    let room = ROWS * (p.more + 1);
    if !r.stops.is_empty() {
        ui.add_space(space::SM);
        say(ui, th, Role::Body, &c.plural("erp_panel.stops", r.stops.len() as u64), Some(th.c("error")));
        for (i, f) in r.stops.iter().take(room).enumerate() {
            ui.push_id(("stop", i), |ui| {
                say(ui, th, Role::Body, &crate::ai::ui::logic::finding_text(c, f), None);
                ui.horizontal_wrapped(|ui| {
                    if !f.elements.is_empty() && show_button(a, ui) {
                        acts.push(Act::Show(f.elements.clone()));
                    }
                    if !stale && !matches!(f.fix, Fix::None) {
                        let (label, tip) = (c.t("erp_panel.fix"), c.t("erp_panel.fix_tip"));
                        if Button::secondary(&label).small().tooltip(&tip, "").show(ui, th).clicked() {
                            acts.push(Act::Fix(i));
                        }
                    }
                });
            });
        }
    }
    if !r.lacks.is_empty() {
        ui.add_space(space::SM);
        say(ui, th, Role::Body, &c.plural("erp_panel.lacks", r.lacks.len() as u64), Some(th.c("warning")));
        for (i, l) in r.lacks.iter().take(room).enumerate() {
            let focus = p.focus.as_ref() == Some(&l.el);
            ui.push_id(("lack", i), |ui| {
                let name = ui.add(egui::Label::new(th.rich(Role::Body, &l.name)).truncate());
                let name = ui_kit::user_text_tip(name, &l.name, l.name.as_str());
                if focus {
                    name.scroll_to_me(Some(egui::Align::Center));
                }
                let why = l.lacks.iter().map(|x| c.t(x.key())).collect::<Vec<_>>().join(", ");
                say(ui, th, Role::Caption, &why, Some(th.c("text.secondary")));
                ui.horizontal_wrapped(|ui| {
                    if show_button(a, ui) {
                        acts.push(Act::Show(vec![l.el.clone()]));
                    }
                });
            });
        }
    }
    let hidden = r.stops.len().saturating_sub(room) + r.lacks.len().saturating_sub(room);
    if hidden > 0 {
        say(ui, th, Role::Caption, &c.plural("erp_panel.hidden", hidden as u64), None);
        let (label, tip) = (c.t("erp_panel.more"), c.t("erp_panel.more_tip"));
        if Button::quiet(&label).small().tooltip(&tip, "").show(ui, th).clicked() {
            acts.push(Act::More);
        }
    }
}

fn show_button(a: &EditorApp, ui: &mut egui::Ui) -> bool {
    let (label, tip) = (a.sh.cat.t("erp_panel.show"), a.sh.cat.t("erp_panel.show_tip"));
    Button::secondary(&label).small().tooltip(&tip, "").show(ui, &a.sh.theme).clicked()
}

fn changed_part(a: &EditorApp, ui: &mut egui::Ui) {
    let p: &State = &a.erp_page;
    let Some([added, changed, removed]) = p.changed else {
        note(a, ui, if p.report.is_some() { "erp_panel.changed.none" } else { "erp_panel.changed.unchecked" });
        return;
    };
    ui_kit::props(ui, "erp.changed", |ui| {
        for (k, n) in
            [("erp_panel.changed.added", added), ("erp_panel.changed.changed", changed), ("erp_panel.changed.removed", removed)]
        {
            ui_kit::kv_num(ui, &a.sh.cat.t(k), n.to_string());
        }
    });
}

/// Why nothing can be sent now; `None`: the list of what goes may open.
pub(super) fn send_block(a: &EditorApp) -> Option<String> {
    let (c, p) = (&a.sh.cat, &a.erp_page);
    if p.checking() {
        return Some(c.t("erp_panel.checking"));
    }
    let Some(r) = &p.report else { return Some(c.t("erp_panel.send.check_first")) };
    if p.stale() {
        return Some(c.t("erp_panel.stale"));
    }
    if r.total == 0 {
        return Some(c.t("erp_panel.empty"));
    }
    if !r.stops.is_empty() {
        return Some(c.plural("erp_panel.stops", r.stops.len() as u64));
    }
    link_block(a)
}

/// Why Review is off. A missing, old or running check is not a reason: Review starts it.
pub(super) fn review_block(a: &EditorApp) -> Option<String> {
    let p = &a.erp_page;
    if p.checking() && p.review_next {
        return Some(a.sh.cat.t("erp_panel.checking"));
    }
    if p.checking() || p.report.is_none() || p.stale() {
        return link_block(a);
    }
    send_block(a)
}

#[cfg(feature = "link")]
fn link_block(a: &EditorApp) -> Option<String> {
    crate::link::panel::blocked(a)
}

#[cfg(not(feature = "link"))]
fn link_block(a: &EditorApp) -> Option<String> {
    Some(a.sh.cat.t("erp_panel.link.off"))
}

fn send_part(a: &mut EditorApp, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    if !CAN_SEND {
        note(a, ui, "erp_panel.send.elsewhere");
        note(a, ui, "erp_panel.prices");
        return;
    }
    if a.erp_page.review && send_block(a).is_some() {
        // the model or the connection changed under the open list
        acts.push(Act::Back);
    }
    if a.erp_page.review {
        review(a, ui, acts);
    } else {
        let label = a.sh.cat.t("erp_panel.review");
        let tip = a.sh.cat.t("erp_panel.review_tip");
        let why = review_block(a);
        if ui_kit::primary_click_tip(ui, label, why.as_deref(), &tip) {
            acts.push(Act::Review);
        }
        if let Some(w) = &why {
            let th = &a.sh.theme;
            say(ui, th, Role::Caption, w, Some(th.c("text.secondary")));
        }
    }
    note(a, ui, "erp_panel.prices");
}

/// Exactly what goes. The second press sends it.
fn review(a: &mut EditorApp, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    let Some(r) = &a.erp_page.report else { return };
    let without = |l: Lack| r.lacks.iter().filter(|x| x.lacks.contains(&l)).count();
    let c = &a.sh.cat;
    let th = &a.sh.theme;
    say(ui, th, Role::BodyStrong, &c.t("erp_panel.goes"), None);
    ui_kit::props(ui, "erp.goes", |ui| {
        ui_kit::kv_num(ui, &c.t("erp_panel.goes.elements"), r.total.to_string());
        for l in [Lack::Quantity, Lack::Material, Lack::Code] {
            let n = without(l);
            if n > 0 {
                ui_kit::kv_num(ui, &c.t(l.key()), n.to_string());
            }
        }
    });
    for k in ["erp_panel.goes.table", "erp_panel.goes.model", "erp_panel.goes.diff"] {
        say(ui, th, Role::Body, &c.t(k), None);
    }
    ui.add_space(space::SM);
    message_field(a, ui);
    ui.add_space(space::SM);
    let (send, send_tip) = (a.sh.cat.t("erp.publish"), a.sh.cat.t("erp_panel.send_tip"));
    let (back, back_tip) = (a.sh.cat.t("erp_panel.back"), a.sh.cat.t("erp_panel.back_tip"));
    ui.horizontal_wrapped(|ui| {
        if ui_kit::primary_click_tip(ui, send, None, &send_tip) {
            acts.push(Act::Send);
        }
        if Button::quiet(&back).tooltip(&back_tip, "").show(ui, &a.sh.theme).clicked() {
            acts.push(Act::Back);
        }
    });
}

#[cfg(feature = "link")]
fn message_field(a: &mut EditorApp, ui: &mut egui::Ui) {
    let hint = a.sh.cat.t("erp.message.hint");
    let text = crate::link::panel::message(a);
    ui.add(egui::TextEdit::singleline(text).hint_text(ddc_ui::rtl::display(&hint).into_owned()).desired_width(f32::INFINITY));
}

#[cfg(not(feature = "link"))]
fn message_field(_: &mut EditorApp, _: &mut egui::Ui) {}
