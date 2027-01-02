// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mouse schemes of the model views: which button selects, which navigates.
//!
//! Before this module the 3D view orbited on the plain left drag, the section and drawing
//! views panned on it, and a selection frame needed a tool: the left button both selected and
//! navigated. Map of the old behaviour (all `crate::`):
//! - 3D `viewport.rs` show: left drag orbits (tool captured: grab), middle or shift+left pans,
//!   wheel zooms to the cursor, double middle click fits. `nav_cursor::drag_of` names the icon.
//! - 3D `edit3d/mod.rs`: a selection frame only with the Box tool; a press on empty space orbits.
//! - plan `plan_view.rs`: left selects, frames and drags, middle pans, wheel zooms; no fit gesture.
//! - section `section_view.rs`, drawing `drafting_view.rs`: left drag on empty paper pans
//!   (collides with a frame), middle pans.
//! - sheet `sheet_view.rs`: middle pans, left pans only with the hand tool.
//!
//! The schemes: `Pro` (default): left only selects, frames and drags; middle pans; shift+middle
//! orbits; ctrl+middle zooms; wheel zooms to the cursor; double middle fits; the numbers are in
//! [`pro`]. `Game`: the same, and the right
//! button orbits, W A S D move the view while it is held, a weak perspective, and the walls
//! between the camera and the storey being looked at are hidden on screen only. `Classic`: the
//! old mapping, for people who want it back. Without a middle button: hold Space and drag to
//! pan (Space + Shift: orbit), or switch the left button to orbit or pan with the on-screen
//! buttons. Nothing here touches the model, printing or saved views.

use ddc_render::glam::Vec3;
use ddc_render::OrbitCamera;

/// The numbers of the default scheme, for 3D, plan, section, drawing and sheet alike.
pub mod pro {
    /// Turn of the view per pixel of an orbit drag, radians.
    pub const ORBIT_RAD_PER_PX: f32 = 0.008;
    /// Magnification of one wheel notch.
    pub const WHEEL_STEP: f32 = 1.1;
    /// Ctrl + middle drag: natural logarithm of the magnification per pixel up.
    pub const DRAG_ZOOM_PER_PX: f32 = 0.005;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scheme {
    #[default]
    Pro,
    Game,
    Classic,
}

impl Scheme {
    pub const ALL: [Scheme; 3] = [Scheme::Pro, Scheme::Game, Scheme::Classic];

    pub fn key(self) -> &'static str {
        match self {
            Scheme::Pro => "pro",
            Scheme::Game => "game",
            Scheme::Classic => "classic",
        }
    }

    pub fn parse(s: &str) -> Option<Scheme> {
        Self::ALL.into_iter().find(|k| k.key() == s.trim())
    }
}

/// Catalog key of the on-canvas hint for the scheme in use.
pub fn hint_key() -> &'static str {
    match current() {
        Scheme::Pro => "v3d.hint.nav_pro",
        Scheme::Game => "v3d.hint.nav_game",
        Scheme::Classic => "v3d.hint.nav",
    }
}

/// What the left button does while a sticky navigation button is on (touchpads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    Orbit,
    Pan,
}

/// The state of the schemes. A test thread has a state of its own (the tests run in parallel).
#[cfg(not(test))]
mod store {
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
    static SCHEME: AtomicU8 = AtomicU8::new(0);
    static SEEN: AtomicBool = AtomicBool::new(true);
    static EXISTING: AtomicBool = AtomicBool::new(false);
    static DIRTY: AtomicBool = AtomicBool::new(false);
    static CARD_OFF: AtomicBool = AtomicBool::new(false);
    static TOUCHPAD: AtomicBool = AtomicBool::new(false);
    pub fn touchpad() -> bool {
        TOUCHPAD.load(Relaxed)
    }
    pub fn set_touchpad(v: bool) {
        TOUCHPAD.store(v, Relaxed)
    }
    pub fn card_off() -> bool {
        CARD_OFF.load(Relaxed)
    }
    pub fn set_card_off(v: bool) {
        CARD_OFF.store(v, Relaxed)
    }
    pub fn scheme() -> u8 {
        SCHEME.load(Relaxed)
    }
    pub fn set_scheme(v: u8) {
        SCHEME.store(v, Relaxed)
    }
    pub fn seen() -> bool {
        SEEN.load(Relaxed)
    }
    pub fn set_seen(v: bool) {
        SEEN.store(v, Relaxed)
    }
    pub fn existing() -> bool {
        EXISTING.load(Relaxed)
    }
    pub fn set_existing(v: bool) {
        EXISTING.store(v, Relaxed)
    }
    pub fn take_dirty() -> bool {
        DIRTY.swap(false, Relaxed)
    }
    pub fn set_dirty() {
        DIRTY.store(true, Relaxed)
    }
}

