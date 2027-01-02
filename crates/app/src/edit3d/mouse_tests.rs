// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The default mouse scheme in 3D, row by row, with real pointer events.
use super::*;
use crate::edit3d::snap::SnapKind;
use crate::editor::Sel;
use crate::nav_scheme::pro;
use crate::wall_tool::Mode;
use ddc_geom::v2;
use egui::MouseWheelUnit as Unit;

const STEP: egui::Vec2 = egui::Vec2::new(80.0, -50.0);

/// Two walls along x, `gap` metres apart in y, nothing selected; the ids.
fn two_walls(s: Scheme, gap: f64) -> (Rig, i64, i64) {
    let mut r = Rig::new(s);
    r.ed.set_mode(Mode::Select);
    r.ed.commit_walls(vec![(v2(0.0, 0.0), v2(3.0, 0.0)), (v2(0.0, gap), v2(3.0, gap))]);
    let (a, b) = (r.ed.walls[0].id, r.ed.walls[1].id);
    r.with_scene();
    (r, a, b)
}

/// Steps back, so that the ground around the walls is in the picture too.
fn step_back(r: &mut Rig) {
    r.view.camera.distance *= 2.0;
    r.frame(vec![]);
    let (at, rect) = (r.screen(1.5, -3.0, 0.0), r.view.e3.rect.unwrap());
    assert!(rect.shrink(60.0).contains(at), "{at:?} is outside {rect:?}");
}

fn wheel(r: &mut Rig, unit: Unit, delta: egui::Vec2) {
    let modifiers = r.mods;
    r.frame(vec![Event::MouseWheel { unit, delta, modifiers }]);
}

/// Drag of the middle button from `a` by `d`, first in small steps as a hand starts.
fn middle(r: &mut Rig, a: Pos2, d: egui::Vec2, mut mid: impl FnMut(&mut Rig)) {
    let m = r.mods;
    r.frame(vec![Event::PointerMoved(a)]);
    r.frame(vec![]);
    r.frame(vec![Rig::btn(a, PointerButton::Middle, true, m)]);
    for k in [0.02, 0.05, 0.2, 0.6, 1.0] {
        r.frame(vec![Event::PointerMoved(a + d * k)]);
        mid(r);
    }
    r.frame(vec![Rig::btn(a + d, PointerButton::Middle, false, m)]);
    r.frame(vec![]);
}

fn click_with(r: &mut Rig, at: Pos2, m: Modifiers) {
    r.mods = m;
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, m)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, false, m)]);
    r.mods = Modifiers::NONE;
    idle(r);
}

fn frame_with(r: &mut Rig, a: Pos2, b: Pos2, m: Modifiers) {
    r.mods = m;
    r.frame(vec![Event::PointerMoved(a)]);
    r.frame(vec![Rig::btn(a, PointerButton::Primary, true, m)]);
    for k in 1..=6 {
        r.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]);
    }
    r.frame(vec![Rig::btn(b, PointerButton::Primary, false, m)]);
    r.mods = Modifiers::NONE;
    idle(r);
}

/// Shift + middle over the ground away from the walls: the pivot of that orbit, and how far it
/// moved on the screen meanwhile.
fn orbit(r: &mut Rig) -> (Vec3, f32) {
    let at = r.screen(1.5, -3.0, 0.0);
    let px = |r: &Rig, p: Vec3| r.screen(f64::from(p.x), f64::from(p.y), f64::from(p.z) - r.ed.elevation);
    r.mods = Modifiers::SHIFT;
    let mut seen: Vec<(Vec3, Pos2)> = vec![];
    middle(r, at, STEP, |r| {
        if let Some(p) = r.view.nav.pivot {
            seen.push((p, px(&*r, p)));
        }
    });
    r.mods = Modifiers::NONE;
    r.frame(vec![]);
    let (first, last) = (seen[0], *seen.last().unwrap());
    assert_eq!(first.0, last.0, "the pivot changed in the middle of a drag");
    assert!(r.view.nav.pivot.is_none(), "the pivot outlived the drag");
    (first.0, first.1.distance(last.1))
}

fn near_xy(p: Vec3, x: f32, y: f32) -> bool {
    (p.x - x).abs() < 0.3 && (p.y - y).abs() < 0.3
}

#[test]
fn an_orbit_turns_around_the_middle_of_the_selection_and_the_model_without_one() {
    let (mut r, a, b) = two_walls(Scheme::Pro, 8.0);
    step_back(&mut r);
    r.ed.selection = vec![Sel::Wall(a)];
    r.frame(vec![]);
    let (p, moved) = orbit(&mut r);
    assert!(near_xy(p, 1.5, 0.0) && p.z > 0.5, "one wall: {p:?}");
    assert!(moved < 1.0, "the pivot moved on the screen by {moved}");
    r.ed.selection = vec![Sel::Wall(a), Sel::Wall(b)];
    r.frame(vec![]);
    let (p, moved) = orbit(&mut r);
    assert!(near_xy(p, 1.5, 4.0) && moved < 1.0, "two walls: {p:?} {moved}");
    r.ed.selection.clear();
    r.frame(vec![]);
    let (p, moved) = orbit(&mut r);
    assert!(near_xy(p, 1.5, 4.0) && moved < 1.0, "nothing selected: {p:?} {moved}");
}

/// Close to one end of a long model its middle is out of the picture, and among the walls the eye is
/// inside it: the view turns about what is under the cursor.
#[test]
fn an_orbit_close_to_or_inside_the_model_turns_about_the_point_under_the_cursor() {
    for (what, target, pitch, distance) in [("close", 0.0, 1.2, 8.0), ("inside", 30.0, 0.05, 15.0)] {
        let (mut r, _, _) = two_walls(Scheme::Pro, 40.0);
        let z = r.ed.elevation as f32;
        let c = &mut r.view.camera;
        (c.target, c.yaw, c.pitch, c.distance) = (Vec3::new(1.5, target, 1.5 + z), 0.0, pitch, distance);
        c.yaw = ddc_render::nav::orient(Vec3::new(0.0, -1.0, 0.0), 0.0).0;
        r.frame(vec![]);
        let wall = if target == 0.0 { 0.0 } else { 40.0 };
        let at = r.screen(1.5, wall, 2.0);
        r.mods = Modifiers::SHIFT;
        let mut pivot = None;
        middle(&mut r, at, STEP, |r| pivot = pivot.or(r.view.nav.pivot));
        r.mods = Modifiers::NONE;
        r.frame(vec![]);
        let p = pivot.expect("an orbit");
        assert!(p.distance(Vec3::new(1.5, wall as f32, 2.0 + z)) < 1.2, "{what}: {p:?}");
    }
}

/// A clash or a picked face is shown instead of the selection: the view turns around it alone.
#[test]
fn a_shown_clash_sets_the_pivot_and_not_the_old_selection() {
    let (mut r, a, b) = two_walls(Scheme::Pro, 8.0);
    r.ed.selection = vec![Sel::Wall(b)];
    let range = r.ed.highlight().expect("the wall is in the scene");
    r.ed.selection = vec![Sel::Wall(a)];
    r.view.highlight_one(Some(range));
    r.frame(vec![]);
    let p = r.view.orbit_pivot(&r.scene).unwrap();
    assert!(near_xy(p, 1.5, 8.0), "the clash: {p:?}");
    r.view.highlight_set(Some(range), vec![range].into());
    r.frame(vec![]);
    let p = r.view.orbit_pivot(&r.scene).unwrap();
    assert!(near_xy(p, 1.5, 4.0), "the selection, both walls: {p:?}");
}

/// The option off: the point under the cursor, unless something is selected.
#[test]
fn the_orbit_option_turns_around_the_point_under_the_cursor() {
    let (mut r, a, b) = two_walls(Scheme::Pro, 8.0);
    assert!(r.view.nav.orbits_centre(), "the default");
    r.view.nav.toggle_orbit_centre();
    let at = r.screen(1.5, 0.0, 1.0);
    r.mods = Modifiers::SHIFT;
    let mut pivot = None;
    middle(&mut r, at, STEP, |r| pivot = pivot.or(r.view.nav.pivot));
    r.mods = Modifiers::NONE;
    r.frame(vec![]);
    let far = pivot.expect("an orbit").distance(Vec3::new(1.5, 0.0, 1.0 + r.ed.elevation as f32));
    assert!(far < 0.8, "{pivot:?}");
    r.ed.selection = vec![Sel::Wall(b)];
    r.frame(vec![]);
    assert!(near_xy(orbit(&mut r).0, 1.5, 8.0), "a selection sets the pivot: {a} {b}");
}

/// Right turns the view left, down raises the eye, by the same angle per pixel at any speed.
#[test]
fn an_orbit_turns_by_the_travel_of_the_mouse() {
    let mut r = Rig::new(Scheme::Pro);
    r.view.camera.pitch = 0.3;
    let (yaw, pitch, _) = r.cam();
    r.mods = Modifiers::SHIFT;
    middle(&mut r, A, egui::vec2(100.0, 40.0), |_| {});
    let c = r.cam();
    assert!((c.0 - (yaw - 100.0 * pro::ORBIT_RAD_PER_PX)).abs() < 1e-3, "{yaw} {c:?}");
    assert!((c.1 - (pitch + 40.0 * pro::ORBIT_RAD_PER_PX)).abs() < 1e-3, "{pitch} {c:?}");
    middle(&mut r, A, egui::vec2(0.0, 560.0), |_| {});
    let top = r.cam().1;
    assert!(top <= std::f32::consts::FRAC_PI_2 && top > 1.4, "the view tipped over the top: {top}");
}

