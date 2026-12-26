// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mouse schemes in the 3D view with real pointer events: the left button selects and frames,
//! the middle button pans, Shift + middle orbits; the classic scheme keeps the old mapping.
use super::{show, Drag3, Tool};
use crate::editor::Editor;
use crate::nav_scheme::{self, Hand, Scheme};
use crate::viewport::Viewport;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, Scene};

#[path = "mouse_tests.rs"]
mod mouse;

struct Rig {
    ctx: egui::Context,
    view: Viewport,
    scene: Scene,
    ed: Editor,
    /// Held modifier keys, as the window reports them every frame.
    mods: Modifiers,
    /// Secondary clicks the pointer reported (what the quick menu opens on).
    right_clicks: u32,
    focused: bool,
}

const A: Pos2 = Pos2::new(600.0, 400.0);
const B: Pos2 = Pos2::new(760.0, 520.0);

impl Rig {
    fn new(s: Scheme) -> Rig {
        nav_scheme::set(s);
        let mut view = Viewport::new();
        view.camera.target = Vec3::new(3.0, 2.0, 1.0);
        view.camera.distance = 25.0;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { ctx, view, scene: Scene::default(), ed: Editor::new_in_memory().unwrap(), mods: Modifiers::NONE, right_clicks: 0, focused: true };
        r.frame(vec![]);
        r.frame(vec![]);
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            modifiers: self.mods,
            focused: self.focused,
            ..Default::default()
        };
        let (view, scene, ed) = (&mut self.view, &self.scene, &mut self.ed);
        let mut clicks = 0;
        let _ = self.ctx.run(input, |c| {
            egui::CentralPanel::default().show(c, |ui| show(ui, view, scene, ed));
            clicks += u32::from(c.input(|i| i.pointer.button_clicked(PointerButton::Secondary)));
        });
        self.right_clicks += clicks;
    }

    /// A frame of the window in which the 3D view is not drawn.
    fn away(&mut self, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            ..Default::default()
        };
        let _ = self.ctx.run(input, |c| {
            egui::CentralPanel::default().show(c, |_| {});
        });
    }

    fn cam(&self) -> (f32, f32, Vec3) {
        (self.view.camera.yaw, self.view.camera.pitch, self.view.camera.target)
    }

    fn btn(at: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) -> Event {
        Event::PointerButton { pos: at, button, pressed, modifiers }
    }

    fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers }
    }

    /// Press at A, four moves to B, release; `mid` runs after the second move.
    fn drag(&mut self, button: PointerButton, mods: Modifiers, mut mid: impl FnMut(&mut Rig)) {
        self.frame(vec![Event::PointerMoved(A)]);
        self.frame(vec![Self::btn(A, button, true, mods)]);
        for k in 1..=4 {
            let p = A + (B - A) * (k as f32 / 4.0);
            self.frame(vec![Event::PointerMoved(p)]);
            if k == 2 {
                mid(self);
            }
        }
        self.frame(vec![Self::btn(B, button, false, mods)]);
        self.frame(vec![]);
    }
}

fn changed(a: f32, b: f32) -> bool {
    (a - b).abs() > 1e-4
}

/// The left drag on empty space draws a selection frame and leaves the camera alone: this was
/// the collision (it orbited).
#[test]
fn left_drag_on_empty_space_frames_and_does_not_orbit() {
    let mut r = Rig::new(Scheme::Pro);
    // as the app starts: the bare editor keeps the wall tool armed, which takes the pointer
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    let before = r.cam();
    let mut framing = false;
    r.drag(PointerButton::Primary, Modifiers::NONE, |r| {
        framing = matches!(r.view.e3.drag, Some(Drag3::Box { .. }));
    });
    assert!(framing, "a selection frame follows the pointer");
    assert_eq!(r.cam(), before, "the left drag moved the camera");
    assert!(r.view.e3.drag.is_none(), "the frame ends on release");
    assert_eq!(r.view.e3.tool, Tool::Select);
}

/// The classic scheme still orbits on the left drag.
#[test]
fn the_classic_scheme_keeps_the_left_drag_orbit() {
    let mut r = Rig::new(Scheme::Classic);
    let before = r.cam();
    r.drag(PointerButton::Primary, Modifiers::NONE, |_| {});
    let after = r.cam();
    assert!(changed(after.0, before.0) || changed(after.1, before.1), "{before:?} {after:?}");
    assert!(r.view.e3.drag.is_none());
}

