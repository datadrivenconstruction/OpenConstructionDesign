// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The panel's call shapes over the shared widgets (`ddc_ui::widgets`) and the dialog scaffold
//! (`ui_kit`). Nothing is drawn here except what the shared kit has no widget for: a caption,
//! the hover row and the second action of an inline error.

use ddc_ui::theme::Role;
use ddc_ui::widgets;
use ddc_ui::Theme;
use egui::{self, Response, RichText, Stroke, StrokeKind, Ui};

pub use ddc_ui::theme::space;
pub use ddc_ui::widgets::surface::spinner;
pub use ddc_ui::widgets::{badge, checkbox, elided_label, loading_state, tab_bar, Tone};

pub use crate::ui_kit::{dialog_footer, DialogSize};

/// The shared button with an `enabled` switch.
pub struct Button<'a> {
    inner: widgets::Button<'a>,
    enabled: bool,
    primary: bool,
    label: &'a str,
}

/// Buttons a headless frame drew: the state tests count primaries and measure widths.
#[cfg(test)]
pub mod probe {
    use std::cell::RefCell;

    #[derive(Clone, Debug)]
    pub struct Seen {
        pub label: String,
        pub primary: bool,
        pub enabled: bool,
        pub right: f32,
        pub top: f32,
        pub bottom: f32,
    }

    thread_local! {
        static LOG: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
        static FIELD: RefCell<Option<egui::Rect>> = const { RefCell::new(None) };
    }

    /// The composer's visible input rectangle of the last frame.
    pub fn set_field(r: egui::Rect) {
        FIELD.with(|f| *f.borrow_mut() = Some(r));
    }

    pub fn take_field() -> Option<egui::Rect> {
        FIELD.with(|f| f.borrow_mut().take())
    }

    pub fn push(s: Seen) {
        LOG.with(|l| l.borrow_mut().push(s));
    }

    /// Everything drawn since the last call.
    pub fn take() -> Vec<Seen> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }
}

impl<'a> Button<'a> {
    fn of(inner: widgets::Button<'a>, label: &'a str, primary: bool) -> Self {
        Self {
            inner,
            enabled: true,
            primary,
            label,
        }
    }

    pub fn primary(label: &'a str) -> Self {
        Self::of(widgets::Button::primary(label), label, true)
    }

    pub fn secondary(label: &'a str) -> Self {
        Self::of(widgets::Button::secondary(label), label, false)
    }

    pub fn quiet(label: &'a str) -> Self {
        Self::of(widgets::Button::quiet(label), label, false)
    }

    pub fn danger(label: &'a str) -> Self {
        Self::of(widgets::Button::danger(label), label, false)
    }

    pub fn small(mut self) -> Self {
        self.inner = self.inner.small();
        self
    }

    pub fn min_width(mut self, w: f32) -> Self {
        self.inner = self.inner.min_width(w);
        self
    }

    pub fn full_width(mut self) -> Self {
        self.inner = self.inner.full_width();
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub fn tooltip(mut self, desc: &'a str, keys: &'a str) -> Self {
        self.inner = self.inner.tooltip(desc, keys);
        self
    }

    /// Width with the whole label on one line.
    pub fn width(&self, ui: &Ui, th: &Theme) -> f32 {
        self.inner.width(ui, th)
    }

    pub fn show(self, ui: &mut Ui, th: &Theme) -> Response {
        let Self {
            inner,
            enabled,
            primary,
            label,
        } = self;
        // the enabled scope is a child Ui, so the wrapping row never sees the whole width:
        // start the next line here when the label would not fit the rest of this one
        if ui.layout().main_wrap
            && ui.cursor().left() > ui.max_rect().left() + 0.5
            && inner.width(ui, th)
                > ui.max_rect().right().min(ui.clip_rect().right()) - ui.cursor().left()
        {
            ui.end_row();
        }
        // greyed as `add_enabled_ui` does it; the reason is the caller's `why_off`
        let r = ui
            .scope(|ui| {
                if !enabled {
                    ui.disable();
                }
                inner.show(ui, th)
            })
            .inner;
        #[cfg(test)]
        probe::push(probe::Seen {
            label: label.to_string(),
            primary,
            enabled,
            right: r.rect.right(),
            top: r.rect.top(),
            bottom: r.rect.bottom(),
        });
        #[cfg(not(test))]
        let _ = (primary, label);
        r
    }
}

pub fn card<R>(ui: &mut Ui, th: &Theme, add: impl FnOnce(&mut Ui) -> R) -> R {
    widgets::card(ui, th, add).inner
}

pub fn caption(ui: &mut Ui, th: &Theme, text: &str) -> Response {
    say(ui, th, text, Role::Caption, "text.secondary")
}

/// Wrapped text in reading order: right-to-left scripts are shaped, and end at the right edge.
pub fn say(ui: &mut Ui, th: &Theme, text: &str, role: Role, color: &str) -> Response {
    say_ink(ui, text, th.font(role), th.c(color))
}

/// `say` in a colour of the caller's own.
pub fn say_ink(ui: &mut Ui, text: &str, font: egui::FontId, color: egui::Color32) -> Response {
    if ddc_ui::i18n::rtl() && !ui.layout().is_horizontal() {
        return ui
            .with_layout(egui::Layout::top_down(egui::Align::RIGHT), |ui| {
                widgets::text::state_label(ui, text, font, color)
            })
            .inner;
    }
    widgets::text::state_label(ui, text, font, color)
}

/// A warning line in reading order whose `{text}` is a foreign-language reason (a provider's
/// English error): in a right-to-left interface the reason is a left-to-right isolate, so
/// its words, digits and punctuation keep their order and do not pull the sentence around.
pub fn warn_say(ui: &mut Ui, th: &Theme, cat: &ddc_ui::Catalog, key: &str, reason: &str) -> Response {
    let shown = ddc_ui::rtl::isolate_ltr_if(reason, ddc_ui::i18n::rtl());
    let text = cat.tf(key, &[("text", shown.as_str())]);
    let ink = ui.visuals().warn_fg_color;
    say_ink(ui, &text, th.font(Role::Body), ink)
}

/// A row that starts at the side reading starts from.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, ddc_ui::i18n::layout_dir(), add).inner
}

