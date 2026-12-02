// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The card of the assistant's `ask_user`: the question, one button per option, a field for
//! an own answer and, unless the question forbids it, Skip.

use super::kit::{self, space, Button};
use super::{Action, Cx, Facts};
use crate::ai::ask_tool::AskAnswer;
use ddc_ui::theme::Role;
use egui::{self, RichText, Ui};

pub fn card(ui: &mut Ui, cx: &Cx<'_>, f: &Facts, acts: &mut Vec<Action>) {
    let Some(q) = &f.ask else { return };
    let (th, cat) = (cx.th, cx.cat);
    let typed = egui::Id::new("ddc.ai.ask_text");
    kit::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(cat.t("ai.ask.title"))
                .font(th.font(Role::BodyStrong))
                .color(th.c("text.secondary")),
        );
        ui.add(
            egui::Label::new(
                RichText::new(&q.question).font(th.font(Role::Body)).color(th.c("text.primary")),
            )
            .wrap(),
        );
        ui.add_space(space::XS);
        ui.horizontal_wrapped(|ui| {
            for o in &q.options {
                if Button::secondary(o).show(ui, th).clicked() {
                    acts.push(Action::AnswerAsk(AskAnswer::Text(o.clone())));
                }
            }
        });
        ui.add_space(space::XS);
        let mut text: String = ui.data_mut(|d| d.get_temp(typed)).unwrap_or_default();
        let r = ui.add(
            egui::TextEdit::singleline(&mut text)
                .hint_text(cat.t("ai.ask.other"))
                .desired_width(ui.available_width()),
        );
        ui.data_mut(|d| d.insert_temp(typed, text.clone()));
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let sent = !text.trim().is_empty()
            && (enter || Button::primary(&cat.t("ai.ask.send")).show(ui, th).clicked());
        if sent {
            ui.data_mut(|d| d.insert_temp(typed, String::new()));
            acts.push(Action::AnswerAsk(AskAnswer::Text(text.trim().to_string())));
        }
        if q.allow_skip {
            ui.add_space(space::XS);
            ui.horizontal_wrapped(|ui| {
                if Button::secondary(&cat.t("ai.ask.skip")).show(ui, th).clicked() {
                    acts.push(Action::AnswerAsk(AskAnswer::Skip));
                }
                if let Some(d) = q.default.as_deref().filter(|d| !d.is_empty()) {
                    let note = cat.tf("ai.ask.skip_uses", &[("value", d)]);
                    kit::caption(ui, th, &note);
                }
            });
        }
    });
}