#[test]
fn the_middle_button_pans_and_shift_middle_orbits() {
    let mut r = Rig::new(Scheme::Pro);
    let before = r.cam();
    r.drag(PointerButton::Middle, Modifiers::NONE, |_| {});
    let after = r.cam();
    assert!(after.2.distance(before.2) > 0.05, "no pan: {before:?} {after:?}");
    assert!(!changed(after.0, before.0) && !changed(after.1, before.1), "the pan turned the view");
    assert!(r.view.e3.drag.is_none(), "the middle button framed");

    let mut r = Rig::new(Scheme::Pro);
    r.mods = Modifiers::SHIFT;
    let before = r.cam();
    r.drag(PointerButton::Middle, Modifiers::SHIFT, |_| {});
    let after = r.cam();
    assert!(changed(after.0, before.0) || changed(after.1, before.1), "no orbit: {before:?} {after:?}");
    assert!(after.2.distance(before.2) < 1e-3, "orbit moved the target of an empty scene");
}

/// A mouse without a middle button: Space + left drag pans, Space + Shift + left orbits, and
/// neither starts a frame.
#[test]
fn space_and_left_drag_navigates_without_a_frame() {
    let mut r = Rig::new(Scheme::Pro);
    let before = r.cam();
    r.frame(vec![Event::PointerMoved(A), Rig::key(Key::Space, true, Modifiers::NONE)]);
    let mut framing = false;
    r.drag(PointerButton::Primary, Modifiers::NONE, |r| {
        framing = r.view.e3.drag.is_some();
    });
    r.frame(vec![Rig::key(Key::Space, false, Modifiers::NONE)]);
    let after = r.cam();
    assert!(!framing, "Space + left started a frame");
    assert!(after.2.distance(before.2) > 0.05, "no pan: {before:?} {after:?}");
    assert!(!changed(after.0, before.0), "the pan turned the view");

    let mut r = Rig::new(Scheme::Pro);
    r.mods = Modifiers::SHIFT;
    let before = r.cam();
    r.frame(vec![Event::PointerMoved(A), Rig::key(Key::Space, true, Modifiers::SHIFT)]);
    r.drag(PointerButton::Primary, Modifiers::SHIFT, |_| {});
    let after = r.cam();
    assert!(changed(after.0, before.0) || changed(after.1, before.1), "no orbit: {before:?} {after:?}");
}

/// The on-screen buttons (touchpads): a sticky orbit or pan hand takes the left drag.
#[test]
fn a_hand_button_gives_the_left_drag_to_the_camera() {
    let mut r = Rig::new(Scheme::Pro);
    r.view.nav.hand = Some(Hand::Orbit);
    let before = r.cam();
    r.drag(PointerButton::Primary, Modifiers::NONE, |r| {
        assert!(r.view.e3.drag.is_none(), "a frame started under the orbit hand");
    });
    let after = r.cam();
    assert!(changed(after.0, before.0) || changed(after.1, before.1), "no orbit");

    let mut r = Rig::new(Scheme::Pro);
    r.view.nav.hand = Some(Hand::Pan);
    let before = r.cam();
    r.drag(PointerButton::Primary, Modifiers::NONE, |_| {});
    let after = r.cam();
    assert!(after.2.distance(before.2) > 0.05 && !changed(after.0, before.0), "no pan");
}

/// A double middle click fits the model; the pan before it had moved the view away.
#[test]
fn a_double_middle_click_fits() {
    let mut r = Rig::new(Scheme::Pro);
    r.scene.bounds = Some(Aabb { min: Vec3::ZERO, max: Vec3::new(10.0, 8.0, 3.0) });
    for _ in 0..8 {
        r.frame(vec![]);
    }
    r.drag(PointerButton::Middle, Modifiers::NONE, |_| {});
    for _ in 0..40 {
        r.frame(vec![]);
    }
    let away = r.view.camera.target;
    r.frame(vec![Event::PointerMoved(A)]);
    for _ in 0..2 {
        r.frame(vec![Rig::btn(A, PointerButton::Middle, true, Modifiers::NONE)]);
        r.frame(vec![Rig::btn(A, PointerButton::Middle, false, Modifiers::NONE)]);
    }
    assert!(r.view.nav.anim.is_some(), "no fit started");
    for _ in 0..80 {
        r.frame(vec![]);
    }
    let c = r.view.camera.target;
    assert!(c.distance(Vec3::new(5.0, 4.0, 1.5)) < away.distance(Vec3::new(5.0, 4.0, 1.5)), "{c:?} is not nearer the model than {away:?}");
}

