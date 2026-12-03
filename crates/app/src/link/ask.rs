// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one question before any connection to an ERP: the server address and what the connection
//! does. Asking contacts nobody; only the answer "yes" runs what was asked for.

use ddc_ui::notify::Level;
use ddc_ui::theme::Role;
use ddc_ui::widgets::Button;

use crate::erp_panel::page::say;
use crate::shell::EditorApp;

type Act = Box<dyn FnOnce(&mut EditorApp)>;

pub(super) struct Ask {
    address: String,
    what: &'static str,
    /// The connection keeps the project lock alive: the question says so.
    holds: bool,
    then: Act,
    no: Act,
}

/// Asks before a connection to `address` (shown as it is). `what`: text key of the sentence on
/// what the connection does. `then` runs once, after "yes". False: another question is open.
pub fn before_connect(a: &mut EditorApp, address: &str, what: &'static str, then: impl FnOnce(&mut EditorApp) + 'static) -> bool {
    put(a, address, what, false, Box::new(then), Box::new(say_no))
}

pub(super) fn say_no(a: &mut EditorApp) {
    let t = a.sh.cat.t("erp_ask.no");
    a.sh.toasts.push(Level::Info, t, None);
}

pub(super) fn put(a: &mut EditorApp, address: &str, what: &'static str, holds: bool, then: Act, no: Act) -> bool {
    // an open question stays: a press meant for its address must not land on another
    if a.erp.ask.is_some() {
        let t = a.sh.cat.t("erp.busy");
        a.sh.toasts.push(Level::Info, t, None);
        return false;
    }
    a.erp.ask = Some(Ask { address: address.to_string(), what, holds, then, no });
    true
}

/// The address of the open question.
pub fn asked(a: &EditorApp) -> Option<&str> {
    a.erp.ask.as_ref().map(|q| q.address.as_str())
}

/// What the two buttons do.
pub fn answer(a: &mut EditorApp, yes: bool) {
    let Some(q) = a.erp.ask.take() else { return };
    if yes {
        (q.then)(a)
    } else {
        (q.no)(a)
    }
}

pub(super) fn window(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(q) = &a.erp.ask else { return };
    let c = &a.sh.cat;
    let th = ddc_ui::theme::of(ctx);
    let (mut yes, mut no) = (false, false);
    let r = crate::ui_kit::modal_dialog("erp.consent", ctx, |ui| {
        ui.set_width(440.0);
        ui.heading(ddc_ui::rtl::display(&c.t("erp.consent.title")).into_owned());
        ui.add_space(ddc_ui::sem::space::SM);
        say(ui, &th, Role::Caption, &c.t("erp_ask.address"), Some(th.c("text.secondary")));
        ui.add(egui::Label::new(egui::RichText::new(&q.address).monospace().strong()).wrap());
        ui.add_space(ddc_ui::sem::space::SM);
        say(ui, &th, Role::Body, &c.t(q.what), Some(th.c("text.secondary")));
        if q.holds {
            ui.add_space(ddc_ui::sem::space::SM);
            say(ui, &th, Role::Body, &c.t("erp_ask.beat"), Some(th.c("text.secondary")));
        }
        ui.add_space(ddc_ui::sem::space::MD);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Enter does not answer: the address is to be read first
            yes = Button::primary(&c.t("erp.consent.yes")).show(ui, &th).on_hover_text(&q.address).clicked();
            no = crate::ui_kit::cancel_button(ui, c.t("erp.consent.no")).clicked();
        });
    });
    if yes {
        answer(a, true);
    } else if no || r.should_close() {
        answer(a, false);
    }
}