#[cfg(test)]
mod store {
    use std::cell::Cell;
    thread_local! {
        static OFF: Cell<bool> = const { Cell::new(false) };
        static TOUCHPAD: Cell<bool> = const { Cell::new(false) };
    }
    pub fn touchpad() -> bool {
        TOUCHPAD.with(|c| c.get())
    }
    pub fn set_touchpad(v: bool) {
        TOUCHPAD.with(|c| c.set(v))
    }
    pub fn card_off() -> bool {
        OFF.with(|c| c.get())
    }
    pub fn set_card_off(v: bool) {
        OFF.with(|c| c.set(v))
    }
    thread_local! {
        static STATE: Cell<(u8, bool, bool, bool)> = const { Cell::new((0, true, false, false)) };
    }
    fn edit(f: impl FnOnce(&mut (u8, bool, bool, bool))) {
        STATE.with(|s| {
            let mut v = s.get();
            f(&mut v);
            s.set(v);
        })
    }
    pub fn scheme() -> u8 {
        STATE.with(|s| s.get().0)
    }
    pub fn set_scheme(v: u8) {
        edit(|s| s.0 = v)
    }
    pub fn seen() -> bool {
        STATE.with(|s| s.get().1)
    }
    pub fn set_seen(v: bool) {
        edit(|s| s.1 = v)
    }
    pub fn existing() -> bool {
        STATE.with(|s| s.get().2)
    }
    pub fn set_existing(v: bool) {
        edit(|s| s.2 = v)
    }
    pub fn take_dirty() -> bool {
        let d = STATE.with(|s| s.get().3);
        edit(|s| s.3 = false);
        d
    }
    pub fn set_dirty() {
        edit(|s| s.3 = true)
    }
}

pub fn current() -> Scheme {
    match store::scheme() {
        1 => Scheme::Game,
        2 => Scheme::Classic,
        _ => Scheme::Pro,
    }
}

/// The default scheme is in use.
pub fn is_pro() -> bool {
    current() == Scheme::Pro
}

/// Two fingers on a touchpad move the view, and so does a wheel. Windows and X11 report both alike,
/// so the person says it; elsewhere small scroll steps are known as a touchpad without it.
pub fn touchpad() -> bool {
    store::touchpad()
}

pub fn set_touchpad(on: bool) {
    store::set_touchpad(on);
}

/// Applied from the preferences (`Prefs::apply`) and by the first-start card.
pub fn set(s: Scheme) {
    store::set_scheme(s as u8);
}

/// The person has seen the first-start card or the note about the change.
pub fn seen() -> bool {
    store::seen()
}

/// This person used the program before the schemes: the card says what changed.
pub fn existing_user() -> bool {
    store::existing()
}

pub fn set_notice(seen: bool, existing: bool) {
    store::set_seen(seen);
    store::set_existing(existing);
}

/// The first-start screen of the way of working sets the scheme itself: with this on, the
/// first-start card of the mouse is not drawn. The note for people who used the program
/// before stays either way.
pub fn set_first_card_off(off: bool) {
    store::set_card_off(off);
}

pub fn first_card_off() -> bool {
    store::card_off()
}

/// The card changed a value that the preferences must keep.
pub fn choose(s: Scheme) {
    set(s);
    store::set_seen(true);
    store::set_dirty();
}

pub fn dismiss() {
    store::set_seen(true);
    store::set_dirty();
}

/// Once per frame: values changed on the canvas go to the preferences (and the file); values
/// changed in Settings come back to the state. True when the preferences were written.
pub fn sync_prefs(p: &mut crate::prefs::Prefs) -> bool {
    if store::take_dirty() {
        p.nav_scheme = current();
        p.nav_seen = seen();
        p.save();
        return true;
    }
    if p.nav_scheme != current() {
        set(p.nav_scheme);
    }
    if p.nav_seen != seen() {
        store::set_seen(p.nav_seen);
    }
    if p.nav_touchpad != touchpad() {
        set_touchpad(p.nav_touchpad);
    }
    false
}

