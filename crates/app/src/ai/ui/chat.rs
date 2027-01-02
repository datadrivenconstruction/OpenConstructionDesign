// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Panel frame: header, context strip, the dialog and the composer pinned under it.

use crate::off_why::Why as _;
use super::budget;
use super::card;
use super::kit::{self, space, Button};
use super::logic::{self, ErrKind, PanelState, StateIn};
use super::stream_status;
use super::{
    checks, compare, connect, consent, plan_card, proposal_card, retry, Action, Cx, Entry, Facts, PanelUi,
};
use ddc_ai::Mode;
use ddc_model::ElKey;
use ddc_ui::icons::IconCache;
use ddc_ui::theme::{icon_size, Role};
use ddc_ui::widgets;
use egui::{self, Frame, Key, KeyboardShortcut, Margin, Modifiers, RichText, TextEdit, Ui};
use crate::ui_kit::KitScroll;

const COMPOSER_ROWS: f32 = 6.0;
const BUBBLE_SHARE: f32 = 0.85;
const COMPOSER_MIN_ROWS: usize = 2;
/// Rows of the conversation a tall draft leaves in view.
const TALK_MIN_ROWS: f32 = 4.0;
/// Rows the draft's actions keep however short the panel: Apply and Reject stay in reach.
const FOOT_MIN_ROWS: f32 = 3.0;
/// Widest answer settings popup, in panel pixels.
const SETTINGS_W: f32 = 340.0;
/// The ask level beside the composer's buttons in the floating card, at most.
const ASK_W: f32 = 140.0;
/// Rows of the empty input before the first words.
const FIRST_ROWS: usize = 3;
/// Most width Send may take beside the attach and reference icons, in control rows.
#[cfg(test)]
const SEND_RESERVE_ROWS: f32 = 4.0;

/// The field's own inset: the same as an icon button's around its glyph, so the text and the
/// toolbar icons under it start on one line.
fn composer_margin() -> Margin {
    Margin::symmetric(space::XS as i8, space::SM as i8)
}

/// The composer surface's inset; with the field's own the text sits 16 px in from the ring.
/// Thin top and bottom keep the chips above and the key hint below close to the field.
fn surface_margin() -> Margin {
    let (x, top, bottom) = (space::MD as i8, space::XXS as i8, space::XS as i8);
    Margin { left: x, right: x, top, bottom }
}

/// Two body lines plus the field padding.
fn input_min_height(th: &ddc_ui::Theme) -> f32 {
    let line = th.font(Role::Body).size * 1.4;
    line * COMPOSER_MIN_ROWS as f32 + composer_margin().sum().y
}

/// The field grows with the text up to this height, then scrolls.
pub(super) fn input_max_height(th: &ddc_ui::Theme) -> f32 {
    th.d().row * COMPOSER_ROWS
}

fn mode_of(st: &PanelUi) -> Mode {
    if st.propose {
        Mode::Propose
    } else {
        Mode::ReadOnly
    }
}

pub fn state_of(st: &PanelUi, f: &Facts) -> PanelState {
    let steps = f
        .plan
        .as_ref()
        .is_some_and(|p| !p.compiled.steps.is_empty());
    let has_profile = st.active_ready();
    logic::panel_state(StateIn {
        has_profile,
        needs_consent: st.consent.is_some(),
        local_blocked: st.local_wait,
        preparing: st.starting || st.prepared.is_some(),
        busy: f.busy,
        tool_running: st.tool_running,
        has_steps: steps,
        can_apply: f.can_apply,
        stale: f.stale,
        blocked: f.plan.as_ref().is_some_and(|p| p.blocked()),
        error: st.error.is_some() || st.limit.is_some(),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn panel(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    f: &Facts,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    views(ui, st, cx, icons, f, acts, hot);
    // egui drops the focus on Esc before the card sees the key, and the drawing would take it.
    // After the widgets: an input sets its own filter while it is drawn.
    if let Some(id) = st.card.keep_esc.take() {
        let keep = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: true };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, keep));
    }
}

#[allow(clippy::too_many_arguments)]
fn views(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    f: &Facts,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    header(ui, st, cx, icons, acts, &cx.cat.t("ai.panel.title"), true);
    card::leave_question(ui, st, cx, acts);
    // the one status set: only what calls for a look, so a quiet panel shows nothing new
    if let Some(s) = super::status::headline(&super::status::latest()) {
        let (stop_label, stop_tip) = (cx.cat.t("ai.stream.stop"), cx.cat.t("cmd.ai.cancel"));
        let stop = matches!(s, super::status::Status::Working { .. })
            .then(|| Button::quiet(&stop_label).small().tooltip(&stop_tip, logic::STOP_KEYS));
        let reserve = stop.as_ref().map_or(0.0, |b| b.width(ui, cx.th) + space::SM);
        let line = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(line, ddc_ui::i18n::layout_dir(), |ui| {
            super::status::row(ui, cx.th, cx.cat, &s, reserve);
            if stop.is_some_and(|b| b.show(ui, cx.th).clicked()) {
                acts.push(Action::Cancel);
            }
        });
        ui.add_space(space::XS);
    }
    if !header_parts(!st.profiles.is_empty(), st.active_ready()).strip {
        st.checks_alone &= st.tab == 1 && st.checks.begun();
        if st.checks_alone {
            // the checks need no model; the first tab leads back to the connect card
            let labels = [cx.cat.t("ai.tab.dialog"), cx.cat.t("ai.tab.checks")];
            view_tabs(ui, cx.th, &[labels[0].as_str(), labels[1].as_str()], &mut st.tab);
            ui.add_space(space::XS);
            checks::tab(ui, st, cx, acts, hot);
            return;
        }
        // not connected: no context to show and no other tab to go to, only the connect card
        st.tab = 0;
        ui.add_space(space::XS);
        card::line(ui, st, cx);
        dialog(ui, st, cx, icons, f, acts, hot, true, None);
        return;
    }
    let labels = [
        cx.cat.t("ai.tab.dialog"),
        cx.cat.t("ai.tab.checks"),
        cx.cat.t("ai.tab.options"),
    ];
    let names = [labels[0].as_str(), labels[1].as_str(), labels[2].as_str()];
    view_tabs(ui, cx.th, &names, &mut st.tab);
    ui.add_space(space::XS);
    card::line(ui, st, cx);
    if st.tab != 0 {
        // the other tabs draw no composer: the last focus it had is over
        st.composer_focused = false;
        super::ctx_chips::strip(ui, st, cx, hot, acts);
    }
    if st.tab == 2 {
        compare::tab(ui, &mut st.cmp, cx, acts);
    } else if st.tab == 1 {
        checks::tab(ui, st, cx, acts, hot);
    } else {
        // how much the assistant asks: a matter of the dialog only, so the other tabs keep their room
        // the floating card has it beside the composer's buttons
        if !st.card.in_card {
            let own = crate::ai::ask_level::shown_of_project(&cx.ed.model);
            super::ask_bar::row(ui, cx.th, cx.cat, icons, st.ask_user, own, acts);
        }
        st.chips_at_input = true;
        dialog(ui, st, cx, icons, f, acts, hot, true, None);
        st.chips_at_input = false;
    }
}

/// The panel's three views: a small switch, or the full bar where it would not fit.
fn view_tabs(ui: &mut Ui, th: &ddc_ui::Theme, names: &[&str], sel: &mut usize) {
    let font = th.font(Role::Label);
    let words: f32 = names
        .iter()
        .map(|n| {
            let t = ddc_ui::rtl::display(n).into_owned();
            ui.painter().layout_no_wrap(t, font.clone(), th.c("text.primary")).size().x
        })
        .sum();
    let least = words + 2.0 * space::XS * names.len() as f32 + 2.0 * space::XXS;
    if least > ui.available_width() {
        kit::tab_bar(ui, th, names, sel);
        return;
    }
    ui.add_space(space::XXS);
    // the first view stands where reading starts
    let rtl = ddc_ui::i18n::rtl();
    let turn = |i: usize| if rtl { names.len() - 1 - i } else { i };
    let order: Vec<&str> = (0..names.len()).map(|i| names[turn(i)]).collect();
    if let Some(i) = kit::row(ui, |ui| widgets::segmented(ui, th, &order, turn(*sel))) {
        *sel = turn(i);
    }
}

/// The connection picker: the name the person gave it and, when it fits, where it runs.
fn profile_picker(
    ui: &mut Ui,
    st: &PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    acts: &mut Vec<Action>,
    room: f32,
) {
    let (th, cat) = (cx.th, cx.cat);
    // vendors are never named
    let names: Vec<String> = st
        .profiles
        .iter()
        .map(|p| {
            let key = if connect::is_local(p) { "ai.conn.local" } else { "ai.conn.cloud" };
            format!("{} · {}", p.name, cat.t(key))
        })
        .collect();
    let full = names.get(st.profile).cloned().unwrap_or_default();
    let bare = st.profiles.get(st.profile).map(|p| p.name.clone()).unwrap_or_default();
    let want = {
        let t = ddc_ui::rtl::display(&full).into_owned();
        ui.painter().layout_no_wrap(t, th.font(Role::Label), th.c("text.primary")).size().x
    };
    let arrow = icon_size::SM + 3.0 * space::XS + 1.0;
    let shown = if want + arrow <= room { &full } else { &bare };
    let mut r = kit::name_menu(ui, th, icons, shown, room);
    if *shown != full {
        r = r.on_hover_text(ddc_ui::rtl::display(&full).into_owned());
    }
    egui::Popup::menu(&r).show(|ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            for (i, n) in names.iter().enumerate() {
                let n = ddc_ui::rtl::display(n);
                let b = if i == st.profile { Button::secondary(&n) } else { Button::quiet(&n) };
                if b.show(ui, th).clicked() && i != st.profile {
                    acts.push(Action::SetProfile(i));
                }
            }
        });
    });
}

/// A panel with less height than this keeps its header to one row, for the talk's sake.
const SHORT_PANEL_H: f32 = 480.0;
/// Least room worth giving the connection picker beside the buttons.
const PICKER_MIN_W: f32 = 80.0;

/// Title row, connection picker and answer mode. The quick panel has a close button; an AI tab
/// is left through the view bar instead.
pub(super) fn header(
    ui: &mut Ui,
    st: &PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    acts: &mut Vec<Action>,
    title: &str,
    closable: bool,
) {
    let (th, cat) = (cx.th, cx.cat);
    let parts = header_parts(!st.profiles.is_empty(), st.active_ready());
    let (far, near) = sides();
    let gutter = ui.spacing().scroll.allocated_width();
    let mut picker_below = false;
    let mut title_below = false;
    // a short panel drops the title rather than give the picker a row of its own
    let short = ui.available_height() < SHORT_PANEL_H;
    let mut title_hidden = false;
    let text_w = |ui: &Ui, t: &str, role| {
        let t = ddc_ui::rtl::display(t).into_owned();
        ui.painter().layout_no_wrap(t, th.font(role), th.c("text.primary")).size().x
    };
    let name = |ui: &mut Ui| {
        let t = RichText::new(ddc_ui::rtl::display(title).into_owned())
            .font(th.font(Role::BodyStrong))
            .color(th.c("text.primary"));
        ui.add(egui::Label::new(t).selectable(false).truncate());
    };
    ui.horizontal(|ui| {
        // the conversation under it ends before its scroll bar: so does the row
        ui.set_max_width(ui.available_width() - gutter);
        ui.with_layout(far, |ui| {
            if closable && st.card.in_card {
                card::header_buttons(ui, cx, icons, !st.past.is_empty(), acts);
            } else if closable {
                let close_tip = format!("{}  ·  Ctrl+J", cat.t("ai.panel.close"));
                if widgets::icon_button(ui, icons, th, "close", false, &close_tip).clicked() {
                    acts.push(Action::ClosePanel);
                }
                if st.side_docked() && crate::shell::panel_fold::chevron(ui, th, cat, "", "ai_chat", None) {
                    acts.push(Action::Fold);
                }
                if st.card.in_side {
                    card::unpin_button(ui, cx, icons, acts);
                    card::dock_swap_button(ui, cx, icons, st.card.prefs.dock, acts);
                }
            }
            if closable {
                ddc_ui::widgets::help_button(ui, "ai.panel", &format!("{}  ·  F1", cat.t("help.panel_btn")));
            }
            if widgets::icon_button(ui, icons, th, "settings", false, &cat.t("cmd.ai.settings"))
                .clicked()
            {
                acts.push(Action::OpenSettings);
            }
            // a narrow panel: the title takes its own row instead of being cut beside the buttons
            title_below = ui.available_width() < text_w(ui, title, Role::BodyStrong) + space::SM;
            if parts.picker {
                // the title first: with no room for the name beside it, the picker takes a row
                let free = ui.available_width() - text_w(ui, title, Role::BodyStrong) - 2.0 * space::SM;
                let bare = st.profiles.get(st.profile).map_or("", |p| p.name.as_str());
                let arrow = icon_size::SM + 3.0 * space::XS + 1.0;
                let beside = ui.available_width() - space::SM;
                if !title_below && free >= (text_w(ui, bare, Role::Label) + arrow).min(200.0) {
                    profile_picker(ui, st, cx, icons, acts, free.min(200.0));
                } else if short && beside >= PICKER_MIN_W {
                    title_hidden = true;
                    crate::ui_kit::mark_user_text(ui.ctx(), bare);
                    profile_picker(ui, st, cx, icons, acts, beside.min(200.0));
                } else {
                    picker_below = true;
                }
            }
            if !title_below && !title_hidden {
                ui.with_layout(near, name);
            }
        });
    });
    if title_below && !title_hidden {
        ui.horizontal(name);
    }
    if picker_below {
        ui.horizontal(|ui| {
            ui.set_max_width(ui.available_width() - gutter);
            let room = ui.available_width().min(200.0);
            profile_picker(ui, st, cx, icons, acts, room);
        });
    }
    // the answer mode is chosen where the request is typed: see `answer_settings`
    let _ = parts.mode;
}

