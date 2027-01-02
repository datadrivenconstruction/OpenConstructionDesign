// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ducts, pipes and trays drawn by pointer and keys in the 3D view.

use super::edit_mouse::near;
use super::*;
use crate::quick::defaults;
use ddc_model::RunSpec;

impl Rig {
    fn arm_run(&mut self, id: &str) {
        assert!(self.a.run(id), "{id}");
        defaults::track(&mut self.a);
        self.settle();
    }

    fn runs(&self) -> Vec<RunSpec> {
        let m = &self.a.ed.model;
        m.mep_runs(None).unwrap().into_iter().map(|i| m.mep_run(i).unwrap()).collect()
    }

    fn right_click(&mut self, p: [f64; 3]) {
        let pos = self.screen(p);
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (PointerButton::Secondary, egui::Modifiers::NONE);
            self.frame(vec![Event::PointerButton { pos, button, pressed, modifiers }]);
        }
        self.settle();
    }

    /// A frame with Ctrl held.
    fn ctrl_frame(&mut self, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            modifiers: egui::Modifiers::COMMAND | egui::Modifiers::CTRL,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| {
            pre_input(a, c);
            egui::CentralPanel::default().show(c, |ui| show(ui, &mut a.view, &a.scene, &mut a.ed));
        });
    }

    fn reads(&self, what: &str) -> bool {
        fn walk(s: &egui::Shape, what: &str) -> bool {
            match s {
                egui::Shape::Text(t) => t.galley.text() == what,
                egui::Shape::Vec(v) => v.iter().any(|s| walk(s, what)),
                _ => false,
            }
        }
        self.shapes.iter().any(|s| walk(&s.shape, what))
    }
}

fn at(p: (f64, f64, f64), q: [f64; 3], tol: f64) -> bool {
    near(p.0, q[0], tol) && near(p.1, q[1], tol) && near(p.2, q[2], tol)
}

#[test]
fn the_run_tool_of_3d_takes_the_options_used_last_and_shows_them() {
    let mut r = Rig::new(&[]);
    r.a.view3d = false;
    r.arm_run("mep.duct");
    let o = &mut r.a.ed.model_tool_mut().unwrap().opts;
    (o.width, o.depth, o.z) = (0.6, 0.35, 3.2);
    defaults::track(&mut r.a);
    r.a.ed.set_mode(crate::wall_tool::Mode::Select);
    defaults::track(&mut r.a);
    r.arm_run("e3d.duct");
    assert!(r.reads(&r.a.sh.cat.t("opt.width")), "no option bar");
    r.lone_click([0.0, 1.0, 3.2]);
    r.lone_click([3.0, 1.0, 3.2]);
    r.key(Key::Enter);
    let runs = r.runs();
    assert_eq!(runs.len(), 1, "{}", r.status());
    assert_eq!(runs[0].section.shape.wh(), (0.6, 0.35));
    assert!(near(runs[0].points[0].2, 3.2, 1e-6), "{:?}", runs[0].points);
    // and a size changed in 3D is the one the next start has
    r.a.view.e3.run_options().unwrap().opts.width = 0.5;
    defaults::track(&mut r.a);
    r.key(Key::Escape);
    r.arm_run("e3d.pipe");
    r.arm_run("e3d.duct");
    assert_eq!(r.a.view.e3.run_options().unwrap().opts.width, 0.5);
}

#[test]
fn a_slope_of_the_bar_lowers_the_run_drawn_in_3d() {
    let mut r = Rig::new(&[]);
    r.arm_run("e3d.pipe");
    let o = &mut r.a.view.e3.run_options().unwrap().opts;
    o.slope = 2.0;
    let z = o.z;
    r.lone_click([0.0, 1.0, z]);
    r.lone_click([3.0, 1.0, z]);
    r.key(Key::Enter);
    let runs = r.runs();
    assert_eq!(runs.len(), 1, "{}", r.status());
    let p = &runs[0].points;
    assert!(near(p[0].2 - p[1].2, 0.02 * (p[1].0 - p[0].0), 1e-6), "{p:?}");
}

#[test]
fn a_mistyped_length_writes_no_run() {
    let mut r = Rig::new(&[]);
    r.arm_run("e3d.pipe");
    r.lone_click([0.0, 1.0, 2.6]);
    r.lone_click([3.0, 1.0, 2.6]);
    r.typed("1;2");
    r.key(Key::Enter);
    assert_eq!(r.runs().len(), 0, "written on a mistyped length");
    assert_eq!(r.status(), crate::tr("e3d.err.value", &[]));
    for _ in 0..3 {
        r.key(Key::Backspace);
    }
    r.key(Key::Enter);
    assert_eq!(r.runs().len(), 1, "{}", r.status());
    assert_eq!(r.runs()[0].points.len(), 2, "the points stay");
}

