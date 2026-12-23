// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_geom::component::{Family, Lod};
use egui::{pos2, Event, PointerButton};

const DOOR: &str = "ddcf 4
family Door
category door
host wall
extrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)
joint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)
";

fn door(saved: Vec<(String, f64)>) -> JointPreview {
    let f = Family::parse(DOOR).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let mut p = JointPreview::default();
    p.follow("door", || Some(Source { motion: f.motion(&r).unwrap(), drawn: f.build_shown(&r, Lod::Medium).unwrap(), saved }));
    p
}

/// Seen from above, 200 points to a metre.
fn project(p: V3) -> Option<(Pos2, f32)> {
    Some((pos2(200.0 + 200.0 * p.x as f32, 400.0 - 200.0 * p.y as f32), -p.z as f32))
}

struct View {
    ctx: egui::Context,
    jp: JointPreview,
    time: f64,
}

impl View {
    fn frame(&mut self, events: Vec<Event>) {
        let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 600.0));
        self.time += 0.1;
        let input = egui::RawInput { screen_rect: Some(clip), events, time: Some(self.time), ..Default::default() };
        let jp = &mut self.jp;
        let _ = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                jp.tick(ui);
                jp.handle(ui, egui::Id::new("t"), clip, &project, Units::Metric);
            });
        });
    }

    fn new() -> View {
        let mut v = View { ctx: egui::Context::default(), jp: door(vec![]), time: 0.0 };
        v.frame(vec![]);
        v.frame(vec![]);
        v
    }

    fn at(&self, degrees: f64) -> Pos2 {
        let anchor = self.jp.anchor(0).unwrap();
        let path = self.jp.path(0, anchor);
        let v = degrees.to_radians();
        project(path.iter().min_by(|a, b| (a.0 - v).abs().total_cmp(&(b.0 - v).abs())).unwrap().1).unwrap().0
    }

    fn button(&mut self, at: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }

    fn key(&mut self, key: Key) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    }

    fn pull_to(&mut self, degrees: f64) {
        let mut d = 0.0;
        while d < degrees {
            d = (d + 15.0f64).min(degrees);
            let to = self.at(d);
            self.frame(vec![Event::PointerMoved(to)]);
            self.frame(vec![]);
        }
    }

    fn degrees(&self) -> f64 {
        self.jp.value(0).to_degrees()
    }
}

#[test]
fn a_pull_along_the_arc_moves_the_preview_and_saves_nothing() {
    let mut v = View::new();
    let knob = v.at(0.0);
    v.button(knob, true);
    v.pull_to(45.0);
    assert!((v.degrees() - 45.0).abs() < 1e-6, "{}", v.degrees());
    let to = v.at(45.0);
    v.button(to, false);
    assert!(v.jp.active.is_none() && v.jp.changed());
    assert_eq!(v.jp.unsaved().len(), 1);
    assert!(v.jp.posed().is_some());
    v.jp.reset();
    assert!(!v.jp.changed() && v.jp.posed().is_none());
}

#[test]
fn esc_puts_back_and_a_pull_ends_outside_the_view() {
    let mut v = View::new();
    let knob = v.at(0.0);
    v.button(knob, true);
    v.pull_to(30.0);
    v.key(Key::Escape);
    assert!(v.jp.active.is_none() && !v.jp.changed(), "{}", v.degrees());
    v.button(knob, false);
    v.button(knob, true);
    v.pull_to(30.0);
    v.frame(vec![Event::PointerMoved(pos2(900.0, 900.0))]);
    assert!(v.jp.active.is_none());
    assert!((v.degrees() - 30.0).abs() < 1e-6, "{}", v.degrees());
}

#[test]
fn arrow_keys_step_a_focused_handle() {
    let mut v = View::new();
    let knob = v.at(0.0);
    v.button(knob, true);
    v.button(knob, false);
    assert!(v.jp.takes_keys());
    v.key(Key::ArrowUp);
    v.key(Key::ArrowUp);
    assert!((v.degrees() - 10.0).abs() < 1e-6, "{}", v.degrees());
}

#[test]
fn play_goes_between_the_limits_and_a_press_stops_it() {
    let mut v = View::new();
    v.jp.toggle_play(v.time);
    let mut seen = vec![];
    for _ in 0..45 {
        v.frame(vec![]);
        seen.push(v.degrees());
    }
    let top = seen.iter().copied().fold(0.0, f64::max);
    assert!(top > 80.0 && seen.last().unwrap() < &top, "{seen:?}");
    v.button(pos2(10.0, 10.0), true);
    let stopped = v.degrees();
    v.frame(vec![]);
    assert!(!v.jp.playing() && v.degrees() == stopped);
}

#[test]
fn a_neighbour_is_marked_only_from_a_check_of_the_shown_position() {
    let mut p = door(vec![]);
    let wall = ("wall".to_string(), 7);
    let found = SwingContacts { whole: true, ways: vec![("Swing".into(), 0.0, wall.clone(), 60f64.to_radians())] };
    assert_eq!(p.meeting(Some(&found)), Meet::Drawn);
    p.set_value(0, 30f64.to_radians());
    assert_eq!(p.meeting(Some(&found)), Meet::Clear);
    assert_eq!(p.meeting(None), Meet::Unchecked);
    p.set_value(0, 70f64.to_radians());
    assert_eq!(p.meeting(Some(&found)), Meet::At(vec![(wall, 60f64.to_radians())]));
    // a check that did not follow every way says nothing where it met nothing
    p.set_value(0, 30f64.to_radians());
    assert_eq!(p.meeting(Some(&SwingContacts { whole: false, ..found })), Meet::Unchecked);
}

#[test]
fn the_preview_starts_at_the_saved_position() {
    let p = door(vec![("Swing".into(), 45f64.to_radians())]);
    assert!((p.value(0) - 45f64.to_radians()).abs() < 1e-9 && !p.changed());
}