#[test]
fn a_pan_keeps_the_grabbed_point_under_the_cursor() {
    for ortho in [false, true] {
        let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
        r.view.camera.ortho = ortho;
        r.frame(vec![]);
        for y in [0.0, 8.0] {
            let at = r.screen(1.5, y, 1.0);
            r.frame(vec![Event::PointerMoved(at)]);
            r.frame(vec![]);
            let p = r.view.nav.hover_hit.expect("the cursor is on a wall");
            let (yaw, pitch, _) = r.cam();
            middle(&mut r, at, STEP, |_| {});
            let now = r.screen(f64::from(p.x), f64::from(p.y), f64::from(p.z) - r.ed.elevation);
            assert!(now.distance(at + STEP) < 2.0, "ortho {ortho}, wall at {y}: {now:?} for {:?}", at + STEP);
            assert_eq!((yaw, pitch), (r.cam().0, r.cam().1), "the pan turned the view");
        }
    }
}

/// Pan, orbit with Shift, pan again without letting go: the second pan holds the point that is
/// under the cursor then.
#[test]
fn a_pan_after_an_orbit_in_one_drag_holds_the_point_under_the_cursor() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let at = r.screen(1.5, 0.0, 1.0);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![Rig::btn(at, PointerButton::Middle, true, Modifiers::NONE)]);
    r.frame(vec![Event::PointerMoved(at + STEP)]);
    r.mods = Modifiers::SHIFT;
    r.frame(vec![Event::PointerMoved(at + STEP * 2.0)]);
    assert!(r.view.nav.held.is_none(), "the orbit kept the held point");
    r.mods = Modifiers::NONE;
    let mut last = at + STEP * 2.0;
    for k in 1..=3 {
        last = at + STEP * 2.0 + egui::vec2(-25.0, 15.0) * k as f32;
        r.frame(vec![Event::PointerMoved(last)]);
        let p = r.view.nav.held.expect("a held point");
        let now = r.screen(f64::from(p.x), f64::from(p.y), f64::from(p.z) - r.ed.elevation);
        assert!(now.distance(last) < 2.0, "step {k}: {now:?} for {last:?}");
    }
    r.frame(vec![Rig::btn(last, PointerButton::Middle, false, Modifiers::NONE)]);
}

/// One notch is one step in one frame, on the desktop (lines) and in a browser (pixels), with
/// Ctrl too, and nothing follows; the point under the cursor stays.
#[test]
fn a_wheel_notch_is_one_step_at_once() {
    for (unit, dy, mods, n) in [
        (Unit::Line, 1.0, Modifiers::NONE, 1.0),
        (Unit::Line, -2.0, Modifiers::NONE, -2.0),
        (Unit::Point, 100.0, Modifiers::NONE, 1.0),
        (Unit::Point, -120.0, Modifiers::NONE, -1.0),
        (Unit::Line, 1.0, Modifiers::COMMAND, 1.0),
        (Unit::Point, 100.0, Modifiers::COMMAND, 1.0),
        (Unit::Line, 1.0, Modifiers::SHIFT, 0.0),
    ] {
        let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
        let at = r.screen(1.5, 0.0, 1.0);
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![]);
        let p = r.view.nav.hover_hit.expect("the cursor is on a wall");
        let (d0, cam) = (r.view.camera.distance, r.cam());
        r.mods = mods;
        wheel(&mut r, unit, egui::vec2(0.0, dy));
        let d1 = r.view.camera.distance;
        let want = d0 / pro::WHEEL_STEP.powf(n);
        assert!((d1 - want).abs() < want * 1e-3, "{unit:?} {dy} {mods:?}: {d0} to {d1}, wanted {want}");
        idle(&mut r);
        assert_eq!(r.view.camera.distance, d1, "{unit:?} {dy} {mods:?}: the zoom went on");
        assert_eq!((cam.0, cam.1), (r.cam().0, r.cam().1));
        let now = r.screen(f64::from(p.x), f64::from(p.y), f64::from(p.z) - r.ed.elevation);
        assert!(now.distance(at) < 2.0, "{unit:?} {dy} {mods:?}: the point left the cursor: {now:?} {at:?}");
    }
}

#[test]
fn a_touchpad_pans_and_a_pinch_zooms_finely() {
    let mut r = Rig::new(Scheme::Pro);
    r.frame(vec![Event::PointerMoved(A)]);
    let (d0, t0) = (r.view.camera.distance, r.view.camera.target);
    wheel(&mut r, Unit::Point, egui::vec2(6.0, 9.0));
    assert!(r.view.camera.target.distance(t0) > 1e-3, "the scroll did not pan");
    assert_eq!(r.view.camera.distance, d0);
    r.frame(vec![Event::Zoom(1.02)]);
    let k = d0 / r.view.camera.distance;
    assert!((k - 1.02).abs() < 1e-3, "{k}");
}

fn arrow(r: &mut Rig, k: Key, m: Modifiers, frames: usize) {
    r.mods = m;
    r.frame(vec![Rig::key(k, true, m)]);
    for _ in 1..frames {
        r.frame(vec![]);
    }
    r.frame(vec![Rig::key(k, false, m)]);
    r.mods = Modifiers::NONE;
}

/// The arrow keys turn the view as a drag that way does, with Shift they move it; it stops with the key.
#[test]
fn the_arrow_keys_turn_and_move_the_view() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    r.ed.selection = vec![Sel::Wall(a)];
    r.frame(vec![Event::PointerMoved(A)]);
    let (y0, p0, _) = r.cam();
    let mid = r.view.orbit_pivot(&r.scene).expect("a selection has a middle");
    let far = r.view.camera.eye().distance(mid);
    arrow(&mut r, Key::ArrowRight, Modifiers::NONE, 10);
    let (y1, p1, _) = r.cam();
    assert!(y1 < y0 - 0.05 && !changed(p0, p1), "right turns like a drag to the right: {y0} {y1}");
    assert!((r.view.camera.eye().distance(mid) - far).abs() < 1e-2, "around the middle of the selection");
    idle(&mut r);
    assert_eq!(r.cam().0, y1, "the key is up");
    arrow(&mut r, Key::ArrowUp, Modifiers::NONE, 10);
    assert!(r.cam().1 < p1 - 0.05 && !changed(r.cam().0, y1), "up: {p1} {}", r.cam().1);
    let (y, p, t) = r.cam();
    arrow(&mut r, Key::ArrowLeft, Modifiers::SHIFT, 10);
    assert!(r.cam().2.distance(t) > 0.1, "Shift moves");
    assert_eq!((r.cam().0, r.cam().1), (y, p));
    let was = r.cam();
    arrow(&mut r, Key::ArrowLeft, Modifiers::COMMAND, 5);
    assert_eq!(r.cam(), was, "Ctrl with an arrow is not the view's");
}

#[test]
fn the_arrow_keys_wait_for_a_field_a_nudge_and_the_other_schemes() {
    let mut r = Rig::new(Scheme::Pro);
    r.frame(vec![Event::PointerMoved(A)]);
    let was = r.cam();
    crate::nav_keys::note_nudge(&r.ctx);
    r.frame(vec![Rig::key(Key::ArrowRight, true, Modifiers::NONE)]);
    assert_eq!(r.cam(), was, "a plan beside the view moves its selection with the key");
    r.frame(vec![Rig::key(Key::ArrowRight, false, Modifiers::NONE)]);
    r.ctx.memory_mut(|m| m.request_focus(egui::Id::new("some field")));
    r.frame(vec![Rig::key(Key::ArrowRight, true, Modifiers::NONE)]);
    assert_eq!(r.cam(), was, "a field has the keyboard");
    r.frame(vec![Rig::key(Key::ArrowRight, false, Modifiers::NONE)]);
    for (s, moves) in [(Scheme::Classic, false), (Scheme::Game, true)] {
        let mut r = Rig::new(s);
        r.frame(vec![Event::PointerMoved(A)]);
        idle(&mut r);
        let was = r.cam();
        arrow(&mut r, Key::ArrowRight, Modifiers::NONE, 10);
        assert_eq!((r.cam().0, r.cam().1), (was.0, was.1), "{s:?} turned");
        assert_eq!(r.cam().2 != was.2, moves, "{s:?}");
    }
    nav_scheme::set(Scheme::Pro);
}

/// Without the touchpad setting Alt changes nothing: two fingers move the view, a wheel zooms.
#[test]
fn without_the_touchpad_setting_alt_with_two_fingers_moves_the_view() {
    let mut moved = vec![];
    for m in [Modifiers::NONE, Modifiers::ALT] {
        let mut r = Rig::new(Scheme::Pro);
        nav_scheme::set_touchpad(false);
        r.frame(vec![Event::PointerMoved(A)]);
        idle(&mut r);
        let was = r.cam();
        r.mods = m;
        wheel(&mut r, Unit::Point, egui::vec2(30.0, 8.0));
        assert_eq!((r.cam().0, r.cam().1), (was.0, was.1), "{m:?}: the view turned");
        moved.push(r.cam().2 - was.2);
        let d = r.view.camera.distance;
        wheel(&mut r, Unit::Line, egui::vec2(0.0, 1.0));
        assert!((r.view.camera.distance * pro::WHEEL_STEP / d - 1.0).abs() < 1e-3, "{m:?}: a wheel zooms");
    }
    assert!(moved[0].length() > 1e-3 && moved[0].distance(moved[1]) < 1e-5, "{moved:?}");
}

