// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D view faults, each driven through frames of the app with pointer and key events.

use super::plane::WorkPlane;
use super::*;
use crate::interact::ViewAdapter;
use ddc_geom::{v2, v3};
use ddc_model::{OpeningSpec, RailingSpec, RoomSpec, SlabSpec};
use egui::{Event, Key, PointerButton, Pos2};

#[path = "edit_mouse_tests.rs"]
mod edit_mouse;
#[path = "run_mouse_tests.rs"]
mod run_mouse;
#[path = "tools_mouse_tests.rs"]
mod tools_mouse;
#[path = "modify_way_tests.rs"]
mod modify_way;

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
        self.frame_with(egui::Modifiers::NONE, events);
    }

    fn frame_with(&mut self, modifiers: egui::Modifiers, events: Vec<Event>) {
        let t = crate::ui_kit::light();
        self.a.prepare_3d(None, &t);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            modifiers,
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
        Pos2::from(ad.project(v3(p[0], p[1], p[2])).expect("in front of the camera"))
    }

    fn mouse(&mut self, at: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn click_at(&mut self, at: Pos2) {
        self.frame(vec![Event::PointerMoved(at)]);
        self.mouse(at, true);
        self.mouse(at, false);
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
    // on the level itself the plan's floor tool runs; the 3D one draws on a raised plane
    let (level, z) = (r.a.ed.level, r.a.ed.scene_elevation());
    let e = &mut r.a.view.e3;
    (e.plane, e.plane_user, e.plane_elev) = (WorkPlane::level(level, 1.0), true, z);
    r.a.view.e3.set_tool(Tool::Create(create::Kind::Floor));
    r.settle();
    for p in [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 3.0, 0.0]] {
        r.click([p[0], p[1], 1.0]);
    }
    let at = r.screen([0.0, 3.0, 1.0]);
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
    r.mouse(from, true);
    for k in 1..=4 {
        r.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
    }
    r.typed("2000");
    // off the view, where no ray reaches the model
    r.frame(vec![Event::PointerMoved(egui::pos2(-40.0, -40.0))]);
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
    // narrower than the wall, but not where the window stands
    r.typed("3600");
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

impl Rig {
    fn column(&mut self, at: (f64, f64)) -> i64 {
        let level = self.a.ed.level;
        let m = &mut self.a.ed.model;
        let had = m.member_types().unwrap().into_iter().find(|t| t.1 == "R 400x400").map(|t| t.0);
        let member_type = had.unwrap_or_else(|| m.add_catalog_member_type("R 400x400").unwrap());
        let id = m
            .add_column(&ddc_model::ColumnSpec {
                level,
                top_level: None,
                member_type,
                structural: true,
                at,
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
        self.a.ed.reload().unwrap();
        self.settle();
        id
    }

    /// What the 3D scene draws: whether column `c` and wall `w` are in it.
    fn draws(&mut self, c: i64, w: i64) -> (bool, bool) {
        self.settle();
        let column = Target::new(Cat::Column, c);
        let wall = self.a.ed.element_of(Sel::Wall(w));
        let ext = &self.a.view.e3.ext;
        let m = &self.a.scene.meshes;
        (
            m.iter().any(|m| scene3d::target_of(m.element, ext).flatten() == Some(column)),
            m.iter().any(|m| Some(m.element) == wall),
        )
    }
}

fn column_sel(c: i64) -> Sel {
    Sel::Body(crate::editor::bodies::BodyKind::Column, c)
}

#[test]
fn a_column_selected_on_the_plan_hides_and_isolates_in_3d() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    let c = r.column((2.0, 2.0));
    assert_eq!(r.draws(c, w), (true, true));
    r.a.ed.selection = vec![column_sel(c)];
    assert!(r.a.run("mod.hide"));
    assert_eq!(r.draws(c, w), (false, true), "hidden");
    assert!(r.a.run("mod.reveal"));
    r.a.ed.selection = vec![column_sel(c)];
    assert!(r.a.run("mod.isolate"));
    assert_eq!(r.draws(c, w), (true, false), "isolated");
}

#[test]
fn a_column_picked_earlier_is_not_hidden_with_a_later_selection() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    let c = r.column((2.0, 2.0));
    r.pick(Target::new(Cat::Column, c));
    // the selection moves on outside the view, as a click on the plan does
    r.a.ed.selection = vec![Sel::Wall(w)];
    assert!(r.a.run("mod.hide"));
    assert_eq!(r.draws(c, w), (true, false));
}

#[test]
fn a_saved_view_keeps_its_hidden_column() {
    use crate::view3d::{saved, Action};
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    let c = r.column((2.0, 2.0));
    r.a.view.nav.set_view_hidden([column_sel(c)].into());
    saved::apply(&mut r.a, Action::Save("v".into()));
    let id = r.a.ed.model.view3ds().unwrap().last().map(|v| v.0).unwrap();
    r.a.view.nav.set_view_hidden(Default::default());
    assert_eq!(r.draws(c, w), (true, true));
    saved::apply(&mut r.a, Action::Restore(id));
    assert_eq!(r.draws(c, w), (false, true));
}

#[test]
fn an_opened_saved_view_is_not_left_isolated() {
    use crate::view3d::{saved, Action};
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    let c = r.column((2.0, 2.0));
    saved::apply(&mut r.a, Action::Save("v".into()));
    let id = r.a.view.nav.current.expect("saved");
    r.a.ed.selection = vec![column_sel(c)];
    assert!(r.a.run("mod.isolate"));
    assert_eq!(r.draws(c, w), (true, false));
    saved::apply(&mut r.a, Action::Restore(id));
    assert_eq!(r.draws(c, w), (true, true));
}

#[test]
fn reveal_shows_what_the_open_saved_view_hides() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    let c = r.column((2.0, 2.0));
    r.a.view.nav.set_view_hidden([column_sel(c)].into());
    assert_eq!(r.draws(c, w), (false, true));
    assert!(r.a.run("mod.reveal"));
    assert_eq!(r.draws(c, w), (true, true));
}