/// Layouts of a row's end and of its start, in reading order.
fn sides() -> (egui::Layout, egui::Layout) {
    let (ltr, rtl) = (
        egui::Layout::left_to_right(egui::Align::Center),
        egui::Layout::right_to_left(egui::Align::Center),
    );
    if ddc_ui::i18n::rtl() {
        (ltr, rtl)
    } else {
        (rtl, ltr)
    }
}

/// Every option of the answer behind one quiet entry: the answer mode (answers only, or drafts),
/// the depth and disciplines, how far one request may go, and the quick family.
fn answer_settings(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    can_send: bool,
    acts: &mut Vec<Action>,
) {
    let (th, cat) = (cx.th, cx.cat);
    let read = mode_of(st) == Mode::ReadOnly;
    // the safe mode is never hidden: the entry names it
    let label = if read { cat.t(logic::mode_key(Mode::ReadOnly)) } else { cat.t("ai.answer.settings") };
    let tip = cat.t("ai.answer.settings");
    let send_w = kit::TARGET;
    let menu = egui::Id::new("ddc.ai.answer_settings.menu");
    let button = Button::quiet(&label).small();
    // the tip would lie over the open settings
    let button = if egui::Popup::is_id_open(ui.ctx(), menu) { button } else { button.tooltip(&tip, "") };
    let fits = button.width(ui, th) + send_w + 2.0 * ui.spacing().item_spacing.x <= ui.available_width();
    let resp = if fits {
        button.show(ui, th)
    } else {
        let r = widgets::icon_button(ui, icons, th, super::glyph::ANSWER_SETTINGS, read, &label);
        #[cfg(test)]
        kit::probe::push(kit::probe::Seen {
            label: label.clone(),
            primary: false,
            enabled: true,
            right: r.rect.right(),
            top: r.rect.top(),
            bottom: r.rect.bottom(),
        });
        r
    };
    egui::Popup::menu(&resp)
        .id(menu)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let screen = ui.ctx().screen_rect();
            ui.set_width(SETTINGS_W.min(screen.width() - 4.0 * space::MD));
            egui::ScrollArea::vertical()
                .id_salt("ddc.ai.answer_settings")
                .max_height(screen.height() * 0.6)
                .kit_show(ui, |ui| {
                    // a menu stretches its lines; these are sentences
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        answer_settings_body(ui, st, cx, can_send, acts)
                    });
                });
        });
}

/// What the entry opens; also drawn alone by the layout tests.
pub(super) fn answer_settings_body(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    can_send: bool,
    acts: &mut Vec<Action>,
) {
    let (th, cat) = (cx.th, cx.cat);
    let head = |ui: &mut Ui, text: String| {
        kit::say(ui, th, &text, Role::BodyStrong, "text.primary");
    };
    head(ui, cat.t("ai.mode.pick_tip"));
    mode_rows(ui, st, cx, acts);
    ui.add_space(space::MD);
    let s = super::depth_chip::settings(st, cx);
    head(ui, crate::depth_ui::chip_text(cat, &s));
    super::depth_chip::popup(ui, cx, s, acts);
    ui.add_space(space::MD);
    head(ui, cat.t("ai.reach.chip_tip"));
    super::depth_chip::reach_picker(ui, cx, acts);
    if !cfg!(target_arch = "wasm32") && mode_of(st) == Mode::Propose {
        ui.add_space(space::MD);
        quick_rows(ui, st, cx, can_send, acts);
    }
}

fn mode_rows(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    let now = mode_of(st);
    for (m, desc) in [(Mode::ReadOnly, "ai.mode.read_only.desc"), (Mode::Propose, "ai.mode.propose.desc")] {
        let name = cat.t(logic::mode_key(m));
        let on = m == now;
        let r = widgets::card_button(ui, th, on, |ui| {
            ui.set_width(ui.available_width());
            for (text, role, color) in [
                (name.clone(), Role::Label, "text.primary"),
                (cat.t(desc), Role::Caption, "text.secondary"),
            ] {
                kit::say(ui, th, &text, role, color);
            }
        });
        r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, &name));
        if r.clicked() && !on {
            acts.push(Action::SetPropose(m == Mode::Propose));
        }
        ui.add_space(space::XS);
    }
}

/// The quick family: make one from the text in the field, and which connection writes it.
fn quick_rows(ui: &mut Ui, st: &mut PanelUi, cx: &Cx<'_>, can_send: bool, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    if Button::secondary(&cat.t("ai.quick.create"))
        .small()
        .enabled(can_send)
        .tooltip(&cat.t("ai.quick.tip"), "")
        .show(ui, th).why_off("name")
        .clicked()
    {
        st.recall.reset();
        acts.push(Action::QuickFamily(std::mem::take(&mut st.input)));
        st.focus_input = true;
    }
    kit::caption(ui, th, &cat.t("ai.quick.model"));
    let mut rows = vec![(String::new(), cat.t("ai.quick.same"))];
    rows.extend(st.profiles.iter().enumerate().filter(|(i, _)| *i != st.profile).map(|(_, p)| (p.id.clone(), p.name.clone())));
    for (id, name) in rows {
        let b = if id == st.quick_profile { Button::secondary(&name) } else { Button::quiet(&name) };
        if b.small().show(ui, th).clicked() {
            acts.push(Action::SetQuickProfile(id));
        }
    }
}

/// The conversation: log and cards scrolling, the plan's actions and (with `with_composer`) the
/// composer pinned under them. The build tab leaves the composer out while its brief asks.
#[allow(clippy::too_many_arguments)]
pub(super) fn dialog(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    f: &Facts,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
    with_composer: bool,
    mut above: Option<&mut dyn FnMut(&mut Ui, &mut Vec<Action>)>,
) {
    let state = state_of(st, f);
    // a composer that is no longer drawn has no focus either
    st.composer_focused &= ui.memory(|m| m.has_focus(composer_id()));
    shortcuts(ui, st, cx, f, acts);
    card::set_active(ui.ctx(), st.card.in_card);
    if st.card.in_card {
        card::note_chrome(ui);
    }
    st.attach.rect = Some(ui.max_rect());
    let host = st
        .active()
        .map(|p| ddc_ai::profile::url_origin(&p.base_url))
        .unwrap_or_else(|| cx.cat.t("ai.att.host_none"));
    super::attach_ui::preview(ui.ctx(), st, cx, &host, acts);
    // not connected and nothing said yet: no dead composer or status, but a plan keeps its actions
    let connect = shows_connect_cta(state, st.log.is_empty()) || !with_composer;
    let pending = f.plan.as_deref().filter(|p| !p.items.is_empty());
    // before the first words the input stands in the middle of the panel, with the examples
    let hero = !connect && above.is_none() && st.chips_at_input && greets(st, f, state) && ui.available_height() >= ICON_ROOM;
    let mut composer_h = 0.0;
    // the bottom panel lends its content last frame's height, so a scroll area in it could never
    // grow: the draft's whole height and the rest of the foot are measured and carried instead
    let foot_mem = egui::Id::new("ddc.ai.plan_foot");
    let (foot_need, foot_rest) = ui.ctx().data(|d| d.get_temp::<(f32, f32)>(foot_mem)).unwrap_or_default();
    let cap = foot_cap(ui.available_height(), cx.th.d().row, foot_rest, foot_need);
    // (height the draft's actions took in the foot, their whole height)
    let mut plan_part = (0.0, 0.0);
    if !connect || pending.is_some() || above.is_some() {
        let foot = egui::TopBottomPanel::bottom("ddc.ai.composer_panel")
            .frame(Frame::new().inner_margin(Margin {
                top: if pending.is_some() { 0 } else { space::XS as i8 },
                bottom: space::XS as i8,
                // the conversation keeps this gutter for its bar: one right edge for both
                right: ui.spacing().scroll.allocated_width() as i8,
                ..Margin::ZERO
            }))
            .show_separator_line(false)
            .resizable(false)
            .show_inside(ui, |ui| {
                if let Some(p) = pending {
                    let top = ui.cursor().top();
                    let whole = match cap {
                        None => plan_foot(ui, cx.th, |ui| plan_card::actions(ui, st, cx, p, f, acts)),
                        Some(h) => {
                            egui::ScrollArea::vertical()
                                .id_salt(foot_mem)
                                .min_scrolled_height(h)
                                .max_height(h)
                                .auto_shrink([false, false])
                                .kit_show(ui, |ui| plan_foot(ui, cx.th, |ui| plan_card::actions(ui, st, cx, p, f, acts)))
                                .inner
                        }
                    };
                    ui.add_space(space::XS);
                    plan_part = (ui.cursor().top() - top, whole + space::XS);
                }
                // an AI tab's own row (quick requests) sits between the card and the composer
                if let Some(add) = above.as_mut() {
                    add(ui, acts);
                    ui.add_space(space::XS);
                }
                if !connect {
                    if super::cost_stop::foot(ui, st, cx, acts) {
                        ui.add_space(space::XS);
                    }
                    if !hero {
                        input_group(ui, st, cx, icons, f, acts, hot);
                    }
                    status_line(ui, st, cx, state, f, acts);
                }
            });
        composer_h = foot.response.rect.height();
        if pending.is_some() {
            let carry = (plan_part.1, (composer_h - plan_part.0).max(0.0));
            ui.ctx().data_mut(|d| d.insert_temp(foot_mem, carry));
        }
        if !connect {
            card::set_input(foot.response.rect);
        }
    }
    let talk = egui::CentralPanel::default()
        .frame(Frame::new())
        .show_inside(ui, |ui| {
            let text_w = ui.available_width() - ui.spacing().scroll.allocated_width();
            // a draft is read from its headline down: only the conversation follows its end
            let talk = pending.is_none() && !st.log.is_empty() && super::asks::waiting(&st.log).is_empty();
            let mut area = talk_area(talk, &mut st.result);
            if st.card.in_card {
                // a low card: the area keeps to its room, or it would run on under the rows below
                area = area.min_scrolled_height(0.0);
            }
            // with room for the row alone there would be no talk left to read
            let jump = card::jump_shown(ui.ctx());
            let deciding = pending.is_some() || !super::asks::waiting(&st.log).is_empty();
            let undo = if deciding { None } else { card::undo_wanted(ui.ctx(), &st.log, super::receipt::undo_head(cx.ed)) };
            if st.card.in_card && (jump || undo.is_some()) && ui.available_height() >= JUMP_ROOM {
                egui::TopBottomPanel::bottom("ddc.ai.card.jump_row")
                    .frame(Frame::new().inner_margin(Margin { top: space::XS as i8, right: ui.spacing().scroll.allocated_width() as i8, ..Margin::ZERO }))
                    .show_separator_line(false)
                    .resizable(false)
                    .show_inside(ui, |ui| card::jump_row(ui, cx, st.log.len(), jump, undo, acts));
            } else {
                // the row takes one id: without it the talk's widgets keep theirs, and the keyboard
                ui.skip_ahead_auto_ids(1);
            }
            if st.card.in_card && card::jump_wanted(ui.ctx()) {
                st.result.release();
                area = area.vertical_scroll_offset(1.0e9);
            }
            let out = area.kit_show(ui, |ui| {
                ui.set_width(ui.available_width().min(text_w));
                body(ui, st, cx, icons, state, f, acts, hot, hero);
                if st.card.in_card && !st.log.is_empty() {
                    ui.add_space(space::SM);
                }
            });
            if st.card.in_card {
                // a question or a draft has its own place to be read from, and the examples have no
                // latest message: no pill there
                let decide = st.log.is_empty() || pending.is_some() || !super::asks::waiting(&st.log).is_empty();
                let away = if decide {
                    0.0
                } else {
                    card::away_from_end(out.state.offset.y, out.inner_rect.height(), out.content_size.y)
                };
                card::note_away(ui.ctx(), away, st.log.len());
            }
            out.content_size.y
        });
    // the floating card is as tall as what it holds, up to its limit; scrolled-away actions count,
    // or the card would shrink with its own cap
    if st.card.in_card {
        let hidden = (plan_part.1 - plan_part.0).max(0.0);
        card::note_need(ui.ctx(), composer_h + hidden + talk.inner);
    }
}

/// The talk's scroll area: it keeps to its end, except while a tab just opened is read.
pub(super) fn talk_area(talk: bool, tabs: &mut super::result_tabs::State) -> egui::ScrollArea {
    let back = tabs.take_back_to_end();
    let area = egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(talk && !tabs.holds());
    // what was said after it is followed again
    if back && talk { area.vertical_scroll_offset(1.0e9) } else { area }
}

/// The height the draft's actions scroll in, or `None` when all of them fit: `full` is the
/// dialog's height, `rest` the foot's other rows, `need` the actions' whole height (all measured).
fn foot_cap(full: f32, row: f32, rest: f32, need: f32) -> Option<f32> {
    let cap = (full - TALK_MIN_ROWS * row - rest).max(FOOT_MIN_ROWS * row).floor();
    (need > cap).then_some(cap)
}

/// The input with what belongs to it: attachments, the open question's buttons, the context.
fn input_group(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    f: &Facts,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let idle = !f.busy && !st.starting;
    if idle {
        super::attach_ui::chips(ui, st, cx, acts);
        super::attach_ui::req_card(ui, st, cx, acts);
        super::attach_ui::ifc_card(ui, st, cx, acts);
        ui.add_space(space::XS);
    }
    let planned = f.plan.as_deref().is_some_and(|p| !p.items.is_empty());
    if idle && !super::asks::waiting(&st.log).is_empty() {
        let main = f.plan.is_none() && st.consent.is_none() && st.input.trim().is_empty();
        super::asks::actions(ui, st, cx, mode_of(st), main, acts);
        ui.add_space(space::XS);
    } else if !f.busy && (st.scope.is_some() && !st.chips_above || st.chips_at_input && !planned) {
        // the "Only:" limit holds while its plan stands: it stays in sight and can be lifted
        super::ctx_chips::strip(ui, st, cx, hot, acts);
        ui.add_space(space::XS);
    }
    composer(ui, st, cx, icons, f, acts);
}

