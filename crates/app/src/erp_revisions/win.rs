// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The part of the ERP page: the revisions, the picked one, its added, changed and removed
//! elements with the colours of the legend, and the steps through them.

use crate::off_why::Why as _;
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Button, Cell, Column, RowState, Table};
use egui::{self, Ui};

use super::fetch::{dec, Cost, RevStatus, Revision};
use super::{class_text, State, CLASSES};
use crate::erp_panel::page::say;
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// Lines of the table on screen before it scrolls.
const ROWS: f32 = 10.0;
/// Room of a table cell beside its text.
const CELL_PAD: f32 = 28.0;
const SWATCH: f32 = 10.0;

pub(super) enum Act {
    Ask(Option<Revision>),
    Pick(usize),
    Revision(String),
    Filter,
    Tint,
    Show,
    CostPick(usize),
    ShowKeys(Vec<String>),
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
            r.inner.why_hover(c.t(why));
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
pub(crate) fn time_text(at: &str) -> String {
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
    let n = r.number.to_string();
    let args = [("n", n.as_str()), ("state", &c.t(word))];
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
    note(ui, a, &time_text(&r.created_at));
    if let Some(t) = &r.message {
        note(ui, a, t);
    }
    if r.added.is_none() && !s.without.contains(&r.revision_id) {
        let busy = s.job.is_some().then_some("erp_revs.busy");
        if button(ui, a, "erp_revs.ask_diff", "erp_revs.ask_diff_tip", busy) {
            acts.push(Act::Ask(Some(r.clone())));
        }
    }
    if let Some(c) = &r.cost {
        cost(ui, a, s, c, acts);
    }
}

/// A decimal of the ERP in the style of the language; a change carries its sign.
fn money(a: &EditorApp, v: &str, signed: bool) -> String {
    let v = dec(v);
    let t = crate::units::fmt_num_lang(v.abs(), 2, a.sh.cat.lang);
    // a change that rounds to zero carries no sign
    let shown = t.chars().any(|c| c.is_ascii_digit() && c != '0');
    match (signed, v) {
        (true, v) if v > 0.0 && shown => format!("+{t}"),
        (_, v) if v < 0.0 && shown => format!("\u{2212}{t}"),
        _ => t,
    }
}

/// The estimate after each other revision already asked, beside this one: variants side by side.
fn variants(ui: &mut Ui, a: &EditorApp, s: &State, this: &str, after: f64) {
    let c = &a.sh.cat;
    for r in s.revisions.iter().filter(|r| r.revision_id != this) {
        let Some(Cost::Told(i)) = &r.cost else { continue };
        let Some(t) = i.totals.as_ref().filter(|_| i.estimate) else { continue };
        let diff = format!("{:.4}", dec(&t.after) - after);
        let (n, total, diff) = (r.number.to_string(), money(a, &t.after, false), money(a, &diff, true));
        let args = [("n", n.as_str()), ("after", total.as_str()), ("delta", diff.as_str())];
        note(ui, a, &c.tf("erp_revs.cost.variant", &args));
    }
}

/// What the revision does to the estimate in the ERP: totals, then the positions it touches.
fn cost(ui: &mut Ui, a: &EditorApp, s: &State, cost: &Cost, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    ui.add_space(space::SM);
    say(ui, th, Role::Body, &c.t("erp_revs.cost.title"), None);
    let i = match cost {
        Cost::NoRoute => return note(ui, a, &c.t("erp_revs.cost.no_route")),
        Cost::Failed(e) => {
            let text = c.tf("erp_revs.failed", &[("e", e)]);
            return say(ui, th, Role::Body, &text, Some(th.c("error")));
        }
        Cost::Told(i) => i,
    };
    let Some(t) = i.totals.as_ref().filter(|_| i.estimate) else {
        return note(ui, a, &c.t("erp_revs.cost.no_estimate"));
    };
    let (now, after, delta) = (money(a, &t.current, false), money(a, &t.after, false), money(a, &t.delta, true));
    let args = [("now", now.as_str()), ("after", after.as_str()), ("delta", delta.as_str())];
    say(ui, th, Role::Body, &c.tf("erp_revs.cost.total", &args), None);
    if t.unpriced_positions > 0 {
        let n = t.unpriced_positions.to_string();
        let text = c.tf("erp_revs.cost.unpriced", &[("n", n.as_str())]);
        say(ui, th, Role::Body, &text, Some(th.c("warning")));
    }
    variants(ui, a, s, &i.revision_id, dec(&t.after));
    note(ui, a, &c.t("erp_revs.cost.hint"));
    let n = i.rows.len();
    if n == 0 {
        return note(ui, a, &c.t("erp_revs.cost.none"));
    }
    let titles = [c.t("erp_revs.cost.col.position"), c.t("erp_revs.cost.col.cost")];
    let value = |p: &ddc_link::ImpactRow| match p.unpriced() {
        true => c.t("erp_revs.cost.no_price"),
        false => money(a, &p.cost_delta, true),
    };
    let mut cost_w = text_width(ui, &titles[1], th.font(Role::TableHeader));
    for p in &i.rows {
        cost_w = cost_w.max(text_width(ui, &value(p), th.font(Role::TableCell)));
    }
    let cols = [
        Column::text(&titles[0]).fill(1.0).sortable(false),
        Column::text(&titles[1]).fixed(cost_w + CELL_PAD).sortable(false),
    ];
    let pick = s.cost_pick;
    let out = Table::new("ddc.erp_revs.cost", &cols, n)
        .max_height(th.d().row * ROWS)
        .show(
            ui,
            th,
            &mut None,
            |r| match pick == Some(r) {
                true => RowState::Selected,
                false => RowState::Normal,
            },
            |r, col| {
                let p = &i.rows[r];
                match col {
                    0 => {
                        let name = match p.ordinal.as_deref().filter(|o| !o.is_empty()) {
                            Some(o) => format!("{o} {}", p.label),
                            None => p.label.clone(),
                        };
                        Cell::text(name)
                    }
                    _ => Cell::text(value(p)),
                }
            },
        );
    if let Some(r) = out.clicked {
        acts.push(Act::CostPick(r));
    }
    if let Some(d) = out.moved {
        acts.push(Act::CostPick(pick.map_or(0, |p| p.saturating_add_signed(d).min(n - 1))));
    }
    let keys = |r: usize| {
        let e = &i.rows[r].elements;
        e.added.iter().chain(&e.removed).cloned().collect::<Vec<String>>()
    };
    // the whole name and the quantity of the picked position, which the table may cut
    if let Some(p) = pick.and_then(|r| i.rows.get(r)) {
        let (q, rate) = (money(a, &p.quantity_delta, true), money(a, &p.unit_rate, false));
        let args = [("name", p.label.as_str()), ("qty", q.as_str()), ("unit", p.unit.as_str()), ("rate", rate.as_str())];
        note(ui, a, &c.tf("erp_revs.cost.line", &args));
    }
    let present = s.present.as_ref().map(|(_, p)| p.clone());
    let picked = pick.filter(|&r| r < n).map(keys);
    let here = |k: &[String]| present.as_ref().is_some_and(|p| k.iter().any(|k| p.contains_key(k)));
    let why = match &picked {
        None => Some("erp_revs.pick_first"),
        Some(k) if !here(k) => Some("erp_revs.cost.not_here"),
        _ => None,
    };
    if button(ui, a, "erp_revs.show", "erp_revs.cost.show_tip", why) || out.activated && why.is_none() {
        acts.push(Act::ShowKeys(picked.unwrap_or_default()));
    } else if let Some(k) = out.double_clicked.map(keys).filter(|k| here(k)) {
        acts.push(Act::ShowKeys(k));
    }
    if why == Some("erp_revs.cost.not_here") {
        note(ui, a, &c.t("erp_revs.cost.not_here"));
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
    });
    let why = match (&picked, gone) {
        (None, _) => Some("erp_revs.pick_first"),
        (_, Some(_)) => Some("erp_revs.not_here"),
        _ => None,
    };
    if button(ui, a, "erp_revs.show", "erp_revs.show_tip", why) {
        acts.push(Act::Show);
    }
    if gone.is_some() {
        note(ui, a, &a.sh.cat.t("erp_revs.not_here"));
    }
}

pub(super) fn run(a: &mut EditorApp, s: &mut State, act: Act) {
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
        Act::CostPick(i) => s.cost_pick = Some(i),
        Act::ShowKeys(keys) => super::show(a, s, &keys),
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
            // the estimate lines name elements by key
            if s.revision().is_some_and(|r| r.cost.is_some()) {
                s.present(&a.ed);
            }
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
