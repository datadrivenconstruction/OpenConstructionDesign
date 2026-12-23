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

    /// Frames until nothing is being rebuilt; the value written meanwhile, if any.
    fn settle(&mut self) -> Option<(String, f64)> {
        let from = Instant::now();
        let mut out = None;
        loop {
            out = self.frame(vec![]).or(out);
            if !self.dims.live.busy() || from.elapsed() > Duration::from_secs(30) {
                break;
            }
            std::thread::yield_now();
        }
        self.frame(vec![]).or(out)
    }

    /// Releases the pointer and waits for the value to be built and written.
    fn let_go(&mut self, at: Pos2) -> Option<(String, f64)> {
        let now = self.button(at, false);
        now.or_else(|| self.settle())
    }

    fn new() -> View {
        View::of(DEMO)
    }

    fn of(text: &str) -> View {
        let mut v = View { ctx: egui::Context::default(), dims: DimDrag::default() };
        v.dims.follow("demo", || Some((Family::parse(text).unwrap(), vec![], vec![])));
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
    let got = v.let_go(to).expect("a value to write");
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
    assert_eq!(v.let_go(to).map(|x| x.1), Some(1.2));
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

#[test]
fn a_size_that_cannot_be_built_is_never_written() {
    // a frame of 50 mm walls needs more than 100 mm
    let mut v = View::of("family F\ncategory generic\nparam W length type 110mm\nextrude R frame(0mm, 0mm, W, 200mm, 50mm) z(0mm, 100mm)\n");
    let at = v.dims.hits[0].center();
    v.frame(vec![Event::PointerMoved(at)]);
    v.button(at, true);
    v.button(at, false);
    v.frame(vec![]);
    assert_eq!(v.key(Key::ArrowDown), None);
    assert_eq!(v.settle(), None);
    assert!(!v.dims.dragging() && v.dims.refused.is_some());
    assert!((v.dims.handles[0].value - 0.11).abs() < 1e-9);
    let first = v.key(Key::ArrowUp);
    let got = first.or_else(|| v.settle()).expect("a value that builds");
    assert!((got.1 - 0.12).abs() < 1e-9, "{got:?}");
}

#[test]
fn a_body_small_on_screen_shows_one_arrow_the_nearest_to_the_pointer() {
    let mut v = View::of("family S\ncategory generic\nparam W length type 200mm\nparam H length type 200mm\nextrude B rect(0mm, 0mm, W, 100mm) z(0mm, H)\n");
    assert_eq!(v.dims.handles.len(), 2);
    assert_eq!(v.dims.hits.len(), 1);
    for h in v.dims.handles.clone() {
        let at = project(h.moving).unwrap().0;
        v.frame(vec![Event::PointerMoved(at)]);
        assert!(v.dims.hits.len() == 1 && v.dims.hits[0].center().distance(at) < 0.5, "{}", h.param);
    }
}

const SMALL_TWO: &str = "family S\ncategory generic\nparam W length type 400mm\nparam H length type 400mm\nextrude B rect(0mm, 0mm, W, 100mm) z(0mm, H)\n";

fn end(v: &View, name: &str) -> Pos2 {
    project(v.dims.handles.iter().find(|h| h.param == name).unwrap().moving).unwrap().0
}

fn pulled(v: &View) -> Option<&str> {
    v.dims.preview().map(|p| p.0)
}

#[test]
fn after_a_pull_on_a_small_body_the_other_arrow_can_still_be_grabbed() {
    let mut v = View::of(SMALL_TWO);
    let w = end(&v, "W");
    v.frame(vec![Event::PointerMoved(w)]);
    v.button(w, true);
    let to = w + vec2(10.0, 0.0);
    v.frame(vec![Event::PointerMoved(to)]);
    v.frame(vec![Event::PointerMoved(to)]);
    assert_eq!(pulled(&v), Some("W"));
    assert!(v.let_go(to).is_some());
    v.settle();
    let h = end(&v, "H");
    v.frame(vec![Event::PointerMoved(h)]);
    v.frame(vec![]);
    assert!(v.dims.hits.len() == 1 && v.dims.hits[0].center().distance(h) < 0.5);
    v.button(h, true);
    v.frame(vec![Event::PointerMoved(h - vec2(0.0, 10.0))]);
    assert_eq!(pulled(&v), Some("H"));
}

#[test]
fn a_finger_grabs_the_arrow_under_it_at_the_first_press() {
    let mut v = View::of(SMALL_TWO);
    for name in ["H", "W"] {
        let at = end(&v, name);
        v.button(at, true);
        assert_eq!(pulled(&v), Some(name));
        v.button(at, false);
        v.settle();
        v.frame(vec![Event::PointerGone]);
    }
}

#[test]
fn a_tap_that_jitters_writes_nothing() {
    let mut v = View::of(SMALL_TWO);
    let h = end(&v, "H");
    v.button(h, true);
    let to = h - vec2(0.0, 2.0);
    v.frame(vec![Event::PointerMoved(to)]);
    v.frame(vec![Event::PointerMoved(to)]);
    assert_eq!(v.let_go(to), None);
    assert!(!v.dims.dragging());
}

#[test]
fn arrow_keys_act_on_the_arrow_shown_under_the_pointer() {
    let mut v = View::of(SMALL_TWO);
    let w = end(&v, "W");
    v.button(w, true);
    v.button(w, false);
    v.settle();
    let h = end(&v, "H");
    v.frame(vec![Event::PointerMoved(h)]);
    v.frame(vec![]);
    let first = v.key(Key::ArrowUp);
    let got = first.or_else(|| v.settle()).expect("a value");
    assert!(got.0 == "H" && (got.1 - 0.41).abs() < 1e-9, "{got:?}");
}