#[test]
fn a_wall_that_takes_the_number_of_a_hidden_one_is_drawn() {
    for saved in [false, true] {
        let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
        let c = r.column((2.0, 2.0));
        r.a.ed.commit_walls(vec![(v2(0.0, 5.0), v2(4.0, 5.0))]);
        let w = *r.walls().iter().max().unwrap();
        if saved {
            r.a.view.nav.set_view_hidden([Sel::Wall(w)].into());
        } else {
            r.a.ed.selection = vec![Sel::Wall(w)];
            assert!(r.a.run("mod.hide"));
        }
        crate::isolate::forget_gone(&mut r.a);
        assert_eq!(r.draws(c, w), (true, false), "hidden while it is there");
        r.a.ed.undo();
        crate::isolate::forget_gone(&mut r.a);
        r.a.ed.commit_walls(vec![(v2(0.0, 6.0), v2(4.0, 6.0))]);
        assert!(r.walls().contains(&w), "the number is taken again");
        assert_eq!(r.draws(c, w), (true, true), "saved {saved}");
        assert!(!r.a.plan.b.vis.temp_on(), "nothing is hidden any more");
    }
}

#[test]
fn one_curtain_panel_hides_and_isolates() {
    let mut r = Rig::new(&[]);
    r.a.ed.add_curtains(&[(v2(0.0, 0.0), v2(6.0, 0.0), 0.0)]);
    r.settle();
    let panel = Sel::Panel(r.a.ed.curtains[0].id, 0);
    let drawn = |r: &mut Rig| -> Vec<Sel> {
        r.settle();
        r.a.scene.meshes.iter().filter_map(|m| r.a.ed.sel_of_element(m.element)).collect()
    };
    assert!(drawn(&mut r).contains(&panel));
    r.a.ed.selection = vec![panel];
    assert!(r.a.run("mod.hide"));
    let now = drawn(&mut r);
    assert!(!now.is_empty() && !now.contains(&panel), "{now:?}");
    assert!(r.a.run("mod.reveal"));
    r.a.ed.selection = vec![panel];
    assert!(r.a.run("mod.isolate"));
    let now = drawn(&mut r);
    assert!(!now.is_empty() && now.iter().all(|s| *s == panel), "{now:?}");
}

#[test]
fn a_typed_minus_distance_holds_while_the_cursor_is_away() {
    for extra in [0, 1] {
        let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
        let w = r.walls()[0];
        r.pick(Target::new(Cat::Wall, w));
        let from = r.screen([1.0, 0.0, 3.0]);
        let to = r.screen([1.7, 0.0, 3.0]);
        r.frame(vec![Event::PointerMoved(from)]);
        r.mouse(from, true);
        for k in 1..=4 {
            r.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
        }
        r.typed("-2000");
        // an odd and an even number of frames without the cursor give the same
        for _ in 0..=extra {
            r.frame(vec![Event::PointerGone]);
        }
        assert!(r.a.view.e3.busy(), "the drag holds: {}", r.status());
        r.key(Key::Enter);
        let s = &r.a.ed.walls[0];
        assert!((s.a.x.min(s.b.x) + 2.0).abs() < 1e-4, "{} frames: {:?} busy {} {:?}", extra + 1, (s.a, s.b), r.a.view.e3.busy(), r.status());
    }
}

#[test]
fn a_typed_angle_turns_the_way_the_ring_is_pulled() {
    let down = |x: f32, y: f32| ddc_render::Ray { origin: Vec3::new(x, y, 10.0), dir: Vec3::NEG_Z };
    let d = gizmo::Drag::begin(gizmo::Handle::Ring(2), Vec3::ZERO, &down(1.0, 0.0)).unwrap();
    let clockwise = d.xform(&down(0.866, -0.5), None, 0.1, 5.0).unwrap();
    let t = d.typed(&clockwise, 45.0);
    assert!((gizmo::Drag::value(&t) + 45.0).abs() < 1e-3, "{t:?}");
}

#[test]
fn hide_and_isolate_leave_the_camera_where_it_is() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0)), ((40.0, 0.0), (44.0, 0.0))]);
    let w = r.walls()[0];
    let pose = |r: &Rig| (r.a.view.camera.target, r.a.view.camera.distance);
    let before = pose(&r);
    for op in ["mod.isolate", "mod.reveal", "mod.hide"] {
        r.a.ed.selection = vec![Sel::Wall(w)];
        assert!(r.a.run(op));
        r.settle();
        assert_eq!(pose(&r), before, "{op}");
    }
}

