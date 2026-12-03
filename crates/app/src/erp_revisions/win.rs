// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The part of the ERP page: the revisions, the picked one, its added, changed and removed
//! elements with the colours of the legend, and the steps through them.

use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Button, Cell, Column, RowState, Table};
use egui::{self, Ui};

use super::fetch::{RevStatus, Revision};
use super::{class_text, State, CLASSES};
use crate::erp_panel::page::say;
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// Lines of the table on screen before it scrolls.
const ROWS: f32 = 10.0;
/// Room of a table cell beside its text.
const CELL_PAD: f32 = 28.0;
const SWATCH: f32 = 10.0;

enum Act {
    Ask(Option<Revision>),
    Pick(usize),
    Revision(String),
    Filter,
    Tint,
    Show,
}

/// A button that says why it is off.
fn button(ui: &mut Ui, a: &EditorApp, label: &str, tip: &str, off: Option<&str>) -> bool {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let (label, tip) = (c.t(label), c.t(tip));
    let r = ui.add_enabled_ui(off.is_none(), |ui| {
        Button::secondary(&label)
            .small()
            .tooltip(&tip, "")
            .show(ui, th)
    });
    match off {
        Some(why) => {
            r.inner.on_disabled_hover_text(c.t(why));
            false
        }
        None => r.inner.clicked(),
    }
}

fn text_width(ui: &Ui, text: &str, font: egui::FontId) -> f32 {
    let text = ddc_ui::rtl::display(text).into_owned();
    let g = ui
        .painter()
        .layout_no_wrap(text, font, egui::Color32::PLACEHOLDER);
    g.size().x
}

/// A time as people read it; the zone stays visible.
fn time_text(at: &str) -> String {
    let (day, rest) = at.split_at_checked(10).unwrap_or((at, ""));
    let zone = match rest.get(9..) {
        Some(z) => z.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit()),
        None => "",
    };
    let zone = if zone.eq_ignore_ascii_case("z") {
        "UTC"
    } else {
        zone
    };
    match rest.get(1..6) {
        Some(hm) => format!("{day} {hm} {zone}").trim_end().to_string(),
        None => at.to_string(),
    }
}

fn rev_label(a: &EditorApp, r: &Revision) -> String {
    let c = &a.sh.cat;
    let word = match r.status {
        RevStatus::Shared => "erp_revs.rev.shared",
        RevStatus::Published => "erp_revs.rev.published",
        RevStatus::Rejected => "erp_revs.rev.rejected",
        RevStatus::Archived => "erp_revs.rev.archived",
    };
    let (n, at) = (r.number.to_string(), time_text(&r.created_at));
    let args = [("n", n.as_str()), ("state", &c.t(word)), ("at", &at)];
    c.tf("erp_revs.rev.line", &args)
}

fn note(ui: &mut Ui, a: &EditorApp, text: &str) {
    let th = &a.sh.theme;
    say(ui, th, Role::Body, text, Some(th.sem().text_secondary));
}

fn head(ui: &mut Ui, a: &EditorApp, s: &State, acts: &mut Vec<Act>) {
    let c = &a.sh.cat;
    let busy = s.job.is_some().then_some("erp_revs.busy");
    if button(ui, a, "erp_revs.ask", "erp_revs.ask_tip", busy) {
        acts.push(Act::Ask(None));
    }
    if let Some(b) = busy {
        note(ui, a, &c.t(b));
    } else if let Some(e) = &s.failed {
        let th = &a.sh.theme;
        let text = c.tf("erp_revs.failed", &[("e", e)]);
        say(ui, th, Role::Body, &text, Some(th.c("error")));
    } else if s.revisions.is_empty() {
        let text = match s.read {
            true => "erp_revs.nothing",
            false => "erp_revs.empty",
        };
        note(ui, a, &c.t(text));
    }
}

