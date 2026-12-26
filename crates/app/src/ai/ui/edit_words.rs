// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Change with words": one small field at the selection. What it sends is a turn limited to the
//! selected elements; progress, cancel, the plan card, Apply and undo are the assistant's own.

use super::{with, PanelUi};
use crate::ai::edit_scope;
use crate::ai::session::with_session;
use crate::editor::Sel;
use crate::shell::EditorApp;
use ddc_ai::Mode;
use ddc_model::ElKey;
use ddc_ui::theme::space;
use ddc_ui::widgets::Button;

const WIDTH: f32 = 320.0;

/// The open field.
pub struct Words {
    sel: Vec<Sel>,
    keys: Vec<ElKey>,
    text: String,
    at: egui::Pos2,
    focus: bool,
}

/// Opens the field at `at` for the current selection; `false` when it holds no element.
pub fn open(app: &mut EditorApp, at: egui::Pos2) -> bool {
    let sel = app.ed.selection.clone();
    let keys = edit_scope::keys(&sel);
    if keys.is_empty() {
        return false;
    }
    with(|st| {
        st.init(app);
        st.words = Some(Words { sel, keys, text: String::new(), at, focus: true });
    });
    true
}

enum Act {
    Send,
    Cancel,
    Connect,
}

/// Per frame: the field while it is open, and the end of a limit whose change is done with.
pub fn draw(app: &mut EditorApp, ctx: &egui::Context) {
    with(|st| {
        let (planned, busy) = with_session(|s| {
            s.as_ref().map_or((false, false), |u| (u.plan().is_some_and(|p| !p.items.is_empty()), u.is_busy()))
        });
        lift(st, planned, busy);
        let Some(mut w) = st.words.take() else { return };
        if w.sel != app.ed.selection {
            return;
        }
        let ready = st.active_ready();
        let th = app.sh.theme.clone();
        let cat = &app.sh.cat;
        let shown = |s: String| ddc_ui::rtl::display(&s).into_owned();
        let mut act = None;
        let screen = ctx.screen_rect();
        let width = WIDTH.min(screen.width() - 2.0 * space::XL);
        egui::Area::new(egui::Id::new("ddc.ai.edit_words"))
            .order(egui::Order::Foreground)
            .fixed_pos(w.at)
            .constrain_to(screen)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(width);
                    let title = cat.t("ai.sel_edit.title").replace("{only}", &edit_scope::names(&w.keys));
                    ui.label(egui::RichText::new(shown(title)).strong());
                    let mut field = None;
                    if ready {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut w.text)
                                .id(egui::Id::new("ddc.ai.edit_words.text"))
                                .desired_width(width)
                                .hint_text(shown(cat.t("ai.sel_edit.hint"))),
                        );
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            act = Some(Act::Send);
                        }
                        field = Some(r);
                    } else {
                        ui.label(shown(cat.t("ai.sel_edit.no_key")));
                    }
                    if busy {
                        ui.label(shown(cat.t("ai.sel_edit.busy")));
                    }
                    ui.horizontal(|ui| {
                        if ready {
                            if Button::primary(&shown(cat.t("ai.sel_edit.send"))).show(ui, &th).clicked() {
                                act = Some(Act::Send);
                            }
                        } else if Button::primary(&shown(cat.t("ai.sel_edit.connect"))).show(ui, &th).clicked() {
                            act = Some(Act::Connect);
                        }
                        if Button::quiet(&shown(cat.t("ai.sel_edit.cancel"))).show(ui, &th).clicked() {
                            act = Some(Act::Cancel);
                        }
                    });
                    if let Some(r) = field {
                        if std::mem::take(&mut w.focus) {
                            r.request_focus();
                        }
                    }
                });
            });
        // Esc closes the field and keeps the selection
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            act = Some(Act::Cancel);
        }
        match act {
            Some(Act::Cancel) => {}
            Some(Act::Connect) => {
                st.set_open(app, true);
                st.settings_open = true;
            }
            Some(Act::Send) if ready && !busy && !w.text.trim().is_empty() => {
                st.watch_project(app);
                st.set_open(app, true);
                st.tab = 0;
                st.use_selection = true;
                // a new limit starts from its own keys, not from what an earlier one grew to
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.set_scope(None);
                    }
                });
                st.scope = Some(w.keys);
                st.scope_had_plan = false;
                st.submit(app, w.text, Mode::Propose, false);
            }
            _ => st.words = Some(w),
        }
    });
}

/// The limit ends with its change (applied or discarded) and with the conversation.
fn lift(st: &mut PanelUi, planned: bool, busy: bool) {
    if st.scope.is_none() {
        return;
    }
    if (st.scope_had_plan && !planned && !busy) || (st.log.is_empty() && st.pending.is_none()) {
        st.scope = None;
    }
    st.scope_had_plan = planned;
}