#[test]
fn the_right_button_ends_a_wall_chain() {
    let mut r = Rig::new(&[]);
    r.a.view.e3.set_tool(Tool::Create(create::Kind::Wall));
    r.settle();
    r.click([0.0, 0.0, 0.0]);
    r.click([4.0, 0.0, 0.0]);
    let (mode, status) = (r.a.ed.tool.mode, r.status());
    assert!(!r.a.ed.chain().is_empty(), "a chain is being drawn: walls {:?}, {mode:?}, {status:?}", r.walls());
    let at = r.screen([4.0, 3.0, 0.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        r.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE }]);
    }
    r.settle();
    assert!(r.a.ed.chain().is_empty(), "the chain is over");
    assert_eq!(r.walls().len(), 1);
}

#[test]
fn a_saved_view_restored_from_another_level_keeps_home_in_place() {
    use crate::view3d::{saved::apply, Action};
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let ground = r.a.ed.level;
    r.a.ed.run_op(crate::editor::OpFn(std::sync::Arc::new(|m: &mut ddc_model::Model| m.add_level("Up", 3.0).map(|_| ())))).unwrap();
    r.settle();
    let up = r.a.ed.levels().into_iter().map(|l| l.0).find(|id| *id != ground).unwrap();
    r.a.ed.set_level(up);
    r.settle();
    r.a.view.nav.level_view = Some((up, 1.2));
    apply(&mut r.a, Action::Save("v".into()));
    let id = r.a.view.nav.current.expect("saved");
    r.a.ed.set_level(ground);
    r.settle();
    r.a.view.nav.home = Some((r.a.view.camera.pose(), r.a.view.camera.ortho));
    let z = r.a.view.camera.target.z;
    apply(&mut r.a, Action::Restore(id));
    r.settle();
    let home = r.a.view.nav.home.as_ref().unwrap().0.target.z;
    assert!((home - (z - 3.0)).abs() < 1e-4, "home {home}, was {z} on the level below");
}

#[test]
fn ctrl_z_during_a_drag_drops_the_drag_and_nothing_else() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    let ends = |r: &Rig| (r.a.ed.walls[0].a, r.a.ed.walls[0].b);
    let start = ends(&r);
    let from = r.screen([1.0, 0.0, 3.0]);
    let to = r.screen([1.7, 0.0, 3.0]);
    r.frame(vec![Event::PointerMoved(from)]);
    r.mouse(from, true);
    for k in 1..=4 {
        r.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
    }
    r.frame(vec![Event::Key { key: Key::Z, physical_key: Some(Key::Z), pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    assert!(!r.a.view.e3.busy(), "the drag is dropped");
    r.mouse(to, false);
    r.settle();
    assert_eq!(r.walls(), vec![w], "the wall drawn before the drag stays");
    assert_eq!(ends(&r), start, "and the release writes nothing");
    // the next undo takes back the real last step, drawing the wall, and redo brings it back
    assert!(r.a.run("edit.undo"));
    r.settle();
    assert_eq!(r.walls(), Vec::<i64>::new());
    assert!(r.a.run("edit.redo"));
    r.settle();
    assert_eq!(r.walls(), vec![w]);
    assert_eq!(ends(&r), start);
}

#[test]
fn walking_starts_where_the_eye_was() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let eye = r.a.view.camera.eye();
    assert!(r.a.run("view.walk"));
    r.settle();
    assert!(r.a.view.nav.walk.is_some(), "walking");
    let now = r.a.view.camera.eye();
    assert!((now - eye).truncate().length() < 0.5, "the eye moved over the plan: {eye} to {now}");
}

#[test]
fn walking_starts_at_eye_height_on_the_current_level() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let up = r.a.ed.model.add_level("Up", 3.0).unwrap();
    r.a.ed.reload().unwrap();
    r.a.ed.set_level(up);
    r.settle();
    assert!(r.a.view.camera.eye().z > 5.0, "seen from above");
    assert!(r.a.run("view.walk"));
    r.settle();
    let c = &r.a.view.camera;
    assert!((c.eye().z - ddc_render::nav::EYE_HEIGHT).abs() < 1e-3, "over the floor of the level: {}", c.eye().z);
    assert!(c.pitch.abs() < 1e-3, "looks ahead, not down");
    // leaving and starting again from where one stands moves nothing
    let was = c.eye();
    assert!(r.a.run("view.walk"));
    assert!(r.a.run("view.walk"));
    r.settle();
    assert!((r.a.view.camera.eye() - was).length() < 1e-3);
}

#[test]
fn hiding_the_category_of_a_column_leaves_the_other_things() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    let c = r.column((2.0, 2.0));
    let c2 = r.column((3.0, 2.0));
    r.settle();
    r.a.ed.selection = vec![column_sel(c)];
    assert!(r.a.run("view.hide_cat_3d"));
    assert_eq!(r.draws(c, w), (false, true));
    assert_eq!(r.draws(c2, w), (false, true), "every column");
    assert!(r.a.view.nav.temp.is_none(), "not the whole class of other things");
    assert!(r.a.run("view.reveal_3d"));
    assert_eq!(r.draws(c, w), (true, true));
}

