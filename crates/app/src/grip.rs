// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The life of one handle on a 3D shape: pointer pull, focus, arrow keys, typed number, Enter
//! and Esc. Dimension arrows and joint handles differ only in what a value does.

use ddc_geom::component::drag::{self, Stop};
use egui::{Event, Key, Modifiers, Pos2, Vec2};

/// A press that jitters less than this far in screen points changes nothing.
const SLOP: f32 = 6.0;

/// The handle held by pointer or keyboard.
pub struct Grab {
    pub index: usize,
    pub start: f64,
    pub value: f64,
    pub typed: String,
    pub pointer: bool,
    /// Where the pointer drag began.
    pub from: Pos2,
    /// Screen pixels of one unit along a straight handle when it began, so a view that refits
    /// under the finger does not move the value.
    pub along: Vec2,
    pub stop: Option<Stop>,
    /// Let go: held until the owner has written or refused the value.
    pub released: bool,
    /// The pointer has once gone farther than [`SLOP`] from where it was pressed.
    pub moved: bool,
    pub checked: Option<Result<(), String>>,
}

/// The owner of the handles.
pub trait Host {
    fn grab(&mut self) -> &mut Option<Grab>;
    /// A new hold begins.
    fn started(&mut self) {}
    /// Asks for `raw`; the owner clamps it and stores it in the grab.
    fn set(&mut self, index: usize, raw: f64);
    fn release(&mut self);
    /// Puts the value back and drops the grab.
    fn back(&mut self);
}

/// One handle of this frame.
pub struct Spec<'a> {
    pub index: usize,
    /// The written value.
    pub value: f64,
    /// Where the handle is drawn.
    pub at: Pos2,
    pub along: Vec2,
    pub step: f64,
    /// The press that showed the handle starts the pull: egui saw no drag of it.
    pub pressed: bool,
    pub parse: &'a dyn Fn(&str) -> Option<f64>,
    /// The value a pull to this point means.
    pub track: &'a dyn Fn(&Grab, Pos2) -> Option<f64>,
}

/// Whether the handle has keyboard focus.
pub fn answer(ui: &mut egui::Ui, resp: &egui::Response, host: &mut impl Host, spec: Spec<'_>) -> bool {
    let i = spec.index;
    let begin = |pointer: bool, from: Pos2| Grab {
        index: i,
        start: spec.value,
        value: spec.value,
        typed: String::new(),
        pointer,
        from,
        along: spec.along,
        stop: None,
        released: false,
        moved: false,
        checked: None,
    };
    if resp.clicked() || resp.drag_started() {
        resp.request_focus();
    }
    // a value still being built is not thrown away by grabbing another handle
    let waiting = host.grab().as_ref().filter(|a| a.released).map(|a| a.index);
    let pulled = host.grab().as_ref().is_some_and(|a| a.pointer && a.index == i && !a.released);
    if (spec.pressed || resp.drag_started_by(egui::PointerButton::Primary) && !pulled) && waiting.is_none_or(|w| w == i) {
        if spec.pressed {
            resp.request_focus();
        }
        host.started();
        let from = ui.input(|x| x.pointer.press_origin()).unwrap_or(spec.at);
        *host.grab() = Some(begin(true, from));
    }
    let focused = resp.has_focus();
    if focused {
        // Esc returns the value and keeps the focus, also while pulling
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() }));
    }
    let waiting = host.grab().as_ref().filter(|a| a.released && a.index == i).map(|a| a.value);
    if focused && (host.grab().is_none() || waiting.is_some()) {
        let presses = ui.input_mut(|x| {
            let up = x.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) + x.count_and_consume_key(Modifiers::NONE, Key::ArrowRight);
            let down = x.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) + x.count_and_consume_key(Modifiers::NONE, Key::ArrowLeft);
            up as f64 - down as f64
        });
        let typing = ui.input(|x| x.events.iter().any(|e| matches!(e, Event::Text(t) if t.starts_with(|c: char| c.is_ascii_digit()))));
        if waiting.is_none() && (presses != 0.0 || typing) {
            host.started();
            *host.grab() = Some(begin(false, spec.at));
        }
        if presses != 0.0 {
            host.set(i, drag::snap(waiting.unwrap_or(spec.value), spec.step) + presses * spec.step);
            host.release();
        }
    }
    let held = host.grab().as_ref().filter(|a| a.index == i).map(|a| a.released);
    if held == Some(true) {
        if ui.input_mut(|x| x.consume_key(Modifiers::NONE, Key::Escape)) {
            host.back();
        }
    } else if held == Some(false) {
        let (enter, esc, text, erase) = ui.input_mut(|x| {
            let mut text = String::new();
            x.events.retain(|e| match e {
                Event::Text(t) => {
                    text.push_str(t);
                    false
                }
                _ => true,
            });
            (
                x.consume_key(Modifiers::NONE, Key::Enter),
                x.consume_key(Modifiers::NONE, Key::Escape),
                text,
                x.count_and_consume_key(Modifiers::NONE, Key::Backspace),
            )
        });
        let mut retyped = !text.is_empty() || erase > 0;
        let mut want = None;
        if let Some(act) = host.grab().as_mut() {
            act.typed.push_str(&text);
            for _ in 0..erase {
                act.typed.pop();
            }
            retyped &= act.pointer || !act.typed.is_empty();
            if !act.typed.is_empty() {
                // an exact number is taken as written, not snapped
                want = (spec.parse)(&act.typed);
            } else if act.pointer {
                let at = ui.input(|x| x.pointer.latest_pos());
                want = at.and_then(|p| (spec.track)(act, p));
                // until the pointer has really moved, the exact value stays
                act.moved |= at.is_some_and(|p| p.distance(act.from) > SLOP);
                if !act.moved {
                    want = Some(act.start);
                }
            }
        }
        if let Some(v) = want {
            host.set(i, v);
        } else if retyped {
            ui.ctx().request_repaint();
        }
        let pointer = host.grab().as_ref().is_some_and(|a| a.pointer);
        if esc {
            host.back();
        } else if enter || (pointer && (resp.drag_stopped() || ui.input(|x| !x.pointer.primary_down()))) || (!pointer && resp.lost_focus()) {
            host.release();
        }
    }
    focused
}
