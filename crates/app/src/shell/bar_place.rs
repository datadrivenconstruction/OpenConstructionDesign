// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How the bar over a selection looks and where it stands: a slim row of actions, the whole bar
//! with values, edges and joins, or only its handle; beside the selection or pinned to the top or
//! bottom edge of the canvas. The handle drags it to an edge and opens the choices; what was chosen
//! is kept in the prefs.
use super::ui_mode::k;
use super::EditorApp;
use ddc_ui::widgets;
use egui::{pos2, vec2, Align2, Id, LayerId, Order, Rect, Sense};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarMode {
    /// One row of actions; type, values, edges and joins are in the docked properties.
    Slim,
    /// The whole bar.
    Full,
    /// Only the handle.
    Hidden,
}

/// What a bar without a saved choice shows.
pub const DEFAULT_MODE: BarMode = BarMode::Slim;

impl BarMode {
    pub const ALL: [BarMode; 3] = [BarMode::Slim, BarMode::Full, BarMode::Hidden];

    pub fn key(self) -> &'static str {
        match self {
            BarMode::Slim => "slim",
            BarMode::Full => "full",
            BarMode::Hidden => "hidden",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            BarMode::Slim => "ctxbar.slim",
            BarMode::Full => "ctxbar.full",
            BarMode::Hidden => "ctxbar.hide",
        }
    }
}

/// Pinned to the top or bottom edge, `dx` points from the middle of the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    pub bottom: bool,
    pub dx: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarPrefs {
    pub mode: BarMode,
    pub pin: Option<Pin>,
}

impl BarPrefs {
    pub fn parse(text: &str) -> BarPrefs {
        let mut parts = text.split(';').map(str::trim);
        let mode = parts
            .next()
            .and_then(|m| BarMode::ALL.into_iter().find(|b| b.key() == m))
            .unwrap_or(DEFAULT_MODE);
        let (mut edge, mut dx) = (None, 0.0f32);
        for p in parts {
            if let Some(e) = p.strip_prefix("pin=") {
                edge = match e {
                    "top" => Some(false),
                    "bottom" => Some(true),
                    _ => None,
                };
            } else if let Some(v) = p.strip_prefix("dx=") {
                dx = ddc_model::parse_invariant(v).map(|x| x as f32).filter(|v| v.is_finite()).unwrap_or(0.0);
            }
        }
        BarPrefs { mode, pin: edge.map(|bottom| Pin { bottom, dx: dx.clamp(-5000.0, 5000.0) }) }
    }

    pub fn text(self) -> String {
        match self.pin {
            Some(p) => format!("{};pin={};dx={:.0}", self.mode.key(), if p.bottom { "bottom" } else { "top" }, p.dx),
            None => self.mode.key().to_string(),
        }
    }
}

/// Anchor and pivot of a pinned bar: at the top or bottom edge of `bounds`, kept inside it.
pub fn pinned(bounds: Rect, p: Pin) -> (egui::Pos2, Align2) {
    let x = (bounds.center().x + p.dx).clamp(bounds.left(), bounds.right());
    if p.bottom {
        (pos2(x, bounds.bottom()), Align2::CENTER_BOTTOM)
    } else {
        (pos2(x, bounds.top()), Align2::CENTER_TOP)
    }
}

impl EditorApp {
    /// The handle of the bar: a drag to the top or bottom half pins the bar there, a click lists
    /// the choices. The new choice, when there is one.
    pub(super) fn bar_grip(&mut self, ui: &mut egui::Ui, bp: BarPrefs, bounds: Rect) -> Option<BarPrefs> {
        let th = self.sh.theme.clone();
        let tip = self.sh.cat.t("ctxbar.grip_tip");
        // in a slot as high as the bar's buttons, so the smaller grip is centred on them
        let r = ui
            .allocate_ui_with_layout(vec2(0.0, k::BUTTON), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                widgets::icon_button(ui, &mut self.sh.icons, &th, "dock-side", false, &tip)
            })
            .inner;
        // the same widget senses both: a drag area laid over the button would take its clicks
        let drag = r.interact(Sense::drag());
        let ctx = ui.ctx().clone();
        let mut out = None;
        if drag.dragged() {
            if let Some(p) = ctx.pointer_latest_pos() {
                let y = if p.y > bounds.center().y { bounds.bottom() } else { bounds.top() };
                let line = Rect::from_center_size(pos2(p.x.clamp(bounds.left(), bounds.right()), y), vec2(k::TILE_W, k::INSET));
                let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("ddc.ctxbar.pin")));
                painter.rect_filled(line, k::INSET / 2.0, th.c("accent"));
            }
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            ctx.request_repaint();
        }
        if drag.drag_stopped() {
            if let Some(p) = ctx.pointer_latest_pos() {
                let half = bounds.width() / 2.0;
                let pin = Pin { bottom: p.y > bounds.center().y, dx: (p.x - bounds.center().x).clamp(-half, half) };
                out = Some(BarPrefs { pin: Some(pin), ..bp });
            }
        }
        let cat = &self.sh.cat;
        egui::Popup::menu(&r).show(|ui| {
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                let item = |ui: &mut egui::Ui, key: &str| {
                    let text = ddc_ui::rtl::display(&cat.t(key)).into_owned();
                    widgets::Button::quiet(&text).show(ui, &th).clicked()
                };
                if bp.pin.is_some() && item(ui, "ctxbar.follow") {
                    out = Some(BarPrefs { pin: None, ..bp });
                }
                for (bottom, key) in [(false, "ctxbar.pin_top"), (true, "ctxbar.pin_bottom")] {
                    if bp.pin.map(|p| p.bottom) != Some(bottom) && item(ui, key) {
                        out = Some(BarPrefs { pin: Some(Pin { bottom, dx: 0.0 }), ..bp });
                    }
                }
                for m in BarMode::ALL {
                    if m != bp.mode && item(ui, m.label_key()) {
                        out = Some(BarPrefs { mode: m, ..bp });
                    }
                }
            });
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_survives_its_text() {
        for mode in BarMode::ALL {
            for pin in [None, Some(Pin { bottom: false, dx: -120.0 }), Some(Pin { bottom: true, dx: 0.0 })] {
                let b = BarPrefs { mode, pin };
                assert_eq!(BarPrefs::parse(&b.text()), b);
            }
        }
    }

    #[test]
    fn bad_text_is_the_default() {
        for t in ["", "huge", ";;", "slim;pin=left", "full;dx=nan", "x;pin=top;dx=inf"] {
            let b = BarPrefs::parse(t);
            assert!(BarMode::ALL.contains(&b.mode));
            if let Some(p) = b.pin {
                assert!(p.dx.is_finite());
            }
        }
        assert_eq!(BarPrefs::parse("").mode, DEFAULT_MODE);
        assert_eq!(BarPrefs::parse("slim;pin=left").pin, None);
    }

    #[test]
    fn a_pinned_bar_stays_inside_the_canvas() {
        let b = Rect::from_min_max(pos2(100.0, 50.0), pos2(900.0, 650.0));
        let (at, pivot) = pinned(b, Pin { bottom: true, dx: 9000.0 });
        assert_eq!((at.x, at.y, pivot), (900.0, 650.0, Align2::CENTER_BOTTOM));
        let (at, pivot) = pinned(b, Pin { bottom: false, dx: -50.0 });
        assert_eq!((at.x, at.y, pivot), (450.0, 50.0, Align2::CENTER_TOP));
    }
}