impl Rig {
    /// Every text drawn in the last frame with its place, and every filled plate.
    fn drawn(&self) -> (Vec<(String, egui::Rect)>, Vec<egui::Rect>) {
        fn walk(s: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>, plates: &mut Vec<egui::Rect>) {
            match s {
                egui::Shape::Text(t) => texts.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
                egui::Shape::Rect(r) if r.fill.a() > 128 => plates.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, texts, plates)),
                _ => {}
            }
        }
        let (mut texts, mut plates) = (vec![], vec![]);
        self.shapes.iter().for_each(|s| walk(&s.shape, &mut texts, &mut plates));
        (texts, plates)
    }

    /// A right click at `at`, then what the app does with it: whether the quick menu opened.
    fn right_click_opens_menu(&mut self, at: Pos2) -> bool {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
        self.opens_menu(at, [(vec![button(true)], 0.02), (vec![button(false)], 0.02)])
    }

    /// The same with a finger held at `at`.
    fn long_press_opens_menu(&mut self, at: Pos2) -> bool {
        let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos: at, force: None };
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        self.opens_menu(at, [
            (vec![touch(egui::TouchPhase::Start), button(true)], 0.02),
            (vec![], 1.0),
            (vec![touch(egui::TouchPhase::End), button(false)], 0.02),
        ])
    }

    fn opens_menu<const N: usize>(&mut self, at: Pos2, frames: [(Vec<Event>, f64); N]) -> bool {
        self.a.quick.menu = None;
        self.frame(vec![Event::PointerMoved(at)]);
        for (events, dt) in frames {
            let t = crate::ui_kit::light();
            self.a.prepare_3d(None, &t);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                time: Some(self.ctx.input(|i| i.time) + dt),
                events,
                ..Default::default()
            };
            let a = &mut self.a;
            let _ = self.ctx.run(input, |c| {
                pre_input(a, c);
                egui::CentralPanel::default().show(c, |ui| show(ui, &mut a.view, &a.scene, &mut a.ed));
                let area = a.view.e3.rect.expect("the view was drawn");
                crate::quick::menu::right_click(a, c, area);
            });
        }
        self.a.quick.menu.is_some()
    }
}

#[test]
fn the_right_click_that_ends_a_chain_opens_no_menu() {
    let mut r = Rig::new(&[]);
    r.a.view.e3.set_tool(Tool::Create(create::Kind::Wall));
    r.settle();
    r.click([0.0, 0.0, 0.0]);
    r.click([4.0, 0.0, 0.0]);
    let at = r.screen([4.0, 3.0, 0.0]);
    assert!(!r.right_click_opens_menu(at), "one click, two effects");
    assert!(r.a.ed.chain().is_empty(), "the chain is over");
    r.settle();
    assert!(r.right_click_opens_menu(at), "with no chain the right button is the menu");
}

/// A tablet has no second button: a finger held in the view does what it does.
#[test]
fn a_held_finger_ends_the_chain_and_opens_the_menu() {
    let mut r = Rig::new(&[]);
    r.a.view.e3.set_tool(Tool::Create(create::Kind::Wall));
    r.settle();
    r.click([0.0, 0.0, 0.0]);
    r.click([4.0, 0.0, 0.0]);
    let at = r.screen([4.0, 3.0, 0.0]);
    assert!(!r.long_press_opens_menu(at), "one press, two effects");
    assert!(r.a.ed.chain().is_empty(), "the chain is over");
    // the chain is written when it ends: the wall clicked, none to the finger
    assert_eq!(r.walls().len(), 1, "the finger draws no wall");
    let w = &r.a.ed.walls[0];
    assert!((w.a - v2(0.0, 0.0)).len() < 1e-2 && (w.b - v2(4.0, 0.0)).len() < 1e-2, "{:?} {:?}", w.a, w.b);
    r.settle();
    assert!(r.long_press_opens_menu(at), "with no chain the held finger opens the menu");
}

/// The finger on a selected wall, held or not, then dragged along the wall: only the plain drag moves it.
#[test]
fn a_held_finger_leaves_no_drag_under_the_menu() {
    for held in [true, false] {
        let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
        let w = r.walls()[0];
        r.pick(Target::new(Cat::Wall, w));
        let (from, to) = (r.screen([1.0, 0.0, 3.0]), r.screen([2.5, 0.0, 3.0]));
        let touch = |phase, pos| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None };
        let button = |pressed, pos| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let slide = |k: f32| {
            let p = from + (to - from) * k;
            (vec![touch(egui::TouchPhase::Move, p), Event::PointerMoved(p)], 0.02)
        };
        let at = |r: &Rig| (r.a.ed.walls[0].a.x, r.a.ed.walls[0].a.y);
        let before = at(&r);
        let menu = r.opens_menu(from, [
            (vec![touch(egui::TouchPhase::Start, from), button(true, from)], 0.02),
            (vec![], if held { 1.0 } else { 0.02 }),
            slide(0.3),
            slide(0.6),
            slide(1.0),
            (vec![touch(egui::TouchPhase::End, to), button(false, to)], 0.02),
        ]);
        r.settle();
        assert_eq!(menu, held, "the menu opens for a held finger only");
        assert_eq!(at(&r) == before, held, "held {held}: {before:?} is {:?}", at(&r));
    }
}