/// With the touchpad setting every scroll moves the view, in lines too as Windows sends them;
/// Ctrl zooms finely, Alt turns.
#[test]
fn with_the_touchpad_setting_two_fingers_move_zoom_and_turn() {
    for s in Scheme::ALL {
        let mut r = Rig::new(s);
        nav_scheme::set_touchpad(true);
        r.frame(vec![Event::PointerMoved(A)]);
        idle(&mut r);
        let (d, was) = (r.view.camera.distance, r.cam());
        wheel(&mut r, Unit::Line, egui::vec2(0.1, 0.3));
        assert!(r.cam().2.distance(was.2) > 1e-3 && r.cam().0 == was.0, "{s:?}: two fingers did not move the view");
        assert_eq!(r.view.camera.distance, d, "{s:?}: two fingers zoomed");
        r.mods = Modifiers::COMMAND;
        wheel(&mut r, Unit::Line, egui::vec2(0.0, 0.3));
        let k = d / r.view.camera.distance;
        assert!(k > 1.01 && k < 1.1, "{s:?}: a pinch is fine: {k}");
        r.mods = Modifiers::ALT;
        let (d, was) = (r.view.camera.distance, r.cam());
        wheel(&mut r, Unit::Line, egui::vec2(0.75, 0.0));
        assert!(changed(r.cam().0, was.0), "{s:?}: Alt with two fingers did not turn the view");
        assert_eq!(r.view.camera.distance, d, "{s:?}: the turn zoomed");
        nav_scheme::set_touchpad(false);
    }
    nav_scheme::set(Scheme::Pro);
}

/// The buttons at the edge: a press is some steps, holding one goes on.
#[test]
fn the_zoom_buttons_are_at_the_right_edge() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let rect = r.view.e3.rect.unwrap();
    let n = pro::WHEEL_STEP.powf(crate::nav_keys::BUTTON_NOTCHES);
    let mut found = [None; 2];
    'scan: for dy in -16..=16 {
        for dx in 1..14 {
            let at = rect.right_center() + egui::vec2(-8.0 * dx as f32, 6.0 * dy as f32);
            r.view.nav.anim = None;
            let d0 = r.view.camera.distance;
            r.frame(vec![Event::PointerMoved(at)]);
            r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
            r.frame(vec![Rig::btn(at, PointerButton::Primary, false, Modifiers::NONE)]);
            r.frame(vec![]);
            let k = d0 / r.view.camera.distance;
            for (f, want) in found.iter_mut().zip([n, 1.0 / n]) {
                if (k - want).abs() < 1e-3 {
                    f.get_or_insert(at);
                }
            }
            if found.iter().all(Option::is_some) {
                break 'scan;
            }
        }
    }
    let [Some(plus), Some(minus)] = found else { panic!("no zoom buttons: {found:?}") };
    assert!(plus.x < minus.x && (plus.y - minus.y).abs() < 12.0, "{plus:?} {minus:?}");
    r.view.nav.hand = None;
    let d0 = r.view.camera.distance;
    r.frame(vec![Event::PointerMoved(plus)]);
    r.frame(vec![Rig::btn(plus, PointerButton::Primary, true, Modifiers::NONE)]);
    for _ in 0..60 {
        r.frame(vec![]);
    }
    let d1 = r.view.camera.distance;
    assert!(d1 < d0 / pro::WHEEL_STEP.powf(2.0), "holding does not zoom on: {d0} {d1}");
    r.frame(vec![Rig::btn(plus, PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    let d2 = r.view.camera.distance;
    assert!(d2 > d1 / pro::WHEEL_STEP, "the release of a held button is no press: {d1} {d2}");
}

/// Ctrl + middle: up is nearer, down is farther, back again is where it was.
#[test]
fn ctrl_and_the_middle_button_zoom() {
    let mut r = Rig::new(Scheme::Pro);
    r.mods = Modifiers::COMMAND;
    let (d0, cam) = (r.view.camera.distance, r.cam());
    middle(&mut r, A, egui::vec2(30.0, -120.0), |_| {});
    let near = r.view.camera.distance;
    assert!((near / d0 - (-120.0 * pro::DRAG_ZOOM_PER_PX).exp()).abs() < 1e-3, "{d0} to {near}");
    middle(&mut r, A, egui::vec2(-30.0, 120.0), |_| {});
    assert!((r.view.camera.distance - d0).abs() < d0 * 1e-3);
    assert_eq!((cam.0, cam.1), (r.cam().0, r.cam().1), "the zoom turned the view");
    // both keys: the orbit
    r.mods = Modifiers::COMMAND | Modifiers::SHIFT;
    middle(&mut r, A, STEP, |_| {});
    assert!(changed(r.cam().0, cam.0));

    for s in [Scheme::Game, Scheme::Classic] {
        let mut r = Rig::new(s);
        r.frame(vec![]);
        r.mods = Modifiers::COMMAND;
        let (d0, t0) = (r.view.camera.distance, r.view.camera.target);
        middle(&mut r, A, STEP, |_| {});
        assert_eq!(r.view.camera.distance, d0, "{s:?}");
        assert!(r.view.camera.target.distance(t0) > 0.05, "{s:?}: no pan");
    }
}

/// F shows everything selected, the double middle click the whole model.
#[test]
fn f_frames_the_selection_and_a_double_middle_click_the_model() {
    let (mut r, a, b) = two_walls(Scheme::Pro, 60.0);
    let settle = |r: &mut Rig| {
        for _ in 0..90 {
            r.frame(vec![]);
        }
        r.view.camera.target
    };
    // both walls are wholly in the picture and fill at least half of it one way
    let both_fill = |r: &Rig, what: &str| {
        let rect = r.view.e3.rect.unwrap();
        let mut b = egui::Rect::NOTHING;
        for y in [0.0, 60.0] {
            for (x, z) in [(0.0, 0.0), (3.0, 0.0), (0.0, 3.0), (3.0, 3.0)] {
                b.extend_with(r.screen(x, y, z));
            }
        }
        assert!(rect.contains_rect(b), "{what}: {b:?} is not inside {rect:?}");
        assert!((b.width() / rect.width()).max(b.height() / rect.height()) > 0.5, "{what}: {b:?} is small in {rect:?}");
    };
    r.frame(vec![Event::PointerMoved(A)]);
    let key = |r: &mut Rig| {
        r.frame(vec![Rig::key(Key::F, true, Modifiers::NONE)]);
        r.frame(vec![Rig::key(Key::F, false, Modifiers::NONE)]);
    };
    r.ed.selection = vec![Sel::Wall(a)];
    r.frame(vec![]);
    key(&mut r);
    let t = settle(&mut r);
    assert!(near_xy(t, 1.5, 0.0), "F on one wall: {t:?}");
    let close = r.view.camera.distance;
    for _ in 0..2 {
        r.frame(vec![Rig::btn(A, PointerButton::Middle, true, Modifiers::NONE)]);
        r.frame(vec![Rig::btn(A, PointerButton::Middle, false, Modifiers::NONE)]);
    }
    settle(&mut r);
    both_fill(&r, "double middle");
    assert!(r.view.camera.distance > close * 3.0);
    // near one wall again, so that F has something to do
    r.ed.selection = vec![Sel::Wall(b)];
    r.frame(vec![]);
    key(&mut r);
    let t = settle(&mut r);
    assert!(near_xy(t, 1.5, 60.0), "F on the other wall: {t:?}");
    r.ed.selection = vec![Sel::Wall(a), Sel::Wall(b)];
    r.frame(vec![]);
    key(&mut r);
    settle(&mut r);
    both_fill(&r, "F on two walls");
}

#[test]
fn the_middle_button_leaves_a_running_command_and_the_selection() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    r.ed.selection = vec![Sel::Wall(a)];
    r.ed.set_mode(Mode::Polyline);
    r.frame(vec![]);
    let (walls, mode, sel, t0) = (r.ed.walls.len(), r.ed.wall_mode(), r.ed.selection.clone(), r.view.camera.target);
    middle(&mut r, A, STEP, |_| {});
    r.mods = Modifiers::SHIFT;
    middle(&mut r, A, STEP, |_| {});
    assert!(r.view.camera.target.distance(t0) > 0.05);
    assert_eq!((r.ed.walls.len(), r.ed.wall_mode(), &r.ed.selection), (walls, mode, &sel));
}

#[test]
fn ctrl_adds_and_shift_removes_by_clicks() {
    let (mut r, a, b) = two_walls(Scheme::Pro, 3.0);
    step_back(&mut r);
    let (on_a, on_b, empty) = (r.screen(1.5, 0.0, 1.5), r.screen(1.5, 3.0, 2.5), r.screen(1.5, -3.0, 0.0));
    click_with(&mut r, on_a, Modifiers::NONE);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)]);
    click_with(&mut r, on_b, Modifiers::CTRL);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a), Sel::Wall(b)]);
    click_with(&mut r, on_b, Modifiers::CTRL);
    assert_eq!(r.ed.selection.len(), 2, "Ctrl on a selected wall keeps it");
    for m in [Modifiers::CTRL, Modifiers::SHIFT] {
        click_with(&mut r, empty, m);
        assert_eq!(r.ed.selection.len(), 2, "{m:?} on empty space lost the selection");
    }
    click_with(&mut r, on_a, Modifiers::SHIFT);
    assert_eq!(r.ed.selection, vec![Sel::Wall(b)]);
    click_with(&mut r, on_a, Modifiers::SHIFT);
    assert_eq!(r.ed.selection, vec![Sel::Wall(b)], "Shift added a wall");
    click_with(&mut r, empty, Modifiers::NONE);
    assert!(r.ed.selection.is_empty());
}

