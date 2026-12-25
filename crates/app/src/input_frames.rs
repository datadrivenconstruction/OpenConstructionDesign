// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A button event lands where the button was: egui answers clicks, drags and snaps from the last
//! pointer position of a frame, so what came after the button in a long frame waits for the next.

use egui::{Event, Pos2};

/// Events held back for the next frame.
#[derive(Default)]
pub struct InputFrames {
    held: Vec<Event>,
    /// A button is down.
    down: bool,
}

impl InputFrames {
    /// Call once per frame from `eframe::App::raw_input_hook`.
    pub fn apply(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if !self.held.is_empty() {
            let new = std::mem::replace(&mut raw.events, std::mem::take(&mut self.held));
            raw.events.extend(new);
        }
        if let Some(i) = self.cut(&raw.events) {
            self.held = raw.events.split_off(i);
            ctx.request_repaint();
        }
    }

    pub fn pending(&self) -> bool {
        !self.held.is_empty()
    }

    /// The first event that must not share a frame with what precedes it.
    fn cut(&mut self, events: &[Event]) -> Option<usize> {
        // where the frame's button event was; the pointer stays there until the frame ends
        let mut button = None;
        let mut dragged = false;
        for (i, e) in events.iter().enumerate() {
            match e {
                Event::PointerButton { pos, pressed, .. } => {
                    // a release in the frame of the drag would lose where the drag began
                    if (*pressed && button.is_some()) || (!*pressed && dragged) {
                        return Some(i);
                    }
                    self.down = *pressed;
                    button = Some(*pos);
                }
                Event::PointerMoved(p) => {
                    if button.is_some_and(|b| b != *p) {
                        return Some(i);
                    }
                    dragged |= self.down && button.is_none();
                }
                Event::PointerGone | Event::Key { pressed: true, .. } | Event::Text(_) if button.is_some() => {
                    return Some(i);
                }
                _ => {}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Pos2 = egui::pos2(50.0, 60.0);
    const B: Pos2 = egui::pos2(300.0, 200.0);

    fn button(p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    #[derive(Debug, Default)]
    struct Seen {
        clicks: Vec<(Pos2, Option<Pos2>)>,
        double: usize,
        drag_from: Vec<(Pos2, Option<Pos2>)>,
        drag_to: Vec<Pos2>,
    }

    /// All `events` arrive before one frame; frames run until nothing is held.
    fn long_frame(events: Vec<Event>) -> Seen {
        let ctx = egui::Context::default();
        let mut queue = InputFrames::default();
        let mut seen = Seen::default();
        let mut feed = vec![vec![Event::PointerMoved(A)], events];
        feed.reverse();
        let mut t = 0.0;
        while !feed.is_empty() || queue.pending() {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
                time: Some(t),
                events: feed.pop().unwrap_or_default(),
                ..Default::default()
            };
            t += 0.05;
            queue.apply(&ctx, &mut raw);
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let r = ui.allocate_response(ui.available_size(), egui::Sense::click_and_drag());
                    if r.clicked() {
                        seen.clicks.push((r.interact_pointer_pos().unwrap(), r.hover_pos()));
                    }
                    seen.double += usize::from(r.double_clicked());
                    if r.drag_started() {
                        seen.drag_from.push((crate::plan_view::drag_origin(&r).unwrap(), r.interact_pointer_pos()));
                    }
                    if r.drag_stopped() {
                        seen.drag_to.push(r.interact_pointer_pos().unwrap());
                    }
                });
            });
        }
        seen
    }

    #[test]
    fn a_click_is_where_the_button_was_not_where_the_pointer_went() {
        let s = long_frame(vec![button(A, true), button(A, false), Event::PointerMoved(B)]);
        assert_eq!(s.clicks, [(A, Some(A))], "{s:?}");
        assert!(s.drag_from.is_empty(), "{s:?}");
    }

    #[test]
    fn two_clicks_in_one_frame_are_two_clicks_at_their_places() {
        let s = long_frame(vec![
            button(A, true),
            button(A, false),
            Event::PointerMoved(B),
            button(B, true),
            button(B, false),
            Event::PointerMoved(A),
        ]);
        let at: Vec<Pos2> = s.clicks.iter().map(|c| c.0).collect();
        assert_eq!(at, [A, B], "{s:?}");
    }

    #[test]
    fn a_double_click_in_one_frame_is_a_double_click() {
        let s = long_frame(vec![button(A, true), button(A, false), button(A, true), button(A, false)]);
        assert_eq!((s.clicks.len(), s.double), (2, 1), "{s:?}");
    }

    #[test]
    fn a_drag_starts_at_the_press_and_ends_at_the_release() {
        let c = egui::pos2(20.0, 20.0);
        let s = long_frame(vec![button(A, true), Event::PointerMoved(B), button(B, false), Event::PointerMoved(c)]);
        assert_eq!(s.drag_from.iter().map(|d| d.0).collect::<Vec<_>>(), [A], "{s:?}");
        assert_eq!(s.drag_to, [B], "{s:?}");
    }
}
