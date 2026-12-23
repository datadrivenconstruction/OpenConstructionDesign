// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use egui::{pos2, vec2, PointerButton};
use std::time::{Duration, Instant};

struct View {
    ctx: egui::Context,
    dims: DimDrag,
}

fn project(p: V3) -> Option<(Pos2, f32)> {
    Some((pos2(400.0 + p.x as f32 * 200.0, 300.0 - p.z as f32 * 200.0 - p.y as f32 * 50.0), p.y as f32))
}

impl View {
    fn frame(&mut self, events: Vec<Event>) -> Option<(String, f64)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), events, ..Default::default() };
        let mut out = None;
        let dims = &mut self.dims;
        let _ = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let clip = ui.max_rect();
                out = dims.show(ui, egui::Id::new("t"), clip, &project, Units::Metric).or(out.take());
            });
        });
        out
    }

    /// Frames until nothing is being rebuilt.
    fn settle(&mut self) {
        let from = Instant::now();
        loop {
            self.frame(vec![]);
            if !self.dims.live.busy() || from.elapsed() > Duration::from_secs(30) {
                break;
            }
            std::thread::yield_now();
        }
        self.frame(vec![]);
    }

    fn new() -> View {
        let mut v = View { ctx: egui::Context::default(), dims: DimDrag::default() };
        v.dims.follow("demo", || Some((Family::parse(DEMO).unwrap(), vec![], vec![])));
        v.settle();
        v
    }

    fn button(&mut self, at: Pos2, pressed: bool) -> Option<(String, f64)> {
        self.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }])
    }

    fn key(&mut self, key: Key) -> Option<(String, f64)> {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }])
    }

    /// Presses the width arrow and pulls it `dx` pixels.
    fn pull(&mut self, dx: f32) -> Pos2 {
        let at = pos2(460.0, 200.0);
        self.frame(vec![Event::PointerMoved(at)]);
        self.button(at, true);
        let to = at + vec2(dx, 0.0);
        for _ in 0..3 {
            self.frame(vec![Event::PointerMoved(to)]);
        }
        to
    }
}

#[test]
fn a_pull_snaps_and_is_written_once_on_release() {
    let mut v = View::new();
    assert_eq!(v.dims.handles.len(), 3);
    let to = v.pull(20.6);
    assert!(v.dims.dragging());
    v.settle();
    let got = v.button(to, false).expect("a value to write");
    // the face of a centred body moves half as fast as the width: 0.103 m of it is 0.206 m, snapped
    assert!(got.0 == "Width" && (got.1 - 0.81).abs() < 1e-9, "{got:?}");
    assert_eq!(v.button(to, false), None);
}

#[test]
fn past_the_limit_it_stops_and_says_so() {
    let mut v = View::new();
    let to = v.pull(200.0);
    let a = v.dims.active.as_ref().unwrap();
    assert!((a.value - 1.2).abs() < 1e-9 && a.stop == Some(Stop { bound: 1.2, upper: true }));
    v.settle();
    assert!((v.dims.shape().unwrap().bbox[1].x - 0.6).abs() < 1e-9, "the shape follows while held");
    assert_eq!(v.button(to, false).map(|x| x.1), Some(1.2));
}

#[test]
fn a_number_typed_while_pulling_is_taken_as_written_and_esc_returns() {
    let mut v = View::new();
    let to = v.pull(20.0);
    v.frame(vec![Event::Text("733".into())]);
    assert!((v.dims.active.as_ref().unwrap().value - 0.733).abs() < 1e-9);
    v.key(Key::Escape);
    assert!(!v.dims.dragging());
    v.settle();
    assert!((v.dims.shape().unwrap().bbox[1].x - 0.3).abs() < 1e-9);
    assert_eq!(v.button(to, false), None);
}