/// Left to right takes what is wholly inside, right to left what it touches; Ctrl adds, Shift
/// removes, and the filter of the status bar holds for the frame too.
#[test]
fn frames_select_add_remove_and_follow_the_filter() {
    let (mut r, a, b) = two_walls(Scheme::Pro, 8.0);
    // a frame over the left half of both walls, and one around everything
    let rect = r.view.e3.rect.unwrap().shrink(4.0);
    let corners = |r: &Rig, x1: f64| {
        let mut b = egui::Rect::NOTHING;
        for (x, y, z) in [(-0.4, -0.4, 0.0), (x1, -0.4, 0.0), (-0.4, 8.4, 0.0), (x1, 8.4, 0.0), (-0.4, 8.4, 3.4), (x1, 8.4, 3.4), (-0.4, -0.4, 3.4), (x1, -0.4, 3.4)] {
            b.extend_with(r.screen(x, y, z));
        }
        b.expand(6.0).intersect(rect)
    };
    let all = corners(&r, 3.4);
    let set = |r: &Rig| {
        let mut v = r.ed.selection.clone();
        v.sort_by_key(|s| if *s == Sel::Wall(a) { 0 } else { 1 });
        v
    };
    let both = vec![Sel::Wall(a), Sel::Wall(b)];
    frame_with(&mut r, all.left_top(), all.right_bottom(), Modifiers::NONE);
    assert_eq!(set(&r), both, "the window around both");
    // a thin frame across wall a only
    let c = r.screen(1.5, 0.0, 1.5);
    let thin = egui::Rect::from_center_size(c, egui::vec2(16.0, 12.0));
    // wall a is selected, so a drag that starts on it would move it: clear first
    r.ed.selection.clear();
    r.frame(vec![]);
    frame_with(&mut r, thin.left_top(), thin.right_bottom(), Modifiers::NONE);
    assert!(set(&r).is_empty(), "a window took a wall it only touches: {:?}", r.ed.selection);
    frame_with(&mut r, thin.right_bottom(), thin.left_top(), Modifiers::NONE);
    assert_eq!(set(&r), vec![Sel::Wall(a)], "the crossing frame");
    frame_with(&mut r, all.left_top(), all.right_bottom(), Modifiers::CTRL);
    assert_eq!(set(&r), both, "Ctrl adds");
    frame_with(&mut r, all.left_top(), all.right_bottom(), Modifiers::SHIFT);
    assert!(set(&r).is_empty(), "Shift removes");
    r.ed.pick_filter.off.insert("wall");
    frame_with(&mut r, all.left_top(), all.right_bottom(), Modifiers::NONE);
    assert!(set(&r).is_empty(), "the frame took a category the filter leaves out");
}

/// A scheme changes which button does what, not what may be taken: filter and pins hold in all.
#[test]
fn a_frame_of_the_other_schemes_obeys_the_filter_and_pins() {
    for scheme in [Scheme::Game, Scheme::Classic] {
        let (mut r, a, _) = two_walls(scheme, 8.0);
        let c = r.screen(1.5, 0.0, 1.5);
        let thin = egui::Rect::from_center_size(c, egui::vec2(16.0, 12.0));
        r.view.e3.tool = Tool::Box;
        frame_with(&mut r, thin.right_bottom(), thin.left_top(), Modifiers::NONE);
        assert_eq!(r.ed.selection, vec![Sel::Wall(a)], "{scheme:?}");
        r.ed.selection.clear();
        r.frame(vec![]);
        r.ed.pick_filter.off.insert("wall");
        frame_with(&mut r, thin.right_bottom(), thin.left_top(), Modifiers::NONE);
        assert!(r.ed.selection.is_empty(), "{scheme:?}: a filtered wall was taken");
        r.ed.pick_filter.off.clear();
        r.ed.model.pin(&[("wall", a)]).unwrap();
        r.ed.reload().unwrap();
        r.ed.pick_filter.skip_pinned = true;
        frame_with(&mut r, thin.right_bottom(), thin.left_top(), Modifiers::NONE);
        assert!(r.ed.selection.is_empty(), "{scheme:?}: a pinned wall was taken");
    }
}

/// The other schemes: Ctrl toggles, Shift is nothing special, as before.
#[test]
fn ctrl_still_toggles_in_the_other_schemes() {
    use crate::edit3d::SelMods;
    let (mut r, a, _) = two_walls(Scheme::Classic, 3.0);
    // away from the middle, where the move handles of a selected wall are
    let on_a = r.screen(0.4, 0.0, 0.6);
    click_with(&mut r, on_a, Modifiers::CTRL);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)]);
    click_with(&mut r, on_a, Modifiers::CTRL);
    assert!(r.ed.selection.is_empty(), "Ctrl did not take the wall out");
    for s in [Scheme::Game, Scheme::Classic] {
        nav_scheme::set(s);
        assert!(SelMods::of(&Modifiers::CTRL) == SelMods::Toggle, "{s:?}");
        assert!(SelMods::of(&Modifiers::SHIFT) == SelMods::Replace, "{s:?}");
        assert!(!r.view.nav.orbits_centre(), "{s:?}");
    }
}

/// The right button opens the menu and never moves the view; a right drag is no click.
#[test]
fn the_right_button_is_the_menu_only() {
    let mut r = Rig::new(Scheme::Pro);
    r.frame(vec![Event::PointerMoved(A)]);
    r.frame(vec![Rig::btn(A, PointerButton::Secondary, true, Modifiers::NONE)]);
    r.frame(vec![Rig::btn(A, PointerButton::Secondary, false, Modifiers::NONE)]);
    assert_eq!(r.right_clicks, 1);
    let cam = r.cam();
    r.drag(PointerButton::Secondary, Modifiers::NONE, |_| {});
    assert_eq!((r.right_clicks, r.cam()), (1, cam));
}

/// The view cube turns the view around the same pivot as the mouse.
#[test]
fn a_drag_of_the_view_cube_turns_around_the_selection() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    r.ed.selection = vec![Sel::Wall(a)];
    r.frame(vec![]);
    let at = crate::view3d::cube::center(r.view.e3.rect.unwrap());
    let yaw = r.cam().0;
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
    let mut seen = vec![];
    for k in 1..=5 {
        r.frame(vec![Event::PointerMoved(at + egui::vec2(-12.0 * k as f32, 0.0))]);
        if let Some(p) = r.view.nav.pivot {
            seen.push((p, r.screen(f64::from(p.x), f64::from(p.y), f64::from(p.z) - r.ed.elevation)));
        }
    }
    r.frame(vec![Rig::btn(at, PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert!(changed(r.cam().0, yaw), "the cube did not turn the view");
    let (first, last) = (seen[0], *seen.last().unwrap());
    assert!(near_xy(first.0, 1.5, 0.0) && first.0 == last.0, "{first:?} {last:?}");
    assert!(first.1.distance(last.1) < 1.0, "the pivot moved on the screen: {first:?} {last:?}");
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)]);
}

