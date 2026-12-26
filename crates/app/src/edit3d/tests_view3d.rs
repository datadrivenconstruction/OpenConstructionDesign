// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D view faults, each driven through frames of the app with pointer and key events.

use super::plane::WorkPlane;
use super::*;
use crate::interact::ViewAdapter;
use ddc_geom::{v2, v3};
use ddc_model::{OpeningSpec, RailingSpec, RoomSpec, SlabSpec};
use egui::{Event, Key, PointerButton, Pos2};

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    shapes: Vec<egui::epaint::ClippedShape>,
}

impl Rig {
    /// Walls as drawn; the camera looks steeply down at (2, 2).
    fn new(walls: &[((f64, f64), (f64, f64))]) -> Rig {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        ed.commit_walls(walls.iter().map(|(a, b)| (v2(a.0, a.1), v2(b.0, b.1))).collect());
        ed.selection.clear();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.view3d = true;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { a, ctx, shapes: vec![] };
        r.settle();
        r.look();
        r
    }

    fn look(&mut self) {
        let c = &mut self.a.view.camera;
        c.target = Vec3::new(2.0, 2.0, 1.0);
        c.distance = 22.0;
        c.pitch = 1.25;
        self.settle();
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        let t = crate::ui_kit::light();
        self.a.prepare_3d(None, &t);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        self.shapes = self
            .ctx
            .run(input, |c| {
                pre_input(a, c);
                egui::CentralPanel::default().show(c, |ui| show(ui, &mut a.view, &a.scene, &mut a.ed));
            })
            .shapes;
    }

    fn screen(&self, p: [f64; 3]) -> Pos2 {
        let rect = self.a.view.e3.rect.expect("a frame was drawn");
        let wp = WorkPlane::level(self.a.ed.level, 0.0);
        let ad = adapter(&self.a.view.camera, rect, self.a.ed.elevation, &wp);
        let s = ad.project_at(v3(p[0], p[1], p[2])).expect("in front of the camera");
        egui::pos2(s[0] as f32, s[1] as f32)
    }

    fn button(&mut self, at: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn click_at(&mut self, at: Pos2) {
        self.frame(vec![Event::PointerMoved(at)]);
        self.button(at, true);
        self.button(at, false);
        self.settle();
    }

    fn click(&mut self, p: [f64; 3]) {
        let at = self.screen(p);
        self.click_at(at);
    }

    fn key(&mut self, key: Key) {
        self.frame(vec![Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        self.settle();
    }

    fn typed(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.into())]);
    }

    /// Centre of the drawn text that reads `what`.
    fn text_at(&self, what: &str) -> Pos2 {
        fn walk(s: &egui::Shape, what: &str, out: &mut Option<Pos2>) {
            match s {
                egui::Shape::Text(t) if t.galley.text() == what => *out = Some(t.visual_bounding_rect().center()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, what, out)),
                _ => {}
            }
        }
        let mut out = None;
        self.shapes.iter().for_each(|s| walk(&s.shape, what, &mut out));
        out.unwrap_or_else(|| panic!("no text {what:?} in the view"))
    }

    fn status(&self) -> String {
        self.a.ed.status.clone().unwrap_or_default()
    }

    fn pick(&mut self, t: Target) {
        self.a.view.e3.set_sel(&mut self.a.ed, vec![t]);
        self.settle();
    }

    fn walls(&self) -> Vec<i64> {
        self.a.ed.walls.iter().map(|w| w.id).collect()
    }

    fn count(&self, table: &str) -> i64 {
        self.a.ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }
}

const BOX: [((f64, f64), (f64, f64)); 4] = [
    ((0.0, 0.0), (4.0, 0.0)),
    ((4.0, 0.0), (4.0, 4.0)),
    ((4.0, 4.0), (0.0, 4.0)),
    ((0.0, 4.0), (0.0, 0.0)),
];

#[test]
fn a_room_isolated_away_takes_no_click() {
    let mut r = Rig::new(&BOX);
    let level = r.a.ed.level;
    r.a.ed
        .model
        .add_room(&RoomSpec { level, name: "R".into(), number: "1".into(), point: (2.0, 2.0), height: 3.0 })
        .unwrap();
    r.a.ed.reload().unwrap();
    r.settle();
    r.look();
    // control: the room takes the click while it shows
    r.click([2.0, 2.0, 3.0]);
    assert!(matches!(r.a.ed.selection[..], [Sel::Room(_)]), "{:?}", r.a.ed.selection);

    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    assert!(r.a.run("mod.isolate"));
    r.settle();
    r.look();
    r.click([2.0, 2.0, 3.0]);
    assert!(!r.a.ed.selection.iter().any(|s| matches!(s, Sel::Room(_))), "{:?}", r.a.ed.selection);
}