/// Game scheme: the right button orbits, and with it held W moves the view point on the ground.
#[test]
fn the_game_scheme_orbits_on_the_right_button_and_moves_with_wasd() {
    let mut r = Rig::new(Scheme::Game);
    let before = r.cam();
    r.drag(PointerButton::Secondary, Modifiers::NONE, |_| {});
    let after = r.cam();
    assert!(changed(after.0, before.0) || changed(after.1, before.1), "the right drag did not orbit");
    assert!(r.view.e3.drag.is_none());

    let mut r = Rig::new(Scheme::Game);
    r.frame(vec![Event::PointerMoved(A)]);
    let z0 = r.view.camera.target.z;
    let t0 = r.view.camera.target;
    // W without the right button does nothing (command keys keep their meaning)
    r.frame(vec![Rig::key(Key::W, true, Modifiers::NONE)]);
    for _ in 0..6 {
        r.frame(vec![]);
    }
    assert!(r.view.camera.target.distance(t0) < 1e-4, "W moved the view without the right button");
    r.frame(vec![Rig::key(Key::W, false, Modifiers::NONE)]);
    r.frame(vec![Rig::btn(A, PointerButton::Secondary, true, Modifiers::NONE), Rig::key(Key::W, true, Modifiers::NONE)]);
    for _ in 0..8 {
        r.frame(vec![]);
    }
    let t1 = r.view.camera.target;
    assert!(t1.distance(t0) > 0.5, "W did not move the view: {t0:?} {t1:?}");
    assert!((t1.z - z0).abs() < 1e-4, "W left the ground");
}

/// Game scheme: a weak perspective with the same framing of the target, and the person's lens
/// comes back with the old scheme.
#[test]
fn the_game_scheme_has_a_weak_perspective_and_gives_the_lens_back() {
    let mut r = Rig::new(Scheme::Pro);
    let (fov0, dist0) = (r.view.camera.fov_y, r.view.camera.distance);
    nav_scheme::set(Scheme::Game);
    r.frame(vec![]);
    let cam = &r.view.camera;
    assert!(cam.fov_y < fov0 * 0.6 && (cam.fov_y - nav_scheme::GAME_FOV).abs() < 1e-3, "{}", cam.fov_y);
    // the target keeps its size: distance · tan(fov / 2) is unchanged
    let k = |c: &ddc_render::OrbitCamera| c.distance * (c.fov_y * 0.5).tan();
    assert!((k(cam) - dist0 * (fov0 * 0.5).tan()).abs() < 0.05);
    nav_scheme::set(Scheme::Pro);
    r.frame(vec![]);
    assert!((r.view.camera.fov_y - fov0).abs() < 1e-3 && (r.view.camera.distance - dist0).abs() < 0.05);
}

impl Rig {
    /// The scene of the model, as the app composes it, then a few frames.
    fn with_scene(&mut self) {
        let (scene, t) = super::scene3d::compose(&mut self.ed);
        self.scene = scene;
        self.view.e3.set_ext(t);
        for _ in 0..4 {
            self.frame(vec![]);
        }
    }

    fn screen(&self, x: f64, y: f64, z: f64) -> Pos2 {
        use crate::interact::adapter::ViewAdapter;
        let rect = self.view.e3.rect.expect("a frame was drawn");
        let wp = super::plane::WorkPlane::level(self.ed.level, 0.0);
        let ad = super::adapter(&self.view.camera, rect, self.ed.elevation, &wp);
        let s = ad.project_at(ddc_geom::v3(x, y, z + self.ed.elevation)).expect("in front of the camera");
        egui::pos2(s[0] as f32, s[1] as f32)
    }

    fn click_at(&mut self, at: Pos2) {
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
        self.frame(vec![Rig::btn(at, PointerButton::Primary, false, Modifiers::NONE)]);
        self.frame(vec![]);
    }

    fn drag_between(&mut self, a: Pos2, b: Pos2) {
        self.frame(vec![Event::PointerMoved(a)]);
        self.frame(vec![Rig::btn(a, PointerButton::Primary, true, Modifiers::NONE)]);
        for k in 1..=6 {
            self.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]);
        }
        self.frame(vec![Rig::btn(b, PointerButton::Primary, false, Modifiers::NONE)]);
        self.frame(vec![]);
    }
}