/// The greeting and its examples are shown. The build and review tabs bring their own examples:
/// the chat's greeting would crowd them.
fn greets(st: &PanelUi, f: &Facts, state: PanelState) -> bool {
    let own = matches!(st.modes.cur, Some(super::modes::AiMode::Build | super::modes::AiMode::Review));
    st.log.is_empty() && f.plan.is_none() && state == PanelState::Idle && !own
}

fn shortcuts(ui: &Ui, st: &mut PanelUi, cx: &Cx<'_>, f: &Facts, acts: &mut Vec<Action>) {
    if cx.palette_open || st.settings_open {
        return;
    }
    // the keys follow the person into the plan and 3D view, where the preview is looked at; a
    // text field keeps them (Ctrl+Enter in an annotation commits that text, not the plan)
    let at = key_at(ui, st, cx);
    let (apply, stop) = logic::card_keys(at);
    // Esc leaves the pointing mode without a trace; "?" outside a text field enters it
    if st.point.active() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        st.point.esc();
        return;
    }
    if crate::shell::pane_focus::focused(ui.ctx()).is_none()
        && ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Slash))
    {
        st.point.toggle();
        return;
    }
    let exact = |m: Modifiers| ui.input(|i| i.modifiers.matches_exact(m));
    // the keys take what the Apply button takes, never more
    let armed = match f.plan.as_deref() {
        Some(p) => super::plan_card::apply_armed(super::plan_card::apply_reason(st, cx, p, f)),
        None => f.can_apply && !st.cut_holds(),
    };
    // the ghost draft on the canvas: Enter takes it as one undo step, Esc drops it
    if f.can_apply && !f.busy && !st.starting && logic::draft_keys_on_canvas(at) && exact(Modifiers::NONE) {
        if armed && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            acts.push(Action::Apply);
            return;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            acts.push(Action::Reject);
            return;
        }
    }
    if apply
        && armed
        && exact(Modifiers::COMMAND)
        && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter))
    {
        acts.push(Action::Apply);
    }
    if stop
        && (f.busy || st.starting)
        && exact(Modifiers::NONE)
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        acts.push(Action::Cancel);
    }
    // in the card, Esc with nothing to close or stop hands the focus back to the drawing
    if st.card.in_card
        && exact(Modifiers::NONE)
        && card::esc_step(
            egui::Popup::is_any_open(ui.ctx()),
            st.attach.preview.is_some(),
            f.busy || st.starting,
            at.focus_in == Some(true),
        ) == card::Esc::Blur
    {
        let held = ui.memory(|m| m.focused());
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if let Some(id) = held {
                ui.memory_mut(|m| m.surrender_focus(id));
            }
        } else {
            st.card.keep_esc = held;
        }
    }
}

/// What the frame knows of the keyboard for `logic::card_keys`.
fn key_at(ui: &Ui, st: &PanelUi, cx: &Cx<'_>) -> logic::KeyAt {
    let ctx = ui.ctx();
    let ed = cx.ed;
    let tool =
        st.canvas_tool || ed.tool_armed() || !ed.wall_idle();
    logic::KeyAt {
        focus_in: kit::focus_inside(ui, ui.max_rect()),
        typing: crate::shell::pane_focus::keys_taken(ctx),
        composer: st.composer_focused,
        canvas_free: crate::ui_kit::canvas_owns_keys(ctx),
        canvas_esc: tool || ed.drag.is_some() || !ed.selection.is_empty(),
    }
}

#[allow(clippy::too_many_arguments)]
fn body(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    state: PanelState,
    f: &Facts,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
    hero: bool,
) {
    let (th, cat) = (cx.th, cx.cat);
    let connect = shows_connect_cta(state, st.log.is_empty());
    let pending = f.plan.as_deref().filter(|p| !p.items.is_empty());
    // only the connect card when there is no draft to decide on: a plan, or an agent's proposal
    // or draft (an agent over MCP needs no model: its draft is the person's to Apply)
    if connect && pending.is_none() && f.proposals.is_empty() && f.agents.is_empty() {
        // a refusal or a turn limit stays readable above the card
        errors(ui, st, cx, acts);
        if connect_card(ui, cx, false, acts) {
            acts.push(Action::OpenSettings);
        }
        return;
    }
    if hero {
        welcome(ui, st, cx, icons, f, acts, hot);
    } else if greets(st, f, state) {
        suggestions(ui, st, cx, icons, acts);
    }
    let reply_top = log(
        ui,
        st,
        cx,
        icons,
        (f.busy || st.starting, f.plan.as_deref()),
        acts,
        hot,
    );
    let mut ask_top = None;
    let asks = !f.busy && !st.starting && !super::asks::waiting(&st.log).is_empty();
    if asks {
        // new questions open at the sentence before the first one
        let seen = egui::Id::new("ddc.ai.ask_top");
        let key = egui::Id::new(match st.log.last() {
            Some(Entry::Assistant(t)) => (st.log.len(), t.as_str()),
            _ => (st.log.len(), ""),
        });
        if ui.data(|d| d.get_temp::<egui::Id>(seen)) != Some(key) {
            ui.data_mut(|d| d.insert_temp(seen, key));
            let lead = 4.0 * ui.text_style_height(&egui::TextStyle::Body);
            let top = ui.cursor().min - egui::vec2(0.0, lead);
            ask_top = Some(egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0)));
        }
        super::asks::card(ui, st, cx, mode_of(st), acts);
    } else if state == PanelState::Idle && f.plan.is_none() {
        follow_ups(ui, st, cx, acts);
    }
    let mut card_top = None;
    match state {
        PanelState::Streaming => waiting_card(ui, st, cx, f),
        PanelState::Preparing => match st.prepared {
            Some((done, total)) if total > 0 => kit::progress(
                ui,
                th,
                done as f32 / total as f32,
                &cat.t("ai.state.preparing"),
            ),
            _ => waiting_rows(ui, th, &cat.t("ai.state.preparing"), ""),
        },
        PanelState::NeedConsent => consent::card(ui, st, cx, acts),
        PanelState::LocalOnlyBlocked => local_blocked(ui, cx, acts),
        _ => {}
    }
    if let Some(p) = pending {
        ui.add_space(space::SM);
        // a new draft opens at its counts line, also under a long conversation; each tab's talk
        // opens it once, with the words just above it in view
        let seen = egui::Id::new("ddc.ai.plan_top_rev").with(ui.id());
        // asked for a few frames: the first one does not know the card's height yet
        let (rev, left) = ui.data(|d| d.get_temp::<(u64, u8)>(seen)).unwrap_or((u64::MAX, 0));
        let left = if rev == f.plan_rev { left } else { PLAN_TOP_FRAMES };
        if left > 0 {
            ui.data_mut(|d| d.insert_temp(seen, (f.plan_rev, left - 1)));
            ui.ctx().request_repaint();
            // the model's closing words open with it when short; a long answer leaves its end
            let line = ui.text_style_height(&egui::TextStyle::Body);
            let here = ui.cursor().top();
            let y = reply_top.filter(|t| here - t <= PLAN_LEAD_WHOLE * line).unwrap_or(here - PLAN_LEAD_LINES * line);
            card_top = Some(egui::Rect::from_min_size(egui::pos2(ui.cursor().left(), y), egui::vec2(1.0, 1.0)));
        }
        plan_card::card(ui, st, cx, p, f, acts, hot);
        st.card_rev[0] = Some(f.plan_rev);
    }
    proposal_card::cards(ui, cx, f, acts, hot);
    if f.plan.is_none() {
        kept_card(ui, st, cx, acts);
    }
    super::agent_draft_card::cards(ui, cx, f, acts, hot);
    family_offers(ui, st, cx);
    errors(ui, st, cx, acts);
    let kept = state == PanelState::NoProfile && st.pending.is_some();
    if (connect || kept) && connect_card(ui, cx, true, acts) {
        acts.push(Action::OpenSettings);
    }
    if kept {
        ui.add_space(space::XS);
        kit::caption(ui, th, &cat.t("ai.state.no_profile.kept"));
    }
    // a request just sent shows its waiting lines, wherever the person had scrolled to
    let sent = egui::Id::new("ddc.ai.sent_seen");
    let waits = (state == PanelState::Streaming || state == PanelState::Preparing).then_some(st.log.len());
    if ui.data(|d| d.get_temp::<Option<usize>>(sent)).flatten() != waits {
        ui.data_mut(|d| d.insert_temp(sent, waits));
        if waits.is_some() && card_top.is_none() && ask_top.is_none() {
            let end = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(1.0, 1.0));
            let now = egui::style::ScrollAnimation::none();
            ui.scroll_to_rect_animation(end, Some(egui::Align::BOTTOM), now);
        }
    }
    // asked last: a scroll area that ends first (rows, proposals) would take the request
    if let Some(r) = card_top.or(ask_top) {
        let now = egui::style::ScrollAnimation::none();
        ui.scroll_to_rect_animation(r, Some(egui::Align::TOP), now);
    }
}

const PLAN_TOP_FRAMES: u8 = 3;
/// Body lines of the talk kept in view above a new draft: the model's closing words.
const PLAN_LEAD_LINES: f32 = 2.0;
/// The longest closing reply, in body lines, that a new draft opens with in full.
const PLAN_LEAD_WHOLE: f32 = 6.0;

/// While an answer is on its way: what happens now, how long it took so far, and grey lines
/// where the answer will stand.
fn waiting_card(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, f: &Facts) {
    let cat = cx.cat;
    let row = stream_status::stream_status(&st.stream, web_time::Instant::now());
    if !f.busy || !row.live() {
        waiting_rows(ui, cx.th, &cat.t("ai.state.streaming"), "");
        return;
    }
    let what = match &row.tool {
        Some(t) => cat.t(&logic::tool_key(t)),
        None => cat.t(if row.local_busy { "ai.stream.local" } else { "ai.state.streaming" }),
    };
    let secs = cat.tf("ai.stream.secs", &[("n", &row.secs.to_string())]);
    waiting_rows(ui, cx.th, &what, &secs);
}

fn waiting_rows(ui: &mut Ui, th: &ddc_ui::Theme, what: &str, secs: &str) {
    ui.add_space(space::XS);
    kit::row(ui, |ui| {
        kit::spinner(ui, th);
        let gap = ui.spacing().item_spacing.x;
        let width = |t: &str, role| {
            let t = ddc_ui::rtl::display(t).into_owned();
            ui.painter().layout_no_wrap(t, th.font(role), th.c("text.primary")).size().x
        };
        let need = width(what, Role::Label) + width(secs, Role::Caption) + 2.0 * gap;
        let lines = |ui: &mut Ui| {
            kit::say(ui, th, what, Role::Label, "text.primary");
            if !secs.is_empty() {
                kit::caption(ui, th, secs);
            }
        };
        if need <= ui.available_width() {
            lines(ui);
        } else {
            ui.with_layout(egui::Layout::top_down(ddc_ui::i18n::text_align()), lines);
        }
    });
    let wide = ui.available_width();
    let calm = th.reduced_motion || ui.ctx().style().animation_time <= 0.0;
    let t = ui.input(|i| i.time);
    // one slow breath of the colour; still when motion is off
    let glow = if calm { 0.5 } else { 0.5 + 0.5 * (t * 2.0).sin() as f32 };
    let fill = th.c("bg.sunken").lerp_to_gamma(th.c("bg.hover"), glow);
    for share in [0.92, 0.78, 0.55] {
        let (r, _) = ui.allocate_exact_size(egui::vec2(wide, 10.0), egui::Sense::hover());
        let mut bar = egui::Rect::from_min_size(r.min, egui::vec2(wide * share, 10.0));
        if ddc_ui::i18n::rtl() {
            bar = bar.translate(egui::vec2(wide - bar.width(), 0.0));
        }
        ui.painter().rect_filled(bar, th.radius("sm"), fill);
    }
}

/// What the last entry invites next: up to three prompts, each with the mode it runs in.
/// After an applied draft, checking it; after an answer, its sources or a change; else nothing.
pub(super) fn next_keys(last: Option<&Entry>, with_selection: bool) -> Vec<(&'static str, Mode)> {
    match last {
        Some(Entry::Applied(_)) => vec![("ai.next.check_change", Mode::ReadOnly), ("ai.prompt.fix", Mode::Propose)],
        Some(Entry::Assistant(_)) => {
            let mut v = vec![("ai.next.sources", Mode::ReadOnly)];
            if with_selection {
                v.push(("ai.prompt.explain", Mode::ReadOnly));
            }
            v.push(("ai.next.propose", Mode::Propose));
            v
        }
        _ => vec![],
    }
}