/// A press-and-drag per button, as the view's response reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Down {
    pub primary: bool,
    pub middle: bool,
    pub secondary: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub shift: bool,
    pub ctrl: bool,
    /// Space is held: the key for a drag without a middle button.
    pub space: bool,
}

impl Keys {
    pub fn read(ui: &egui::Ui) -> Self {
        ui.input(|i| Keys { shift: i.modifiers.shift, ctrl: i.modifiers.command, space: i.key_down(egui::Key::Space) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    None,
    Orbit,
    Pan,
    /// The drag zooms at the pressed point: up is in.
    Zoom,
    /// The left button belongs to a tool or to a selection frame, not to the camera.
    Tool,
}

/// What a drag does in the 3D view. `capture`: a tool or a frame owns the left button.
pub fn gesture(s: Scheme, d: Down, k: Keys, capture: bool, hand: Option<Hand>) -> Gesture {
    if s == Scheme::Classic {
        // the old mapping, unchanged
        return if capture && !k.shift && d.primary {
            Gesture::Tool
        } else if d.middle || (k.shift && d.primary && !capture) {
            Gesture::Pan
        } else if d.primary && !capture {
            Gesture::Orbit
        } else {
            Gesture::None
        };
    }
    if d.middle {
        return match (k.shift, k.ctrl && s == Scheme::Pro) {
            (true, _) => Gesture::Orbit,
            (_, true) => Gesture::Zoom,
            _ => Gesture::Pan,
        };
    }
    if d.secondary && s == Scheme::Game {
        return if k.shift { Gesture::Pan } else { Gesture::Orbit };
    }
    if d.primary {
        if k.space {
            return if k.shift { Gesture::Orbit } else { Gesture::Pan };
        }
        if !capture {
            match hand {
                Some(Hand::Orbit) => return Gesture::Orbit,
                Some(Hand::Pan) => return Gesture::Pan,
                None => {}
            }
        }
        if capture {
            return Gesture::Tool;
        }
    }
    Gesture::None
}

/// The icon class of a gesture.
pub fn drag_of(g: Gesture) -> crate::nav_cursor::Drag {
    use crate::nav_cursor::Drag;
    match g {
        Gesture::Orbit => Drag::Orbit,
        Gesture::Pan => Drag::Pan,
        Gesture::Zoom => Drag::Zoom,
        Gesture::Tool => Drag::Tool,
        Gesture::None => Drag::None,
    }
}

/// The left button picks, frames and drags (anything but the classic scheme) and no sticky
/// navigation button or key takes it.
pub fn left_selects(hand: Option<Hand>, space: bool) -> bool {
    current() != Scheme::Classic && hand.is_none() && !space
}

/// Panning of a 2D view (plan, section, drawing, sheet): middle drag; Space + left drag for
/// mice without a middle button; in the classic scheme also what the view panned with before
/// (`old_left`: the left drag on empty paper that is not a frame).
pub fn pans_2d(resp: &egui::Response, ui: &egui::Ui, old_left: bool) -> bool {
    pans_2d_of(
        current(),
        resp.dragged_by(egui::PointerButton::Middle) && zoom_drag(resp, ui).is_none(),
        resp.dragged_by(egui::PointerButton::Primary),
        Keys::read(ui).space,
        old_left,
    )
}

pub fn pans_2d_of(s: Scheme, middle: bool, primary: bool, space: bool, old_left: bool) -> bool {
    middle || (primary && space) || (s == Scheme::Classic && old_left)
}

/// The canvas response with what its handles must not take: a drag that moves the view, a right
/// drag, a double middle click and the wheel. Call it before the handles are drawn, so that a
/// handle under the pointer never sees such a drag start.
pub fn over_handles(ui: &egui::Ui, resp: egui::Response) -> egui::Response {
    use egui::{response::Flags, PointerButton as B};
    let ctx = ui.ctx();
    let mut resp = resp;
    let (starts, down, wheel) = ctx.input(|i| {
        let p = &i.pointer;
        let space = current() != Scheme::Classic && i.key_down(egui::Key::Space);
        let nav = p.button_pressed(B::Middle) || p.button_pressed(B::Secondary);
        let left = p.button_pressed(B::Primary) && space;
        // a handle already pulled by the left button keeps its drag
        (left || (nav && !p.primary_down()), p.any_down(), crate::nav_cursor::wheel_moved(i))
    });
    let over = |r: &egui::Response| r.enabled() && ui.rect_contains_pointer(r.rect);
    if starts && !resp.is_pointer_button_down_on() && over(&resp) {
        ctx.set_dragged_id(resp.id);
        resp = ctx.read_response(resp.id).unwrap_or(resp);
    }
    if resp.drag_stopped() && ctx.input(|i| i.pointer.button_clicked(B::Middle)) {
        resp.flags.insert(Flags::CLICKED);
    }
    if wheel && !down && !resp.hovered() && over(&resp) {
        resp.flags.insert(Flags::HOVERED | Flags::CONTAINS_POINTER);
    }
    resp
}

/// Pointer travel of this frame of a camera drag. The travel before the press counted as a drag is
/// in the first frame, so the pressed point stays under the pointer.
pub fn nav_delta(resp: &egui::Response, ui: &egui::Ui) -> egui::Vec2 {
    if is_pro() && resp.drag_started() {
        let from = ui.input(|i| i.pointer.press_origin());
        if let (Some(p), Some(o)) = (resp.interact_pointer_pos(), from) {
            return p - o;
        }
    }
    resp.drag_delta()
}

/// Magnification of a zoom drag of `dy` pixels (down is positive).
pub fn drag_zoom(dy: f32) -> f32 {
    (-dy * pro::DRAG_ZOOM_PER_PX).exp()
}

/// Ctrl + middle drag in a 2D view: the magnification of this frame and the pressed point.
pub fn zoom_drag(resp: &egui::Response, ui: &egui::Ui) -> Option<(f32, egui::Pos2)> {
    let d = Down { middle: resp.dragged_by(egui::PointerButton::Middle), ..Default::default() };
    if gesture(current(), d, Keys::read(ui), false, None) != Gesture::Zoom {
        return None;
    }
    let at = ui.input(|i| i.pointer.press_origin())?;
    Some((drag_zoom(nav_delta(resp, ui).y), at))
}

/// Space pressed and let go with no mouse button down in between: a tap (the palette), not the
/// key of a pan drag. Call once per frame.
pub fn space_taps(ctx: &egui::Context) -> bool {
    tap_of(ctx, egui::Id::new("nav.space_used"))
}

fn tap_of(ctx: &egui::Context, id: egui::Id) -> bool {
    // one lock at a time: `data` inside `input` would wait for itself for ever
    let before = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let (used, held, released) = ctx.input(|i| {
        let released = i.key_released(egui::Key::Space) && i.modifiers.is_none();
        (before || i.pointer.any_down(), i.key_down(egui::Key::Space), released)
    });
    ctx.data_mut(|d| d.insert_temp(id, held && used));
    released && !used
}

/// A tap of Space for the tool of view `who`. The tap is used up: another view open beside it does
/// not act on it too. Call once per frame.
pub fn take_space_tap(ctx: &egui::Context, who: &str) -> bool {
    let tap = tap_of(ctx, egui::Id::new(("nav.space_used", who)));
    if tap {
        let up = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Space, pressed: false, .. });
        ctx.input_mut(|i| i.events.retain(|e| !up(e)));
    }
    tap
}

/// A press that starts a pan or orbit by key must not also start a frame or a drag.
pub fn key_nav(ui: &egui::Ui) -> bool {
    Keys::read(ui).space
}

// ---- game scheme: lens, keyboard, walls between the camera and the interior ----

/// Vertical field of view of the game scheme: a weak perspective.
pub const GAME_FOV: f32 = 20.0 * std::f32::consts::PI / 180.0;

/// Moves the camera along its view line so the target keeps its size while the lens changes.
pub fn dolly_to_fov(cam: &mut OrbitCamera, fov: f32) {
    let (a, b) = ((cam.fov_y * 0.5).tan(), (fov * 0.5).tan());
    if a > 1e-4 && b > 1e-4 {
        cam.distance = (cam.distance * a / b).clamp(0.05, 1.0e6);
        cam.fov_y = fov;
    }
}

/// Weak perspective in the game scheme, the person's own lens otherwise. `saved` keeps the lens
/// to go back to. The camera is changed, not the model: saved views keep their own pose.
pub fn apply_lens(cam: &mut OrbitCamera, saved: &mut Option<f32>, s: Scheme) {
    if s == Scheme::Game && !cam.ortho {
        if saved.is_none() {
            *saved = Some(cam.fov_y);
        }
        if (cam.fov_y - GAME_FOV).abs() > 1e-4 {
            dolly_to_fov(cam, GAME_FOV);
        }
    } else if let Some(f) = saved.take() {
        if !cam.ortho && (cam.fov_y - GAME_FOV).abs() < 1e-3 {
            dolly_to_fov(cam, f);
        }
    }
}

/// Keyboard move of the game scheme: `(forward, right, up)` each -1..1.
pub fn move_axes(
    i: &egui::InputState,
    placed: &std::collections::HashSet<egui::Key>,
    with_letters: bool,
) -> (f32, f32, f32) {
    use egui::Key::*;
    let arrow = |a: egui::Key| f32::from(u8::from(i.key_down(a)));
    let letter = |a: egui::Key| f32::from(u8::from(with_letters && placed.contains(&a)));
    let fwd = arrow(ArrowUp) - arrow(ArrowDown) + letter(W) - letter(S);
    let right = arrow(ArrowRight) - arrow(ArrowLeft) + letter(D) - letter(A);
    let up = letter(E) - letter(Q);
    (fwd.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0), up.clamp(-1.0, 1.0))
}