fn wall_a(r: &Rig, id: i64) -> (f64, f64) {
    crate::edit3d::grips::wall_spec(&r.ed.model, id).unwrap().a
}

/// A left drag that starts on the selected wall moves it, in one undo step; the same drag on an
/// unselected wall or on empty space draws a frame and moves nothing.
#[test]
fn the_left_drag_on_a_selected_element_moves_it_and_elsewhere_frames() {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    r.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
    r.with_scene();
    let id = r.ed.walls[0].id;
    let before = wall_a(&r, id);
    let (on_wall, off) = (r.screen(3.0, 0.0, 1.0), r.screen(3.0, 0.0, 1.0) + egui::vec2(90.0, 40.0));
    // not selected yet: the drag frames
    let pushes = r.ed.pushes;
    r.drag_between(on_wall, off);
    assert_eq!(wall_a(&r, id), before, "an unselected element was dragged");
    assert_eq!(r.ed.pushes, pushes);
    r.click_at(on_wall);
    assert!(!r.ed.selection.is_empty(), "the click did not select the wall");
    r.drag_between(on_wall, off);
    let after = wall_a(&r, id);
    assert!((after.0 - before.0).abs() + (after.1 - before.1).abs() > 0.05, "the selected wall did not move: {after:?}");
    assert_eq!(r.ed.pushes - pushes, 1, "one drag, one undo step");
    r.ed.undo();
    assert_eq!(wall_a(&r, id), before);
}

/// One wall along x in the scene, selected by a click; its id and the screen point it is held at.
fn selected_wall() -> (Rig, i64, Pos2) {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    r.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
    r.with_scene();
    let (id, at) = (r.ed.walls[0].id, r.screen(3.0, 0.0, 1.0));
    r.click_at(at);
    assert_eq!(r.ed.selection, vec![crate::editor::Sel::Wall(id)]);
    // the next press is not the second one of a double click
    for _ in 0..30 {
        r.frame(vec![]);
    }
    (r, id, at)
}

fn idle(r: &mut Rig) {
    for _ in 0..30 {
        r.frame(vec![]);
    }
}

/// Press and release come in separate frames, so the press has begun a drag: the click must
/// still reach the Select tool.
#[test]
fn a_click_passes_the_drag_its_press_began() {
    let (mut r, id, at) = selected_wall();
    let pushes = r.ed.pushes;
    r.click_at(at);
    assert_eq!(r.ed.selection, vec![crate::editor::Sel::Wall(id)], "a second click lost the wall");
    idle(&mut r);
    r.mods = Modifiers::SHIFT;
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::SHIFT)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, false, Modifiers::SHIFT)]);
    r.frame(vec![]);
    assert!(r.ed.selection.is_empty(), "Shift+click did not deselect");
    r.mods = Modifiers::NONE;
    idle(&mut r);
    // a hand that slips past the frame threshold but not past a click
    let slip = at + egui::vec2(5.0, 0.0);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
    r.frame(vec![Event::PointerMoved(slip)]);
    r.frame(vec![Rig::btn(slip, PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert_eq!(r.ed.selection, vec![crate::editor::Sel::Wall(id)], "a trembling click did not select");
    idle(&mut r);
    // the ground in front of the wall: in the view, under nothing
    let empty = r.screen(3.0, -2.0, 0.0);
    r.frame(vec![Event::PointerMoved(empty)]);
    assert!(r.view.e3.rect.is_some_and(|v| v.contains(empty)) && !r.view.overlay_hover, "{empty:?}");
    assert!(r.view.e3.hover.is_none(), "not empty space");
    r.click_at(empty);
    assert!(r.ed.selection.is_empty(), "a click on empty space did not clear");
    assert_eq!((r.ed.pushes, r.ed.walls.len()), (pushes, 1));
}

/// Two walls selected: Shift+click takes out only the clicked one, a plain click picks one, and
/// a slip on a selected element is a click that moves nothing.
#[test]
fn a_click_on_a_selected_element_keeps_or_toggles_only_it() {
    use crate::editor::Sel;
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    r.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(3.0, 0.0)), (ddc_geom::v2(4.0, 0.0), ddc_geom::v2(7.0, 0.0))]);
    let (a, b) = (r.ed.walls[0].id, r.ed.walls[1].id);
    r.with_scene();
    r.ed.selection = vec![Sel::Wall(a), Sel::Wall(b)];
    r.frame(vec![]);
    let (at, other) = (r.screen(1.5, 0.0, 1.0), r.screen(5.5, 0.0, 1.0));
    let (pushes, before) = (r.ed.pushes, wall_a(&r, a));
    r.mods = Modifiers::CTRL;
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::CTRL)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, false, Modifiers::CTRL)]);
    r.frame(vec![]);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a), Sel::Wall(b)], "Ctrl+click on a selected wall lost it");
    idle(&mut r);
    r.mods = Modifiers::SHIFT;
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::SHIFT)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, false, Modifiers::SHIFT)]);
    r.frame(vec![]);
    assert_eq!(r.ed.selection, vec![Sel::Wall(b)]);
    r.mods = Modifiers::NONE;
    idle(&mut r);
    r.click_at(other);
    assert_eq!(r.ed.selection, vec![Sel::Wall(b)], "a click on the selected wall lost it");
    idle(&mut r);
    r.click_at(at);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)], "a click on another wall selects it");
    idle(&mut r);
    let slip = at + egui::vec2(5.0, 0.0);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
    r.frame(vec![Event::PointerMoved(slip)]);
    r.frame(vec![Rig::btn(slip, PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)]);
    assert_eq!((r.ed.pushes, wall_a(&r, a)), (pushes, before), "a slip moved the wall");
}