/// Follow-up chips under the last reply: one tap asks the next natural question.
fn follow_ups(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    let with_selection = !cx.ed.selection.is_empty() && st.use_selection;
    let keys = next_keys(st.log.last(), with_selection);
    if keys.is_empty() {
        return;
    }
    ui.add_space(space::XS);
    // one chip a row, as wide as its words: side by side a long one folds into a column
    for (key, mode) in keys {
        let text = cat.t(key);
        let chip = |ui: &mut Ui| {
            let (font, ink) = (th.font(Role::Label), th.c("text.primary"));
            let wrap = ui.available_width() - 2.0 * space::MD;
            let shaped = ddc_ui::rtl::contains_rtl(&text).then(|| {
                ddc_ui::rtl::display_wrapped(&text, ddc_ui::i18n::rtl(), wrap, |t| {
                    ui.fonts(|f| f.layout_no_wrap(t.to_owned(), font.clone(), ink).size().x)
                })
            });
            let r = Frame::new()
                .fill(th.c("bg.sunken"))
                .stroke(egui::Stroke::new(ddc_ui::sem::stroke::HAIRLINE, th.c("border.subtle")))
                .corner_radius(th.radius("lg"))
                // the card's corner radius needs a chip tall enough not to turn into a pill
                .inner_margin(Margin::symmetric(space::MD as i8, space::SM as i8))
                .show(ui, |ui| {
                    let words = RichText::new(shaped.as_deref().unwrap_or(&text)).font(font).color(ink);
                    let label = egui::Label::new(words).selectable(false);
                    ui.add(if shaped.is_some() { label.extend() } else { label.wrap() });
                })
                .response;
            // an id of its own: egui takes the keyboard from the frame's id every time it is laid out
            let r = ui.interact(r.rect, r.id.with("press"), egui::Sense::click());
            if r.gained_focus() {
                r.scroll_to_me(None);
            }
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
            if r.hovered() || r.has_focus() {
                ui.painter().rect_stroke(
                    r.rect,
                    th.radius("lg"),
                    egui::Stroke::new(ddc_ui::sem::stroke::HAIRLINE, th.c("accent")),
                    egui::StrokeKind::Inside,
                );
            }
            if r.clicked() {
                acts.push(Action::Send(text.clone(), mode));
            }
        };
        if ddc_ui::i18n::rtl() {
            ui.with_layout(egui::Layout::top_down(egui::Align::RIGHT), chip);
        } else {
            ui.horizontal(chip);
        }
        ui.add_space(space::XS);
    }
}

/// Keys of the muted examples shown under the connect card.
pub(super) const CONNECT_EXAMPLES: [&str; 3] = ["ai.suggest.count", "ai.suggest.check", "ai.prompt.fix"];
/// What each example can already do without a connection: (button label key, command id).
/// Never a dead end: the same question gets a manual answer now, the assistant's after connect.
pub(super) const OFFLINE_ANSWERS: [(&str, &str); 3] = [
    ("sketch_hints.ai.offline.schedule", "view.schedule"),
    ("sketch_hints.ai.offline.check", "data.check"),
    ("sketch_hints.ai.offline.warnings", "view.warnings"),
];
/// Most room above the not-connected card, whatever the panel height.
pub(super) const CONNECT_TOP_MAX: f32 = space::XXL;

/// The not-connected group: the card with the one primary button, then quiet examples of what
/// to ask, each with a quiet button that answers it by hand right now. Under a pending draft it
/// is the card alone, in flow, with a quiet button: Apply owns the primary. True on connect.
fn connect_card(ui: &mut Ui, cx: &Cx<'_>, under_draft: bool, acts: &mut Vec<Action>) -> bool {
    let (th, cat) = (cx.th, cx.cat);
    let mut go = false;
    // the group reads from the top: a short panel spreads it a little, a tall one never opens a
    // void above the card; its height comes from the previous frame
    let hid = egui::Id::new("ddc.ai.connect_h");
    if under_draft {
        ui.add_space(space::SM);
    } else {
        let known: f32 = ui.data(|d| d.get_temp(hid)).unwrap_or(0.0);
        // a scroll area gives infinite height: the visible clip is the room there is
        let room = ui.clip_rect().bottom() - ui.cursor().top();
        let free = if room.is_finite() { (room - known).max(0.0) } else { 0.0 };
        ui.add_space((free * 0.4).clamp(space::MD, CONNECT_TOP_MAX));
    }
    let y0 = ui.cursor().top();
    kit::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        ui.vertical_centered(|ui| {
            let title = if crate::web_files::in_browser() { "ai.panel.title" } else { "ai.state.no_profile" };
            widgets::text::state_label(ui, &cat.t(title), th.font(Role::BodyStrong), th.c("text.primary"));
            ui.add_space(space::XS);
            if crate::web_files::in_browser() {
                // keys never go into a page: there is nothing to set up here
                widgets::text::state_label(ui, &cat.t("web_files.ai_off"), th.font(Role::Body), th.c("text.secondary"));
                ui.add_space(space::MD);
                crate::web_files::ai_links(ui, th, cat);
                return;
            }
            widgets::text::state_label(ui, &cat.t("ai.state.no_profile.hint"), th.font(Role::Body), th.c("text.secondary"));
            ui.add_space(space::MD);
            let label = cat.t("ai.state.no_profile.action");
            let button = if under_draft {
                Button::secondary(&label)
            } else {
                Button::primary(&label)
            };
            go = button.show(ui, th).clicked();
        });
    });
    if under_draft || super::connect::off_in_page() {
        return go;
    }
    ui.add_space(space::LG);
    kit::caption(ui, th, &cat.t("ai.state.no_profile.examples"));
    ui.add_space(space::XS);
    for (key, (label, cmd)) in CONNECT_EXAMPLES.into_iter().zip(OFFLINE_ANSWERS) {
        Frame::new()
            .fill(th.c("bg.sunken"))
            .stroke(egui::Stroke::new(1.0, th.c("border.subtle")))
            .corner_radius(th.radius("md"))
            .inner_margin(Margin::symmetric(space::SM as i8, space::XS as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                super::asks::words(ui, &cat.t(key), th.font(Role::Label), th.c("text.secondary"));
                let start = egui::Layout::top_down(ddc_ui::i18n::text_align());
                if ui.with_layout(start, |ui| Button::quiet(&cat.t(label)).small().show(ui, th)).inner.clicked() {
                    acts.push(Action::Offline(cmd));
                }
            });
        ui.add_space(space::XS);
    }
    let h = ui.cursor().top() - y0;
    ui.data_mut(|d| d.insert_temp(hid, h));
    go
}

fn prompt_icon(key: &str) -> &'static str {
    match key {
        "ai.suggest.check" => "check-mark",
        "ai.suggest.replace" => "swap-type",
        "ai.prompt.explain" => "spark-why",
        "ai.suggest.count" => "door",
        "ai.start.ex1" => "ai-build",
        "ai.start.ex2" => "roof-shed",
        _ => "spark",
    }
}

/// A quiet starter row: icon, then the prompt wrapped whole. True when clicked.
fn prompt_row(
    ui: &mut Ui,
    th: &ddc_ui::Theme,
    icons: &mut IconCache,
    key: &str,
    text: &str,
) -> bool {
    let icon = icon_size::MD;
    let pad = space::MD;
    let rtl = ddc_ui::i18n::rtl();
    let wrap = (ui.available_width() - icon - space::SM - 2.0 * pad).max(1.0);
    let (font, ink) = (th.font(Role::Label), th.c("text.primary"));
    let shown = if ddc_ui::rtl::contains_rtl(text) {
        ddc_ui::rtl::display_wrapped(text, ddc_ui::i18n::rtl(), wrap, |t| {
            ui.fonts(|f| f.layout_no_wrap(t.to_owned(), font.clone(), ink).size().x)
        })
    } else {
        text.to_string()
    };
    let galley = ui.painter().layout(shown, font, ink, wrap);
    let h = (galley.size().y + 2.0 * space::SM).max(kit::TARGET + space::SM);
    let size = egui::vec2(ui.available_width(), h);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    // a quiet card that lifts on hover: the starters read as things to tap, not as text
    let hot = ui.ctx().animate_bool_with_time(r.id.with("lift"), r.hovered(), ui.style().animation_time);
    let fill = th.c("bg.panel").lerp_to_gamma(th.c("bg.hover"), hot);
    let edge = if r.has_focus() {
        egui::Stroke::new(2.0, th.c("accent"))
    } else {
        egui::Stroke::new(1.0, th.c(if r.hovered() { "border.control" } else { "border.subtle" }))
    };
    ui.painter().rect(rect, th.radius("lg"), fill, edge, egui::StrokeKind::Inside);
    let x = if rtl { rect.right() - pad - icon } else { rect.left() + pad };
    let at = egui::pos2(x, rect.center().y - icon / 2.0);
    let spot = egui::Rect::from_min_size(at, egui::Vec2::splat(icon));
    icons.paint(ui, prompt_icon(key), icon as u32, spot, th.c("accent"));
    let text_y = rect.center().y - galley.size().y / 2.0;
    let text_x = if rtl { at.x - space::SM - galley.size().x } else { at.x + icon + space::SM };
    ui.painter().galley(egui::pos2(text_x, text_y), galley, ink);
    r.clicked()
}

/// Before the first words in a tall panel: the greeting, the input and the examples as one group
/// a little above the middle.
fn welcome(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    f: &Facts,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (th, cat) = (cx.th, cx.cat);
    // the group's height is last frame's
    let hid = egui::Id::new("ddc.ai.welcome_h");
    let known: f32 = ui.data(|d| d.get_temp(hid)).unwrap_or(0.0);
    let left = ui.clip_rect().bottom() - ui.cursor().top();
    if left.is_finite() {
        ui.add_space(((left - known) * 0.4).max(space::MD).round());
    }
    let y0 = ui.cursor().top();
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = space::XS;
        widgets::text::state_label(ui, &cat.t("ai.state.idle"), th.font(Role::Title), th.c("text.primary"));
        let (font, ink) = (th.font(Role::Body), th.c("text.secondary"));
        widgets::text::state_label(ui, &cat.t("ai.start.hint"), font.clone(), ink);
        widgets::text::state_label(ui, &cat.t("ai.state.idle.hint"), font, ink);
    });
    ui.add_space(space::LG);
    let top = ui.cursor().top();
    input_group(ui, st, cx, icons, f, acts, hot);
    let input = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
    card::set_bar_input(input.intersect(ui.clip_rect()));
    ui.add_space(space::MD);
    let with_selection = !cx.ed.selection.is_empty() && st.use_selection;
    let described: &[&'static str] = if with_selection { &[] } else { &START_EXAMPLES[..1] };
    starter_rows(ui, st, cx, icons, described, with_selection);
    ui.add_space(space::XS);
    attach_button(ui, cx, acts);
    if st.card.in_card {
        ui.add_space(space::SM);
    }
    let h = ui.cursor().top() - y0;
    ui.data_mut(|d| d.insert_temp(hid, h));
}

/// Examples to tap: the text goes into the input, for the person to change and send.
fn starter_rows(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    described: &[&'static str],
    with_selection: bool,
) {
    // the card has room for three: the two descriptions and the check
    let three = st.card.in_card && !with_selection;
    let more = suggestion_keys(with_selection).into_iter().map(|k| k.0).filter(|k| !three || *k == "ai.suggest.check");
    for (i, key) in described.iter().copied().chain(more).enumerate() {
        if i > 0 {
            ui.add_space(space::XS);
        }
        let text = cx.cat.t(key);
        if prompt_row(ui, cx.th, icons, key, &text) {
            st.input = text;
            st.focus_input = true;
        }
    }
}

fn attach_button(ui: &mut Ui, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    ui.vertical_centered(|ui| {
        if Button::quiet(&cx.cat.t("ai.start.attach"))
            .tooltip(&cx.cat.t("ai.att.attach_tip"), "")
            .show(ui, cx.th)
            .clicked()
        {
            acts.push(Action::AttachFiles);
        }
    });
}

/// Before the first words: an invitation, the plan attachment and examples. A tap on an example
/// only fills the input, for the person to change and send.
fn suggestions(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    acts: &mut Vec<Action>,
) {
    let (th, cat) = (cx.th, cx.cat);
    // the card grows with what it holds: what counts is the room the views leave it
    let room = match st.card.in_card {
        true => (ui.clip_rect().height() + st.card.grow).min(ICON_ROOM - 1.0),
        false => ui.clip_rect().height(),
    };
    let hint = format!("{} {}", cat.t("ai.start.hint"), cat.t("ai.state.idle.hint"));
    // a low card keeps its examples: the hint goes, and the plus under the input attaches too
    let low = st.card.in_card && room < SHORT_ROOM;
    if low {
        ui.vertical_centered(|ui| {
            ui.add_space(space::XS);
            widgets::text::state_label(ui, &cat.t("ai.state.idle"), th.font(Role::BodyStrong), th.c("text.primary"));
            ui.add_space(space::SM);
        });
    } else if room < SHORT_ROOM {
        widgets::empty_state_compact(ui, th, &cat.t("ai.state.idle"), &cat.t("ai.start.hint"));
    } else if room < ICON_ROOM {
        widgets::empty_state_compact(ui, th, &cat.t("ai.state.idle"), &hint);
    } else {
        widgets::empty_state(ui, th, Some((&mut *icons, "spark")), &cat.t("ai.state.idle"), &hint, None);
    }
    if !low {
        attach_button(ui, cx, acts);
    }
    // the rows sit right above the composer: the room above them is last frame's leftover
    let hid = egui::Id::new("ddc.ai.prompts_h");
    let known: f32 = ui.data(|d| d.get_temp(hid)).unwrap_or(0.0);
    let left = ui.clip_rect().bottom() - ui.cursor().top();
    // in a low card the title's own room is enough
    if st.card.in_card {
        ui.add_space(if low { 0.0 } else { space::MD });
    } else if left.is_finite() {
        ui.add_space((left - known - 1.0).max(space::MD));
    }
    let y0 = ui.cursor().top();
    let with_selection = !cx.ed.selection.is_empty() && st.use_selection;
    let described: &[&'static str] = if (room < SHORT_ROOM && !low) || with_selection { &[] } else { &START_EXAMPLES };
    starter_rows(ui, st, cx, icons, described, with_selection);
    // a low card gives these rows all its room
    if !low {
        ui.add_space(space::XS + if st.card.in_card { space::SM } else { 0.0 });
    }
    let h = ui.cursor().top() - y0;
    ui.data_mut(|d| d.insert_temp(hid, h));
}

/// Free descriptions of a project, as a person could write them.
const START_EXAMPLES: [&str; 2] = ["ai.start.ex1", "ai.start.ex2"];
/// Under this height the conversation has no room for them.
const SHORT_ROOM: f32 = 320.0;
/// The row to the end of the talk, and two lines of the talk above it.
const JUMP_ROOM: f32 = 64.0;
/// From this height on the greeting has room for its icon.
const ICON_ROOM: f32 = 560.0;

fn local_blocked(ui: &mut Ui, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    kit::card(ui, th, |ui| {
        ui.label(
            RichText::new(cat.t("ai.state.local_only"))
                .font(th.font(Role::BodyStrong))
                .color(th.c("text.primary")),
        );
        ui.label(
            RichText::new(cat.t("ai.state.local_only.hint"))
                .font(th.font(Role::Label))
                .color(th.c("text.secondary")),
        );
        ui.add_space(space::XS);
        ui.horizontal(|ui| {
            if Button::secondary(&cat.t("cmd.ai.settings"))
                .small()
                .show(ui, th)
                .clicked()
            {
                acts.push(Action::OpenSettings);
            }
            if Button::quiet(&cat.t("ai.common.cancel"))
                .small()
                .show(ui, th)
                .clicked()
            {
                acts.push(Action::ConsentNo);
            }
        });
    });
}

/// Family drafts of external agents: they wait here until the person opens or dismisses them.
/// The answer goes through egui's memory; `family_editor::windows` applies it.
/// A draft an earlier session kept on disk (`draft_keep`): what it holds and why it was not
/// applied; its Apply goes through the merge window, which shows what changed since.
fn kept_card(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let Some((_, m)) = &st.kept else {
        return;
    };
    let (th, cat) = (cx.th, cx.cat);
    ui.add_space(space::SM);
    let why = match &m.stopped {
        Some(w) => cat.tf("ai.kept.stopped", &[("what", &cat.t(logic::turn_limit_name(w)))]),
        None => cat.t("ai.kept.not_applied"),
    };
    let (items, elements) = (m.items.to_string(), m.elements.to_string());
    kit::warn_note(ui, th, &cat.tf("ai.kept.title", &[("items", &items), ("elements", &elements), ("why", &why)]));
    if !m.request.is_empty() {
        kit::caption(ui, th, &cat.tf("ai.kept.request", &[("text", &m.request)]));
    }
    ui.horizontal_wrapped(|ui| {
        let (apply, apply_tip) = (cat.t("ai.kept.apply"), cat.t("ai.kept.apply_tip"));
        if Button::secondary(&apply).tooltip(&apply_tip, "").show(ui, th).clicked() {
            acts.push(Action::KeptApply);
        }
        let (discard, discard_tip) = (cat.t("ai.kept.discard"), cat.t("ai.kept.discard_tip"));
        if Button::quiet(&discard).tooltip(&discard_tip, "").show(ui, th).clicked() {
            acts.push(Action::KeptDiscard);
        }
    });
}

fn family_offers(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>) {
    for (name, _, _, _) in &st.family_offers {
        ui.horizontal_wrapped(|ui| {
            ui.label(cx.cat.tf_iso("ai.fam_offer", &[("name", name)]));
            if widgets::Button::secondary(&cx.cat.t("ai.fam_offer.open")).show(ui, cx.th).clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("ddc.fam_offer"), (name.clone(), true)));
            }
            if widgets::Button::quiet(&cx.cat.t("ai.fam_offer.dismiss")).show(ui, cx.th).clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("ddc.fam_offer"), (name.clone(), false)));
            }
        });
    }
}