/// As `row`, going on in the next line when it is full.
pub fn row_wrapped<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if !ddc_ui::i18n::rtl() {
        return ui.horizontal_wrapped(add).inner;
    }
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = ddc_ui::i18n::layout_dir().with_main_wrap(true);
    ui.allocate_ui_with_layout(size, layout, add).inner
}

/// Smallest side of a click target.
pub const TARGET: f32 = 32.0;

/// What a round button draws.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Send,
    Stop,
}

/// Round button, 32 px: the one action of the input. `primary` fills it with the accent.
#[allow(clippy::too_many_arguments)]
pub fn round_button(
    ui: &mut Ui,
    th: &Theme,
    glyph: Glyph,
    label: &str,
    tip: &str,
    keys: &str,
    primary: bool,
    enabled: bool,
) -> Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(TARGET), sense);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let s = th.sem();
    let hot = ui.ctx().animate_bool_with_time(
        r.id.with("hover"),
        enabled && (r.hovered() || r.has_focus()),
        ui.style().animation_time,
    );
    let (fill, ink) = if !enabled {
        (th.c("bg.sunken"), s.text_disabled)
    } else if primary {
        (s.accent.lerp_to_gamma(s.text_primary, 0.12 * hot), s.accent_text_on)
    } else {
        (th.c("bg.sunken").lerp_to_gamma(th.c("bg.hover"), hot), s.text_primary)
    };
    let (c, p) = (rect.center(), ui.painter());
    p.circle_filled(c, TARGET / 2.0 - 1.0, fill);
    if r.has_focus() {
        p.circle_stroke(c, TARGET / 2.0 - 1.0, Stroke::new(2.0, s.accent));
    } else if !primary && enabled {
        p.circle_stroke(c, TARGET / 2.0 - 1.0, Stroke::new(1.0, th.c("border.control")));
    }
    if glyph == Glyph::Stop {
        p.rect_filled(egui::Rect::from_center_size(c, egui::Vec2::splat(10.0)), 2.0, ink);
    } else {
        let pen = Stroke::new(2.0, ink);
        let top = c - egui::vec2(0.0, 6.0);
        p.line_segment([c + egui::vec2(0.0, 6.0), top], pen);
        let head = vec![top + egui::vec2(-5.0, 5.0), top, top + egui::vec2(5.0, 5.0)];
        p.add(egui::Shape::line(head, pen));
    }
    #[cfg(test)]
    probe::push(probe::Seen {
        label: label.to_string(),
        primary,
        enabled,
        right: rect.right(),
        top: rect.top(),
        bottom: rect.bottom(),
    });
    widgets::rich_tooltip(r, th, tip, "", keys)
}

/// A name that opens a list: plain text and a small arrow, no frame.
pub fn name_menu(
    ui: &mut Ui,
    th: &Theme,
    icons: &mut ddc_ui::icons::IconCache,
    text: &str,
    room: f32,
) -> Response {
    let (font, ink) = (th.font(Role::Label), th.c("text.secondary"));
    let shaped = ddc_ui::rtl::display(text).into_owned();
    let want = ui.painter().layout_no_wrap(shaped.clone(), font.clone(), ink).size().x;
    let arrow = ddc_ui::theme::icon_size::SM;
    let w = (want + arrow + 3.0 * space::XS).min(room).max(TARGET);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(w, TARGET), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, text));
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, th.control_radius(), th.c("bg.hover"));
    }
    let mut words = rect.shrink2(egui::vec2(space::XS, 0.0));
    let x = if ddc_ui::i18n::rtl() {
        words.min.x += arrow;
        rect.left() + space::XS + arrow / 2.0
    } else {
        words.max.x -= arrow;
        rect.right() - space::XS - arrow / 2.0
    };
    let cut = widgets::text::paint_in(ui, words, text, font, ink, egui::Align::Min);
    let spot = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), egui::Vec2::splat(arrow));
    icons.paint(ui, "chevron-down", arrow as u32, spot, ink);
    if cut {
        return r.on_hover_text(shaped);
    }
    r
}

