// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A button event lands where the button was: egui answers clicks, drags and snaps from the last
//! pointer position of a frame, so what came after the button in a long frame waits for the next.

use egui::{Event, PointerButton, Pos2};

/// egui's `max_click_dist`: a hand that moves less than this has not left the spot.
const TREMOR: f32 = 6.0;

/// Events held back for the next frame.
#[derive(Default)]
pub struct InputFrames {
    held: Vec<Event>,
    /// Buttons that are down, with where each was pressed.
    down: Vec<(PointerButton, Pos2)>,
}

impl InputFrames {
    /// Call once per frame from `eframe::App::raw_input_hook`.
    pub fn apply(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let mut events = std::mem::take(&mut self.held);
        events.append(&mut raw.events);
        self.split(events, &mut raw.events);
        // a held Ctrl or Shift may be up again by now: the click keeps the ones it was made with
        let made_with = raw.events.iter().rev().find_map(|e| match e {
            Event::PointerButton { modifiers, .. } => Some(*modifiers),
            _ => None,
        });
        if let Some(m) = made_with {
            raw.modifiers = m;
        }
        if !self.held.is_empty() {
            ctx.request_repaint();
        }
    }

    pub fn pending(&self) -> bool {
        !self.held.is_empty()
    }

    /// Moves to `now` what may share this frame, keeps the rest.
    fn split(&mut self, events: Vec<Event>, now: &mut Vec<Event>) {
        // where the frame's last button event was, and a small move left for later
        let mut button: Option<Pos2> = None;
        let mut small = None;
        let mut dragged = false;
        let mut events = events.into_iter();
        while let Some(e) = events.next() {
            let wait = match &e {
                Event::PointerButton { pos, button: b, pressed, .. } => {
                    // a press elsewhere is a click of its own; a release in the frame of its drag
                    // would lose where the drag began
                    let wait = if *pressed { button.is_some_and(|p| p.distance(*pos) > TREMOR) } else { dragged };
                    if !wait {
                        self.down.retain(|d| d.0 != *b);
                        if *pressed {
                            self.down.push((*b, *pos));
                        }
                        button = Some(*pos);
                        small = None;
                    }
                    wait
                }
                Event::PointerMoved(p) => match button {
                    // within the spot: the pointer goes there next frame
                    Some(at) if at.distance(*p) <= TREMOR => {
                        small = (at != *p).then_some(e.clone());
                        continue;
                    }
                    Some(_) => true,
                    None => {
                        dragged |= self.down.iter().any(|d| d.1.distance(*p) > TREMOR);
                        false
                    }
                },
                Event::PointerGone
                | Event::Key { pressed: true, .. }
                | Event::Text(_)
                | Event::Paste(_)
                | Event::Copy
                | Event::Cut
                | Event::Ime(_) => button.is_some(),
                _ => false,
            };
            if wait {
                self.held.extend(small.take());
                self.held.push(e);
                self.held.extend(events);
                return;
            }
            now.push(e);
        }
        self.held.extend(small);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Pos2 = egui::pos2(50.0, 60.0);
    const B: Pos2 = egui::pos2(300.0, 200.0);

    fn button(p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    #[derive(Debug, Default)]
    struct Seen {
        clicks: Vec<(Pos2, Option<Pos2>)>,
        double: usize,
        drag_from: Vec<(Pos2, Option<Pos2>)>,
        drag_to: Vec<Pos2>,
        ctrl: Vec<bool>,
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
            t += 0.5; // a slow machine: longer than the double-click delay
            queue.apply(&ctx, &mut raw);
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let r = ui.allocate_response(ui.available_size(), egui::Sense::click_and_drag());
                    if r.clicked() {
                        seen.clicks.push((r.interact_pointer_pos().unwrap(), r.hover_pos()));
                        seen.ctrl.push(ui.input(|i| i.modifiers.ctrl));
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
        assert_eq!((s.clicks.len(), s.double), (1, 1), "{s:?}");
    }

    /// A hand is never still: a point of tremor makes neither a drag nor two single clicks.
    #[test]
    fn a_trembling_hand_still_clicks_and_double_clicks() {
        let c = egui::pos2(51.0, 60.0);
        let s = long_frame(vec![button(A, true), Event::PointerMoved(c), button(c, false), Event::PointerMoved(B)]);
        assert_eq!(s.clicks, [(c, Some(c))], "{s:?}");
        assert!(s.drag_from.is_empty(), "{s:?}");
        let s = long_frame(vec![
            button(A, true),
            button(A, false),
            Event::PointerMoved(c),
            button(c, true),
            button(c, false),
        ]);
        assert_eq!(s.double, 1, "{s:?}");
    }

    /// Touch and pen as the windowing layers send them: the touch event, then the pointer it
    /// stands for, and the pointer gone once lifted.
    #[test]
    fn a_tap_by_finger_or_pen_in_one_frame_is_one_click_at_its_place() {
        for force in [None, Some(0.4)] {
            let touch = |phase, pos| Event::Touch {
                device_id: egui::TouchDeviceId(1),
                id: egui::TouchId(1),
                phase,
                pos,
                force,
            };
            let tap = |p| {
                [
                    touch(egui::TouchPhase::Start, p),
                    Event::PointerMoved(p),
                    button(p, true),
                    touch(egui::TouchPhase::End, p),
                    button(p, false),
                    Event::PointerGone,
                ]
            };
            let s = long_frame(tap(A).into());
            assert_eq!(s.clicks.iter().map(|c| c.0).collect::<Vec<_>>(), [A], "{force:?} {s:?}");
            assert!(s.drag_from.is_empty(), "{force:?} {s:?}");
            let s = long_frame([tap(A), tap(B)].concat());
            assert_eq!(s.clicks.iter().map(|c| c.0).collect::<Vec<_>>(), [A, B], "{force:?} {s:?}");
        }
    }

    #[test]
    fn a_held_click_keeps_its_modifiers() {
        let ctrl = |p, pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::CTRL,
        };
        let s = long_frame(vec![ctrl(A, true), ctrl(A, false), Event::PointerMoved(B), ctrl(B, true), ctrl(B, false)]);
        assert_eq!(s.ctrl, [true, true], "{s:?}");
    }

    #[test]
    fn a_drag_starts_at_the_press_and_ends_at_the_release() {
        let c = egui::pos2(20.0, 20.0);
        let s = long_frame(vec![button(A, true), Event::PointerMoved(B), button(B, false), Event::PointerMoved(c)]);
        assert_eq!(s.drag_from.iter().map(|d| d.0).collect::<Vec<_>>(), [A], "{s:?}");
        assert_eq!(s.drag_to, [B], "{s:?}");
    }
}