fn errors(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    if super::cost_stop::card(ui, st, cx, acts) {
        return;
    }
    if retry::card(ui, cx, &st.retry, acts) {
        return;
    }
    let (kind, detail) = match (&st.error, st.limit) {
        (Some(e), _) => {
            let k = logic::classify(e);
            let mut hint = cat.t(&format!("{}.hint", logic::err_key(k)));
            if k == ErrKind::Auth {
                hint = cat.t("ai.status.auth_hint");
            }
            // a cause the hint already names is not repeated in English: it is under "Details"
            if let Some(d) = logic::err_detail(e).filter(|_| super::status::shows_raw_detail(k)) {
                hint = format!("{hint}\n{}", cat.tf("ai.err.detail", &[("text", &d)]));
            }
            (k, hint)
        }
        (None, Some(what)) => {
            let lim = connect::limits_of(&cx.ed.model);
            let out = st.profiles.get(st.profile).map_or(0, |p| p.max_output_tokens);
            let n = logic::turn_limit_value(what, &lim, out);
            (ErrKind::TurnLimit, cat.tf(logic::turn_limit_key(what), &[("n", &n)]))
        }
        (None, None) => return,
    };
    if st.retry.exhausted() {
        retry::exhausted_note(ui, cx);
    }
    let retry = cat.t("ai.common.retry");
    let settings = if kind == ErrKind::Auth && st.error.is_some() {
        cat.t("ai.status.key_settings")
    } else {
        cat.t("cmd.ai.settings")
    };
    let shorten = cat.t(retry::fix_label_key(retry::Fix::Shorten));
    let shorten_fix = retry::fix_for(kind) == Some(retry::Fix::Shorten);
    let cont = cat.t("ai.limit.continue");
    let raise = cat.t("ai.limit.raise_continue");
    let stopped = st.error.is_none().then_some(st.limit).flatten().filter(|w| logic::can_continue(w));
    let mut labels: Vec<&str> = vec![];
    if let Some(w) = stopped {
        labels.push(cont.as_str());
        if logic::can_raise(w) {
            labels.push(raise.as_str());
        }
        labels.push(settings.as_str());
    } else if shorten_fix {
        labels.push(shorten.as_str());
    } else {
        if logic::can_retry(kind) || kind == ErrKind::Auth {
            labels.push(retry.as_str());
        }
        if logic::goes_to_settings(kind) || logic::can_retry(kind) {
            labels.push(settings.as_str());
        }
    }
    ui.add_space(space::SM);
    let hit = kit::error_state(ui, th, &cat.t(logic::err_key(kind)), &detail, &labels);
    let tech = st.error.as_ref().map(logic::error_detail).unwrap_or_default();
    if !tech.is_empty() {
        ddc_ui::widgets::Collapsing::new(
            RichText::new(cat.t("ai.err.details"))
                .font(th.font(Role::Caption))
                .color(th.c("text.secondary")),
        )
        .id_salt("ddc.ai.err_details")
        .show(ui, |ui| {
            if let Some(code) = tech.status {
                kit::caption(ui, th, &cat.tf("ai.err.http", &[("code", &code.to_string())]));
            }
            if let Some(n) = tech.retry_after_s {
                kit::caption(ui, th, &cat.tf("ai.err.retry_after", &[("n", &n.to_string())]));
            }
            if !tech.text.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(&tech.text)
                            .font(th.font(Role::Numeric))
                            .color(th.c("text.secondary")),
                    )
                    .selectable(true)
                    .wrap(),
                );
            }
        });
    }
    if stopped.is_some() {
        let mut auto = connect::shown_flag(&cx.ed.model, connect::AUTO_CONTINUE_KEY, false);
        if kit::checkbox(ui, th, &mut auto, &cat.t("ai.limit.auto")).changed() {
            acts.push(Action::AutoContinue(auto));
        }
        kit::caption(ui, th, &cat.t("ai.limit.auto_hint"));
    }
    if let Some(i) = hit {
        if stopped.is_some() {
            if labels[i] == cont {
                acts.push(Action::ContinueTurn { raise: false });
            } else if labels[i] == raise {
                acts.push(Action::ContinueTurn { raise: true });
            } else {
                acts.push(Action::OpenSettings);
            }
        } else if shorten_fix {
            acts.push(Action::Shorten);
        } else if labels[i] == retry {
            acts.push(Action::Retry);
        } else {
            acts.push(Action::OpenSettings);
        }
    }
}

/// The file in the project's folder a card not yet clicked would write over, as it names it.
fn replaced(project: Option<&str>, rel: &str, saved: bool) -> Option<String> {
    let there = !saved && crate::ai::sched_tool::project_file(project, rel).is_ok_and(|f| f.is_file());
    there.then(|| rel.to_string())
}

/// The DWG command adds the extension a path does not end in.
fn dwg_name(rel: &str) -> String {
    if rel.to_ascii_lowercase().ends_with(".dwg") {
        rel.to_string()
    } else {
        format!("{rel}.dwg")
    }
}

