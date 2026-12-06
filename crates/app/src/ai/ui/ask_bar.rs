// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! At the top of the dialog: how much the assistant asks, in one click. Three pills with a hint
//! each, and a pin that keeps the level for this project only. Where the pills do not fit, one
//! menu button holds the same choices; the floating card keeps that button beside the composer.

use super::kit::space;
use super::Action;
use crate::ai::ask_level::AskLevel;
use ddc_ui::icons::IconCache;
use ddc_ui::widgets;
use egui::Ui;

/// The row. `user` is the person's own level, `project` the open project's override.
pub(super) fn row(
    ui: &mut Ui,
    th: &ddc_ui::Theme,
    cat: &ddc_ui::Catalog,
    icons: &mut IconCache,
    user: AskLevel,
    project: Option<AskLevel>,
    acts: &mut Vec<Action>,
) {
    row_in(ui, th, cat, icons, user, project, acts, ddc_ui::i18n::rtl());
}

/// `row` in a given reading direction.
#[allow(clippy::too_many_arguments)]
fn row_in(
    ui: &mut Ui,
    th: &ddc_ui::Theme,
    cat: &ddc_ui::Catalog,
    icons: &mut IconCache,
    user: AskLevel,
    project: Option<AskLevel>,
    acts: &mut Vec<Action>,
    rtl: bool,
) {
    let level = project.unwrap_or(user);
    let names: Vec<String> = AskLevel::ALL.iter().map(|l| cat.t(l.label_key())).collect();
    let tips: Vec<String> = AskLevel::ALL.iter().map(|l| cat.t(l.tip_key())).collect();
    let sel = AskLevel::ALL.iter().position(|l| *l == level).unwrap_or(1);
    let gutter = ui.spacing().scroll.allocated_width();
    let pin_w = th.d().control + 4.0 + ui.spacing().item_spacing.x;
    let room = ui.available_width() - gutter - pin_w;
    let font = th.font(ddc_ui::theme::Role::Label);
    let words: f32 = names
        .iter()
        .map(|n| {
            let t = ddc_ui::rtl::display(n).into_owned();
            ui.painter().layout_no_wrap(t, font.clone(), th.c("text.primary")).size().x
        })
        .sum();
    // the pills' tightest padding, as `segmented` draws them
    let least = words + 2.0 * space::XS * names.len() as f32 + 2.0 * space::XXS;
    let size = egui::vec2(ui.available_width() - gutter, ui.spacing().interact_size.y);
    let dir = if rtl {
        egui::Layout::right_to_left(egui::Align::Center)
    } else {
        egui::Layout::left_to_right(egui::Align::Center)
    };
    ui.allocate_ui_with_layout(size, dir, |ui| {
        let picked = if least <= room {
            // the pills widen their padding to the room they see: leave the pin its place
            ui.allocate_ui_with_layout(egui::vec2(room, size.y), dir, |ui| pills(ui, th, &names, &tips, sel, rtl)).inner
        } else {
            menu(ui, th, icons, &names, &tips, sel, room, rtl)
        };
        if let Some(i) = picked.filter(|i| *i != sel) {
            acts.push(Action::AskLevel(AskLevel::ALL[i]));
        }
        let (key, on) = match project {
            Some(_) => ("ai.ask.project_on", true),
            None => ("ai.ask.project_off", false),
        };
        let pin = widgets::icon_button(ui, icons, th, "pin", on, &cat.t(key));
        #[cfg(test)]
        PIN_AT.with(|c| c.set(pin.rect));
        if pin.clicked() {
            acts.push(Action::AskProject(!on));
        }
    });
    ui.add_space(space::XS);
}

/// The three pills, the first where reading starts; each says on hover what changes.
fn pills(ui: &mut Ui, th: &ddc_ui::Theme, names: &[String], tips: &[String], sel: usize, rtl: bool) -> Option<usize> {
    let n = names.len();
    let turn = |i: usize| if rtl { n - 1 - i } else { i };
    let order: Vec<&str> = (0..n).map(|i| names[turn(i)].as_str()).collect();
    let picked = widgets::segmented(ui, th, &order, turn(sel)).map(turn);
    for (i, name) in order.iter().enumerate() {
        // the id `segmented` gives each pill
        if let Some(r) = ui.ctx().read_response(ui.id().with(("seg", *name))) {
            hint(r, &tips[turn(i)], rtl);
        }
    }
    picked
}

