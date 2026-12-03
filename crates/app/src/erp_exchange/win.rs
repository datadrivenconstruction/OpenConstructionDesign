// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The answer list: what came back, which view of it, the states as a filter with the colours
//! of the legend, the lines, and the picked line in full.

use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Button, Cell, Column, RowState, Table};
use egui::{self, RichText, Ui};

use super::doc::Revision;
use super::state::{self, Lines, View};
use super::{Busy, State};
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// Lines of the table on screen before it scrolls.
const ROWS: f32 = 10.0;
const STATE_W: f32 = 120.0;
const COUNT_W: f32 = 64.0;
const SWATCH: f32 = 10.0;

enum Act {
    Open,
    Remove,
    /// Revisions from the ERP.
    Ask,
    /// Differences of one revision from the ERP.
    AskDiff(Revision),
    View(View),
    Revision(String),
    Filter,
    Tint,
    Pick(usize),
    Show,
    Link(String),
    Dismiss,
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

fn label(ui: &mut Ui, text: &str, role: Role, color: egui::Color32) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(ddc_ui::theme::of(ui.ctx()).font(role))
                .color(color),
        )
        .wrap(),
    );
}

fn notices(ui: &mut Ui, a: &EditorApp, s: &State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let mut say = |ui: &mut Ui, tone, head: &str, text: &str| {
        let body = |ui: &mut Ui| {
            if !head.is_empty() {
                let strong = th.font(Role::BodyStrong);
                widgets::elided_label(ui, head, strong, th.sem().text_primary);
            }
            label(ui, text, Role::Body, th.sem().text_primary);
        };
        // the cross first, so that the text wraps beside it; its name comes from this window's
        // catalog, not from the language of the thread
        let out = kit::banner::banner(ui, th, tone, |ui| {
            let side = egui::Layout::right_to_left(egui::Align::Min);
            ui.with_layout(side, |ui| {
                let (ctx, tip) = (ui.ctx().clone(), c.t("dlg.close"));
                let x = widgets::with_icons(&ctx, |icons| {
                    widgets::icon_button(ui, icons, th, "close", false, &tip)
                });
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), body);
                x.clicked()
            })
            .inner
        });
        if out.inner {
            acts.push(Act::Dismiss);
        }
        ui.add_space(space::SM);
    };
    if let Some((file, r)) = &s.refused {
        let kept = if s.kept.is_some() {
            "erp_back.no.kept"
        } else {
            "erp_back.no.none"
        };
        say(
            ui,
            widgets::Tone::Danger,
            file,
            &format!("{} {}", r.text(c), c.t(kept)),
        );
    }
    if let Some(e) = &s.failed {
        say(
            ui,
            widgets::Tone::Warning,
            "",
            &c.tf("erp_back.failed", &[("e", e)]),
        );
    }
    if let Some(e) = &s.unsaved {
        say(
            ui,
            widgets::Tone::Warning,
            "",
            &c.tf("erp_back.unsaved", &[("e", e)]),
        );
    }
}

fn head(ui: &mut Ui, a: &EditorApp, s: &State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    if let Some(k) = &s.kept {
        let n = k.answer.revision_number.to_string();
        let t = c.tf(
            "erp_back.head",
            &[("n", &n), ("at", &state::time_text(&k.answer.as_of))],
        );
        label(ui, &t, Role::BodyStrong, th.sem().text_primary);
        if let Some(Some(l)) = &k.answer.lock {
            let t = c.tf(
                "erp_back.lock",
                &[
                    ("name", &l.held_by),
                    ("at", &state::time_text(&l.expires_at)),
                ],
            );
            label(ui, &t, Role::Body, th.sem().text_secondary);
        }
        ui.add_space(space::XS);
    }
    let busy = s.busy().map(|b| match b {
        Busy::File => "erp_back.busy.file",
        Busy::Erp => "erp_back.busy.erp",
    });
    ui.horizontal_wrapped(|ui| {
        if button(ui, a, "erp_back.open", "erp_back.open_tip", busy) {
            acts.push(Act::Open);
        }
        if super::can_ask(a, s) && button(ui, a, "erp_back.ask", "erp_back.ask_tip", busy) {
            acts.push(Act::Ask);
        }
        if s.kept.is_some() && button(ui, a, "erp_back.remove", "erp_back.remove_tip", busy) {
            acts.push(Act::Remove);
        }
    });
    if let Some(b) = busy {
        label(ui, &c.t(b), Role::Body, th.sem().text_secondary);
    }
}