/// The compass ring turns the view around the same pivot, not around the camera's target.
#[test]
fn a_drag_of_the_compass_ring_turns_around_the_selection() {
    use crate::view3d::cube::{center, grab_at, Grab};
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    r.ed.selection = vec![Sel::Wall(a)];
    r.frame(vec![]);
    let c = center(r.view.e3.rect.unwrap());
    let on_ring: Vec<f32> = (0..400).map(|k| k as f32 * 0.5).filter(|d| grab_at(*d, false) == Some(Grab::Ring)).collect();
    let far = on_ring[on_ring.len() / 2];
    // between two letters of the compass
    let at = |deg: f32| c + egui::vec2(deg.to_radians().cos(), deg.to_radians().sin()) * far;
    let px = |r: &Rig| r.screen(1.5, 0.0, 1.5);
    let (yaw, mark) = (r.cam().0, px(&r));
    r.frame(vec![Event::PointerMoved(at(20.0))]);
    r.frame(vec![Rig::btn(at(20.0), PointerButton::Primary, true, Modifiers::NONE)]);
    let mut pivot = None;
    for k in 1..=5 {
        r.frame(vec![Event::PointerMoved(at(20.0 + 8.0 * k as f32))]);
        pivot = pivot.or(r.view.nav.pivot);
    }
    r.frame(vec![Rig::btn(at(60.0), PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert!((r.cam().0 - yaw).abs() > 0.3, "the ring did not turn the view");
    assert!(near_xy(pivot.expect("a pivot"), 1.5, 0.0), "{pivot:?}");
    assert!(px(&r).distance(mark) < 25.0, "the wall ran away: {mark:?} to {:?}", px(&r));
}

/// A walker before the first wall, looking along y.
fn walker(r: &mut Rig) {
    let c = &mut r.view.camera;
    (c.yaw, c.pitch, c.distance) = (-std::f32::consts::FRAC_PI_2, 0.0, 6.0);
    c.target = Vec3::new(1.5, 0.0, 1.5);
    r.frame(vec![]);
    r.view.nav.toggle_walk(&mut r.view.camera);
    r.frame(vec![]);
    assert!(r.view.nav.walk.is_some() && r.view.camera.distance <= 1.0);
}

/// `n` quick clicks at `at`, and the way of the camera to its end.
fn clicks(r: &mut Rig, at: Pos2, n: usize) {
    r.frame(vec![Event::PointerMoved(at)]);
    for _ in 0..n {
        r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
        r.frame(vec![Rig::btn(at, PointerButton::Primary, false, Modifiers::NONE)]);
    }
    for _ in 0..4 {
        idle(r);
    }
    assert!(r.view.nav.anim.is_none());
}

/// A double click on a floor puts the walker there, eyes at 1.65 m; one click or a double click on
/// a wall moves nobody.
#[test]
fn a_double_click_on_a_floor_puts_the_walker_there() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let slab_type = r.ed.model.add_slab_type("S walk", &layer).unwrap();
    let outer = vec![(-9.0, -9.0), (9.0, -9.0), (9.0, 12.0), (-9.0, 12.0)];
    r.ed.model.add_slab(&ddc_model::SlabSpec { level: r.ed.level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    r.ed.reload().unwrap();
    r.with_scene();
    walker(&mut r);
    let (eye, yaw) = (r.view.camera.eye(), r.view.camera.yaw);
    let (floor, wall) = (r.screen(2.5, -0.5, 0.0), r.screen(1.5, 0.0, 1.2));
    clicks(&mut r, floor, 1);
    assert!(r.view.camera.eye().distance(eye) < 1e-3, "one click moved the walker");
    idle(&mut r);
    clicks(&mut r, wall, 2);
    assert!(r.view.camera.eye().distance(eye) < 1e-3, "a wall is no place to stand: {}", r.view.camera.eye());
    r.ed.selection.clear();
    idle(&mut r);
    clicks(&mut r, floor, 2);
    let c = &r.view.camera;
    assert!(c.eye().distance(Vec3::new(2.5, -0.5, 1.65)) < 0.05, "stands at {}", c.eye());
    assert!((c.yaw - yaw).abs() < 1e-3 && c.pitch.abs() < 1e-3 && r.view.nav.walk.is_some());
}

/// A plain door and a door with a family.
#[test]
fn a_double_click_on_a_door_takes_the_walker_through_it() {
    const FAMILY: &str = "ddcf 4\nfamily Leaf\ncategory door\nhost wall\nparam Width length type 1000mm\nparam Height length type 2100mm\nextrude Leaf rect(-500mm, -20mm, 500mm, 20mm) z(0, 2100mm)\nextrude Cut void rect(-500mm, -200mm, 500mm, 200mm) z(0, 2100mm)\ntype \"Standard\"\n";
    for family in [false, true] {
        let (mut r, wall, _) = two_walls(Scheme::Pro, 8.0);
        if family {
            let f = r.ed.model.load_family(FAMILY).unwrap();
            let t = r.ed.model.comp_types(f).unwrap()[0].0;
            r.ed.model.add_opening_component(wall, t, 1.5, ddc_model::Swing::default()).unwrap();
        } else {
            let spec = ddc_model::OpeningSpec { along: 1.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
            r.ed.model.add_opening(wall, &spec).unwrap();
        }
        r.ed.reload().unwrap();
        r.with_scene();
        walker(&mut r);
        let yaw = r.view.camera.yaw;
        assert!(r.view.camera.eye().y < -1.0, "before the door");
        let door = r.screen(1.5, 0.0, 1.2);
        clicks(&mut r, door, 2);
        let c = &r.view.camera;
        assert!(c.eye().distance(Vec3::new(1.5, 1.0, 1.65)) < 0.3, "family {family}: stands at {}", c.eye());
        assert!((c.yaw - yaw).abs() < 1e-3 && r.view.nav.walk.is_some());
    }
}

/// On another level than the active one, where the first of the two clicks makes that level active:
/// to its floor, then through its door. The scene measured anew on the way changes nothing.
#[test]
fn a_walker_goes_to_the_floors_and_through_the_doors_of_every_level() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let low = r.ed.level;
    let up = r.ed.model.add_level("Up", 3.0).unwrap();
    r.ed.reload().unwrap();
    r.ed.set_level(up);
    r.ed.commit_walls(vec![(v2(0.0, 0.0), v2(3.0, 0.0))]);
    let wall = r.ed.walls[0].id;
    let spec = ddc_model::OpeningSpec { along: 1.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
    r.ed.model.add_opening(wall, &spec).unwrap();
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let slab_type = r.ed.model.add_slab_type("S up", &layer).unwrap();
    let outer = vec![(-9.0, -9.0), (9.0, -9.0), (9.0, 12.0), (-9.0, 12.0)];
    r.ed.model.add_slab(&ddc_model::SlabSpec { level: up, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    r.ed.reload().unwrap();
    r.ed.set_level(low);
    r.ed.selection.clear();
    r.with_scene();
    r.view.nav.elevation = Some(0.0);
    walker(&mut r);
    r.view.camera.target.z += 3.0;
    r.frame(vec![]);
    for (p, to) in [([1.2, -2.0, 3.0], Vec3::new(1.2, -2.0, 4.65)), ([1.5, 0.0, 4.2], Vec3::new(1.5, 1.0, 4.65))] {
        r.ed.set_level(low);
        r.frame(vec![]);
        // the height over the active level, as the helper takes it
        let at = r.screen(p[0], p[1], p[2]);
        clicks(&mut r, at, 2);
        let e = r.view.camera.eye();
        assert!(e.distance(to) < 0.3 && (e.z - to.z).abs() < 0.02, "stands at {e} instead of {to}");
        idle(&mut r);
    }
}

#[test]
fn a_movement_goes_on_when_the_scene_is_measured_from_another_level() {
    let mut v = crate::viewport::Viewport::new();
    v.rebase(0.0);
    let to = ddc_render::Pose { target: Vec3::new(4.0, 5.0, 6.0), ..v.camera.pose() };
    v.nav.go(&v.camera, to);
    v.rebase(3.0);
    let end = v.nav.anim.expect("the movement goes on").step(10.0);
    assert!(end.1 && end.0.target.distance(Vec3::new(4.0, 5.0, 3.0)) < 1e-4, "{:?}", end.0.target);
}

/// The back button of the mouse: through the views where the person stopped, not through every
/// frame of a movement; another project has none.
#[test]
fn the_back_button_of_the_mouse_returns_to_the_views_before() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let rest = |r: &mut Rig| (0..3).for_each(|_| idle(r));
    let near = |a: ddc_render::Pose, b: ddc_render::Pose| {
        a.target.distance(b.target) < 1e-3 && (a.yaw - b.yaw).abs() < 1e-3 && (a.distance - b.distance).abs() < 1e-3
    };
    let press = |r: &mut Rig| {
        let at = r.view.e3.rect.unwrap().center();
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![Rig::btn(at, PointerButton::Extra1, true, Modifiers::NONE)]);
        r.frame(vec![Rig::btn(at, PointerButton::Extra1, false, Modifiers::NONE)]);
        (0..3).for_each(|_| idle(r));
    };
    rest(&mut r);
    let first = r.view.camera.pose();
    for _ in 0..10 {
        r.view.camera.yaw += 0.05;
        r.frame(vec![]);
    }
    rest(&mut r);
    let second = r.view.camera.pose();
    r.view.camera.distance *= 2.0;
    r.view.camera.target.x += 1.0;
    rest(&mut r);
    press(&mut r);
    assert!(near(r.view.camera.pose(), second), "one view back: {:?}", r.view.camera.pose());
    press(&mut r);
    assert!(near(r.view.camera.pose(), first), "two views back: {:?}", r.view.camera.pose());
    press(&mut r);
    assert!(near(r.view.camera.pose(), first) && !r.view.nav.has_past());

    r.view.camera.yaw += 0.5;
    rest(&mut r);
    assert!(r.view.nav.has_past());
    r.view.forget_element_state();
    assert!(!r.view.nav.has_past());
}

/// Steps of the wheel over floors 17 cm and 34 cm higher lift the eye by as much.
#[test]
fn a_walker_goes_up_the_steps_of_the_model() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    walker(&mut r);
    let e = r.view.camera.eye();
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let slab_type = r.ed.model.add_slab_type("S steps", &layer).unwrap();
    for (k, offset) in [0.0, 0.17, 0.34].into_iter().enumerate() {
        let (a, b) = (f64::from(e.y) - 0.3 + 0.6 * k as f64, f64::from(e.y) + 0.3 + 0.6 * k as f64);
        let outer = vec![(-9.0, a), (9.0, a), (9.0, b), (-9.0, b)];
        r.ed.model.add_slab(&ddc_model::SlabSpec { level: r.ed.level, slab_type, offset, outer, holes: vec![] }).unwrap();
    }
    r.ed.reload().unwrap();
    r.with_scene();
    let at = r.view.e3.rect.unwrap().center();
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    for k in 1..=2 {
        wheel(&mut r, Unit::Line, egui::vec2(0.0, 1.0));
        idle(&mut r);
        idle(&mut r);
        let to = e + Vec3::new(0.0, 0.6, 0.17) * k as f32;
        assert!(r.view.camera.eye().distance(to) < 1e-2, "step {k}: {} instead of {to}", r.view.camera.eye());
    }
}

/// Without a floor the ground at the walker's feet is walked on: the eye keeps its height.
#[test]
fn a_double_click_beside_the_model_keeps_the_height_of_the_eye() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    walker(&mut r);
    let z = r.view.camera.eye().z;
    let at = r.screen(2.5, -0.5, f64::from(z) - 1.65);
    clicks(&mut r, at, 2);
    let e = r.view.camera.eye();
    assert!(e.distance(Vec3::new(2.5, -0.5, z)) < 0.05, "stands at {e}");
}

/// The wheel and two fingers are steps of a walker, wherever the cursor points; a flight still
/// goes to the cursor.
#[test]
fn the_wheel_and_two_fingers_are_steps_of_a_walker() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    walker(&mut r);
    let at = r.screen(2.8, 0.0, 0.2);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let e = r.view.camera.eye();
    wheel(&mut r, Unit::Line, egui::vec2(0.0, 1.0));
    assert!(r.view.camera.eye().distance(e + Vec3::new(0.0, 0.6, 0.0)) < 1e-3, "{e} to {}", r.view.camera.eye());
    wheel(&mut r, Unit::Line, egui::vec2(0.0, -1.0));
    assert!(r.view.camera.eye().distance(e) < 1e-3);
    wheel(&mut r, Unit::Point, egui::vec2(-10.0, 9.0));
    assert!(r.view.camera.eye().distance(e + Vec3::new(0.1, 0.09, 0.0)) < 1e-3, "{e} to {}", r.view.camera.eye());
    let e = r.view.camera.eye();
    r.view.nav.walk.as_mut().unwrap().fly = true;
    wheel(&mut r, Unit::Line, egui::vec2(0.0, 1.0));
    assert!(r.view.camera.eye().z < e.z - 1e-3, "a flight goes to the cursor");
}

/// A walk begun before the first picture of the model stays a walk, from where the model is
/// framed; a zoom to fit asked for later ends it.
#[test]
fn a_walk_begun_before_the_first_picture_goes_on() {
    let mut r = Rig::new(Scheme::Pro);
    r.ed.commit_walls(vec![(v2(0.0, 0.0), v2(3.0, 0.0))]);
    r.view.nav.toggle_walk(&mut r.view.camera);
    r.with_scene();
    assert!(r.view.nav.walk.is_some(), "the first fit ended the walk");
    let c = &r.view.camera;
    assert!(c.distance <= 1.0 && c.eye().distance(Vec3::new(1.5, 0.0, 1.5)) < 40.0, "{} m, eye {}", c.distance, c.eye());
    r.view.fit_asked();
    r.frame(vec![]);
    assert!(r.view.nav.walk.is_none() && r.view.camera.distance > 1.0);
    // also where the camera was a remembered one
    r.view.keep_camera();
    r.view.nav.toggle_walk(&mut r.view.camera);
    r.frame(vec![]);
    assert!(r.view.nav.walk.is_some());
    r.view.fit_asked();
    r.frame(vec![]);
    assert!(r.view.nav.walk.is_none() && r.view.camera.distance > 1.0, "a remembered camera");
}

/// After a walk the target is what one looks at: a pan, a turn and the wheel are in its scale.
#[test]
fn leaving_a_walk_aims_at_what_is_seen_and_keeps_the_picture() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    walker(&mut r);
    let (eye, mark) = (r.view.camera.eye(), r.screen(0.5, 0.0, 1.0));
    r.frame(vec![Rig::key(Key::Escape, true, Modifiers::NONE)]);
    r.frame(vec![]);
    assert!(r.view.nav.walk.is_none());
    let c = &r.view.camera;
    assert!((c.eye() - eye).length() < 1e-2, "the eye moved: {eye} to {}", c.eye());
    assert!((5.0..6.5).contains(&c.distance), "aims {} m ahead, the wall is 6 m away", c.distance);
    assert!(r.screen(0.5, 0.0, 1.0).distance(mark) < 1.0);
}

/// A parallel view started from a walk shows what the walker saw, not a hand's breadth of it.
#[test]
fn a_parallel_view_from_a_walk_shows_the_same_wall() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    walker(&mut r);
    let ends = |r: &Rig| r.screen(0.5, 0.0, 1.5).distance(r.screen(2.5, 0.0, 1.5));
    let before = ends(&r);
    crate::view3d::overlay::set_ortho(&mut r.view, &r.scene, true);
    r.frame(vec![]);
    assert!(r.view.camera.ortho && r.view.nav.walk.is_none());
    assert!((ends(&r) / before - 1.0).abs() < 0.1, "{before} px before, {} after", ends(&r));
    // and back again
    crate::view3d::overlay::set_ortho(&mut r.view, &r.scene, false);
    r.frame(vec![]);
    assert!((ends(&r) / before - 1.0).abs() < 0.1, "{before} px before, {} after", ends(&r));
}