/// A click whose button stays down for some frames, with a hand that trembles, moves nothing and
/// leaves no undo step; with Ctrl it makes no copy.
#[test]
fn a_click_held_for_some_frames_moves_and_copies_nothing() {
    for mods in [Modifiers::NONE, Modifiers::CTRL] {
        let (mut r, id, at) = selected_wall();
        let (before, pushes) = (wall_a(&r, id), r.ed.pushes);
        r.mods = mods;
        r.frame(vec![Rig::btn(at, PointerButton::Primary, true, mods)]);
        assert!(r.view.e3.body.is_some(), "the press holds the wall");
        for d in [egui::vec2(1.0, 0.0), egui::vec2(2.0, 1.0), egui::vec2(1.0, 1.0)] {
            r.frame(vec![Event::PointerMoved(at + d)]);
            assert!(matches!(r.view.e3.drag, Some(Drag3::Gizmo { x: None, .. })), "a shift without a drag");
        }
        r.frame(vec![Rig::btn(at, PointerButton::Primary, false, mods)]);
        r.frame(vec![]);
        assert_eq!(wall_a(&r, id), before, "{mods:?}");
        assert_eq!(r.ed.walls.len(), 1, "{mods:?}: a copy appeared");
        assert_eq!(r.ed.pushes, pushes, "{mods:?}: an undo step without a change");
        assert!(r.view.e3.drag.is_none());
    }
}

/// With the gizmo off the body drag still moves: only past the drag threshold, as one undo step.
#[test]
fn with_the_gizmo_off_a_body_drag_is_one_undo_step_past_the_threshold() {
    let (mut r, _, at) = selected_wall();
    r.view.e3.gizmo = false;
    let id = r.ed.walls[0].id;
    let (before, pushes) = (wall_a(&r, id), r.ed.pushes);
    r.drag_between(at, at + egui::vec2(3.0, 0.0));
    assert_eq!(wall_a(&r, id), before, "a shift under the threshold moved the wall");
    assert_eq!(r.ed.pushes, pushes);
    for _ in 0..30 {
        r.frame(vec![]);
    }
    r.drag_between(at, at + egui::vec2(90.0, 40.0));
    assert_ne!(wall_a(&r, id), before, "the selected wall did not move");
    assert_eq!(r.ed.pushes - pushes, 1, "one drag, one undo step");
    r.ed.undo();
    assert_eq!(wall_a(&r, id), before);
}