#[test]
fn a_length_typed_with_ctrl_is_the_height_of_the_riser() {
    let mut r = Rig::new(&[]);
    r.flat_look();
    r.arm_run("e3d.pipe");
    r.lone_click([0.0, 1.0, 2.6]);
    r.lone_click([3.0, 1.0, 2.6]);
    let up = r.screen([3.0, 1.0, 3.2]);
    r.ctrl_frame(vec![Event::PointerMoved(up)]);
    r.typed("1000");
    r.ctrl_frame(vec![]);
    let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::CTRL;
    for pressed in [true, false] {
        let button = PointerButton::Primary;
        r.ctrl_frame(vec![Event::PointerButton { pos: up, button, pressed, modifiers }]);
    }
    r.settle();
    r.key(Key::Enter);
    let runs = r.runs();
    assert_eq!(runs.len(), 1, "{}", r.status());
    let p = &runs[0].points;
    assert_eq!(p.len(), 3, "{p:?}");
    assert!(near(p[2].2, 3.6, 1e-3), "{p:?}");
}

#[test]
fn a_double_click_on_a_run_end_starts_there_and_right_click_ends_the_run() {
    let mut r = Rig::new(&[]);
    r.arm_run("e3d.pipe");
    r.lone_click([0.0, 1.0, 2.6]);
    r.lone_click([3.0, 1.0, 2.6]);
    r.right_click([2.0, 3.0, 2.6]);
    assert_eq!(r.runs().len(), 1, "the right click writes the run: {}", r.status());
    r.settle();
    let end = r.runs()[0].points[1];
    for _ in 0..30 {
        r.frame(vec![]);
    }
    r.click([end.0, end.1, end.2]);
    r.click([end.0, end.1, end.2]);
    assert_eq!(r.a.view.e3.mep.pts.len(), 1, "the second click of a double click is no end");
    r.lone_click([3.0, 3.0, 2.6]);
    r.key(Key::Enter);
    let runs = r.runs();
    assert_eq!(runs.len(), 2, "{}", r.status());
    assert_eq!(runs[0].system, runs[1].system);
    assert!(at(runs[1].points[0], [end.0, end.1, end.2], 1e-6), "{:?}", runs[1].points);
}

/// The ribbon button of a run pressed in 3D: the points lie under the cursor at the height of the
/// run, and an end seen there is joined.
#[test]
fn a_ribbon_run_in_3d_goes_where_the_cursor_is() {
    let mut r = Rig::new(&[]);
    r.flat_look();
    r.arm_run("mep.pipe");
    r.lone_click([0.0, 1.0, 2.6]);
    r.lone_click([3.0, 1.0, 2.6]);
    r.key(Key::Enter);
    let one = r.runs();
    assert_eq!(one.len(), 1, "{}", r.status());
    assert!(at(one[0].points[0], [0.0, 1.0, 2.6], 0.05) && at(one[0].points[1], [3.0, 1.0, 2.6], 0.05), "{:?}", one[0].points);
    r.settle();
    let end = one[0].points[1];
    r.lone_click([end.0, end.1, end.2]);
    r.lone_click([3.0, 3.0, 2.6]);
    r.key(Key::Enter);
    let two = r.runs();
    assert_eq!(two.len(), 2, "{}", r.status());
    assert_eq!(two[1].system, one[0].system);
    assert!(at(two[1].points[0], [end.0, end.1, end.2], 1e-6), "{:?}", two[1].points);
}

/// The button of the running run tool, in both forms: two points are written, one point stays.
#[test]
fn a_run_button_pressed_again_writes_the_drawn_run_and_stays_on() {
    for id in ["e3d.pipe", "mep.pipe"] {
        let mut r = Rig::new(&[]);
        r.flat_look();
        r.arm_run(id);
        let on = r.a.active_command();
        assert!(on.is_some(), "{id}");
        r.arm_run(id);
        assert_eq!(r.a.active_command(), on, "{id}: pressed with nothing drawn");
        r.lone_click([0.0, 1.0, 2.6]);
        r.arm_run(id);
        assert_eq!((r.runs().len(), r.a.active_command()), (0, on), "{id}");
        r.lone_click([3.0, 1.0, 2.6]);
        r.arm_run(id);
        let runs = r.runs();
        assert_eq!(runs.len(), 1, "{id}: {}", r.status());
        assert!(at(runs[0].points[0], [0.0, 1.0, 2.6], 0.05), "{id}: the first point was lost, {:?}", runs[0].points);
        assert!(at(runs[0].points[1], [3.0, 1.0, 2.6], 0.05), "{id}: {:?}", runs[0].points);
        assert_eq!(r.a.active_command(), on, "{id}: the tool went off");
        r.key(Key::Enter);
        assert_eq!(r.runs().len(), 1, "{id}: written twice");
    }
}

#[test]
fn a_length_typed_before_the_button_ends_the_run_is_not_the_height_of_the_next() {
    let mut r = Rig::new(&[]);
    r.arm_run("e3d.pipe");
    r.lone_click([0.0, 1.0, 2.6]);
    r.lone_click([3.0, 1.0, 2.6]);
    r.typed("5");
    assert_eq!(r.a.view.e3.typing.as_deref(), Some("5"));
    r.arm_run("e3d.pipe");
    assert_eq!(r.runs().len(), 1, "{}", r.status());
    assert_eq!(r.a.view.e3.typing, None);
    r.lone_click([0.0, 3.0, 2.6]);
    r.lone_click([3.0, 3.0, 2.6]);
    r.key(Key::Enter);
    let runs = r.runs();
    assert_eq!(runs.len(), 2, "{}", r.status());
    assert!(near(runs[1].points[0].2, 2.6, 1e-6), "{:?}", runs[1].points);
}