/// Determinate bar in the theme's accent.
pub fn progress(ui: &mut Ui, th: &Theme, fraction: f32, label: &str) {
    widgets::progress(ui, th, Some(fraction), label);
}

/// Title, hint and at most one action; true when the action was clicked.
pub fn empty_state(ui: &mut Ui, th: &Theme, title: &str, hint: &str, action: Option<&str>) -> bool {
    widgets::empty_state(ui, th, None, title, hint, action)
}

/// Inline, not modal: a red card with a start edge; the first action is the shared one, the
/// rest are quiet buttons under it.
pub fn error_state(
    ui: &mut Ui,
    th: &Theme,
    title: &str,
    detail: &str,
    actions: &[&str],
) -> Option<usize> {
    let mut hit = None;
    error_frame(ui, th, |ui| {
        say(ui, th, title, Role::BodyStrong, "error");
        if !detail.is_empty() {
            say(ui, th, detail, Role::Label, "text.primary");
        }
        if !actions.is_empty() {
            ui.add_space(space::XS);
            ui.horizontal_wrapped(|ui| {
                for (i, a) in actions.iter().enumerate() {
                    let b = if i == 0 { Button::secondary(a) } else { Button::quiet(a) };
                    if b.small().show(ui, th).clicked() {
                        hit = Some(i);
                    }
                }
            });
        }
    });
    hit
}

/// The red card of `error_state` around content of the caller's own (buttons with hints).
pub fn error_frame(ui: &mut Ui, th: &Theme, add: impl FnOnce(&mut Ui)) {
    let radius = egui::CornerRadius::same(th.radius("md").round().clamp(0.0, 255.0) as u8);
    let shown = egui::Frame::new()
        .fill(th.c("danger.subtle"))
        .stroke(Stroke::new(1.0, th.c("error")))
        .corner_radius(radius)
        .inner_margin(egui::Margin { left: 14, right: 10, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            add(ui);
        });
    // the 4 point edge stands at the start of the reading direction
    let r = shown.response.rect;
    let edge = if ddc_ui::i18n::rtl() {
        egui::Rect::from_min_max(egui::pos2(r.right() - 4.0, r.top()), r.right_bottom())
    } else {
        egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 4.0, r.bottom()))
    };
    ui.painter().rect_filled(edge, radius, th.c("error"));
}

/// Combo of plain strings under a salt; true when the index changed.
pub fn dropdown(
    ui: &mut Ui,
    th: &Theme,
    salt: &str,
    sel: &mut usize,
    items: &[&str],
    width: f32,
) -> bool {
    // the combo elides against the room left in the row, not its width: hold it to `width`
    ui.scope(|ui| {
        ui.set_max_width(width);
        widgets::dropdown(ui, th, salt, sel, items, Some(width)).changed()
    })
    .inner
}

/// Rows the keyboard cursor or the pointer is on.
pub fn row_highlight(ui: &Ui, th: &Theme, rect: egui::Rect, cursor: bool) {
    let radius = th.radius("sm");
    ui.painter().rect_filled(rect, radius, th.c("bg.hover"));
    if cursor {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, th.c("accent")),
            StrokeKind::Inside,
        );
    }
}

/// Window of the shared scaffold; `open` closes on the title's cross and on Esc.
pub struct Dialog<'a>(crate::ui_kit::Dialog<'a>);

impl<'a> Dialog<'a> {
    pub fn new(key: &str, title: &str, size: DialogSize) -> Self {
        Self(crate::ui_kit::Dialog::new(key, title, size))
    }

    pub fn open(mut self, open: &'a mut bool) -> Self {
        self.0 = self.0.open(open);
        self
    }

    pub fn scroll_body(mut self) -> Self {
        self.0 = self.0.scroll_body();
        self
    }

    pub fn show(self, ctx: &egui::Context, add: impl FnOnce(&mut Ui)) {
        let _ = self.0.show(ctx, add);
    }
}

pub fn section_title(ui: &mut Ui, _th: &Theme, text: &str) {
    crate::ui_kit::section_title(ui, text);
}

pub fn error_note(ui: &mut Ui, _th: &Theme, text: &str) {
    crate::ui_kit::error_note(ui, text);
}

pub fn warn_note(ui: &mut Ui, _th: &Theme, text: &str) {
    crate::ui_kit::warn_note(ui, text);
}

/// `Some(true)` when the focused widget sits inside `rect`, `Some(false)` when it is elsewhere,
/// `None` when nothing has focus.
pub fn focus_inside(ui: &Ui, rect: egui::Rect) -> Option<bool> {
    let id = ui.ctx().memory(|m| m.focused())?;
    let hit = ui.ctx().read_response(id)?;
    Some(rect.contains(hit.rect.center()))
}