/// To the parallel view and back between two walls: the wall at one's back takes no part.
#[test]
fn a_parallel_view_and_back_leaves_the_eye_between_the_walls() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let c = &mut r.view.camera;
    (c.yaw, c.pitch, c.distance) = (std::f32::consts::FRAC_PI_2, 0.0, 5.0);
    c.target = Vec3::new(1.5, 0.0, 1.5);
    r.frame(vec![]);
    r.view.nav.toggle_walk(&mut r.view.camera);
    r.frame(vec![]);
    let eye = r.view.camera.eye();
    for on in [true, false] {
        crate::view3d::overlay::set_ortho(&mut r.view, &r.scene, on);
        r.frame(vec![]);
        r.frame(vec![]);
    }
    assert!((r.view.camera.eye() - eye).length() < 1e-2, "the eye went from {eye} to {}", r.view.camera.eye());
}

/// The projection switched during a flight: the view is where the flight was going.
#[test]
fn a_projection_switch_ends_a_flight_at_its_goal() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let mut to = r.view.camera.pose();
    to.yaw += 1.0;
    r.view.nav.go(&r.view.camera, to);
    crate::view3d::overlay::set_ortho(&mut r.view, &r.scene, true);
    r.frame(vec![]);
    assert!((r.view.camera.yaw - to.yaw).abs() < 1e-3, "{} of {}", r.view.camera.yaw, to.yaw);
}

/// A parallel view zoomed in so far that its eye is between the walls shows the front wall; the
/// perspective after it stands before that wall.
#[test]
fn a_perspective_after_a_close_parallel_view_stands_before_the_front() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let c = &mut r.view.camera;
    (c.ortho, c.yaw, c.pitch, c.distance) = (true, -std::f32::consts::FRAC_PI_2, 0.0, 2.0);
    c.target = Vec3::new(1.5, 6.0, 1.5);
    r.frame(vec![]);
    crate::view3d::overlay::set_ortho(&mut r.view, &r.scene, false);
    r.frame(vec![]);
    let eye = r.view.camera.eye();
    assert!((-2.5..-1.5).contains(&eye.y), "the eye is at {eye}");
}

/// A quarter turn by the cube's arrows keeps the selection where it stands in the picture.
#[test]
fn an_arrow_of_the_cube_turns_around_the_selection() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    r.ed.selection = vec![Sel::Wall(a)];
    let c = &mut r.view.camera;
    (c.yaw, c.pitch) = (-std::f32::consts::FRAC_PI_2, 0.0);
    r.frame(vec![]);
    let c = crate::view3d::cube::center(r.view.e3.rect.unwrap());
    let (yaw, mark) = (r.cam().0, r.screen(1.5, 0.0, 1.5));
    // the arrows stand on the cube's axes outside its ring; nearer in, its edges turn by an eighth
    'found: for d in 64..74 {
        for dir in [egui::vec2(1.0, 0.0), egui::vec2(-1.0, 0.0)] {
            click_with(&mut r, c + dir * d as f32, Modifiers::NONE);
            for _ in 0..60 {
                r.frame(vec![]);
            }
            if changed(r.cam().0, yaw) {
                break 'found;
            }
        }
    }
    assert!(((r.cam().0 - yaw).abs() - std::f32::consts::FRAC_PI_2).abs() < 1e-2, "no quarter turn: {}", r.cam().0 - yaw);
    let now = r.screen(1.5, 0.0, 1.5);
    assert!(now.distance(mark) < 2.0, "the wall ran from {mark:?} to {now:?}");
}