/// A pinned element in the selection stops the drag of all of it: one message, nothing moved.
#[test]
fn with_the_gizmo_off_a_pinned_element_in_the_selection_stops_the_whole_drag() {
    let (mut r, id, _) = selected_wall();
    r.ed.commit_walls(vec![(ddc_geom::v2(0.0, 3.0), ddc_geom::v2(6.0, 3.0))]);
    r.with_scene();
    let other = r.ed.walls.iter().map(|w| w.id).find(|i| *i != id).expect("a second wall");
    r.ed.model.pin(&[("wall", other)]).unwrap();
    r.ed.selection = vec![crate::editor::Sel::Wall(id), crate::editor::Sel::Wall(other)];
    r.view.e3.gizmo = false;
    for _ in 0..30 {
        r.frame(vec![]);
    }
    let at = r.screen(3.0, 0.0, 1.0);
    let (before, pushes, said) = ((wall_a(&r, id), wall_a(&r, other)), r.ed.pushes, r.ed.status_seq);
    r.drag_between(at, at + egui::vec2(90.0, 40.0));
    assert_eq!((wall_a(&r, id), wall_a(&r, other)), before, "something moved");
    assert_eq!(r.ed.pushes, pushes, "an undo step without a change");
    assert_eq!(r.ed.status_seq - said, 1, "one message");
    assert!(r.ed.status.clone().unwrap_or_default().contains("pinned"), "{:?}", r.ed.status);
}

/// The grabbed point goes where the cursor goes, at the height it was grabbed at.
#[test]
fn a_dragged_wall_moves_by_the_path_of_the_cursor() {
    let (mut r, id, at) = selected_wall();
    let before = wall_a(&r, id);
    let hit = r.view.e3.cursor_pt.expect("the cursor is on the wall");
    let (dx, dy) = (1.6, -1.2);
    let to = r.screen(f64::from(hit.x) + dx, f64::from(hit.y) + dy, f64::from(hit.z));
    r.drag_between(at, to);
    let after = wall_a(&r, id);
    // the free drag goes in steps of 8 pixels
    let (ex, ey) = (after.0 - before.0 - dx, after.1 - before.1 - dy);
    assert!(ex.abs() < 0.25 && ey.abs() < 0.25, "off the cursor by {ex:.3}, {ey:.3}");
}

/// A release this view never sees (another window took the focus, the view was not drawn) ends the
/// drag without a change, and the next click does not write the move either.
#[test]
fn a_drag_whose_release_is_lost_is_cancelled() {
    for unfocused in [true, false] {
        let (mut r, id, at) = selected_wall();
        let (before, pushes) = (wall_a(&r, id), r.ed.pushes);
        r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
        for k in 1..=4 {
            r.frame(vec![Event::PointerMoved(at + egui::vec2(20.0 * k as f32, 0.0))]);
        }
        assert!(matches!(r.view.e3.drag, Some(Drag3::Gizmo { x: Some(_), .. })), "the drag runs");
        let far = at + egui::vec2(80.0, 0.0);
        if unfocused {
            r.focused = false;
            r.frame(vec![]);
            r.focused = true;
        } else {
            r.away(vec![Rig::btn(far, PointerButton::Primary, false, Modifiers::NONE)]);
        }
        r.frame(vec![Event::PointerMoved(far + egui::vec2(30.0, 0.0))]);
        assert!(r.view.e3.drag.is_none(), "unfocused {unfocused}: the wall still follows the cursor");
        r.frame(vec![Rig::btn(far, PointerButton::Primary, false, Modifiers::NONE)]);
        r.click_at(Pos2::new(1500.0, 60.0));
        assert_eq!(wall_a(&r, id), before, "unfocused {unfocused}");
        assert_eq!(r.ed.pushes, pushes, "unfocused {unfocused}");
    }
}