#[cfg(test)]
mod replaced_tests {
    #[test]
    fn a_card_names_the_file_it_would_write_over() {
        let home = std::env::temp_dir().join(format!("ddc_replaced_{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let db = home.join("p.ddc").to_string_lossy().into_owned();
        std::fs::write(home.join("a.dwg"), b"x").unwrap();
        assert_eq!(super::replaced(Some(&db), &super::dwg_name("a"), false).as_deref(), Some("a.dwg"));
        assert_eq!(super::replaced(Some(&db), "a.dwg", true), None, "already written");
        assert_eq!(super::replaced(Some(&db), "b.dwg", false), None);
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// What a stopped or failed turn left in the model: nothing, its draft waits for the Apply.
pub(super) fn standing_key(plan: Option<&crate::ai::plan::PlanView>) -> &'static str {
    match plan {
        Some(p) if !p.items.is_empty() => "ai.status.tip.draft",
        _ => "ai.state.idle.hint",
    }
}

fn log(
    ui: &mut Ui,
    st: &PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    (busy, plan): (bool, Option<&crate::ai::plan::PlanView>),
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) -> Option<f32> {
    let (th, cat) = (cx.th, cx.cat);
    let undo_top = super::receipt::undo_head(cx.ed);
    let items = &st.log;
    let mut reply_top = None;
    let numbers = super::provenance::numbers(items);
    let link = super::steps::Link {
        prov: plan
            .filter(|p| !p.origin.is_empty())
            .map(super::provenance::Prov::of),
        numbers: &numbers,
    };
    let mut i = 0;
    while i < items.len() {
        if i + 1 == items.len() && matches!(items[i], Entry::Assistant(_)) {
            reply_top = Some(ui.cursor().top());
        }
        match &items[i] {
            Entry::Tool { .. } => {
                let end = (i..items.len())
                    .find(|j| !matches!(items[*j], Entry::Tool { .. }))
                    .unwrap_or(items.len());
                tools(ui, cx, &items[i..end], i, link, acts, hot);
                if let Some(o) = super::steps::outcome_of(items, end, plan) {
                    super::steps::outcome(ui, cx, &o, acts, hot);
                }
                i = end;
                continue;
            }
            Entry::User(text) => {
                let shown = ui.scope(|ui| bubble(ui, cx, text)).response.rect;
                super::recall::actions(ui, cx, text, i, busy, shown);
            }
            Entry::Assistant(text) => {
                // a reply after the person's words is signed once; follow-ups in a run are not
                if i == 0 || matches!(items[i - 1], Entry::User(_)) {
                    author(ui, cx, icons);
                }
                let open = i + 1 == items.len() && !busy;
                super::md::answer(ui, cx, &super::asks::shown(text, open), i);
                if let Some(r) = super::md::take_pill_click(ui.ctx()) {
                    acts.extend(super::md::pill_action(&r));
                }
            }
            Entry::Note(key) => {
                kit::caption(ui, th, &cat.t(key));
                if *key == "ai.state.cancelled" && i + 1 == items.len() {
                    kit::caption(ui, th, &cat.t(standing_key(plan)));
                }
            }
            Entry::Applied(r) => {
                super::receipt::card(ui, cx, r, undo_top, acts, hot);
                if let Some(a) = st.after.iter().find(|a| a.op_seq == r.op_seq).filter(|_| !r.undone) {
                    super::after_check::view(ui, th, cat, a, acts, hot);
                }
                super::result_tabs::strip(ui, cx, &st.result, r, acts, hot);
            }
            Entry::Redraft(n) => {
                kit::caption(ui, th, &n.history(cat));
            }
            Entry::Stopped(why) => {
                kit::warn_say(ui, th, cat, "ai.status.stopped_error", why);
                if i + 1 == items.len() {
                    kit::caption(ui, th, &cat.t(standing_key(plan)));
                }
            }
            Entry::Export {
                cat: what,
                columns,
                group,
                opts,
                saved,
                ..
            } => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(cat.tf("ai.export.offer", &[("cat", what)]))
                            .font(th.font(Role::Label))
                            .color(th.c("text.primary")),
                    );
                    if !columns.is_empty() {
                        kit::caption(ui, th, &columns.join(", "));
                    }
                    if let Some(g) = group {
                        kit::caption(ui, th, &cat.tf("ai.export.group", &[("col", g)]));
                    }
                    if let Some(p) = &opts.preset {
                        if !p.group.is_empty() {
                            kit::caption(ui, th, &cat.tf("ai.export.group", &[("col", &p.group.join(", "))]));
                        }
                    }
                    if let Some(p) = &opts.path {
                        kit::caption(ui, th, &cat.tf("ai.export.path", &[("path", p)]));
                        if let Some(p) = replaced(cx.ed.model.db_path().as_deref(), p, *saved) {
                            kit::caption(ui, th, &cat.tf("ai.export.replaces", &[("path", &p)]));
                        }
                    }
                    let label = cat.t(if *saved {
                        "ai.export.saved"
                    } else {
                        "ai.export.save"
                    });
                    if Button::secondary(&label)
                        .small()
                        .enabled(!*saved)
                        .show(ui, th)
                        .clicked()
                    {
                        acts.push(Action::Export(i));
                    }
                });
            }
            Entry::FamilyExport { name, ty, ext, path, saved } => {
                kit::card(ui, th, |ui| {
                    let what = match ty {
                        Some(t) => format!("{name} / {t}"),
                        None => name.clone(),
                    };
                    ui.label(
                        RichText::new(cat.tf("ai.family_export.offer", &[("name", &what), ("ext", &ext.to_uppercase())]))
                            .font(th.font(Role::Label))
                            .color(th.c("text.primary")),
                    );
                    if let Some(p) = path {
                        kit::caption(ui, th, &cat.tf("ai.export.path", &[("path", p)]));
                        if let Some(p) = replaced(cx.ed.model.db_path().as_deref(), p, *saved) {
                            kit::caption(ui, th, &cat.tf("ai.export.replaces", &[("path", &p)]));
                        }
                    }
                    let label = cat.t(if *saved { "ai.export.saved" } else { "ai.family_export.save" });
                    if Button::secondary(&label).small().enabled(!*saved).show(ui, th).clicked() {
                        acts.push(Action::ExportFamily(i));
                    }
                });
            }
            Entry::SaveProject { file, saved } => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(cat.tf("ai.save_project.offer", &[("file", file)]))
                            .font(th.font(Role::Label))
                            .color(th.c("text.primary")),
                    );
                    kit::caption(ui, th, &cat.t("ai.save_project.note"));
                    let label = cat.t(if *saved { "ai.save_project.sent" } else { "ai.save_project.save" });
                    if Button::secondary(&label).small().enabled(!*saved).show(ui, th).clicked() {
                        acts.push(Action::SaveProject(i));
                    }
                });
            }
            Entry::DwgExport { n, path, saved, .. } => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(cat.tf("ai.export_dwg.offer", &[("n", &n.to_string())]))
                            .font(th.font(Role::Label))
                            .color(th.c("text.primary")),
                    );
                    if let Some(p) = path {
                        kit::caption(ui, th, &cat.tf("ai.export.path", &[("path", p)]));
                        if let Some(p) = replaced(cx.ed.model.db_path().as_deref(), &dwg_name(p), *saved) {
                            kit::caption(ui, th, &cat.tf("ai.export.replaces", &[("path", &p)]));
                        }
                    }
                    let label = cat.t(if *saved { "ai.export.saved" } else { "ai.export_dwg.save" });
                    if Button::secondary(&label).small().enabled(!*saved).show(ui, th).clicked() {
                        acts.push(Action::ExportDwg(i));
                    }
                });
            }
            Entry::DocsExport(card) => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(ddc_ui::rtl::display(&card.titles).into_owned())
                            .font(th.font(Role::Label))
                            .color(th.c("text.primary")),
                    );
                    let first = (!card.in_project(&cx.ed.model)).then(|| cat.t("doctext.pdf.first"));
                    if let Some(s) = first.clone().or_else(|| card.status(cat)) {
                        kit::caption(ui, th, &s);
                    }
                    let saved = cat.t("ai.export.saved");
                    let label = if card.saved() { saved } else { crate::doc_export::save_label(cat) };
                    if Button::secondary(&label).small().enabled(first.is_none() && card.idle()).show(ui, th).clicked() {
                        acts.push(Action::ExportDocs(i));
                    }
                });
            }
            Entry::Schedule { made, saved } => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(&made.title)
                            .font(th.font(Role::BodyStrong))
                            .color(th.c("text.primary")),
                    );
                    kit::caption(
                        ui,
                        th,
                        &cat.tf(
                            "ai.schedule.rows",
                            &[("cat", &made.cat), ("n", &made.rows.to_string())],
                        ),
                    );
                    if !made.preset.group.is_empty() {
                        kit::caption(
                            ui,
                            th,
                            &cat.tf("ai.export.group", &[("col", &made.preset.group.join(", "))]),
                        );
                    }
                    ui.horizontal(|ui| {
                        if Button::primary(&cat.t("ai.schedule.open"))
                            .small()
                            .show(ui, th)
                            .clicked()
                        {
                            acts.push(Action::OpenSchedule(i));
                        }
                        let label = cat.t(if *saved {
                            "ai.export.saved"
                        } else {
                            "ai.export.save"
                        });
                        if Button::secondary(&label)
                            .small()
                            .enabled(!*saved)
                            .show(ui, th)
                            .clicked()
                        {
                            acts.push(Action::ExportSchedule(i));
                        }
                    });
                });
            }
            Entry::Rule { def, text, saved } => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(&def.title)
                            .font(th.font(Role::BodyStrong))
                            .color(th.c("text.primary")),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .font(th.font(Role::Label))
                                .color(th.c("text.secondary")),
                        )
                        .wrap(),
                    );
                    let label = cat.t(if *saved {
                        "ai.rule.saved"
                    } else {
                        "ai.rule.save"
                    });
                    if Button::secondary(&label)
                        .small()
                        .enabled(!*saved)
                        .show(ui, th)
                        .clicked()
                    {
                        acts.push(Action::SaveRule(i));
                    }
                });
            }
            Entry::Found(f) => super::found::card(ui, cx, f, i, acts, hot),
            Entry::Clashes { draft, saved } => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(format!("{} ({})", draft.test, draft.pairs.len()))
                            .font(th.font(Role::BodyStrong))
                            .color(th.c("text.primary")),
                    );
                    let status = draft.accept.map(|a| cat.t(if a { "clash.status.approved" } else { "clash.status.active" }));
                    let who = draft.assignee.as_ref().map(|a| format!("{}: {a}", cat.t("links.coord.assignee")));
                    let said = draft.comment.as_ref().map(|c| format!("{}: {c}", cat.t("clash.comment")));
                    let why = (!draft.why.is_empty()).then(|| draft.why.clone());
                    for line in [status, why, who, said].into_iter().flatten() {
                        ui.add(
                            egui::Label::new(RichText::new(line).font(th.font(Role::Label)).color(th.c("text.secondary")))
                                .wrap(),
                        );
                    }
                    match *saved {
                        None => {
                            if Button::secondary(&cat.t("clash.save")).small().show(ui, th).clicked() {
                                acts.push(Action::SaveClashes(i));
                            }
                        }
                        Some(n) => {
                            let said = match n {
                                0 => cat.t("links.coord.rerun"),
                                n => cat.tf("links.coord.saved_n", &[("n", n.to_string().as_str())]),
                            };
                            ui.add(
                                egui::Label::new(RichText::new(said).font(th.font(Role::Label)).color(th.c("text.primary")))
                                    .wrap(),
                            );
                        }
                    }
                });
            }
            Entry::Issue { topic, saved } => {
                kit::card(ui, th, |ui| {
                    ui.label(
                        RichText::new(&topic.title)
                            .font(th.font(Role::BodyStrong))
                            .color(th.c("text.primary")),
                    );
                    if !topic.description.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&topic.description)
                                    .font(th.font(Role::Label))
                                    .color(th.c("text.secondary")),
                            )
                            .wrap(),
                        );
                    }
                    let n = topic.elements.len().to_string();
                    ui.label(
                        RichText::new(cat.tf("ai.issue.elements", &[("n", n.as_str())]))
                            .font(th.font(Role::Label))
                            .color(th.c("text.secondary")),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let keys: Vec<_> = topic.elements.iter().map(|e| (e.table.clone(), e.id)).collect();
                        if !keys.is_empty()
                            && Button::secondary(&cat.t("ai.issue.show")).small().show(ui, th).clicked()
                        {
                            acts.push(Action::ShowDraft(keys));
                        }
                        let label = cat.t(if saved.is_some() {
                            "ai.issue.saved"
                        } else {
                            "ai.issue.save"
                        });
                        if Button::secondary(&label)
                            .small()
                            .enabled(saved.is_none())
                            .show(ui, th)
                            .clicked()
                        {
                            acts.push(Action::SaveIssue(i));
                        }
                    });
                });
            }
            Entry::Req { offer, done } => super::requirements::card(ui, cx, offer, *done, i, acts),
        }
        // a turn ends with a wider gap than the parts inside it
        // the person's copy/edit row already spaces their bubble from the reply
        let gap = match (&items[i], items.get(i + 1)) {
            (Entry::User(_), _) => space::XS,
            (_, Some(Entry::User(_))) => space::LG,
            _ => space::SM,
        };
        ui.add_space(gap);
        i += 1;
    }
    reply_top
}

/// The assistant's name over its reply: the spark in the accent, then the name in a caption.
fn author(ui: &mut Ui, cx: &Cx<'_>, icons: &mut IconCache) {
    let th = cx.th;
    kit::row(ui, |ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        let s = icon_size::SM;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(s, s), egui::Sense::hover());
        icons.paint(ui, "spark", s as u32, rect, th.c("accent"));
        ui.add(
            egui::Label::new(
                RichText::new(ddc_ui::rtl::display(&cx.cat.t("ai.panel.title")).into_owned())
                    .font(th.font(Role::Caption))
                    .color(th.c("text.secondary")),
            )
            .selectable(false),
        );
    });
    ui.add_space(space::XXS);
}

/// Own message: 12 px corners, the one next to the author (bottom right) 4.
pub(super) fn bubble_radius(th: &ddc_ui::Theme) -> egui::CornerRadius {
    let r = th.radius("lg").round().clamp(0.0, 255.0) as u8;
    let corner = th.radius("sm").round().clamp(0.0, 255.0) as u8;
    egui::CornerRadius { nw: r, ne: r, sw: r, se: corner }
}

fn bubble(ui: &mut Ui, cx: &Cx<'_>, text: &str) {
    let th = cx.th;
    // right-to-left languages put the own bubble on the left and align its text to the right
    let rtl = ddc_ui::i18n::rtl();
    let side = if rtl { egui::Align::Min } else { egui::Align::Max };
    ui.with_layout(egui::Layout::top_down(side), |ui| {
        let max = ui.available_width() * BUBBLE_SHARE;
        Frame::new()
            .fill(th.c("ai.subtle"))
            .corner_radius(bubble_radius(th))
            .inner_margin(Margin::symmetric(space::MD as i8, space::SM as i8))
            .show(ui, |ui| {
                ui.set_max_width(max);
                ui.with_layout(egui::Layout::top_down(ddc_ui::i18n::text_align()), |ui| {
                    let font = th.font(Role::Body);
                    let w = ui.available_width();
                    // right-to-left text is wrapped logically first, then shaped and ordered per line
                    let shaped = ddc_ui::rtl::contains_rtl(text).then(|| {
                        ddc_ui::rtl::display_wrapped(text, rtl, w, |t| {
                            ui.fonts(|f| {
                                f.layout_no_wrap(t.to_owned(), font.clone(), th.c("text.primary")).size().x
                            })
                        })
                    });
                    let label = egui::Label::new(
                        RichText::new(shaped.as_deref().unwrap_or(text))
                            .font(font)
                            .color(th.c("text.primary")),
                    )
                    .selectable(true);
                    ui.add(if shaped.is_some() { label.extend() } else { label.wrap() });
                });
            });
    });
}

/// A run of tool calls is one quiet card; see `steps`.
fn tools(
    ui: &mut Ui,
    cx: &Cx<'_>,
    run: &[Entry],
    at: usize,
    link: super::steps::Link<'_>,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let run: Vec<&super::steps::Step> = run
        .iter()
        .filter_map(|e| match e {
            Entry::Tool(s) => Some(s),
            _ => None,
        })
        .collect();
    super::steps::card(ui, cx, &run, at, link, acts, hot);
}

pub(super) fn composer_id() -> egui::Id {
    egui::Id::new("ddc.ai.composer")
}