/// 200 small orbits there and back, after zoom and pan and with a section box: the centre of the
/// turn stands still on the screen (half a pixel) and the camera ends where it was (1 cm, 0.001 rad).
#[test]
fn orbits_there_and_back_leave_the_camera_where_it_was() {
    for (ortho, picked) in [(false, true), (true, true), (false, false), (true, false)] {
        let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
        r.view.camera.ortho = ortho;
        if picked {
            r.ed.selection = vec![Sel::Wall(a)];
        } else {
            // the point under the pointer is the centre
            r.view.nav.center_orbit = Some(false);
        }
        r.frame(vec![]);
        wheel(&mut r, Unit::Line, egui::vec2(0.0, 2.0));
        let mid = r.screen(1.5, 0.0, 1.0);
        middle(&mut r, mid, STEP, |_| ());
        r.view.section_box = Some(ddc_render::Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(2.0, 9.0, 2.0) });
        idle(&mut r);
        let at = r.screen(0.4, 0.0, 0.7);
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![]);
        let (eye, yaw, pitch) = (r.view.camera.eye(), r.view.camera.yaw, r.view.camera.pitch);
        r.mods = Modifiers::SHIFT;
        let px = |r: &Rig, p: Vec3| r.screen(f64::from(p.x), f64::from(p.y), f64::from(p.z) - r.ed.elevation);
        let (mut centre, mut turned) = (None, 0.0f32);
        for k in 0..200 {
            let d = egui::Vec2::angled(k as f32) * 12.0;
            r.frame(vec![Rig::btn(at, PointerButton::Middle, true, r.mods)]);
            for to in [at + d, at] {
                r.frame(vec![Event::PointerMoved(to)]);
                let p = r.view.nav.pivot.expect("an orbit");
                let (p0, s0) = *centre.get_or_insert((p, px(&r, p)));
                assert!(p.distance(p0) < 0.02, "drag {k}: the centre went from {p0} to {p}");
                assert!(px(&r, p0).distance(s0) < 0.5, "drag {k}: {s0:?} to {:?}", px(&r, p0));
                turned = turned.max((r.view.camera.yaw - yaw).abs());
            }
            r.frame(vec![Rig::btn(at, PointerButton::Middle, false, r.mods)]);
        }
        let c = &r.view.camera;
        assert!(turned > 0.01, "nothing turned");
        assert!(c.eye().distance(eye) < 0.01, "ortho {ortho}, picked {picked}: {eye} to {}", c.eye());
        assert!((c.yaw - yaw).abs() < 1e-3 && (c.pitch - pitch).abs() < 1e-3);
    }
}

/// Tab takes the point of the pointer along with the highlight: paste and markup follow it.
#[test]
fn the_point_under_the_pointer_follows_tab() {
    let (mut r, a, b) = two_walls(Scheme::Pro, 8.0);
    let c = &mut r.view.camera;
    (c.yaw, c.pitch, c.distance, c.target) = (-std::f32::consts::FRAC_PI_2, 0.0, 25.0, Vec3::new(1.5, 0.0, 1.5));
    r.frame(vec![]);
    let at = r.screen(1.5, 0.0, 1.5);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let seen = |r: &Rig| (r.view.e3.hover.and_then(|t| t.sel()), r.view.e3.cursor_pt.expect("a point").y);
    let (s, y) = seen(&r);
    assert!(s == Some(Sel::Wall(a)) && y.abs() < 1.0, "{s:?} {y}");
    // the window routes the key here (`pre_input` is not part of the rig)
    r.view.e3.keys.push(crate::edit3d::Key3::Tab);
    r.frame(vec![]);
    r.frame(vec![]);
    let (s, y) = seen(&r);
    assert!(s == Some(Sel::Wall(b)) && (y - 8.0).abs() < 1.0, "{s:?} {y}");
}

/// Two fingers move the point under the pointer with them, however far the target is.
#[test]
fn two_fingers_move_the_point_under_the_pointer() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 8.0);
    let c = &mut r.view.camera;
    (c.yaw, c.pitch, c.distance) = (-std::f32::consts::FRAC_PI_2, 0.0, 60.0);
    // the eye is 6 m before the first wall, the target far behind it
    c.target = Vec3::new(1.5, 54.0, 1.5);
    r.frame(vec![]);
    let at = r.screen(1.5, -0.1, 1.5);
    r.frame(vec![Event::PointerMoved(at)]);
    idle(&mut r);
    for _ in 0..5 {
        wheel(&mut r, Unit::Point, egui::vec2(10.0, 7.0));
    }
    let now = r.screen(1.5, -0.1, 1.5);
    assert!((now - at - egui::vec2(50.0, 35.0)).length() < 3.0, "moved by {:?}", now - at);
}

/// Over a floor the highlight and the click take the same far wall beside the pointer, and Tab
/// goes on to the floor.
#[test]
fn hover_and_click_agree_on_a_thin_wall_before_a_floor() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 400.0);
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let slab_type = r.ed.model.add_slab_type("S far", &layer).unwrap();
    let outer = vec![(-90.0, -90.0), (90.0, -90.0), (90.0, 90.0), (-90.0, 90.0)];
    r.ed.model.add_slab(&ddc_model::SlabSpec { level: r.ed.level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    r.ed.reload().unwrap();
    r.with_scene();
    let c = &mut r.view.camera;
    (c.yaw, c.pitch, c.distance) = (-std::f32::consts::FRAC_PI_2, 1.2, 500.0);
    c.target = Vec3::new(1.5, 0.0, 0.0);
    r.frame(vec![]);
    let at = r.screen(1.5, 0.0, 0.0) + egui::vec2(0.0, 4.0);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let over = r.view.e3.hover.and_then(|t| t.sel());
    assert_eq!(over, Some(Sel::Wall(a)));
    click_with(&mut r, at, Modifiers::NONE);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)]);
}

/// A wall some pixels high is taken by a click just beside it, not by one farther off.
#[test]
fn a_far_small_wall_is_taken_beside_the_pointer() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 400.0);
    let c = &mut r.view.camera;
    (c.yaw, c.pitch, c.distance) = (-std::f32::consts::FRAC_PI_2, 0.0, 700.0);
    c.target = Vec3::new(1.5, 0.0, 1.5);
    r.frame(vec![]);
    let foot = r.screen(1.5, 0.0, 0.0);
    click_with(&mut r, foot + egui::vec2(0.0, 20.0), Modifiers::NONE);
    assert!(r.ed.selection.is_empty(), "{:?}", r.ed.selection);
    click_with(&mut r, foot + egui::vec2(0.0, 3.0), Modifiers::NONE);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)]);
}

/// Fit frames what the section box keeps, not the whole model.
#[test]
fn fit_frames_what_the_section_box_keeps() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 40.0);
    r.view.section_box = Some(ddc_render::Aabb { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(4.0, 1.0, 4.0) });
    r.view.refit();
    r.frame(vec![]);
    let c = &r.view.camera;
    assert!(c.target.y.abs() < 3.0 && c.distance < 25.0, "frames {} from {} m", c.target, c.distance);
}

/// A parallel view fitted to a small model shows the parts added far away later.
#[test]
fn a_parallel_view_shows_what_was_added_after_the_fit() {
    let (mut r, _, _) = two_walls(Scheme::Pro, 400.0);
    let c = &mut r.view.camera;
    (c.ortho, c.scene_radius, c.yaw, c.pitch) = (true, 3.0, std::f32::consts::FRAC_PI_2, 0.0);
    c.target = Vec3::new(1.5, 0.0, 1.0);
    r.frame(vec![]);
    let z = r.view.camera.project(Vec3::new(1.5, 400.0, 1.0), 1.6).z;
    assert!(z > 0.0 && z < 1.0, "the far wall is cut away: {z}");
}

/// A click on a handle of the section box is no click on the wall behind it.
#[test]
fn a_click_on_a_section_box_handle_selects_nothing() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    let z = r.ed.elevation as f32;
    r.view.section_box = Some(Aabb { min: Vec3::new(-0.5, -0.5, z - 0.2), max: Vec3::new(3.5, 0.5, z + 3.2) });
    idle(&mut r);
    // a handle stands on a free spot of its face: take one that is in front of the wall
    let on_wall: Vec<Pos2> = (2..=58)
        .flat_map(|i| (2..=58).map(move |k| (f64::from(i) * 0.05, f64::from(k) * 0.05)))
        .map(|(x, z)| r.screen(x, 0.0, z))
        .collect();
    let boxed = &r.view.boxed;
    let handle = boxed.placed.iter().map(|h| h.screen).find(|h| on_wall.iter().any(|p| p.distance(*h) < 6.0));
    let handle = handle.expect("no handle is in front of the wall");
    let beside = on_wall.iter().copied().filter(|p| !boxed.covers(*p)).min_by(|a, b| a.distance(handle).total_cmp(&b.distance(handle)));
    let beside = beside.expect("the handles hide the whole wall");
    click_with(&mut r, handle, Modifiers::NONE);
    assert!(r.ed.selection.is_empty(), "the handle let the click through");
    click_with(&mut r, beside, Modifiers::NONE);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)], "the wall is behind the handle");
}

