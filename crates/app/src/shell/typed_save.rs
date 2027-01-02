// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ctrl+S, Ctrl+O, Ctrl+N and the closing of the window while a field is typed in. A field gives its value to the
//! model when it is left, so it is left first and the act runs in the next frame. A value that was
//! refused stops the act.

use ddc_ui::notify::Level;

use super::EditorApp;
use crate::editor::Editor;

pub(super) struct TypedSave {
    then: Then,
    /// The field gets the focus back: the typing goes on in it.
    field: egui::Id,
    /// Set when the field was left; `None` waits for a frame that has not drawn its fields yet.
    left: Option<Before>,
}

enum Then {
    Run(String),
    Close,
}

/// Commands that save or leave the project.
pub(super) fn takes_field(id: &str) -> bool {
    matches!(id, "file.save" | "file.save_as" | "file.save_copy" | "file.new" | "file.open")
}

/// What was told and stored before typed values go into the model.
pub(crate) struct Before {
    refused: u64,
    head: u64,
    status: Option<String>,
}

impl Editor {
    pub(crate) fn before_typed(&mut self) -> Before {
        // taken out, so the same refusal told twice is seen twice
        Before { refused: self.refused, head: self.model.change_head(), status: self.status.take() }
    }

    /// `true` when a typed value was refused since `b`. A bare status text without a change of the
    /// model counts as a refusal too, so a field that forgets to say so cannot pass as stored.
    pub(crate) fn typed_refused(&mut self, b: Before) -> bool {
        let bare = self.status.is_some() && self.status_severity().is_none();
        if self.status.is_none() {
            self.status = b.status;
        }
        self.refused != b.refused || (bare && self.model.change_head() == b.head)
    }
}

impl EditorApp {
    pub(super) fn save_after_field(&mut self, ctx: &egui::Context, id: String) {
        let Some(field) = ctx.memory(|m| m.focused()) else {
            self.run(&id);
            return;
        };
        let left = Some(self.leave_field(ctx, field));
        self.typed_save = Some(TypedSave { then: Then::Run(id), field, left });
    }

    /// The window is asked to close: `true` when a field has to give its value first. The close
    /// is asked again by itself.
    pub(crate) fn close_after_field(&mut self, ctx: &egui::Context) -> bool {
        let again = matches!(&self.typed_save, Some(TypedSave { then: Then::Close, .. }));
        // the start page draws no fields of the project
        if std::mem::take(&mut self.field_left) || again || self.chrome.start.open {
            if again {
                self.typed_save = None;
            }
            return false;
        }
        let Some(field) = ctx.memory(|m| m.focused()) else { return false };
        self.typed_save = Some(TypedSave { then: Then::Close, field, left: None });
        ctx.request_repaint();
        true
    }

    fn leave_field(&mut self, ctx: &egui::Context, field: egui::Id) -> Before {
        ctx.memory_mut(|m| m.surrender_focus(field));
        ctx.request_repaint();
        crate::phase_ui::told_unread();
        self.ed.before_typed()
    }

    /// The frame after: the field was drawn without the focus and has given or refused its value.
    pub(super) fn save_waiting(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.typed_save.take() else { return };
        let Some(before) = w.left.take() else {
            w.left = Some(self.leave_field(ctx, w.field));
            self.typed_save = Some(w);
            return;
        };
        // a field of a window drawn late in the frame is told here
        crate::ui_kit::say_refusals(ctx, &mut self.ed);
        let quiet = self.ed.status.is_none();
        let mut refused = self.ed.typed_refused(before);
        if refused && matches!(w.then, Then::Close) && crate::phase_ui::told_unread() {
            // its text stays in the Phases window and the question about unsaved work names it
            refused = false;
        }
        refused |= !crate::project_ui::commit_typed(self);
        if quiet && !refused {
            // the text put back is no news
            self.last_status = self.ed.status.clone();
        }
        let save = matches!(w.then, Then::Run(_));
        if refused || (save && self.modal_up()) {
            self.tell_not_saved();
        } else {
            match w.then {
                Then::Run(id) => {
                    self.run(&id);
                }
                Then::Close => {
                    self.field_left = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
            }
        }
        if !self.modal_up() && ctx.memory(|m| m.focused()).is_none() {
            ctx.memory_mut(|m| m.request_focus(w.field));
        }
    }

    /// The project is not saved, with the reason a value was refused for.
    pub(crate) fn tell_not_saved(&mut self) {
        let title = self.sh.cat.t("save_fail.save_fail.title");
        let text = match self.ed.status.as_deref() {
            Some(why) if !why.is_empty() => format!("{title}: {why}"),
            _ => title,
        };
        self.sh.toasts.push(Level::Warning, text, None);
    }
}