fn picker(ui: &mut Ui, a: &EditorApp, s: &State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let names: Vec<String> = s.revisions.iter().map(|r| rev_label(a, r)).collect();
    let items: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut ids = s.revisions.iter().map(|r| Some(&r.revision_id));
    let mut sel = ids.position(|i| i == s.revision.as_ref()).unwrap_or(0);
    let w = ui.available_width();
    let r = widgets::dropdown(ui, th, "ddc.erp_revs.rev", &mut sel, &items, Some(w));
    if r.changed() {
        acts.push(Act::Revision(s.revisions[sel].revision_id.clone()));
    }
    r.on_hover_text(c.t("erp_revs.rev.tip"));
    let Some(r) = s.revision() else { return };
    if let Some(t) = &r.message {
        note(ui, a, t);
    }
    if r.added.is_none() && !s.without.contains(&r.revision_id) {
        let busy = s.job.is_some().then_some("erp_revs.busy");
        if button(ui, a, "erp_revs.ask_diff", "erp_revs.ask_diff_tip", busy) {
            acts.push(Act::Ask(Some(r.clone())));
        }
    }
}

/// Draws one piece of a wrapped row: it goes to the next line as a whole and is not cut.
fn whole(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui)) {
    let size = egui::vec2(w.min(ui.max_rect().width()), ui.spacing().interact_size.y);
    let lay = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, lay, add);
}