#[test]
fn a_typed_distance_stands_in_the_dimension_and_nowhere_else() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let w = r.walls()[0];
    r.pick(Target::new(Cat::Wall, w));
    let (from, to) = (r.screen([1.0, 0.0, 3.0]), r.screen([1.7, 0.0, 3.0]));
    r.frame(vec![Event::PointerMoved(from)]);
    r.mouse(from, true);
    for k in 1..=4 {
        r.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
    }
    let numbers = |r: &Rig| -> Vec<String> {
        r.drawn().0.into_iter().map(|t| t.0).filter(|t| t.chars().any(|c| c.is_ascii_digit())).collect()
    };
    let before = numbers(&r);
    r.typed("1500");
    r.frame(vec![]);
    let after = numbers(&r);
    assert_eq!(after.iter().filter(|t| t.contains('▏')).count(), 1, "{after:?}");
    assert_eq!(after.len(), before.len(), "the typed text replaces the value: {before:?} {after:?}");
}

#[test]
fn the_option_bar_leaves_the_view_cube_free() {
    let mut r = Rig::new(&BOX);
    r.a.view.e3.set_tool(Tool::Create(create::Kind::Floor));
    r.settle();
    assert!(r.a.view.e3.plan_tool.is_some(), "the plan's floor tool runs on the level");
    let control = ddc_ui::theme::of(&r.ctx).d().control;
    let cube = crate::view3d::cube::taken(r.a.view.e3.rect.unwrap(), control);
    let bars: Vec<_> = r.drawn().1.into_iter().filter(|p| p.width() > 600.0 && p.height() < 300.0).collect();
    assert!(!bars.is_empty(), "the bar is drawn");
    // touching the zone is no overlap
    assert!(bars.iter().all(|b| !b.shrink(1.0).intersects(cube)), "{bars:?} over {cube:?}");
}

#[test]
fn the_option_bar_of_every_kind_of_tool_leaves_the_view_cube_free() {
    for tool in ["arch.roof", "arch.floor", "arch.column", "str.beam", "mep.duct"] {
        let mut r = Rig::new(&BOX);
        assert!(r.a.run(tool), "{tool}");
        r.settle();
        let control = ddc_ui::theme::of(&r.ctx).d().control;
        let cube = crate::view3d::cube::taken(r.a.view.e3.rect.unwrap(), control);
        let bars: Vec<_> = r.drawn().1.into_iter().filter(|p| p.width() > 600.0 && p.height() < 300.0).collect();
        assert!(!bars.is_empty(), "{tool}: the bar is drawn");
        assert!(bars.iter().all(|b| !b.shrink(1.0).intersects(cube)), "{tool}: {bars:?} over {cube:?}");
    }
}

/// The view beside the plan may be narrow: the bar is then under the cube, not over it.
#[test]
fn the_option_bar_leaves_the_view_cube_free_in_a_narrow_view() {
    let r = Rig::new(&[]);
    let control = ddc_ui::theme::of(&r.ctx).d().control;
    for w in (260..=1000).step_by(20) {
        let view = egui::Rect::from_min_size(egui::pos2(30.0, 190.0), egui::vec2(w as f32, 700.0));
        let cube = crate::view3d::cube::taken(view, control);
        let room = super::bar_room(&r.ctx, view);
        assert!(!room.shrink(1.0).intersects(cube), "{w}: {room:?} over {cube:?}");
        assert!(room.width() >= view.width().min(300.0) && room.height() > 300.0, "{w}: {room:?}");
    }
}

#[test]
fn the_name_under_the_pointer_has_a_plate() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let at = r.screen([2.0, 0.0, 3.0]);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let (texts, plates) = r.drawn();
    let near = egui::Rect::from_min_size(at, egui::vec2(40.0, 40.0));
    let name = texts.iter().find(|t| near.contains(t.1.min)).unwrap_or_else(|| panic!("no name at {at:?}: {texts:?}"));
    assert!(plates.iter().any(|p| p.width() < 500.0 && p.contains_rect(name.1)), "{name:?} on the bare model");
}

/// A long type name in the first row widened the panel, and the rows below were laid out past
/// its edge.
#[test]
fn a_long_column_name_keeps_the_rows_inside_the_panel() {
    let right = |name: &str| {
        let mut r = Rig::new(&[]);
        let c = r.column((2.0, 2.0));
        r.a.ed.model.sql().execute("UPDATE member_type SET name=?1", [name]).unwrap();
        r.a.ed.reload().unwrap();
        r.a.ed.selection = vec![column_sel(c)];
        (r.a.prefs.onboarded, r.a.prefs.start_screen) = (true, false);
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1366.0, 768.0))),
                ..Default::default()
            };
            let a = &mut r.a;
            let _ = r.ctx.run(input, |c| a.ui(c, None));
        }
        let row = crate::ui_kit::probed(&r.ctx, &crate::tr("geom.type", &[])).expect("the type row is drawn");
        row.right()
    };
    let (short, long) = (right("R1"), right("Cast in place reinforced concrete column 400 x 400 C30/37"));
    assert!((short - long).abs() < 1.0, "the row ends at {long}, with a short name at {short}");
}

