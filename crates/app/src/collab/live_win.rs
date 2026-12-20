// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Live session in the shell: the session itself, the presence panel (who is online, their
//! colour, what they select and hold, undo of own edits) and the badges in the plan at each
//! person's cursor. Every frame takes in what the relay sent.

use std::net::SocketAddr;
use std::time::Duration;

use ddc_geom::v2;
use eframe::egui;

use super::live::{Live, Person};
use crate::shell::EditorApp;

/// Colour slots for people: hues spread evenly around the wheel.
pub const SLOTS: usize = 8;

#[derive(Default)]
pub struct LiveState {
    pub(crate) live: Option<Live>,
    open: bool,
    error: Option<String>,
}

/// Joins a session; the panel opens.
pub fn join(a: &mut EditorApp, addr: SocketAddr, token: &str, user: &str, since: u64) -> Result<(), String> {
    let live = Live::join(addr, token, user, since)?;
    let st = &mut a.collab.live;
    st.live = Some(live);
    st.open = true;
    st.error = None;
    Ok(())
}

pub fn session(a: &mut EditorApp) -> Option<&mut Live> {
    a.collab.live.live.as_mut()
}

/// Leaves the session; the model keeps everything applied so far.
pub fn leave(a: &mut EditorApp) {
    a.collab.live = LiveState::default();
}

/// A person's colour: data, not a theme role, so it is built from the slot's hue.
pub fn person_color(slot: usize) -> egui::Color32 {
    let h = slot as f32 / SLOTS as f32;
    egui::ecolor::Hsva::new(h, 0.75, 0.8, 1.0).into()
}

pub fn frame(st: &mut LiveState, a: &mut EditorApp, ctx: &egui::Context) {
    let Some(live) = st.live.as_mut() else { return };
    if let Err(e) = live.tick(&mut a.ed, 0, Duration::ZERO) {
        st.error = Some(e);
    }
    ctx.request_repaint_after(Duration::from_millis(100));
    let people = live.people(SLOTS);
    badges(a, ctx, &people);
    if !st.open {
        return;
    }
    let c = &a.sh.cat;
    let gap = a.sh.theme.d().gap;
    let mut open = st.open;
    let mut undo = false;
    crate::ui_kit::Dialog::new("collab.live", c.t("live.title"), crate::ui_kit::DialogSize::Form)
        .id(egui::Id::new("ddc_live"))
        .open(&mut open)
        .show(ctx, |ui| {
            if live.role() == ddc_model::live::Role::Viewer {
                ui.label(c.t("live.viewer"));
            }
            if live.pending() > 0 {
                let n = live.pending().to_string();
                ui.label(crate::tr("live.pending", &[("n", n.as_str())]));
            }
            ui.add_space(gap);
            if people.is_empty() {
                crate::ui_kit::empty_note(ui, c.t("live.nobody"), None);
            }
            for p in &people {
                person_row(ui, p);
            }
            if let Some(e) = &st.error {
                ui.label(e.as_str());
            }
            if let Some((_, why)) = live.refused().last() {
                ui.label(crate::tr("live.refused", &[("why", why.as_str())]));
            }
            if live.role() == ddc_model::live::Role::Editor {
                ui.add_space(gap);
                undo = crate::ui_kit::secondary_button(ui, c.t("live.undo")).clicked();
            }
        });
    st.open = open;
    if undo {
        if let Err(e) = live.undo() {
            st.error = Some(e);
        }
    }
}

fn person_row(ui: &mut egui::Ui, p: &Person) {
    ui.horizontal(|ui| {
        let h = ui.text_style_height(&egui::TextStyle::Body);
        let (r, _) = ui.allocate_exact_size(egui::vec2(h, h), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), h * 0.3, person_color(p.slot));
        ui.strong(p.user.as_str());
    });
    if !p.selection.is_empty() {
        ui.label(crate::tr("live.selected", &[("items", p.selection.join(", ").as_str())]));
    }
    if !p.claims.is_empty() {
        ui.label(crate::tr("live.holds", &[("items", p.claims.join(", ").as_str())]));
    }
}

/// A dot and the name at each person's cursor in the plan; a held element adds the lock line.
fn badges(a: &EditorApp, ctx: &egui::Context, people: &[Person]) {
    let Some(clip) = a.plan.drawn_rect() else { return };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("ddc_live_badges")));
    let painter = painter.with_clip_rect(clip);
    let font = egui::TextStyle::Small.resolve(&ctx.style());
    let th = ddc_ui::theme::of(ctx);
    for p in people {
        let Some(at) = a.plan.screen_of(v2(p.cursor[0], p.cursor[1])) else { continue };
        let col = person_color(p.slot);
        let r = font.size * 0.5;
        painter.circle_filled(at, r, col);
        let mut text = p.user.clone();
        if !p.claims.is_empty() {
            text = crate::tr("live.held_by", &[("user", p.user.as_str()), ("items", p.claims.join(", ").as_str())]);
        }
        let pos = at + egui::vec2(r * 1.6, -r);
        let galley = painter.layout_no_wrap(text, font.clone(), th.c("text.primary"));
        let bg = egui::Rect::from_min_size(pos, galley.size()).expand(r * 0.4);
        painter.rect_filled(bg, th.radius("sm"), th.c("bg.panel"));
        painter.rect_stroke(bg, th.radius("sm"), egui::Stroke::new(1.0, col), egui::StrokeKind::Outside);
        painter.galley(pos, galley, th.c("text.primary"));
    }
}