/// The kinds of change with their colours and counts; a tick taken off hides a kind everywhere.
fn filter(ui: &mut Ui, a: &EditorApp, s: &mut State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    ui.horizontal_wrapped(|ui| {
        for (i, class) in CLASSES.iter().enumerate() {
            let text = format!("{} ({})", class_text(i, c), s.shown.counts[i]);
            let w = SWATCH + ui.spacing().item_spacing.x + widgets::checkbox_width(ui, th, &text);
            whole(ui, w, |ui| {
                let (r, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(SWATCH), egui::Sense::hover());
                let [_, red, green, blue] = class.2.to_be_bytes();
                let color = egui::Color32::from_rgb(red, green, blue); // design-lint: data
                ui.painter().rect_filled(r, th.radius("sm"), color);
                let mut on = !s.off[i];
                if widgets::checkbox(ui, th, &mut on, &text).changed() {
                    s.off[i] = !on;
                    acts.push(Act::Filter);
                }
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        let mut sw = |ui: &mut Ui, on: &mut bool, name: &str, tip: &str| {
            let name = c.t(name);
            // a switch is wider than a tick
            let w = widgets::checkbox_width(ui, th, &name) + space::XL;
            whole(ui, w, |ui| {
                let r = widgets::toggle(ui, th, on, &name);
                if r.changed() {
                    acts.push(Act::Tint);
                }
                r.on_hover_text(c.t(tip));
            });
        };
        sw(ui, &mut s.tint, "erp_revs.tint", "erp_revs.tint_tip");
        sw(ui, &mut s.only, "erp_revs.only", "erp_revs.only_tip");
    });
}

fn table(ui: &mut Ui, a: &EditorApp, s: &mut State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let lines = s.lines();
    let all = lines.as_deref().unwrap_or_default();
    let n = s.shown.visible.len();
    if n == 0 {
        let text = match (lines.is_some(), all.is_empty()) {
            (false, _) if s.revision.as_ref().is_some_and(|r| s.without.contains(r)) => {
                "erp_revs.without"
            }
            (false, _) => "erp_revs.untold",
            (true, true) => "erp_revs.none",
            (true, false) => "erp_revs.hidden",
        };
        note(ui, a, &c.t(text));
        return;
    }
    let titles = [c.t("erp_revs.col.state"), c.t("erp_revs.col.element")];
    let mut state_w = text_width(ui, &titles[0], th.font(Role::TableHeader));
    for i in 0..CLASSES.len() {
        state_w = state_w.max(text_width(ui, &class_text(i, c), th.font(Role::TableCell)));
    }
    let cols = [
        Column::text(&titles[0])
            .fixed(state_w + CELL_PAD)
            .sortable(false),
        Column::text(&titles[1]).fill(1.0).sortable(false),
    ];
    let pick = s.pick;
    let scroll = std::mem::take(&mut s.reveal).then_some(pick).flatten();
    let out = Table::new("ddc.erp_revs.lines", &cols, n)
        .max_height(th.d().row * ROWS)
        .scroll_to(scroll)
        .show(
            ui,
            th,
            &mut None,
            |r| match pick == Some(r) {
                true => RowState::Selected,
                false => RowState::Normal,
            },
            |r, col| {
                let l = &all[s.shown.visible[r]];
                let [_, red, green, blue] = CLASSES[l.class].2.to_be_bytes();
                match col {
                    0 => Cell::text(class_text(l.class, c))
                        .with_edge(Some(egui::Color32::from_rgb(red, green, blue))), // design-lint: data
                    _ => Cell::text(l.key.clone()),
                }
            },
        );
    if let Some(r) = out.clicked {
        acts.push(Act::Pick(r));
    }
    if let Some(d) = out.moved {
        let to = pick.map_or(0, |p| p.saturating_add_signed(d).min(n - 1));
        s.reveal = true;
        acts.push(Act::Pick(to));
    }
    if out.activated || out.double_clicked.is_some() {
        acts.push(Act::Show);
    }
    steps(ui, a, s, n, acts);
}

fn steps(ui: &mut Ui, a: &EditorApp, s: &mut State, n: usize, acts: &mut Vec<Act>) {
    let picked = s.picked();
    let present = s.present(&a.ed);
    let gone = picked.as_ref().filter(|l| !present.contains_key(&l.key));
    ui.add_space(space::SM);
    ui.horizontal_wrapped(|ui| {
        let first = (s.pick == Some(0)).then_some("erp_revs.step_end");
        if button(ui, a, "erp_revs.prev", "erp_revs.prev_tip", first) {
            acts.push(Act::Pick(s.pick.map_or(0, |p| p.saturating_sub(1))));
            s.reveal = true;
        }
        let end = (s.pick == Some(n - 1)).then_some("erp_revs.step_end");
        if button(ui, a, "erp_revs.next", "erp_revs.next_tip", end) {
            acts.push(Act::Pick(s.pick.map_or(0, |p| (p + 1).min(n - 1))));
            s.reveal = true;
        }
        let why = match (&picked, gone) {
            (None, _) => Some("erp_revs.pick_first"),
            (_, Some(_)) => Some("erp_revs.not_here"),
            _ => None,
        };
        if button(ui, a, "erp_revs.show", "erp_revs.show_tip", why) {
            acts.push(Act::Show);
        }
    });
    if gone.is_some() {
        note(ui, a, &a.sh.cat.t("erp_revs.not_here"));
    }
}

fn run(a: &mut EditorApp, s: &mut State, act: Act) {
    match act {
        Act::Ask(of) => super::ask_erp(a, s, of),
        Act::Pick(i) => s.pick = Some(i),
        Act::Revision(id) => {
            s.revision = Some(id);
            s.touch();
            super::retint(a, s);
        }
        Act::Filter => {
            s.touch();
            super::retint(a, s);
        }
        Act::Tint => super::retint(a, s),
        Act::Show => {
            if let Some(l) = s.picked() {
                super::show(a, s, &[l.key]);
            }
        }
    }
}

/// Draws nothing for a model that did not come from an ERP, or with the link off.
pub(super) fn section(ui: &mut Ui, a: &mut EditorApp) {
    let mut s = std::mem::take(&mut a.erp_revs);
    if super::linked(a, &s) {
        let title = a.sh.cat.t("erp_revs.title");
        if kit::heading_keyed(ui, "erp.page.revisions", &title, None) {
            let mut acts = vec![];
            s.refresh();
            head(ui, a, &s, &mut acts);
            if !s.revisions.is_empty() {
                ui.add_space(space::SM);
                picker(ui, a, &s, &mut acts);
                if s.shown.counts.iter().any(|n| *n > 0) || s.tint || s.only {
                    filter(ui, a, &mut s, &mut acts);
                }
                table(ui, a, &mut s, &mut acts);
            }
            for act in acts {
                run(a, &mut s, act);
            }
        }
    }
    a.erp_revs = s;
}
