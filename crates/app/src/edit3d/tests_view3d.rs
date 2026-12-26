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