fn composer(
    ui: &mut Ui,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    f: &Facts,
    acts: &mut Vec<Action>,
) {
    let (th, cat) = (cx.th, cx.cat);
    let id = composer_id();
    // nothing to answer with: the field stays in place but cannot take input or send
    let off = !st.active_ready();
    // a new card is drawn disabled in its first frame, and a disabled field drops the keyboard
    if st.focus_input && !off && !ui.is_enabled() && ui.is_sizing_pass() {
        ui.ctx().request_repaint();
    } else if st.focus_input && !off {
        ui.memory_mut(|m| m.request_focus(id));
        st.focus_input = false;
    }
    let focused = ui.memory(|m| m.has_focus(id));
    st.composer_focused = focused;
    let idle = st.consent.is_none() && !f.busy && !st.starting;
    super::recall::keys(ui, id, &mut st.input, &mut st.recall, &st.log, focused && idle);
    let focused = ui.memory(|m| m.has_focus(id));
    // Enter sends and Shift+Enter breaks the line; `consume_key` alone would also take Shift+Enter
    let enter = focused
        && st.consent.is_none()
        && ui.input_mut(|i| {
            !i.modifiers.shift && !i.modifiers.command && i.consume_key(Modifiers::NONE, Key::Enter)
        });
    let first = !off && st.log.is_empty() && f.plan.is_none();
    let hint = cat.t(if off {
        "ai.composer.hint_off"
    } else if first && st.propose {
        "ai.composer.hint_first"
    } else if st.propose {
        "ai.composer.hint_propose"
    } else {
        "ai.composer.hint_read"
    });
    // one surface holds the field and its actions; the ring takes the accent while typing
    let ring = if focused && !off { th.c("accent") } else { th.c("border.control") };
    let surface = Frame::new()
        .fill(th.c("bg.input"))
        .stroke(egui::Stroke::new(ddc_ui::sem::stroke::CONTROL, ring))
        .corner_radius(th.radius("lg"))
        .inner_margin(surface_margin());
    let mut send = false;
    surface.show(ui, |ui| {
    let field = egui::ScrollArea::vertical()
        .id_salt("ddc.ai.composer_scroll")
        .max_height(input_max_height(th))
        .min_scrolled_height(input_min_height(th))
        .kit_show(ui, |ui| {
            ui.add(
                TextEdit::multiline(&mut st.input)
                    .id(id)
                    .interactive(!off)
                    .desired_rows(if first { FIRST_ROWS } else { COMPOSER_MIN_ROWS })
                    .desired_width(f32::INFINITY)
                    .margin(composer_margin())
                    .frame(false)
                    .horizontal_align(ddc_ui::i18n::text_align())
                    .hint_text(RichText::new(ddc_ui::rtl::display(&hint).into_owned()).color(th.c("text.secondary")))
                    .font(th.font(Role::Body))
                    .return_key(Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))),
            );
        });
    // `inner_rect` is the room the area was offered; the field shrinks to its text inside it
    #[cfg(test)]
    super::kit::probe::set_field(egui::Rect::from_min_size(
        field.inner_rect.min,
        field.inner_rect.size().min(field.content_size),
    ));
    #[cfg(not(test))]
    let _ = field;
    if off {
        return;
    }
    if focused && idle {
        paste_attachments(ui, st, acts);
    }
    let context = budget::context_of(st);
    let chips = budget::live_chips(st, cx);
    let bud = budget::measure(&st.input, &chips, context);
    let can_send = budget::can_send(&st.input, f.busy, bud.level);
    let send_tip = if bud.level == budget::Level::Block {
        budget::reason(cat, &bud)
    } else {
        cat.t("ai.composer.send_tip")
    };
    send = enter && can_send;
    // the toolbar inside the surface: attach and reference on the left, Send (or Stop) on the right
    kit::row(ui, |ui| {
        if !f.busy && !st.starting {
            if widgets::icon_button(ui, icons, th, super::glyph::ATTACH, false, &cat.t("ai.att.attach_tip")).clicked()
                || crate::file_pick::ready("ui:ai-files")
            {
                acts.push(Action::AttachFiles);
            }
            if widgets::icon_button(ui, icons, th, super::glyph::REFERENCE, false, &cat.t("ai.ref.attach_tip")).clicked()
                || crate::file_pick::ready("ui:ai-reference")
            {
                acts.push(Action::AttachReference);
            }
            if st.card.in_card && st.tab == 0 {
                let own = crate::ai::ask_level::shown_of_project(&cx.ed.model);
                // the answer settings fold to an icon before the level is cut
                let room = (ui.available_width() - 2.0 * kit::TARGET - 3.0 * ui.spacing().item_spacing.x).min(ASK_W);
                super::ask_bar::compact(ui, th, cat, icons, st.ask_user, own, room, acts);
            }
            answer_settings(ui, st, cx, icons, can_send, acts);
        }
        ui.with_layout(sides().0, |ui| {
        if f.busy || st.starting {
            let label = cat.t("ai.common.stop");
            let tip = cat.t("cmd.ai.cancel");
            let keys = logic::STOP_KEYS;
            if kit::round_button(ui, th, kit::Glyph::Stop, &label, &tip, keys, false, true).clicked() {
                acts.push(Action::Cancel);
            }
            return;
        }
        // Apply, or the consent choice, is the primary while it is shown: only one per surface
        let label = cat.t("ai.common.send");
        // an open question answers with its own button until the person types
        let asked = st.input.trim().is_empty() && !super::asks::waiting(&st.log).is_empty();
        let main = f.plan.is_none() && st.consent.is_none() && !asked;
        let glyph = kit::Glyph::Send;
        if kit::round_button(ui, th, glyph, &label, &send_tip, "Enter", main, can_send).clicked() {
            send = true;
        }
        });
    });
    });
    if off {
        return;
    }
    if !f.busy && !st.starting {
        // the keys are said until the first message; after that the Send tip tells them
        if st.log.is_empty() && f.plan.is_none() {
            ui.add_space(space::XXS);
            kit::caption(ui, th, &cat.t("ai.composer.keys_hint"));
        }
        let context = budget::context_of(st);
        let chips = budget::live_chips(st, cx);
        let bud = budget::measure(&st.input, &chips, context);
        let way = budget::way_out(&st.input, &chips, context);
        if let Some(w) = budget::row(ui, th, cat, &bud, way) {
            budget::apply(w, st, &chips, context);
        }
    }
    if send {
        st.recall.reset();
        acts.push(Action::Send(std::mem::take(&mut st.input), mode_of(st)));
        st.focus_input = true;
    }
}

/// Ctrl+V in the composer: pasted file paths attach those files instead of landing as text,
/// and a paste that brought no text may be an image on the clipboard.
fn paste_attachments(ui: &Ui, st: &mut PanelUi, acts: &mut Vec<Action>) {
    let (text, key) = ui.input(|i| {
        let text = i.events.iter().find_map(|e| match e {
            egui::Event::Paste(s) => Some(s.clone()),
            _ => None,
        });
        (text, i.modifiers.command && i.key_pressed(Key::V))
    });
    match text {
        Some(s) if !s.trim().is_empty() => {
            let paths = super::attach_ui::pasted_paths(&s);
            if !paths.is_empty() {
                st.input = st.input.replacen(&s, "", 1);
                acts.push(Action::AttachPaths(paths));
            }
        }
        _ if key => acts.push(Action::AttachClipboardImage),
        _ => {}
    }
}

fn status_line(
    ui: &mut Ui,
    st: &PanelUi,
    cx: &Cx<'_>,
    state: PanelState,
    f: &Facts,
    acts: &mut Vec<Action>,
) {
    let (th, cat) = (cx.th, cx.cat);
    let row = stream_status::stream_status(&st.stream, web_time::Instant::now());
    // frames only while a turn streams: an idle panel asks for none
    if let Some(after) = stream_status::repaint_after(&row).filter(|_| f.busy) {
        ui.ctx().request_repaint_after(after);
    }
    // The usage text and the status share one row only when both fit; otherwise the usage
    // text takes a row of its own, and every text is cut with an ellipsis to its room.
    let detail = super::cost_view::detail_of(&cx.ed.model);
    let left = st.estimate.balance;
    let step = st.estimate.step_max;
    let live_now = f.busy && row.live();
    let live = super::cost_view::Live {
        secs: live_now.then_some(row.secs),
        rate: if live_now { row.rate } else { None },
        step: live_now.then(|| st.journal.steps.len() as u32 + 1),
    };
    let used = super::cost_view::usage_text(cat, detail, &st.usage, live);
    let diverges = used.as_ref().is_some_and(|u| u.diverges);
    let usage_text = (detail != super::cost_view::Detail::Off).then(|| {
        let line = used.map(|u| u.text).unwrap_or_default();
        let est = (!f.busy && st.journal_open).then(|| usual_turn(ui.ctx(), &cx.ed.model, cat)).flatten();
        with_balance(cat, line, step, left, est)
    }).filter(|t| !t.is_empty());
    // a running answer is told by the waiting card, where the answer will stand
    let in_card = state == PanelState::Streaming && !row.stalled && !row.local_busy;
    let status_text = if in_card {
        String::new()
    } else if f.busy && row.live() {
        let line = stream_status::row_text(&row, &|k, a| cat.tf(k, a));
        let made = stream_status::made_text(cat, &row.made);
        stream_status::with_made(line, &row, &made, &cat.t("ai.stream.sep"))
    } else if !matches!(state, PanelState::Idle | PanelState::Error) {
        // a failure is told in full by its own card
        cat.t(logic::state_key(state))
    } else {
        String::new()
    };
    let font = th.font(Role::Caption);
    let width = |t: &str| {
        ui.painter()
            .layout_no_wrap(t.to_owned(), font.clone(), egui::Color32::WHITE) // design-lint: data
            .size()
            .x
    };
    let gap = ui.spacing().item_spacing.x;
    let mut buttons = 0.0;
    let more = !st.sent.is_empty() || !st.journal.steps.is_empty() || usage_text.is_some();
    if more {
        buttons += width(&cat.t("ai.step.details")) + BUTTON_PAD + gap;
    }
    let stop_w = if row.stalled || row.local_busy { width(&cat.t("ai.stream.stop")) + BUTTON_PAD + gap } else { 0.0 };
    let spinner_w = if f.busy && !in_card { ui.spacing().interact_size.y + gap } else { 0.0 };
    let layout = status_layout(
        ui.available_width(),
        width(&status_text) + CARET_W,
        0.0,
        buttons + stop_w + spinner_w,
        gap,
    );
    if detail != super::cost_view::Detail::Off {
        meter_row(ui, st, cx, acts);
    } else if super::cost_stop::near_limit(st, cx) {
        super::cost_stop::meter(ui, st, cx, acts);
    }
    if status_text.is_empty() && !row.incomplete && !more {
        return;
    }
    kit::row(ui, |ui| {
        if f.busy && !in_card {
            kit::spinner(ui, th);
        }
        if f.busy && row.live() && !in_card {
            let line = status_text.clone();
            let line = if row.caret {
                let calm = th.reduced_motion || ui.ctx().style().animation_time <= 0.0;
                let t = ui.ctx().input(|i| i.time);
                if !calm {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                }
                // the caret keeps its width when off so the line does not jitter
                let c = if crate::ai::ghost::caret_visible(t, calm) { "\u{258c}" } else { "\u{2002}" };
                format!("{line} {c}")
            } else {
                line
            };
            let r = elided_caption(ui, th, &line, layout.status_room, "text.secondary");
            if let Some(name) = &row.tool {
                r.on_hover_text(cat.t(&logic::tool_key(name)));
            }
            if (row.stalled || row.local_busy)
                && Button::quiet(&cat.t("ai.stream.stop"))
                    .small()
                    .tooltip(&cat.t("cmd.ai.cancel"), logic::STOP_KEYS)
                    .show(ui, th)
                    .clicked()
            {
                acts.push(Action::Cancel);
            }
        } else {
            // the greeting is the empty panel's own title; idle, the line stays quiet
            if !status_text.is_empty() {
                elided_caption(ui, th, &status_text, layout.status_room, "text.secondary");
            }
            if row.incomplete {
                kit::caption(ui, th, &cat.t("ai.stream.incomplete"));
            }
        }
        ui.with_layout(sides().0, |ui| {
            if !more {
                return;
            }
            let r = Button::quiet(&cat.t("ai.step.details")).small().show(ui, th);
            egui::Popup::menu(&r).id(egui::Id::new("ddc.ai.details.menu")).show(|ui| {
                ui.set_width(DETAILS_W.min(ui.ctx().screen_rect().width() - 2.0 * space::MD));
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    details(ui, st, cx, usage_text.as_deref(), diverges, acts)
                });
            });
        });
    });
    if st.journal_open && !st.journal.steps.is_empty() {
        step_feed(ui, &st.journal, cx, acts);
    }
}

/// The turn's tokens and money as the provider reports them, and what the project's cap leaves
/// against the costliest step. Plain text that changes with each reported step: nothing moves.
fn meter_row(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    let m = &cx.ed.model;
    let spent = super::connect::shown_spent(m) + st.spent_pending;
    // the cap itself is the project meter's; here only the warning that one step may not fit
    let cap = super::cost_view::limit_view(cat, st.estimate.step_max, crate::ai::cost_guard::shown_cap(m), spent)
        .filter(|c| c.over);
    let meter = super::cost_view::meter(cat, &st.usage.turn, &st.journal.steps);
    if meter.is_none() && cap.is_none() && !super::cost_stop::shows(st, cx) {
        return;
    }
    // one row with the project meter, which alone would take a row of its own
    kit::row_wrapped(ui, |ui| {
        super::cost_stop::meter_items(ui, st, cx, acts);
        if let Some(t) = &meter {
            let mut tip = super::cost_view::meter_tip(cat, &st.journal.steps);
            let mut t = t.clone();
            if st.usage.unpriced {
                t = format!("{t} \u{b7} {}", cat.t("ai.cost.no_price"));
            }
            if st.usage.estimated {
                t = format!("\u{2248} {t}");
                tip = format!("{tip}\n{}", cat.t("ai.cost.estimated"));
            }
            if let Some(date) = &st.price_date {
                tip = format!("{tip}\n{}", cat.tf("ai.cost.price_date", &[("date", date)]));
                if ddc_ai::profile::price_is_old(date, &ddc_ai::profile::price_day()) {
                    tip = format!("{tip}\n{}", cat.t("ai.cost.price_old"));
                }
            }
            let r = kit::say(ui, th, &t, Role::Numeric, "text.secondary");
            if !tip.is_empty() {
                r.on_hover_text(tip.trim());
            }
        }
        if let Some(t) = super::cost_view::chat_total(cat, &st.usage) {
            kit::say(ui, th, &t, Role::Numeric, "text.secondary");
        }
        if let Some(c) = &cap {
            let color = if c.over { "warning" } else { "text.secondary" };
            kit::say(ui, th, &c.text, Role::Caption, color);
        }
    });
}

/// What the last requests used, sent and did.
fn details(
    ui: &mut Ui,
    st: &PanelUi,
    cx: &Cx<'_>,
    usage: Option<&str>,
    diverges: bool,
    acts: &mut Vec<Action>,
) {
    let (th, cat) = (cx.th, cx.cat);
    if let Some(line) = usage {
        // money says more than tokens: these wait in the tooltip when there is a price
        match line.split_once(" · ").filter(|_| st.usage.cost.is_some()) {
            Some((tokens, money)) => {
                let tip = format!("{tokens}
{}", cat.t("ai.usage.cost_tip"));
                usage_caption(ui, th, money, diverges).on_hover_text(tip);
            }
            None => {
                usage_caption(ui, th, line, diverges);
            }
        }
    }
    let steps = st.journal.steps.len();
    if steps > 0 {
        let label = cat.tf("ai.journal.open", &[("n", &steps.to_string())]);
        if Button::quiet(&label).show(ui, th).clicked() {
            acts.push(Action::ToggleJournal);
        }
    }
    if !st.sent.is_empty() && Button::quiet(&cat.t("cmd.ai.what_sent")).show(ui, th).clicked() {
        acts.push(Action::OpenSent);
    }
}

/// Width of the details list.
const DETAILS_W: f32 = 260.0;

/// The end of the plan card: always in view, joined to the list that scrolls above it.
fn plan_foot(ui: &mut Ui, th: &ddc_ui::Theme, add: impl FnOnce(&mut Ui)) -> f32 {
    let r = th.radius("lg").round().clamp(0.0, 255.0) as u8;
    Frame::new()
        .fill(th.c("bg.panel"))
        .stroke(egui::Stroke::new(ddc_ui::sem::stroke::HAIRLINE, th.c("border.subtle")))
        .corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: r, se: r })
        .inner_margin(Margin::same(space::MD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        })
        .response
        .rect
        .height()
}

/// Room a small button takes beyond its label, and the caret's width in the status text.
const BUTTON_PAD: f32 = 24.0;
const CARET_W: f32 = 10.0;