/// Moves the view point over the ground along the looking direction; `fast` is three times quicker.
pub fn step_target(cam: &mut OrbitCamera, axes: (f32, f32, f32), dt: f32, fast: bool) {
    let flat = |v: Vec3| Vec3::new(v.x, v.y, 0.0).normalize_or_zero();
    let fwd = flat(-cam.back());
    let right = flat(cam.right_axis());
    let speed = cam.distance.max(0.5) * 0.6 * if fast { 3.0 } else { 1.0 };
    cam.target += (fwd * axes.0 + right * axes.1 + Vec3::Z * axes.2) * speed * dt.clamp(0.0, 0.1);
}

/// A wall of the storey in plan: id and the two end points of its axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub id: i64,
    pub a: [f64; 2],
    pub b: [f64; 2],
}

/// Looking down this steeply nothing stands between the camera and the interior.
pub const STEEP: f32 = 0.95;

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn segments_meet(p: [f64; 2], q: [f64; 2], r: [f64; 2], s: [f64; 2]) -> bool {
    let (d1, d2) = (cross(p, q, r), cross(p, q, s));
    let (d3, d4) = (cross(r, s, p), cross(r, s, q));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn inside(t: [[f64; 2]; 3], p: [f64; 2]) -> bool {
    let s = [cross(t[0], t[1], p), cross(t[1], t[2], p), cross(t[2], t[0], p)];
    s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)
}