/// The floating card's form, beside the composer's buttons: one button with the current level,
/// its menu holding the levels and the project pin. The card has no height to spare for a row.
#[allow(clippy::too_many_arguments)]
pub(super) fn compact(
    ui: &mut Ui,
    th: &ddc_ui::Theme,
    cat: &ddc_ui::Catalog,
    icons: &mut IconCache,
    user: AskLevel,
    project: Option<AskLevel>,
    room: f32,
    acts: &mut Vec<Action>,
) {
    let level = project.unwrap_or(user);
    let names: Vec<String> = AskLevel::ALL.iter().map(|l| cat.t(l.label_key())).collect();
    let tips: Vec<String> = AskLevel::ALL.iter().map(|l| cat.t(l.tip_key())).collect();
    let sel = AskLevel::ALL.iter().position(|l| *l == level).unwrap_or(1);
    let rtl = ddc_ui::i18n::rtl();
    let r = super::kit::name_menu(ui, th, icons, &names[sel], room.max(space::XL));
    let r = hint(r, &tips[sel], rtl);
    egui::Popup::menu(&r).show(|ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            for (i, n) in names.iter().enumerate() {
                let n = ddc_ui::rtl::display(n);
                let b = if i == sel { super::kit::Button::secondary(&n) } else { super::kit::Button::quiet(&n) };
                if b.tooltip(&tips[i], "").show(ui, th).clicked() && i != sel {
                    acts.push(Action::AskLevel(AskLevel::ALL[i]));
                }
            }
            ui.separator();
            let key = if project.is_some() { "ai.ask.project_on" } else { "ai.ask.project_off" };
            let pin = ddc_ui::rtl::display(&cat.t(key)).into_owned();
            if super::kit::Button::quiet(&pin).show(ui, th).clicked() {
                acts.push(Action::AskProject(project.is_none()));
            }
        });
    });
}

/// One button with the current level; its menu lists the levels with their hints.
fn menu(
    ui: &mut Ui,
    th: &ddc_ui::Theme,
    icons: &mut IconCache,
    names: &[String],
    tips: &[String],
    sel: usize,
    room: f32,
    rtl: bool,
) -> Option<usize> {
    let r = super::kit::name_menu(ui, th, icons, &names[sel], room.max(space::XL));
    let r = hint(r, &tips[sel], rtl);
    let mut picked = None;
    egui::Popup::menu(&r).show(|ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            for (i, n) in names.iter().enumerate() {
                let n = ddc_ui::rtl::display(n);
                let b = if i == sel { super::kit::Button::secondary(&n) } else { super::kit::Button::quiet(&n) };
                if b.tooltip(&tips[i], "").show(ui, th).clicked() {
                    picked = Some(i);
                }
            }
        });
    });
    picked
}

/// A level's hint. Right-to-left text is cut into lines first and each line is then ordered for
/// drawing: wrapping text already ordered would scramble the reading order.
fn hint(r: egui::Response, tip: &str, rtl: bool) -> egui::Response {
    if !ddc_ui::rtl::contains_rtl(tip) {
        return r.on_hover_text(tip);
    }
    let lines = hint_lines(&r.ctx, tip, rtl);
    r.on_hover_ui(|ui| {
        let align = if rtl { egui::Align::Max } else { egui::Align::Min };
        ui.with_layout(egui::Layout::top_down(align), |ui| {
            for l in lines.lines() {
                ui.add(egui::Label::new(l).wrap_mode(egui::TextWrapMode::Extend));
            }
        });
    })
}

/// `tip` as drawn lines no wider than a tooltip.
fn hint_lines(ctx: &egui::Context, tip: &str, rtl: bool) -> String {
    let style = ctx.style();
    let font = egui::TextStyle::Body.resolve(&style);
    let w = |s: &str| ctx.fonts(|f| f.layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::PLACEHOLDER).size().x);
    ddc_ui::rtl::display_wrapped(tip, rtl, style.spacing.tooltip_width, w)
}

#[cfg(test)]
thread_local! {
    /// Where the last frame drew the pin.
    static PIN_AT: std::cell::Cell<egui::Rect> = const { std::cell::Cell::new(egui::Rect::NOTHING) };
}

#[cfg(test)]
#[path = "ask_bar_tests.rs"]
mod tests;