/// Over a handle of the selection the view buttons and the wheel still belong to the view, and only
/// the left button pulls the handle.
#[test]
fn over_a_handle_the_view_moves_and_the_element_stays() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    r.ed.selection = vec![Sel::Wall(a)];
    r.view.e3.gizmo = true;
    idle(&mut r);
    let line = |r: &Rig| r.ed.walls.iter().find(|w| w.id == a).map(|w| format!("{:?}", (w.a, w.b))).unwrap();
    let (cam, stood) = (r.view.camera.clone(), line(&r));
    // on the upright arrow of the gizmo, clear of its other handles
    let spot = |r: &Rig| {
        let (o, up) = (r.screen(1.5, 0.0, 0.0), r.screen(1.5, 0.0, 1.0));
        o + (up - o).normalized() * 40.0
    };
    let at = spot(&r);
    let undo = r.ed.undo_depth();
    middle(&mut r, at, STEP, |r| assert!(r.view.e3.drag.is_none(), "the middle button pulled the handle"));
    assert!(r.view.camera.target.distance(cam.target) > 0.05, "no pan over the handle");

    r.view.camera = cam.clone();
    idle(&mut r);
    r.mods = Modifiers::SHIFT;
    middle(&mut r, at, STEP, |r| assert!(r.view.e3.drag.is_none(), "Shift + middle pulled the handle"));
    r.mods = Modifiers::NONE;
    assert!(changed(r.view.camera.yaw, cam.yaw), "no orbit over the handle");

    r.view.camera = cam.clone();
    idle(&mut r);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    wheel(&mut r, Unit::Line, egui::vec2(0.0, 1.0));
    assert!(r.view.camera.distance < cam.distance * 0.99, "no zoom over the handle");

    r.view.camera = cam.clone();
    idle(&mut r);
    r.frame(vec![Event::PointerMoved(at), Rig::key(Key::Space, true, Modifiers::NONE)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
    r.frame(vec![Event::PointerMoved(at + STEP * 0.5)]);
    r.frame(vec![Event::PointerMoved(at + STEP)]);
    assert!(r.view.e3.drag.is_none(), "Space + left pulled the handle");
    r.frame(vec![Rig::btn(at + STEP, PointerButton::Primary, false, Modifiers::NONE)]);
    r.frame(vec![Rig::key(Key::Space, false, Modifiers::NONE)]);
    assert!(r.view.camera.target.distance(cam.target) > 0.05, "no pan with Space over the handle");

    r.view.camera = cam.clone();
    idle(&mut r);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![Rig::btn(at, PointerButton::Secondary, true, Modifiers::NONE)]);
    r.frame(vec![Event::PointerMoved(at + STEP)]);
    assert!(r.view.e3.drag.is_none(), "the right button pulled the handle");
    r.frame(vec![Rig::btn(at + STEP, PointerButton::Secondary, false, Modifiers::NONE)]);
    r.frame(vec![]);
    assert_eq!((line(&r), r.ed.undo_depth()), (stood, undo), "the element moved");

    r.view.camera = cam.clone();
    // close to one wall: showing the model moves the eye well away
    (r.view.camera.target, r.view.camera.distance) = (Vec3::new(1.5, 0.0, 0.5), cam.distance * 0.2);
    idle(&mut r);
    let (near, near_at) = (r.view.camera.distance, spot(&r));
    r.frame(vec![Event::PointerMoved(near_at)]);
    for _ in 0..2 {
        r.frame(vec![Rig::btn(near_at, PointerButton::Middle, true, Modifiers::NONE)]);
        r.frame(vec![Rig::btn(near_at, PointerButton::Middle, false, Modifiers::NONE)]);
    }
    for _ in 0..90 {
        r.frame(vec![]);
    }
    assert!(r.view.camera.distance > near * 1.5, "a double middle click over the handle did not fit");

    // the same spot is a handle for the left button
    r.view.camera = cam;
    idle(&mut r);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![Rig::btn(at, PointerButton::Primary, true, Modifiers::NONE)]);
    r.frame(vec![Event::PointerMoved(at + STEP)]);
    assert!(matches!(r.view.e3.drag, Some(Drag3::Gizmo { .. })) && r.view.e3.body.is_none(), "the left button did not pull the handle");
}

/// The same over a grip and over a handle of the section box, also in the Classic scheme.
#[test]
fn over_a_grip_and_a_box_handle_the_middle_button_and_the_wheel_move_the_view() {
    for scheme in [Scheme::Pro, Scheme::Classic] {
        for boxed in [false, true] {
            let what = format!("{scheme:?}, {}", if boxed { "section box handle" } else { "grip" });
            let (mut r, a, _) = two_walls(scheme, 8.0);
            r.view.e3.gizmo = false;
            if boxed {
                let z = r.ed.elevation as f32;
                r.view.section_box = Some(Aabb { min: Vec3::new(-0.5, -0.5, z - 0.2), max: Vec3::new(3.5, 0.5, z + 3.2) });
            } else {
                r.ed.selection = vec![Sel::Wall(a)];
            }
            idle(&mut r);
            let at = if boxed {
                r.view.boxed.placed.first().expect("a handle is drawn").screen
            } else {
                let g = r.view.e3.grips(&r.ed);
                let p = g.first().expect("a selected wall has grips").pos;
                r.screen(f64::from(p.x), f64::from(p.y), f64::from(p.z))
            };
            let line = |r: &Rig| r.ed.walls.iter().find(|w| w.id == a).map(|w| format!("{:?}", (w.a, w.b))).unwrap();
            let (cam, stood, undo) = (r.view.camera.clone(), line(&r), r.ed.undo_depth());
            let cut = r.view.section_box.map(|b| (b.min, b.max));

            middle(&mut r, at, STEP, |r| {
                assert!(r.view.e3.drag.is_none() && r.view.boxed.active().is_none(), "{what}: the middle button pulled it");
            });
            let c = &r.view.camera;
            let went = c.target.distance(cam.target) > 0.05 || (c.yaw - cam.yaw).abs() > 0.01;
            assert!(went, "{what}: the middle button did not move the view");

            r.view.camera = cam.clone();
            idle(&mut r);
            r.frame(vec![Event::PointerMoved(at)]);
            r.frame(vec![]);
            wheel(&mut r, Unit::Line, egui::vec2(0.0, 1.0));
            idle(&mut r);
            assert!(r.view.camera.distance < cam.distance * 0.995, "{what}: the wheel did not zoom");
            assert_eq!((line(&r), r.ed.undo_depth()), (stood, undo), "{what}: the wall changed");
            assert_eq!(r.view.section_box.map(|b| (b.min, b.max)), cut, "{what}: the box changed");
        }
    }
}

/// The same over the arrow of a dimension label.
#[test]
fn over_a_dimension_arrow_the_middle_button_and_the_wheel_move_the_view() {
    const CAB: &str = "family Cab\ncategory furniture\nparam W length type 600mm\nparam H length instance 800mm\nextrude B rect(0mm, 0mm, W, 400mm) z(0mm, H)\ntype \"A\" W=600mm\n";
    for scheme in [Scheme::Pro, Scheme::Classic] {
        let mut r = Rig::new(scheme);
        r.ed.set_mode(Mode::Select);
        let family = r.ed.model.load_family(CAB).unwrap();
        let ctype = r.ed.model.comp_types(family).unwrap()[0].0;
        let id = r.ed.model.add_component(&ddc_model::CompSpec::at(r.ed.level, ctype, 1.0, 1.0)).unwrap();
        r.ed.reload().unwrap();
        r.with_scene();
        r.view.e3.gizmo = false;
        r.ed.selection = vec![Sel::Comp(id)];
        let end = web_time::Instant::now() + std::time::Duration::from_secs(60);
        while r.view.e3.comp_dims.dims.first_hit().is_none() {
            assert!(web_time::Instant::now() < end, "{scheme:?}: no dimension arrow");
            std::thread::sleep(std::time::Duration::from_millis(5));
            r.frame(vec![]);
        }
        idle(&mut r);
        let at = r.view.e3.comp_dims.dims.first_hit().expect("an arrow is drawn").center();
        let spec = |r: &Rig| {
            let c = r.ed.model.component(id).unwrap();
            format!("{:?}", (c.values, r.ed.model.comp_type_values(c.ctype).unwrap()))
        };
        let (cam, stood, undo) = (r.view.camera.clone(), spec(&r), r.ed.undo_depth());

        middle(&mut r, at, STEP, |r| assert!(!r.view.e3.comp_dims.dims.dragging(), "{scheme:?}: the middle button pulled it"));
        let c = &r.view.camera;
        let went = c.target.distance(cam.target) > 0.05 || (c.yaw - cam.yaw).abs() > 0.01;
        assert!(went, "{scheme:?}: the middle button did not move the view");

        r.view.camera = cam.clone();
        idle(&mut r);
        r.frame(vec![Event::PointerMoved(at)]);
        r.frame(vec![]);
        wheel(&mut r, Unit::Line, egui::vec2(0.0, 1.0));
        idle(&mut r);
        assert!(r.view.camera.distance < cam.distance * 0.995, "{scheme:?}: the wheel did not zoom");
        assert_eq!((spec(&r), r.ed.undo_depth()), (stood, undo), "{scheme:?}: the component changed");
    }
}

#[test]
fn alt_switches_object_snaps_off_in_3d_too() {
    let (mut r, ..) = two_walls(Scheme::Pro, 8.0);
    step_back(&mut r);
    r.view.e3.tool = Tool::Measure;
    let at = r.screen(3.0, 0.0, 0.0);
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    let kind = |r: &Rig| r.view.e3.snap.as_ref().map(|s| s.kind);
    assert!(kind(&r).is_some_and(|k| k != SnapKind::Plane), "{:?}", kind(&r));
    r.mods = Modifiers::ALT;
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![]);
    assert!(kind(&r).is_none_or(|k| k == SnapKind::Plane), "{:?}", kind(&r));
}