#[test]
fn a_saved_view_is_renamed_in_place_and_undo_brings_the_name_back() {
    use crate::view3d::{saved::apply, Action};
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    apply(&mut r.a, Action::Save("First".into()));
    apply(&mut r.a, Action::Save("Second".into()));
    let first = r.a.ed.model.view3ds().unwrap()[0].0;
    let was = r.a.ed.model.view3d(first).unwrap();
    r.a.view.camera.orbit(80.0, 10.0);
    apply(&mut r.a, Action::Rename(first, "Entrance".into()));
    r.settle();
    let mut now = r.a.ed.model.view3d(first).unwrap();
    assert_eq!(now.name, "Entrance");
    now.name = was.name.clone();
    assert_eq!(now, was, "only the name changes, not what the view shows");
    let names: Vec<String> = r.a.view.nav.saved.iter().map(|v| v.1.clone()).collect();
    assert!(names.contains(&"Entrance".to_string()) && names.contains(&"Second".to_string()), "{names:?}");
    assert!(r.a.run("edit.undo"));
    assert_eq!(r.a.ed.model.view3d(first).unwrap().name, "First");
}

#[test]
fn an_element_of_a_linked_model_is_picked_hidden_and_isolated() {
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0))]);
    let own = r.walls()[0];
    let (level, top) = (r.a.ed.level, 6.0);
    // two walls of different length: both lie in one batch of the link
    crate::links_ui::link_walls(&mut r.a, &r.ctx, &[((0.0, 2.0), (4.0, 2.0)), ((0.0, 5.0), (3.0, 5.0))], top - 3.0);
    r.settle();
    let tris = |r: &Rig| -> usize {
        let of = |g: &&ddc_render::Instanced| g.proto.element == crate::scene_ids::LINK;
        r.a.scene.instanced.iter().filter(of).map(|g| g.inst.len() * g.proto.triangles.len()).sum()
    };
    let host = |r: &Rig| r.a.scene.meshes.iter().any(|m| r.a.ed.sel_of_element(m.element) == Some(Sel::Wall(own)));
    let all = tris(&r);
    assert!(all > 0 && host(&r), "both models are drawn");
    let click = |r: &mut Rig| {
        r.click([2.0, 2.0, top]);
        crate::links_ui::frame(&mut r.a, &r.ctx);
        r.settle();
    };
    click(&mut r);
    assert!(r.a.ed.link_pick.is_some(), "the linked wall is picked");
    assert!(r.status().contains("site"), "it says whose it is: {}", r.status());
    assert_eq!(r.a.ed.level, level, "a click on a linked model is no level switch");
    assert!(r.a.ed.selection.is_empty(), "no edit command gets it");
    assert_eq!(tris(&r), all, "a picked element is drawn once");

    assert!(r.a.run("mod.hide"));
    r.settle();
    let left = tris(&r);
    assert!(left > 0 && left < all, "one linked wall of two is hidden: {left} of {all}");
    assert!(host(&r));
    r.a.plan.b.vis.reset();
    r.settle();
    assert_eq!(tris(&r), all);

    click(&mut r);
    assert!(r.a.run("mod.isolate"));
    r.settle();
    assert_eq!(tris(&r), all - left, "only the picked linked wall stays");
    assert!(!host(&r));
    r.a.plan.b.vis.reset();

    // isolating an element of this model leaves no linked model around it
    r.a.ed.selection = vec![Sel::Wall(own)];
    crate::links_ui::frame(&mut r.a, &r.ctx);
    assert!(r.a.ed.link_pick.is_none(), "a selection ends the pick");
    assert!(r.a.run("mod.isolate"));
    r.settle();
    assert_eq!(tris(&r), 0);
    assert!(host(&r));
}

/// No panel draws Properties here: the sentence about a broken rule does not wait for one.
#[test]
fn a_broken_gap_rule_is_named_without_properties() {
    use crate::gap_ui::{report, tests as gap};
    let mut r = Rig::new(&[((0.0, 0.0), (4.0, 0.0)), ((0.0, 9.0), (4.0, 9.0))]);
    let keys: Vec<ddc_model::ElKey> = r.a.ed.walls.iter().map(|w| ("wall".to_string(), w.id)).collect();
    r.a.ed.model.set_gap_rule(&keys[0], &keys[1], ddc_model::GapKind::Max, 1.0).unwrap();
    r.settle();
    gap::put(&r.a.ed, &keys[0], gap::fine([0.0; 3], 1.0, 12));
    gap::put(&r.a.ed, &keys[1], gap::fine([4.0, 0.0, 0.0], 1.0, 12));
    r.a.ed.status = None;
    report(&mut r.a.ed, &keys[..1]);
    assert!(r.a.ed.status.is_none(), "too much work for the window");
    let named = |r: &Rig| r.a.ed.status.as_ref().is_some_and(|t| t.contains(&crate::gap_ui::name(&keys[0])));
    let t0 = std::time::Instant::now();
    while !named(&r) {
        assert!(t0.elapsed().as_secs() < 60, "never named: {:?}", r.a.ed.status);
        std::thread::sleep(std::time::Duration::from_millis(5));
        r.frame(vec![]);
        // the window ticks this each frame with its tasks
        crate::gap_ui::tick(&mut r.a.ed);
    }
}