#[test]
fn a_mistyped_length_and_enter_write_no_floor() {
    let mut r = Rig::new(&[]);
    r.a.view.e3.set_tool(Tool::Create(create::Kind::Floor));
    r.settle();
    for p in [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 3.0, 0.0]] {
        r.click(p);
    }
    let at = r.screen([0.0, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.typed("3..5");
    r.key(Key::Enter);
    assert_eq!(r.count("slab"), 0, "{}", r.status());
    assert_eq!(r.status(), crate::tr("e3d.err.value", &[]));
}

#[test]
fn a_dimension_box_closes_with_its_selection() {
    let mut r = Rig::new(&BOX);
    let [w0, w1] = [r.walls()[0], r.walls()[1]];
    r.pick(Target::new(Cat::Wall, w0));
    let at = r.text_at("3000");
    r.click_at(at);
    assert!(r.a.view.e3.busy(), "the box is open");
    // the selection changes outside the view, as from the browser
    r.a.ed.selection = vec![Sel::Wall(w1)];
    r.settle();
    assert!(!r.a.view.e3.busy(), "no box left over");
    r.key(Key::Delete);
    assert!(!r.walls().contains(&w1), "Delete works again: {}", r.status());
}

#[test]
fn an_unreadable_dimension_is_said_and_kept_for_correction() {
    let mut r = Rig::new(&BOX);
    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    let at = r.text_at("3000");
    r.click_at(at);
    r.typed("3..5");
    r.key(Key::Enter);
    assert_eq!(r.status(), crate::tr("e3d.err.value", &[]));
    assert!(r.a.view.e3.busy(), "the box stays open");
    r.text_at("3..5▏");
}

#[test]
fn a_typed_distance_counts_with_the_cursor_outside_the_view() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    // the body drag of the selected wall, along X
    let from = r.screen([1.0, 0.0, 3.0]);
    let to = r.screen([1.7, 0.0, 3.0]);
    r.frame(vec![Event::PointerMoved(from)]);
    r.button(from, true);
    for k in 1..=4 {
        r.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
    }
    r.typed("2000");
    r.frame(vec![Event::PointerGone]);
    r.key(Key::Enter);
    let s = &r.a.ed.walls[0];
    let moved = s.a.x.hypot(s.a.y);
    assert!((moved - 2.0).abs() < 1e-4, "moved {moved}: {}", r.status());
}

#[test]
fn a_typed_width_that_does_not_fit_is_refused_not_cut() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    let o = r
        .a
        .ed
        .model
        .add_opening(w, &OpeningSpec { along: 1.0, width: 1.2, sill: 0.9, height: 1.3, kind: "window".into() })
        .unwrap();
    r.a.ed.reload().unwrap();
    r.settle();
    r.pick(Target::new(Cat::Opening, o));
    let at = r.text_at("1200");
    r.click_at(at);
    r.typed("9000");
    r.key(Key::Enter);
    let width = r.a.ed.opening(o).map(|o| o.width).unwrap();
    assert!((width - 1.2).abs() < 1e-6, "width {width}");
    assert!(!r.status().is_empty(), "the refusal is said");
}

#[test]
fn moving_a_railing_held_by_its_slab_says_why_nothing_moved() {
    let mut r = Rig::new(&[]);
    let level = r.a.ed.level;
    let m = &mut r.a.ed.model;
    let st = m.add_slab_type("S view3d", &[ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let slab = m
        .add_slab(&SlabSpec {
            level,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)],
            holes: vec![],
        })
        .unwrap();
    let host = m.railing_edge("slab", slab, 0, None).unwrap();
    let rail = m.add_railing(&RailingSpec::new(level, host)).unwrap();
    r.a.ed.reload().unwrap();
    r.settle();
    r.pick(Target::new(Cat::Railing, rail));
    let undo = r.a.ed.can_undo();
    r.a.view.e3.commit_xform(&mut r.a.ed, Xform::Move(Vec3::X), false);
    assert_eq!(r.status(), crate::tr("e3d.err.fixed", &[]));
    assert_eq!(r.a.ed.can_undo(), undo, "no undo step");
}