fn rev_label(a: &EditorApp, r: &Revision) -> String {
    let c = &a.sh.cat;
    let n = r.number.to_string();
    c.tf(
        "erp_back.rev.line",
        &[
            ("n", &n),
            ("state", &c.t(state::rev_word(r.status))),
            ("at", &state::time_text(&r.created_at)),
        ],
    )
}

fn pickers(ui: &mut Ui, a: &EditorApp, s: &State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let names: Vec<String> = View::ALL.iter().map(|v| c.t(v.name())).collect();
    let items: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut sel = View::ALL.iter().position(|v| *v == s.view).unwrap_or(0);
    let w = ui.available_width().min(280.0);
    let r = widgets::dropdown(ui, th, "ddc.erp_answer.view", &mut sel, &items, Some(w));
    if r.changed() {
        acts.push(Act::View(View::ALL[sel]));
    }
    r.on_hover_text(c.t("erp_back.view.tip"));
    if s.view != View::Changes || s.revisions.is_empty() {
        return;
    }
    let names: Vec<String> = s.revisions.iter().map(|r| rev_label(a, r)).collect();
    let items: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut sel = s
        .revisions
        .iter()
        .position(|r| Some(&r.revision_id) == s.revision.as_ref())
        .unwrap_or(0);
    if widgets::dropdown(ui, th, "ddc.erp_answer.rev", &mut sel, &items, Some(w)).changed() {
        acts.push(Act::Revision(s.revisions[sel].revision_id.clone()));
    }
    let Some(r) = s.revision() else { return };
    for t in r.message.iter().chain(&r.comment).filter(|t| !t.is_empty()) {
        label(ui, t, Role::Body, th.sem().text_secondary);
    }
    if super::can_ask(a, s) && r.added.is_none() {
        let busy = s.busy().map(|_| "erp_back.busy.erp");
        if button(ui, a, "erp_back.ask_diff", "erp_back.ask_diff_tip", busy) {
            acts.push(Act::AskDiff(r.clone()));
        }
    }
}

/// Draws one piece of a wrapped row: it goes to the next line as a whole and is not cut.
fn whole(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui)) {
    let size = egui::vec2(w.min(ui.max_rect().width()), ui.spacing().interact_size.y);
    let lay = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, lay, add);
}