impl Rig {
    /// Bodies of the storeys that are not active: whether wall y=0 and the column at (2, 2) are
    /// drawn, and how many bodies there are.
    fn away(&mut self) -> (bool, bool, usize) {
        self.settle();
        let other = self.a.scene.meshes.iter().filter(|m| crate::scene_ids::is_away(m.element));
        let boxes: Vec<Aabb> = other.map(|m| ddc_render::scene::mesh_box(m)).collect();
        let wall = |b: &Aabb| b.max.y < 0.5 && b.max.x - b.min.x > 3.0;
        let column = |b: &Aabb| b.min.x > 1.5 && b.max.x < 2.5 && b.min.y > 1.5 && b.max.y < 2.5;
        (boxes.iter().any(wall), boxes.iter().any(column), boxes.len())
    }
}

/// What was hidden or isolated on one level is so after another level becomes active.
#[test]
fn hidden_and_isolated_things_stay_so_on_another_level() {
    let mut r = Rig::new(&BOX);
    let (low, w) = (r.a.ed.level, r.walls()[0]);
    let c = r.column((2.0, 2.0));
    let up = r.a.ed.model.add_level("Up", 3.0).unwrap();
    r.a.ed.reload().unwrap();
    r.a.ed.set_level(up);
    let (wall, column, all) = r.away();
    assert!(wall && column && all >= 5, "{all} bodies");
    let on_low = |r: &mut Rig, cmd: &str| {
        r.a.ed.set_level(low);
        r.settle();
        r.a.ed.selection = vec![Sel::Wall(w), column_sel(c)];
        assert!(r.a.run(cmd));
        r.a.ed.set_level(up);
    };
    on_low(&mut r, "mod.hide");
    let (wall, column, left) = r.away();
    assert!(!wall && !column && left >= 3 && left < all, "{left} of {all}");
    // every storey is built anew, the scene keeps its equal bodies of before
    r.a.ed.model.add_level("Roof", 6.0).unwrap();
    r.a.ed.reload().unwrap();
    assert_eq!(r.away(), (false, false, left), "after a rebuild of all storeys");
    assert!(r.a.run("mod.reveal"));
    assert_eq!(r.away(), (true, true, all));
    on_low(&mut r, "mod.isolate");
    let (wall, column, left) = r.away();
    assert!(wall && column && left < all - 2, "{left} of {all}");
    r.a.ed.model.add_level("Attic", 9.0).unwrap();
    r.a.ed.reload().unwrap();
    assert_eq!(r.away(), (true, true, left), "after a rebuild of all storeys");
    assert!(r.a.run("mod.reveal"));
    // the set of a saved view
    r.a.view.nav.set_view_hidden([Sel::Wall(w)].into());
    let (wall, column, _) = r.away();
    assert!(!wall && column);
}

#[test]
fn hiding_the_category_of_a_column_takes_the_columns_of_every_level() {
    let mut r = Rig::new(&BOX);
    r.column((2.0, 2.0));
    let up = r.a.ed.model.add_level("Up", 3.0).unwrap();
    r.a.ed.reload().unwrap();
    r.a.ed.set_level(up);
    let c = r.column((3.0, 2.0));
    assert!(r.away().1, "the column below shows");
    r.a.ed.selection = vec![column_sel(c)];
    assert!(r.a.run("view.hide_cat_3d"));
    let (wall, column, _) = r.away();
    assert!(wall && !column);
}

/// The analytical lines and nodes lie over the bodies, in the light and the dark theme, follow
/// hiding, and go with the same button.
#[test]
fn the_analytical_model_is_seen_over_the_bodies() {
    fn lines(r: &Rig, c: egui::Color32, px: f32) -> Vec<[Pos2; 2]> {
        fn walk(s: &egui::Shape, c: (egui::Color32, f32), out: &mut Vec<[Pos2; 2]>) {
            match s {
                egui::Shape::LineSegment { points, stroke } if (stroke.color, stroke.width) == c => out.push(*points),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, c, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        r.shapes.iter().for_each(|s| walk(&s.shape, (c, px), &mut out));
        out
    }
    fn dots(r: &Rig, c: egui::Color32) -> Vec<Pos2> {
        let of = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Circle(k) if k.fill == c => Some(k.center),
            _ => None,
        };
        r.shapes.iter().filter_map(of).collect()
    }
    let [x, y, z] = crate::rebar_scene::AXIS_RGB;
    let c = egui::Color32::from_rgb(x, y, z);
    let mut r = Rig::new(&BOX);
    assert!(lines(&r, c, 2.0).is_empty() && dots(&r, c).is_empty(), "off at first");
    for dark in [false, true] {
        r.a.sh.theme.mode = if dark { ddc_ui::Mode::Dark } else { ddc_ui::Mode::Light };
        assert!(r.a.run("str.analytical"));
        r.settle();
        let a = r.a.ed.model.analytical().unwrap();
        assert_eq!(a.panels.len(), 4);
        let (n, l) = (dots(&r, c), lines(&r, c, 2.0));
        let on: std::collections::BTreeSet<usize> = a.panels.iter().flat_map(|p| p.nodes.iter().copied()).collect();
        assert_eq!(n.len(), on.len(), "dark {dark}: every node is in the picture");
        assert_eq!(l.len(), a.panels.iter().map(|p| p.nodes.len()).sum::<usize>(), "dark {dark}: every edge");
        let paper = crate::overlay::pal(dark).paper;
        assert_eq!(lines(&r, paper, 4.5).len(), l.len(), "dark {dark}: a rim in the colour of the theme");
        let luma = |c: egui::Color32| 0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b());
        assert!((luma(paper) - luma(c)).abs() > 60.0, "dark {dark}: the line stands out from its rim");
        for q in on.into_iter().map(|i| a.nodes[i]) {
            let at = r.screen([q.x, q.y, q.z]);
            assert!(n.iter().any(|p| (*p - at).length() < 1.0), "dark {dark}: node at {at:?}");
        }
        assert!(r.a.run("str.analytical"));
        r.settle();
        assert!(lines(&r, c, 2.0).is_empty() && dots(&r, c).is_empty(), "dark {dark}: off again");
    }
    assert!(r.a.run("str.analytical"));
    r.settle();
    let all = lines(&r, c, 2.0).len();
    let wall = crate::editor::Sel::Ext(crate::scene_ids::EXT_ANALYTICAL, crate::rebar_scene::an_id("wall", r.walls()[0]));
    r.a.plan.b.vis.hide(&[wall]);
    r.settle();
    assert!(lines(&r, c, 2.0).len() < all, "a hidden element takes its lines along");
}

