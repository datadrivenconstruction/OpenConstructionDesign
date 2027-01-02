// SPDX-License-Identifier: AGPL-3.0-or-later
//! Why a greyed control is off: the tooltip, the answer to a press and the screen reader's description.
//! Keys are `off_why.<key>` in the catalogs.

use egui::{InnerResponse, Response, Sense, Ui};

/// [`Ui::add_enabled_ui`] that says `off_why.<key>` while `on` is false.
pub(crate) fn gate<R>(ui: &mut Ui, on: bool, key: &str, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    gate_text(ui, on, || crate::tr(&format!("off_why.{key}"), &[]), add)
}

/// [`gate`] with a reason built at the call.
pub(crate) fn gate_text<R>(ui: &mut Ui, on: bool, why: impl FnOnce() -> String, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let out = ui.add_enabled_ui(on, add);
    if !on {
        // the scope itself is not greyed, so it takes no disabled tooltip of its own
        let at = ui.interact(out.response.rect, out.response.id.with("off_why"), Sense::hover());
        let why = why();
        at.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, false, &why));
        press(&at, &why);
        at.on_hover_text(ddc_ui::rtl::display(&why).into_owned());
    }
    out
}

/// Greyed as `add_enabled_ui` does it, without a reason: for wrappers, whose caller says it.
pub(crate) fn greyed<R>(ui: &mut Ui, on: bool, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    ui.scope(|ui| {
        if !on {
            ui.disable();
        }
        add(ui)
    })
}

pub(crate) trait Why {
    /// Says `off_why.<key>` while the control is off.
    fn why_off(self, key: &str) -> Self;
    /// Says `text` while the control is off, for a reason built at the call.
    fn why_text(self, text: &str) -> Self;
    /// Says `text` in the tooltip and to the screen reader while the control is off.
    fn why_hover(self, text: impl Into<String>) -> Self;
}

impl Why for Response {
    fn why_hover(self, text: impl Into<String>) -> Self {
        if self.enabled() {
            return self;
        }
        let why = text.into();
        describe(&self, &why);
        press(&self, &why);
        self.on_disabled_hover_text(ddc_ui::rtl::display(&why).into_owned())
    }

    fn why_off(self, key: &str) -> Self {
        if self.enabled() {
            return self;
        }
        let why = crate::tr(&format!("off_why.{key}"), &[]);
        describe(&self, &why);
        press(&self, &why);
        self.on_disabled_hover_text(ddc_ui::rtl::display(&why).into_owned())
    }

    fn why_text(self, text: &str) -> Self {
        if !self.enabled() {
            describe(&self, text);
            press(&self, text);
        }
        self
    }
}

/// A press on a greyed control says the reason too: a finger has no hover.
fn press(r: &Response, why: &str) {
    if ddc_ui::widgets::field::pressed_off(r) {
        ddc_ui::widgets::field::note_off(&r.ctx, why);
    }
}

fn describe(r: &Response, why: &str) {
    r.ctx.accesskit_node_builder(r.id, |node| node.set_description(why.to_owned()));
}

#[cfg(test)]
#[path = "off_why_tests.rs"]
mod tests;
