// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The default mouse scheme in 3D, row by row, with real pointer events.
use super::*;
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

/// The other schemes keep their frame: the filter of the status bar does not hold for it.
#[test]
fn a_frame_of_the_other_schemes_takes_what_it_took() {
    let (mut r, a, _) = two_walls(Scheme::Game, 8.0);
    r.ed.pick_filter.off.insert("wall");
    let c = r.screen(1.5, 0.0, 1.5);
    let thin = egui::Rect::from_center_size(c, egui::vec2(16.0, 12.0));
    r.view.e3.tool = Tool::Box;
    frame_with(&mut r, thin.right_bottom(), thin.left_top(), Modifiers::NONE);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)]);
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

/// A click on a handle of the section box is no click on the wall behind it.
#[test]
fn a_click_on_a_section_box_handle_selects_nothing() {
    let (mut r, a, _) = two_walls(Scheme::Pro, 8.0);
    let z = r.ed.elevation as f32;
    r.view.section_box = Some(Aabb { min: Vec3::new(-0.5, -0.5, z - 0.2), max: Vec3::new(3.5, 0.5, z + 3.2) });
    idle(&mut r);
    let handle = r.screen(1.5, -0.5, 1.5);
    let beside = handle + egui::vec2(40.0, 0.0);
    click_with(&mut r, handle, Modifiers::NONE);
    assert!(r.ed.selection.is_empty(), "the handle let the click through");
    click_with(&mut r, beside, Modifiers::NONE);
    assert_eq!(r.ed.selection, vec![Sel::Wall(a)], "the wall is behind the handle");
}