/// The line of a wall hides with the wall alone and shows alone with it when it is isolated; the
/// line of a column follows the column.
#[test]
fn an_analytical_line_hides_with_its_element() {
    use crate::rebar_scene::an_id;
    let mut r = Rig::new(&BOX);
    let col = r.column((2.0, 2.0));
    assert!(r.a.run("str.analytical"));
    r.settle();
    let w = r.walls()[0];
    let line = |id: i64| Sel::Ext(crate::scene_ids::EXT_ANALYTICAL, id);
    let (wall, other, column) = (line(an_id("wall", w)), line(an_id("wall", r.walls()[1])), line(an_id("column", col)));
    let shown = |r: &Rig| [wall, other, column].map(|s| r.a.plan.b.vis.visible(&r.a.ed, s));
    assert_eq!(shown(&r), [true; 3]);
    r.a.plan.b.vis.hide(&[Sel::Wall(w)]);
    assert_eq!(shown(&r), [false, true, true], "the wall is hidden");
    r.a.plan.b.vis.reset();
    r.a.plan.b.vis.hide(&[column_sel(col)]);
    assert_eq!(shown(&r), [true, true, false], "the column is hidden");
    r.a.plan.b.vis.reset();
    let ed = &r.a.ed;
    r.a.plan.b.vis.isolate(ed, &[Sel::Wall(w)]);
    assert_eq!(shown(&r), [true, false, false], "the wall is isolated");
}

/// Phase filters, view filters and the view range take the line of every kind of element along,
/// as hide and isolate do, and leave the lines of the others.
#[test]
fn an_analytical_line_follows_every_filter_of_its_element() {
    use crate::isolate::Vis;
    use crate::rebar_scene::{an_host, an_id};
    use std::sync::Arc;
    let mut r = Rig::new(&BOX);
    let column = r.column((2.0, 2.0));
    let level = r.a.ed.level;
    let m = &mut r.a.ed.model;
    let member_type = m.member_types().unwrap()[0].0;
    let beam = ddc_model::BeamSpec { level, member_type, a: (0.0, 2.0, 3.0), b: (4.0, 2.0, 3.0), ..Default::default() };
    let beam = m.add_beam(&beam).unwrap();
    let (a, b) = ((1.0, 0.5, 0.0), (3.0, 0.5, 3.0));
    let brace = m.add_brace(&ddc_model::BraceSpec { level, member_type, a, b, start: None, end: None, rotation: 0.0 }).unwrap();
    let slab_type = m.add_slab_type("S an", &[ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
    let slab = m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    r.a.ed.reload().unwrap();
    let ed = &r.a.ed;
    let kinds = [("column", column), ("beam", beam), ("brace", brace), ("wall", ed.walls[0].id), ("slab", slab)];
    let line = |(kind, id): (&str, i64)| Sel::Ext(crate::scene_ids::EXT_ANALYTICAL, an_id(kind, id));
    let shown = |v: &Vis| kinds.map(|k| v.visible(ed, line(k)));
    assert_eq!(shown(&Vis::default()), [true; 5]);
    for (i, (kind, id)) in kinds.into_iter().enumerate() {
        let host = an_host(an_id(kind, id)).expect("the element");
        let alone: [bool; 5] = std::array::from_fn(|j| j == i);
        let gone = alone.map(|x| !x);
        let with = |f: &dyn Fn(&mut Vis)| {
            let mut v = Vis::default();
            f(&mut v);
            shown(&v)
        };
        assert_eq!(with(&|v| v.hide(&[host])), gone, "{kind} hidden");
        assert_eq!(with(&|v| v.isolate(ed, &[host])), alone, "{kind} isolated");
        assert_eq!(with(&|v| v.phase.hide.extend([host])), gone, "{kind} out of the phase");
        assert_eq!(with(&|v| Arc::make_mut(&mut v.gfx).hide.extend([host])), gone, "{kind} out by a view filter");
        let range = |v: &mut Vis| {
            let mut out = crate::range_layer::RangeLayer::default();
            out.hide.insert(host);
            v.range = Some(Arc::new(out));
        };
        assert_eq!(with(&range), gone, "{kind} out of the view range");
    }
}