/// The states with their colours and counts; a tick taken off hides the state everywhere.
fn filter(ui: &mut Ui, a: &EditorApp, s: &mut State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    ui.horizontal_wrapped(|ui| {
        for (i, cl) in s.view.classes().iter().enumerate() {
            let n = s.shown.counts.get(i).copied().unwrap_or(0);
            let text = format!("{} ({n})", cl.text(c));
            let w = SWATCH + ui.spacing().item_spacing.x + widgets::checkbox_width(ui, th, &text);
            whole(ui, w, |ui| {
                let (r, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(SWATCH), egui::Sense::hover());
                let [_, red, green, blue] = cl.rgb.to_be_bytes();
                ui.painter().rect_filled(
                    r,
                    th.radius("sm"),
                    egui::Color32::from_rgb(red, green, blue),
                ); // design-lint: data
                if widgets::checkbox(ui, th, &mut s.on[i], &text).changed() {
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
        sw(ui, &mut s.tint, "erp_back.tint", "erp_back.tint_tip");
        sw(ui, &mut s.only, "erp_back.only", "erp_back.only_tip");
    });
}

fn table(ui: &mut Ui, a: &EditorApp, s: &mut State, lines: &Lines, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let n = s.shown.visible.len();
    if lines.all().is_empty() {
        let told = matches!(lines, Lines::Told(_));
        let text = match (told, s.view) {
            (true, _) => "erp_back.none",
            (false, View::Changes) => "erp_back.untold_changes",
            (false, _) => "erp_back.untold",
        };
        kit::empty_note(ui, c.t(text), None);
        return;
    }
    if n == 0 {
        kit::empty_note(
            ui,
            c.t("erp_back.hidden"),
            Some(&c.t("erp_back.hidden_hint")),
        );
        return;
    }
    let present = s.present(&a.ed);
    let titles = [
        c.t("erp_back.col.state"),
        c.t("erp_back.col.text"),
        c.t("erp_back.col.elements"),
    ];
    let cols = [
        Column::text(&titles[0]).fixed(STATE_W).sortable(false),
        Column::text(&titles[1]).fill(1.0).sortable(false),
        Column::number(&titles[2], COUNT_W).sortable(false),
    ];
    let classes = s.view.classes();
    let pick = s.pick;
    let scroll = std::mem::take(&mut s.reveal).then_some(pick).flatten();
    let out = Table::new("ddc.erp_answer.lines", &cols, n)
        .max_height(th.d().row * ROWS)
        .scroll_to(scroll)
        .show(
            ui,
            th,
            &mut None,
            |r| {
                if pick == Some(r) {
                    RowState::Selected
                } else {
                    RowState::Normal
                }
            },
            |r, col| {
                let l = &lines.all()[s.shown.visible[r]];
                let [_, red, green, blue] = classes[l.class].rgb.to_be_bytes();
                match col {
                    0 => Cell::text(classes[l.class].text(c))
                        .with_edge(Some(egui::Color32::from_rgb(red, green, blue))), // design-lint: data
                    1 => Cell::text(l.text.replace('\n', " ")),
                    _ => {
                        let there = found(&present, &l.keys);
                        Cell::num(there.to_string(), "")
                            .with_tip(gone_text(a, l.keys.len() - there))
                    }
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
}

fn found(
    present: &std::collections::HashMap<String, Vec<crate::ai::sets::Key>>,
    keys: &[String],
) -> usize {
    keys.iter().filter(|k| present.contains_key(*k)).count()
}

fn gone_text(a: &EditorApp, gone: usize) -> String {
    if gone == 0 {
        return String::new();
    }
    a.sh.cat.tf("erp_back.gone", &[("n", &gone.to_string())])
}

fn detail(ui: &mut Ui, a: &EditorApp, s: &mut State, acts: &mut Vec<Act>) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let n = s.shown.visible.len();
    if n == 0 {
        return;
    }
    ui.add_space(space::SM);
    let picked = s.picked();
    let keys = picked.as_ref().map(|l| l.keys.clone()).unwrap_or_default();
    let there = found(&s.present(&a.ed), &keys);
    ui.horizontal_wrapped(|ui| {
        let off = |edge: usize| (s.pick == Some(edge)).then_some("erp_back.step_end");
        if button(ui, a, "erp_back.prev", "erp_back.prev_tip", off(0)) {
            acts.push(Act::Pick(s.pick.map_or(0, |p| p.saturating_sub(1))));
            s.reveal = true;
        }
        if button(ui, a, "erp_back.next", "erp_back.next_tip", off(n - 1)) {
            acts.push(Act::Pick(s.pick.map_or(0, |p| (p + 1).min(n - 1))));
            s.reveal = true;
        }
        let why = match &picked {
            None => Some("erp_back.pick_first"),
            Some(_) if there == 0 => Some("erp_back.not_here"),
            Some(_) => None,
        };
        if button(ui, a, "erp_back.show", "erp_back.show_tip", why) {
            acts.push(Act::Show);
        }
        if let Some(path) = picked.as_ref().and_then(|l| l.link.clone()) {
            let why = s.base.is_none().then_some("erp_back.no_address");
            if button(ui, a, "erp_back.link", "erp_back.link_tip", why) {
                acts.push(Act::Link(path));
            }
        }
    });
    let Some(l) = picked else { return };
    label(ui, &l.text, Role::BodyStrong, th.sem().text_primary);
    for m in &l.more {
        label(ui, m, Role::Body, th.sem().text_secondary);
    }
    let count = c.tf(
        "erp_back.in_model",
        &[
            ("n", &there.to_string()),
            ("total", &keys.len().to_string()),
        ],
    );
    label(ui, &count, Role::Body, th.sem().text_secondary);
    let gone = gone_text(a, keys.len() - there);
    if !gone.is_empty() {
        label(ui, &gone, Role::Body, th.sem().text_secondary);
    }
}

fn body(ui: &mut Ui, a: &EditorApp, s: &mut State) -> Vec<Act> {
    let mut acts = vec![];
    s.refresh(&a.sh.cat);
    notices(ui, a, s, &mut acts);
    head(ui, a, s, &mut acts);
    if s.kept.is_none() && s.revisions.is_empty() {
        if s.job.is_none() {
            kit::empty_note(
                ui,
                a.sh.cat.t("erp_back.empty"),
                Some(&a.sh.cat.t("erp_back.empty_hint")),
            );
        }
        return acts;
    }
    ui.add_space(space::SM);
    pickers(ui, a, s, &mut acts);
    let lines = s.lines();
    if !lines.all().is_empty() || s.tint || s.only {
        filter(ui, a, s, &mut acts);
    }
    ui.add_space(space::XS);
    table(ui, a, s, &lines, &mut acts);
    detail(ui, a, s, &mut acts);
    acts
}

fn run(a: &mut EditorApp, s: &mut State, act: Act, ctx: &egui::Context) {
    match act {
        Act::Open => {
            let dlg = crate::file_pick::Dlg::new()
                .set_title(a.sh.cat.t("erp_back.open_title"))
                .add_filter(a.sh.cat.t("erp_back.file_kind"), &["json"]);
            // the answer may come back before this call returns, so the state is home for it
            a.erp_exchange = std::mem::take(s);
            dlg.pick_file_then(a, |a, p| {
                if let Some(p) = p {
                    super::read_file(&mut a.erp_exchange, p);
                }
            });
            *s = std::mem::take(&mut a.erp_exchange);
        }
        Act::Remove => {
            if let Some(e) = s
                .path
                .as_deref()
                .and_then(|m| super::store::remove(m).err())
            {
                s.failed = Some(e.to_string());
                return;
            }
            s.drop_answer();
            super::retint(a, s);
        }
        Act::Ask => super::ask_erp(a, s, None),
        Act::AskDiff(r) => super::ask_erp(a, s, Some(r)),
        Act::View(v) => {
            s.set_view(v);
            super::retint(a, s);
        }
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
        Act::Pick(i) => s.pick = Some(i),
        Act::Show => {
            if let Some(l) = s.picked() {
                super::show(a, s, &l.keys);
            }
        }
        Act::Link(path) => {
            if let Some(url) = link_url(s.base.as_deref(), &path) {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            }
        }
        Act::Dismiss => (s.refused, s.failed, s.unsaved) = (None, None, None),
    }
}

/// The page of a line: always inside the ERP the model came from.
pub(super) fn link_url(base: Option<&str>, path: &str) -> Option<String> {
    let base = base?.trim_end_matches('/');
    super::doc::is_link(path).then(|| format!("{base}{path}"))
}

fn content(ui: &mut Ui, a: &mut EditorApp, s: &mut State) {
    let acts = body(ui, a, s);
    let ctx = ui.ctx().clone();
    for act in acts {
        run(a, s, act, &ctx);
    }
}

/// The list without a window of its own, for the page of the linked project.
pub fn section(ui: &mut Ui, a: &mut EditorApp) {
    let mut s = std::mem::take(&mut a.erp_exchange);
    content(ui, a, &mut s);
    a.erp_exchange = s;
}

pub(super) fn window(a: &mut EditorApp, s: &mut State, ctx: &egui::Context) {
    if !s.open {
        return;
    }
    let mut open = true;
    let title =
        a.sh.cat
            .t("cmd.erp.answer")
            .trim_end_matches('…')
            .to_string();
    kit::Dialog::new("erp_answer", title, kit::DialogSize::Tool)
        .open(&mut open)
        .scroll_body()
        .show(ctx, |ui| content(ui, a, s));
    s.open = open;
}