/// Where the status row's parts go: the usage text beside them when all fit, otherwise on a row
/// of its own; `status_room` is what the status text may take before it is cut.
#[derive(Debug, PartialEq)]
struct StatusLayout {
    #[cfg_attr(not(test), allow(dead_code))]
    stacked: bool,
    status_room: f32,
}

fn status_layout(avail: f32, status_w: f32, usage_w: f32, fixed_w: f32, gap: f32) -> StatusLayout {
    let beside = status_w + usage_w + fixed_w + 2.0 * gap;
    let stacked = usage_w > 0.0 && beside > avail;
    let taken = if stacked || usage_w == 0.0 { fixed_w } else { fixed_w + usage_w + gap };
    StatusLayout { stacked, status_room: (avail - taken - gap).max(0.0) }
}

/// The usage text; in the warning colour when the server's price and the estimate disagree.
fn usage_caption(ui: &mut Ui, th: &ddc_ui::Theme, line: &str, diverges: bool) -> egui::Response {
    if !diverges {
        return kit::caption(ui, th, line);
    }
    ui.label(RichText::new(line).font(th.font(Role::Caption)).color(th.c("warning")))
}

/// A caption no wider than `room`, cut with an ellipsis; the whole text on hover when cut.
fn elided_caption(ui: &mut Ui, th: &ddc_ui::Theme, text: &str, room: f32, color: &str) -> egui::Response {
    let h = ui.spacing().interact_size.y;
    ui.allocate_ui_with_layout(
        egui::vec2(room.max(1.0), h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            widgets::elided_label(
                ui,
                text,
                th.font(Role::Caption),
                th.c(color),
            )
        },
    )
    .inner
}

/// The step feed of the last request: a line per model step, the totals, and the export.
fn step_feed(ui: &mut Ui, j: &ddc_ai::TaskJournal, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    crate::ui_kit::column(ui, |ui| {
        let top = super::cost_view::costliest(&j.steps);
        for (i, s) in j.steps.iter().enumerate() {
            let line = logic::step_line(cat, s);
            if top == Some(i) {
                ui.label(RichText::new(line).font(th.font(Role::Caption)).color(th.c("warning")))
                    .on_hover_text(cat.t("ai.cost.costliest"));
            } else {
                kit::caption(ui, th, &line);
            }
        }
        ui.horizontal(|ui| {
            kit::caption(ui, th, &logic::journal_total_line(cat, j));
            if Button::quiet(&cat.t("ai.journal.export"))
                .small()
                .show(ui, th)
                .clicked()
            {
                acts.push(Action::ExportJournal);
            }
            if Button::quiet(&cat.t("ai.cost.export_project")).small().show(ui, th).clicked() {
                acts.push(Action::ExportTurns);
            }
        });
    });
}

/// Which connection controls the header carries. With no connection there is nothing to pick
/// and nothing to answer with: the body's one button is the way in.
#[derive(Debug, PartialEq, Eq)]
struct HeaderParts {
    picker: bool,
    mode: bool,
    /// Context chips and the tab bar: only with a usable connection.
    strip: bool,
}

fn header_parts(has_profiles: bool, ready: bool) -> HeaderParts {
    HeaderParts {
        picker: has_profiles,
        mode: has_profiles,
        strip: ready,
    }
}

fn shows_connect_cta(state: PanelState, log_empty: bool) -> bool {
    state == PanelState::NoProfile && log_empty
}

/// Starter prompts; those about "the selected elements" only when something is selected.
fn suggestion_keys(with_selection: bool) -> Vec<(&'static str, Mode)> {
    let mut list = vec![];
    if with_selection {
        list.push(("ai.prompt.explain", Mode::ReadOnly));
    }
    list.push(("ai.suggest.count", Mode::ReadOnly));
    list.push(("ai.suggest.check", Mode::ReadOnly));
    if with_selection {
        list.push(("ai.suggest.replace", Mode::Propose));
    }
    list
}

/// Tokens of the session, then the estimated cost with what it is based on.
pub(super) fn usage_line(cat: &ddc_ui::Catalog, used: u64, cost: Option<f64>) -> String {
    let mut line = cat.tf("ai.usage.tokens", &[("n", &logic::fmt_tokens(used))]);
    if let Some(c) = cost {
        line.push_str(" · ");
        let cost = super::cost_view::money(cat, c);
        line.push_str(&cat.tf("ai.usage.cost", &[("cost", &cost)]));
    }
    line
}

/// What the project's earlier turns usually took, read from the log at most every few seconds.
fn usual_turn(ctx: &egui::Context, m: &ddc_model::Model, cat: &ddc_ui::Catalog) -> Option<String> {
    type Slot = (f64, Option<super::cost_view::PlanEstimate>);
    let id = egui::Id::new("ai_usual_turn");
    let now = ctx.input(|i| i.time);
    let (at, est): Slot = ctx.data(|d| d.get_temp(id)).unwrap_or((f64::NEG_INFINITY, None));
    let est = if now - at < 5.0 {
        est
    } else {
        let e = super::cost_view::plan_estimate(&super::cost_view::turn_rows(m));
        ctx.data_mut(|d| d.insert_temp::<Slot>(id, (now, e)));
        e
    };
    est.map(|e| super::cost_view::estimate_text(cat, &e))
}

/// The cost of one step at most, the key's limit and the account's money apart (they are
/// different pools), and what a turn usually takes: weighed before a long plan runs.
pub(super) fn with_balance(
    cat: &ddc_ui::Catalog,
    line: String,
    step: Option<f64>,
    left: Option<ddc_ai::gateway::Balance>,
    usual: Option<String>,
) -> String {
    let num = |v: f64| crate::units::fmt_num_lang(v, 2, cat.lang);
    let parts = [
        step.map(|s| cat.tf("ai.usage.step_max", &[("cost", &num(s))])),
        left.and_then(|b| b.key).map(|v| cat.tf("ai.cost.key_left", &[("v", &num(v))])),
        left.and_then(|b| b.account).map(|v| cat.tf("ai.cost.account_left", &[("v", &num(v))])),
        usual,
    ];
    std::iter::once(line)
        .chain(parts.into_iter().flatten())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_usage_never_share_a_row_they_do_not_fit() {
        // the long working line with a long usage text, in a narrow panel
        let l = status_layout(300.0, 220.0, 240.0, 80.0, 6.0);
        assert!(l.stacked);
        assert!(l.status_room <= 300.0 - 80.0);
        // room enough: side by side, and the status keeps what the usage text leaves
        let l = status_layout(900.0, 220.0, 240.0, 80.0, 6.0);
        assert!(!l.stacked);
        assert!(l.status_room >= 220.0, "{l:?}");
        assert!(l.status_room + 240.0 + 80.0 <= 900.0);
        // no usage text, nothing to stack
        assert!(!status_layout(100.0, 220.0, 0.0, 80.0, 6.0).stacked);
    }

    #[test]
    fn balance_follows_the_usage_line() {
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        for k in ["ai.cost.key_left", "ai.cost.account_left", "ai.usage.step_max"] {
            assert_ne!(cat.t(k), k);
        }
        let both = ddc_ai::gateway::Balance { account: Some(3.25), key: Some(1.5) };
        let line = with_balance(&cat, usage_line(&cat, 1200, Some(0.5)), Some(0.75), Some(both), None);
        assert!(line.contains("3.25") && line.contains("1.50") && line.contains("0.50") && line.contains("0.75"), "{line}");
        let (k, a) = (line.find("1.50").unwrap(), line.find("3.25").unwrap());
        assert!(k < a, "key and account are two figures: {line}");
        let only = ddc_ai::gateway::Balance { account: Some(1.0), key: None };
        let before = with_balance(&cat, String::new(), Some(0.75), Some(only), Some("usual".into()));
        assert!(before.contains("1.00") && !before.contains("1.50") && before.ends_with("usual") && !before.starts_with(" ·"), "{before}");
        assert_eq!(with_balance(&cat, String::new(), None, None, None), "");
    }

    #[test]
    fn composer_placeholder_fits_320_px_panel() {
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = egui::Context::default();
        let avail = 320.0 - 2.0 * space::LG - surface_margin().sum().x - composer_margin().sum().x;
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            let mut widths = Vec::new();
            for _ in 0..2 {
                widths.clear();
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    th.apply(ctx);
                    for k in ["ai.composer.hint_propose", "ai.composer.hint_read"] {
                        let t = cat.t(k);
                        assert_ne!(t, k, "{k} in {lang:?}");
                        let w = ctx.fonts(|f| {
                            f.layout_no_wrap(t, th.font(Role::Body), egui::Color32::WHITE)
                                .size()
                                .x
                        });
                        widths.push((k, w));
                    }
                });
            }
            for (k, w) in widths {
                assert!(w > 0.0 && w <= avail, "{k} {lang:?}: {w} > {avail}");
            }
            assert_ne!(cat.t("ai.composer.keys_hint"), "ai.composer.keys_hint", "{lang:?}");
        }
    }

    #[test]
    fn send_and_reference_buttons_fit_the_reserve() {
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = egui::Context::default();
        let reserve = th.d().row * SEND_RESERVE_ROWS;
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            let mut total = 0.0;
            for _ in 0..2 {
                total = 0.0;
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    th.apply(ctx);
                    for k in ["ai.common.send", "ai.common.stop", "ai.ref.attach"] {
                        let t = cat.t(k);
                        assert_ne!(t, k, "{k} in {lang:?}");
                        let w = ctx.fonts(|f| {
                            f.layout_no_wrap(t, th.font(Role::Body), egui::Color32::WHITE).size().x
                        });
                        // Reference is an icon beside it; Stop never sits beside Send
                        if k == "ai.common.send" {
                            total += w + 2.0 * space::MD;
                        }
                    }
                });
            }
            assert!(total > 0.0 && total <= reserve, "{lang:?}: {total} > {reserve}");
        }
    }

    #[test]
    fn composer_min_height_is_two_rows() {
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let body = th.font(Role::Body).size;
        assert!(COMPOSER_MIN_ROWS >= 2);
        assert!(input_min_height(&th) >= 2.0 * body + composer_margin().sum().y);
        assert!(input_min_height(&th) <= th.d().row * COMPOSER_ROWS);
    }

    #[test]
    fn no_profile_shows_one_connect_action() {
        assert_eq!(
            header_parts(false, false),
            HeaderParts {
                picker: false,
                mode: false,
                strip: false
            },
            "the header has no second connect button and no live mode switch"
        );
        assert!(shows_connect_cta(PanelState::NoProfile, true));
        assert!(!shows_connect_cta(PanelState::Idle, true));
        assert_eq!(
            header_parts(true, true),
            HeaderParts {
                picker: true,
                mode: true,
                strip: true
            }
        );
    }

    #[test]
    fn follow_ups_fit_what_came_last() {
        assert!(next_keys(None, false).is_empty());
        assert!(next_keys(Some(&Entry::User("q".into())), true).is_empty());
        let a = Entry::Assistant("a".into());
        let plain: Vec<_> = next_keys(Some(&a), false).into_iter().map(|k| k.0).collect();
        assert_eq!(plain, ["ai.next.sources", "ai.next.propose"]);
        assert_eq!(next_keys(Some(&a), true).len(), 3, "a selection adds the explain prompt");
        assert!(next_keys(Some(&a), true).iter().any(|(_, m)| *m == Mode::Propose));
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            for k in ["ai.next.sources", "ai.next.propose", "ai.next.check_change"] {
                assert_ne!(cat.t(k), k, "{k} in {lang:?}");
            }
        }
    }

    #[test]
    fn replace_suggestion_needs_selection() {
        let keys = |sel| -> Vec<&'static str> {
            suggestion_keys(sel).into_iter().map(|(k, _)| k).collect()
        };
        assert!(!keys(false).contains(&"ai.suggest.replace"));
        assert!(!keys(false).contains(&"ai.prompt.explain"));
        assert!(keys(true).contains(&"ai.suggest.replace"));
        assert!(keys(true).contains(&"ai.prompt.explain"));
        assert!(suggestion_keys(true)
            .iter()
            .any(|(k, m)| *k == "ai.suggest.replace" && *m == Mode::Propose));
    }

    #[test]
    fn cost_caption_is_labelled() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            for k in ["ai.usage.cost", "ai.usage.cost_tip", "ai.panel.close"] {
                assert_ne!(cat.t(k), k, "{k} in {lang:?}");
            }
            let bare = usage_line(&cat, 1200, None);
            let line = usage_line(&cat, 1200, Some(0.125));
            let num = crate::units::fmt_num_lang(0.125, 2, lang);
            assert!(line.starts_with(&bare), "{line}");
            let tail = &line[bare.len()..];
            assert!(tail.contains(&num), "{line}");
            assert!(tail.contains('≈'), "approximate sign: {line}");
            assert!(
                tail.trim_start_matches(" · ").chars().count() > num.chars().count() + 2,
                "more than a bare number: {line}"
            );
        }
    }
}

#[cfg(test)]
mod prompt_icon_tests {
    /// Example prompts may show their subject (a door, a shed roof, a type swap, "why"), never a
    /// command picture with another meaning: the Home 3D camera is not "build a house".
    #[test]
    fn example_prompts_do_not_borrow_unrelated_command_icons() {
        let subject = ["check-mark", "swap-type", "spark-why", "door", "roof-shed", "spark", "ai-build"];
        let keys = ["ai.suggest.check", "ai.suggest.replace", "ai.prompt.explain", "ai.suggest.count", "ai.start.ex1", "ai.start.ex2", "ai.other"];
        let names = ddc_ui::icons::names();
        let bad: Vec<String> = keys
            .iter()
            .map(|k| (*k, super::prompt_icon(k)))
            .filter(|(_, i)| !subject.contains(i) || !names.contains(i))
            .map(|(k, i)| format!("{k}={i}"))
            .collect();
        assert!(bad.is_empty(), "example prompts with an unrelated icon: {bad:?}");
    }
}
