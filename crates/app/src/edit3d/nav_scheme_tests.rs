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

struct Rig {
    ctx: egui::Context,
    view: Viewport,
    scene: Scene,
    ed: Editor,
    /// Held modifier keys, as the window reports them every frame.
    mods: Modifiers,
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
        let mut r = Rig { ctx, view, scene: Scene::default(), ed: Editor::new_in_memory().unwrap(), mods: Modifiers::NONE };
        r.frame(vec![]);
        r.frame(vec![]);
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            modifiers: self.mods,
            ..Default::default()
        };
        let (view, scene, ed) = (&mut self.view, &self.scene, &mut self.ed);
        let _ = self.ctx.run(input, |c| {
            egui::CentralPanel::default().show(c, |ui| show(ui, view, scene, ed));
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
    fn screen(&self, x: f64, y: f64, z: f64) -> Pos2 {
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
    r.frame(vec![]);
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
