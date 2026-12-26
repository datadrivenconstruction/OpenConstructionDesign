// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! On-canvas navigation help of the mouse schemes: buttons for touchpads and mice without a
//! middle button, and the card shown at the first start or once after the change.

use super::overlay::frame;
use crate::nav_scheme::{self, Hand, Scheme};
use crate::viewport::Viewport;
use ddc_ui::widgets::Button;
use egui::{Align2, Rect};

/// Buttons at the right edge (at the left one in a right-to-left language): the left button orbits,
/// pans (sticky until pressed again or Esc), the view zooms, also while the button is held, or
/// fits at once. Not drawn in the classic scheme (the left drag orbits there).
pub(super) fn controls(ctx: &egui::Context, id: egui::Id, v: &mut Viewport, rect: Rect) -> Option<Rect> {
    if nav_scheme::current() == Scheme::Classic || v.nav.walk.is_some() {
        v.nav.hand = None;
        return None;
    }
    if v.nav.hand.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        v.nav.hand = None;
    }
    let t = |k: &str| v.nav.t(k).to_owned();
    let rows = [
        (Some(Hand::Orbit), t("v3d.nav.orbit"), t("v3d.nav.orbit_tip")),
        (Some(Hand::Pan), t("v3d.nav.pan"), t("v3d.nav.pan_tip")),
        (None, t("v3d.nav.fit"), t("v3d.nav.fit_tip")),
    ];
    let zoom = [("+", t("cmd.view.zoom_in"), 1.0), ("\u{2212}", t("cmd.view.zoom_out"), -1.0)];
    let rtl = v.nav.labels_lang.is_some_and(|l| l.is_rtl());
    let (side, at) = if rtl {
        (Align2::LEFT_CENTER, rect.left_center() + egui::vec2(8.0, 0.0))
    } else {
        (Align2::RIGHT_CENTER, rect.right_center() + egui::vec2(-8.0, 0.0))
    };
    let (mut asked, mut held, mut down) = (0.0, v.nav.zoom_btn_held, false);
    let mut fit = false;
    let mut hand = v.nav.hand;
    let dark = v.dark;
    let r = ddc_ui::z::on_view(ctx, id.with("v3d_nav"), side, at, rect, |ui| {
        frame(dark).show(ui, |ui| {
            ui.vertical(|ui| {
                let th = ddc_ui::theme::of(ui.ctx());
                for (h, name, tip) in &rows {
                    match h {
                        Some(h) => {
                            let on = hand == Some(*h);
                            let b = if on { Button::primary(name) } else { Button::secondary(name) };
                            if b.small().tooltip(tip, "").show(ui, &th).clicked() {
                                hand = if on { None } else { Some(*h) };
                            }
                        }
                        None => {
                            ui.horizontal(|ui| {
                                for (sign, tip, dir) in &zoom {
                                    let r = Button::secondary(sign).small().tooltip(tip, "").show(ui, &th);
                                    if r.is_pointer_button_down_on() {
                                        down = true;
                                        asked += dir * held_zoom(ui, &mut held);
                                    } else if r.clicked() && !held {
                                        asked += dir * crate::nav_keys::BUTTON_NOTCHES;
                                    }
                                }
                            });
                            if Button::secondary(name).small().tooltip(tip, "").show(ui, &th).clicked() {
                                fit = true;
                            }
                        }
                    }
                }
            });
        });
    });
    v.nav.hand = hand;
    v.nav.zoom_btn += asked;
    v.nav.zoom_btn_held = held && down;
    if asked != 0.0 {
        ctx.request_repaint();
    }
    if fit {
        v.refit();
    }
    Some(r)
}

/// Notches of this frame for a zoom button that is down; `held` once it is no short press.
fn held_zoom(ui: &egui::Ui, held: &mut bool) -> f32 {
    let (since, dt) = ui.input(|i| (i.pointer.press_start_time().map(|t| i.time - t), i.stable_dt.clamp(0.0, 0.1)));
    *held |= since.is_some_and(|s| s >= crate::nav_keys::HOLD_S);
    ui.ctx().request_repaint();
    if *held { crate::nav_keys::HOLD_NOTCHES_S * dt } else { 0.0 }
}

/// First-start card, or the note for people who used the program before: what the buttons do
/// now, and the way to another scheme. It stays until closed (a note) or until the first action
/// in the view (the first-start card).
pub(super) fn card(ctx: &egui::Context, id: egui::Id, v: &mut Viewport, rect: Rect, acted: bool) -> Option<Rect> {
    if nav_scheme::seen() {
        return None;
    }
    let changed = nav_scheme::existing_user();
    if !changed && nav_scheme::first_card_off() {
        return None;
    }
    let card_id = id.with("v3d_nav_card");
    let over = ddc_ui::z::on_view_rect(ctx, card_id)
        .is_some_and(|r| ctx.pointer_hover_pos().is_some_and(|p| r.contains(p)));
    if acted && !changed && !over {
        nav_scheme::dismiss();
        return None;
    }
    let t = |k: &str| v.nav.t(k).to_owned();
    let (title, body) = if changed {
        (t("v3d.nav.card_changed"), t("v3d.nav.card_changed_body"))
    } else {
        (t("v3d.nav.card_new"), t(nav_scheme::hint_key()))
    };
    let (ok, other_a, other_b) = (t("v3d.nav.card_ok"), t("v3d.nav.card_game"), t("v3d.nav.card_classic"));
    let back = t("v3d.nav.card_back");
    let mut act: Option<Option<Scheme>> = None;
    let at = rect.center_top() + egui::vec2(0.0, 56.0);
    let dark = v.dark;
    let r = ddc_ui::z::on_view(ctx, card_id, Align2::CENTER_TOP, at, rect, |ui| {
        frame(dark).show(ui, |ui| {
            ui.set_max_width(420.0);
            ui.strong(title);
            ui.label(body);
            let th = ddc_ui::theme::of(ui.ctx());
            ui.horizontal_wrapped(|ui| {
                if Button::primary(&ok).show(ui, &th).clicked() {
                    act = Some(None);
                }
                if changed {
                    if Button::secondary(&back).show(ui, &th).clicked() {
                        act = Some(Some(Scheme::Classic));
                    }
                } else {
                    if Button::quiet(&other_a).show(ui, &th).clicked() {
                        act = Some(Some(Scheme::Game));
                    }
                    if Button::quiet(&other_b).show(ui, &th).clicked() {
                        act = Some(Some(Scheme::Classic));
                    }
                }
            });
        });
    });
    match act {
        Some(Some(s)) => nav_scheme::choose(s),
        Some(None) => nav_scheme::dismiss(),
        None => {}
    }
    Some(r)
}