/// Game scheme: a right click that does not move is still a click (the quick menu opens on it),
/// and a right drag that orbits is not one.
#[test]
fn in_the_game_scheme_a_still_right_click_stays_a_click() {
    let mut r = Rig::new(Scheme::Game);
    r.frame(vec![Event::PointerMoved(A)]);
    r.frame(vec![Rig::btn(A, PointerButton::Secondary, true, Modifiers::NONE)]);
    r.frame(vec![Rig::btn(A, PointerButton::Secondary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert_eq!(r.right_clicks, 1, "the right click was swallowed");
    let before = r.cam();
    r.drag(PointerButton::Secondary, Modifiers::NONE, |_| {});
    assert_eq!(r.right_clicks, 1, "an orbit counted as a click");
    assert!(changed(r.cam().0, before.0) || changed(r.cam().1, before.1));
}

/// The left drag never turns or moves the camera in the default and the game scheme.
#[test]
fn a_left_drag_never_moves_the_camera_in_pro_and_game() {
    for s in [Scheme::Pro, Scheme::Game] {
        let mut r = Rig::new(s);
        let before = r.cam();
        let dist = r.view.camera.distance;
        r.drag(PointerButton::Primary, Modifiers::NONE, |_| {});
        assert_eq!(r.cam(), before, "{s:?}");
        assert_eq!(r.view.camera.distance, dist, "{s:?}");
        let mut r = Rig::new(s);
        r.mods = Modifiers::SHIFT;
        let before = r.cam();
        r.drag(PointerButton::Primary, Modifiers::SHIFT, |_| {});
        assert_eq!(r.cam(), before, "{s:?} with Shift");
    }
}

fn slab_x(r: &Rig, id: i64) -> f64 {
    r.ed.model
        .sql()
        .query_row("SELECT MIN(x) FROM slab_vertex WHERE slab=?1", [id], |q| q.get(0))
        .unwrap()
}

fn comp_xy(r: &Rig, id: i64) -> (f64, f64) {
    r.ed.model.sql().query_row("SELECT x, y FROM comp WHERE id=?1", [id], |q| Ok((q.get(0)?, q.get(1)?))).unwrap()
}

/// Selects what is at `at` with a click, then drags from there; the drag is one undo step.
fn drag_selected(r: &mut Rig, at: Pos2, by: egui::Vec2) -> u64 {
    r.click_at(at);
    assert!(!r.ed.selection.is_empty(), "the click did not select anything");
    let pushes = r.ed.pushes;
    r.drag_between(at, at + by);
    (r.ed.pushes - pushes) as u64
}

/// A door dragged by its body slides along its own wall: it stays in that wall and inside its ends.
#[test]
fn a_selected_door_dragged_by_the_left_button_stays_in_its_wall() {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    r.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
    let wall = r.ed.walls[0].id;
    let spec = ddc_model::OpeningSpec { along: 2.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = r.ed.model.add_opening(wall, &spec).unwrap();
    r.ed.reload().unwrap();
    r.with_scene();
    let at = r.screen(2.5, 0.0, 1.0);
    let n = drag_selected(&mut r, at, egui::vec2(120.0, -20.0));
    assert_eq!(n, 1, "one drag, one undo step");
    let o = r.ed.openings.iter().find(|o| o.id == door).expect("the door is still there");
    assert_eq!(o.wall, wall, "the door left its wall");
    assert!(o.along >= -1e-6 && o.along + o.width <= 6.0 + 1e-6, "the door left the wall ends: {}", o.along);
    r.ed.undo();
    let o = r.ed.openings.iter().find(|o| o.id == door).unwrap();
    assert!((o.along - 2.0).abs() < 1e-6);
}

#[test]
fn a_selected_slab_dragged_by_the_left_button_moves_in_one_step() {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let st = r.ed.model.add_slab_type("S nav", &layer).unwrap();
    let spec = ddc_model::SlabSpec {
        level: r.ed.level,
        slab_type: st,
        offset: 0.0,
        outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)],
        holes: vec![],
    };
    let id = r.ed.model.add_slab(&spec).unwrap();
    r.ed.reload().unwrap();
    r.with_scene();
    // off the middle: the gizmo's upright arrow covers the top of a thin body there
    let at = r.screen(1.0, 1.0, 0.0);
    let n = drag_selected(&mut r, at, egui::vec2(90.0, 0.0));
    assert_eq!(n, 1);
    assert!((slab_x(&r, id) - 0.0).abs() > 0.05, "the slab did not move");
    r.ed.undo();
    assert!(slab_x(&r, id).abs() < 1e-9);
}

#[test]
fn a_selected_component_dragged_by_the_left_button_moves_in_one_step() {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    let family = r.ed.model.load_library_family("Table").unwrap();
    let ctype = r.ed.model.comp_types(family).unwrap()[0].0;
    let id = r.ed.model.add_component(&ddc_model::CompSpec::at(r.ed.level, ctype, 3.0, 2.0)).unwrap();
    r.ed.reload().unwrap();
    r.with_scene();
    // on the table top (a ray under it may pass beside the legs), off the middle: the height arrow ends there
    let at = r.screen(3.45, 2.2, 0.74);
    let n = drag_selected(&mut r, at, egui::vec2(90.0, 0.0));
    assert_eq!(n, 1);
    let (x, y) = comp_xy(&r, id);
    assert!((x - 3.0).abs() + (y - 2.0).abs() > 0.05, "the component did not move");
    r.ed.undo();
    assert_eq!(comp_xy(&r, id), (3.0, 2.0));
}

/// Several selected elements move together, in one undo step, by the same shift.
#[test]
fn a_multiple_selection_dragged_by_one_of_its_elements_moves_together() {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    r.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0)), (ddc_geom::v2(0.0, 4.0), ddc_geom::v2(6.0, 4.0))]);
    let ids: Vec<i64> = r.ed.walls.iter().map(|w| w.id).collect();
    r.with_scene();
    r.ed.selection = ids.iter().map(|i| crate::editor::Sel::Wall(*i)).collect();
    r.frame(vec![]);
    let before: Vec<(f64, f64)> = ids.iter().map(|i| wall_a(&r, *i)).collect();
    let at = r.screen(3.0, 0.0, 1.0);
    let pushes = r.ed.pushes;
    r.drag_between(at, at + egui::vec2(80.0, 0.0));
    assert_eq!(r.ed.pushes - pushes, 1, "one undo step for the whole selection");
    let after: Vec<(f64, f64)> = ids.iter().map(|i| wall_a(&r, *i)).collect();
    let d0 = (after[0].0 - before[0].0, after[0].1 - before[0].1);
    let d1 = (after[1].0 - before[1].0, after[1].1 - before[1].1);
    assert!(d0.0.abs() + d0.1.abs() > 0.05, "nothing moved");
    assert!((d0.0 - d1.0).abs() < 1e-6 && (d0.1 - d1.1).abs() < 1e-6, "{d0:?} {d1:?}");
}