/// Walls standing in the way of the view: those that touch the wedge from the eye to the
/// looking point, `half` metres wide there. Walls beyond the looking point (the far ones) and
/// those beside the wedge stay. Pure plan geometry on screen: the model is not changed.
pub fn near_walls(eye: [f64; 2], at: [f64; 2], half: f64, pitch: f32, walls: &[Seg]) -> Vec<i64> {
    let (dx, dy) = (at[0] - eye[0], at[1] - eye[1]);
    let len = dx.hypot(dy);
    if pitch >= STEEP || len < 1e-6 || !half.is_finite() || half <= 0.0 {
        return Vec::new();
    }
    let n = [-dy / len * half, dx / len * half];
    let (p1, p2) = ([at[0] + n[0], at[1] + n[1]], [at[0] - n[0], at[1] - n[1]]);
    let tri = [eye, p1, p2];
    walls
        .iter()
        .filter(|w| {
            inside(tri, w.a)
                || inside(tri, w.b)
                || segments_meet(w.a, w.b, eye, p1)
                || segments_meet(w.a, w.b, eye, p2)
                || segments_meet(w.a, w.b, p1, p2)
        })
        .filter(|w| {
            // the part of the wall that lies beyond the looking point is a far wall: keep it
            let side = |p: [f64; 2]| (p[0] - at[0]) * dx + (p[1] - at[1]) * dy;
            side(w.a) < 0.0 || side(w.b) < 0.0
        })
        .map(|w| w.id)
        .collect()
}

#[cfg(test)]
#[path = "nav_scheme_tests.rs"]
mod tests;