/// With a 3D drawing tool armed the left drag belongs to the tool: the camera stays.
#[test]
fn a_left_drag_with_a_3d_tool_armed_never_orbits() {
    for s in [Scheme::Pro, Scheme::Game] {
        let mut r = Rig::new(s);
        r.view.e3.set_tool(Tool::Create(super::create::Kind::Wall));
        r.frame(vec![]);
        let before = r.cam();
        r.drag(PointerButton::Primary, Modifiers::NONE, |_| {});
        assert_eq!(r.cam(), before, "{s:?}");
    }
}

/// A left drag that starts on an element which is not selected frames as one from empty space
/// does: it moves nothing and leaves the camera alone.
#[test]
fn a_drag_from_an_unselected_element_frames_and_moves_nothing() {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.set_mode(crate::wall_tool::Mode::Rect);
    r.ed.handle(crate::wall_tool::Event::Press(ddc_geom::v2(-20.0, 2.0)));
    r.ed.handle(crate::wall_tool::Event::Release(ddc_geom::v2(26.0, 30.0)));
    r.ed.set_mode(crate::wall_tool::Mode::Select);
    r.ed.selection.clear();
    let (scene, ext) = super::scene3d::compose(&mut r.ed);
    let cats = crate::view3d::scene::categories(&r.ed, &scene);
    r.scene = scene.with_cats(cats);
    r.view.e3.set_ext(ext);
    for _ in 0..8 {
        r.frame(vec![]);
    }
    // the camera looks at a point of the near wall: the middle of the view is on it
    r.view.camera.target = Vec3::new(3.0, 2.0, 1.0);
    r.view.camera.distance = 25.0;
    r.view.nav.anim = None;
    for _ in 0..4 {
        r.frame(vec![]);
    }
    let on = Pos2::new(800.0, 500.0);
    let ends = |ed: &Editor| ed.walls.iter().map(|w| (w.a, w.b)).collect::<Vec<_>>();
    let (before, cam, undo) = (ends(&r.ed), r.cam(), r.ed.undo_len());
    r.frame(vec![Event::PointerMoved(on)]);
    r.frame(vec![Rig::btn(on, PointerButton::Primary, true, Modifiers::NONE)]);
    for k in 1..=4 {
        r.frame(vec![Event::PointerMoved(on + egui::vec2(60.0, 40.0) * k as f32)]);
        assert!(matches!(r.view.e3.drag, Some(Drag3::Box { .. })), "no selection frame from an element");
    }
    r.frame(vec![Rig::btn(on + egui::vec2(240.0, 160.0), PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert!(r.view.e3.drag.is_none(), "the frame ends on release");
    r.ed.selection.clear();
    assert_eq!((ends(&r.ed), r.cam(), r.ed.undo_len()), (before, cam, undo));
    // the same point clicked does select: the drag did start on the element
    r.frame(vec![Event::PointerMoved(on)]);
    r.frame(vec![Rig::btn(on, PointerButton::Primary, true, Modifiers::NONE)]);
    r.frame(vec![Rig::btn(on, PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert_eq!(r.ed.selection.len(), 1, "no element under the point");
}
