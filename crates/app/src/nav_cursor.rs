// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pointer icons of the navigation drags: 3D orbit and pan, view cube faces and the family
//! canvas (reference planes, pan). Pure tables; callers set the icon only when one is returned.

use egui::CursorIcon;

/// What the primary or middle button is doing in a model viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    None,
    Orbit,
    Pan,
    Zoom,
    /// A tool owns the drag and sets its own icon.
    Tool,
}

/// Which drag a pointer press starts in the 3D view: middle button or shift+primary pans,
/// primary orbits, unless a tool captured the pointer.
pub fn drag_of(
    dragged_primary: bool,
    dragged_middle: bool,
    shift: bool,
    capture: bool,
) -> Drag {
    if capture && !shift && dragged_primary {
        Drag::Tool
    } else if dragged_middle || (shift && dragged_primary && !capture) {
        Drag::Pan
    } else if dragged_primary && !capture {
        Drag::Orbit
    } else {
        Drag::None
    }
}

/// Icon of the 3D view: Grabbing while panning, Move while orbiting, Grab when shift readies a
/// pan, PointingHand over a view cube face. `None` keeps whatever the tool or panel set.
pub fn cursor_for(drag: Drag, shift: bool, capture: bool, over_cube: bool) -> Option<CursorIcon> {
    match drag {
        Drag::Pan => Some(CursorIcon::Grabbing),
        Drag::Orbit => Some(CursorIcon::Move),
        Drag::Zoom => Some(CursorIcon::ZoomIn),
        Drag::Tool => None,
        Drag::None if over_cube => Some(CursorIcon::PointingHand),
        Drag::None if shift && !capture => Some(CursorIcon::Grab),
        Drag::None => None,
    }
}

/// Family canvas reference plane: a vertical line (`x` plane) slides sideways, a horizontal
/// one up and down.
pub fn plane_cursor(x_plane: bool) -> CursorIcon {
    if x_plane {
        CursorIcon::ResizeHorizontal
    } else {
        CursorIcon::ResizeVertical
    }
}

/// Family canvas: panning with the middle button wins, then a plane under or in the drag.
pub fn canvas_cursor(panning: bool, plane: Option<bool>) -> Option<CursorIcon> {
    if panning {
        Some(CursorIcon::Grabbing)
    } else {
        plane.map(plane_cursor)
    }
}

/// Wheel input of a viewport frame: `pan` in points (touchpad two-finger scroll, content follows
/// the fingers), `zoom` as a magnification factor, >1 zooms in (mouse wheel notches or pinch), and
/// `turn` in points (two fingers with Alt), a turn of the 3D view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelNav {
    pub pan: egui::Vec2,
    pub zoom: f32,
    pub turn: egui::Vec2,
}

impl Default for WheelNav {
    fn default() -> Self {
        WheelNav { pan: egui::Vec2::ZERO, zoom: 1.0, turn: egui::Vec2::ZERO }
    }
}

/// Splits scroll and pinch: a real wheel (line/page units) or ctrl+scroll zooms, a pixel-unit
/// scroll (touchpad) pans, and `pinch` always zooms.
pub fn wheel_nav(touchpad: bool, scroll: egui::Vec2, pinch: f32) -> WheelNav {
    if touchpad {
        WheelNav { pan: scroll, zoom: pinch, ..Default::default() }
    } else {
        WheelNav { zoom: (scroll.y * 0.0025).exp() * pinch, ..Default::default() }
    }
}

/// This frame's scroll came from a touchpad: point-unit wheel events without ctrl (ctrl+scroll
/// is egui's pinch emulation).
pub fn touchpad_scroll(i: &egui::InputState) -> bool {
    !i.modifiers.command
        && i.events.iter().any(|e| {
            matches!(e, egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } if !notch(*delta))
        })
}

/// A browser reports a mouse wheel in pixels too (Chrome: whole multiples of 100 or 120 per
/// notch, vertical only); a touchpad sends small, uneven steps.
fn notch(d: egui::Vec2) -> bool {
    notch_px(d).is_some()
}

/// Pixels per notch of such a wheel; `None` for a touchpad.
fn notch_px(d: egui::Vec2) -> Option<f32> {
    let y = d.y.abs();
    let whole = |u: f32| d.x == 0.0 && y >= 100.0 && (y / u - (y / u).round()).abs() * u < 0.01;
    match (whole(100.0), whole(120.0)) {
        // 600 is five notches of one wheel and six of another
        (true, true) => Some(WHEEL_PX.get()),
        (false, false) => None,
        (hundred, _) => {
            WHEEL_PX.set(if hundred { 100.0 } else { 120.0 });
            Some(WHEEL_PX.get())
        }
    }
}

thread_local! {
    /// Pixels per notch of the wheel in use, as its last clear event told.
    static WHEEL_PX: std::cell::Cell<f32> = const { std::cell::Cell::new(100.0) };
}

/// Notches of a wheel event; `None` for a touchpad. A desktop window counts a notch as one line, a
/// browser that reports lines (Firefox) as three, never as less than one step.
fn notches(unit: egui::MouseWheelUnit, d: egui::Vec2, web: bool) -> Option<f32> {
    match unit {
        egui::MouseWheelUnit::Point => notch_px(d).map(|u| d.y / u),
        egui::MouseWheelUnit::Line if web && d.y != 0.0 => Some((d.y.abs() / 3.0).round().max(1.0).copysign(d.y)),
        _ => Some(d.y),
    }
}

/// Scroll points of one line, for a touchpad that reports lines.
const LINE_PT: f32 = 40.0;

/// Two fingers move the view: the default scheme sees them where the system tells a touchpad from
/// a wheel, every scheme does when the person says that this is a touchpad.
fn reads_fingers() -> bool {
    crate::nav_scheme::is_pro() || crate::nav_scheme::touchpad()
}

/// The wheel of the default scheme, from the events of this frame and not from egui's smoothed
/// scroll: every notch is one step at once, with Ctrl too. A touchpad scroll pans, a pinch (a
/// small scroll with Ctrl) zooms finely. Shift turns the scroll sideways, as egui does. With the
/// touchpad setting there are no notches, and Alt turns.
fn pro_wheel(i: &egui::InputState) -> WheelNav {
    let n = wheel_events(&i.events, crate::nav_scheme::touchpad(), crate::nav_keys::pinch::marked);
    WheelNav { zoom: n.zoom * i.multi_touch().map_or(1.0, |m| m.zoom_delta), ..n }
}

/// `mark(k, n)`: the system calls wheel event `k` of `n` a pinch.
fn wheel_events(events: &[egui::Event], pad: bool, mark: impl Fn(usize, usize) -> bool) -> WheelNav {
    let mut n = WheelNav::default();
    let all = events.iter().filter(|e| matches!(e, egui::Event::MouseWheel { .. })).count();
    let mut k = 0;
    for e in events {
        match e {
            egui::Event::Zoom(z) => n.zoom *= z,
            egui::Event::MouseWheel { unit, delta, modifiers } => {
                let steps = notches(*unit, *delta, cfg!(target_arch = "wasm32")).filter(|_| !pad);
                let delta = if *unit == egui::MouseWheelUnit::Point { *delta } else { *delta * LINE_PT };
                let pinch = modifiers.command || (pad && mark(k, all));
                k += 1;
                match steps {
                    Some(s) if modifiers.command || !modifiers.shift => n.zoom *= crate::nav_scheme::pro::WHEEL_STEP.powf(s),
                    Some(_) => {}
                    None if pinch => n.zoom *= (delta.y / 200.0).exp(),
                    None if pad && modifiers.alt => n.turn += delta,
                    None if modifiers.shift => n.pan.x += delta.x + delta.y,
                    None => n.pan += delta,
                }
            }
            _ => {}
        }
    }
    n
}

/// The wheel moved in this frame.
pub fn wheel_moved(i: &egui::InputState) -> bool {
    if reads_fingers() {
        pro_wheel(i) != WheelNav::default()
    } else {
        i.smooth_scroll_delta.y != 0.0
    }
}

/// Camera input of a 2D view in this frame: `pan` in points (the drawing follows), then `zoom`
/// about the screen point `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nav2 {
    pub pan: egui::Vec2,
    pub zoom: f32,
    pub at: egui::Pos2,
}

/// Drags, wheel and zoom keys of a 2D view. `old_left` as in `nav_scheme::pans_2d`; `old_wheel` is the wheel
/// of the view in the other schemes.
pub fn nav_2d(
    resp: &egui::Response,
    ui: &egui::Ui,
    old_left: bool,
    old_wheel: impl FnOnce(&egui::InputState) -> WheelNav,
) -> Nav2 {
    let mut n = Nav2 { pan: egui::Vec2::ZERO, zoom: 1.0, at: resp.rect.center() };
    if let Some((zoom, at)) = crate::nav_scheme::zoom_drag(resp, ui) {
        (n.zoom, n.at) = (zoom, at);
    } else if crate::nav_scheme::pans_2d(resp, ui, old_left) {
        n.pan = crate::nav_scheme::nav_delta(resp, ui);
    }
    if let Some(h) = resp.hover_pos() {
        let w = ui.input(|i| if reads_fingers() { pro_wheel(i) } else { old_wheel(i) });
        n.pan += w.pan + w.turn;
        if w.zoom != 1.0 {
            (n.zoom, n.at) = (w.zoom, h);
        }
    }
    if let Some((k, centre)) = crate::nav_keys::take(ui.ctx(), resp) {
        n.zoom *= crate::nav_scheme::pro::WHEEL_STEP.powf(k);
        n.at = resp.hover_pos().filter(|_| !centre).unwrap_or(resp.rect.center());
    }
    n
}

/// The smoothed vertical scroll as a zoom, `k` per point.
pub fn scroll_zoom(k: f32) -> impl FnOnce(&egui::InputState) -> WheelNav {
    move |i| {
        // in the page two fingers arrive as a small pixel scroll and a pinch: they move and zoom
        if crate::web_files::in_browser() {
            let n = wheel_nav(touchpad_scroll(i), i.smooth_scroll_delta, i.zoom_delta());
            if n.pan != egui::Vec2::ZERO || i.zoom_delta() != 1.0 {
                return n;
            }
        }
        WheelNav { zoom: (i.smooth_scroll_delta.y * k).exp(), ..Default::default() }
    }
}

impl Nav2 {
    /// The new centre and scale (points per unit, kept in `range`) of a view with y up whose
    /// centre is drawn at `mid`.
    pub fn apply(&self, c: ddc_geom::V2, scale: f64, mid: egui::Pos2, range: (f64, f64)) -> (ddc_geom::V2, f64) {
        let v2 = ddc_geom::v2;
        let c = c - v2(f64::from(self.pan.x) / scale, -f64::from(self.pan.y) / scale);
        if self.zoom == 1.0 {
            return (c, scale);
        }
        let next = (scale * f64::from(self.zoom)).clamp(range.0, range.1);
        let arm = v2(f64::from(self.at.x - mid.x) / scale, -f64::from(self.at.y - mid.y) / scale);
        (c + arm * (1.0 - scale / next), next)
    }
}

/// Browser canvas: the backing store that egui's pointer and layout maths assume, `css * dpr`
/// pixels (the pointer arrives in CSS pixels, the layout in `canvas px / dpr` points). A browser
/// that reports the wrong box leaves it at the CSS size: the model then draws at the wrong scale and
/// the cursor ray misses the point under it. `Some(size)` when `have` must be set to `size`;
/// a pixel of rounding is no mismatch.
pub fn backing_px(css: (f64, f64), dpr: f64, have: (u32, u32)) -> Option<(u32, u32)> {
    if !(css.0 >= 1.0 && css.1 >= 1.0 && dpr.is_finite() && dpr > 0.0) {
        return None;
    }
    let want = ((css.0 * dpr).round(), (css.1 * dpr).round());
    let off = |w: f64, h: u32| (w - f64::from(h)).abs() > 2.0_f64.max(w * 0.02);
    (off(want.0, have.0) || off(want.1, have.1)).then_some((want.0 as u32, want.1 as u32))
}

/// This frame's wheel input of a 2D view: nothing turns there, two fingers with Alt pan too.
pub fn read_wheel_nav(i: &egui::InputState) -> WheelNav {
    let n = read_wheel_3d(i);
    WheelNav { pan: n.pan + n.turn, turn: egui::Vec2::ZERO, ..n }
}

/// This frame's wheel input of the 3D view.
pub fn read_wheel_3d(i: &egui::InputState) -> WheelNav {
    if reads_fingers() {
        return pro_wheel(i);
    }
    wheel_nav(touchpad_scroll(i), i.smooth_scroll_delta, i.zoom_delta())
}

#[cfg(test)]
mod tests {
    use super::*;
    use CursorIcon as C;

    #[test]
    fn drag_kinds_follow_buttons_and_capture() {
        assert_eq!(drag_of(true, false, false, false), Drag::Orbit);
        assert_eq!(drag_of(true, false, true, false), Drag::Pan);
        assert_eq!(drag_of(false, true, false, false), Drag::Pan);
        assert_eq!(drag_of(true, false, false, true), Drag::Tool);
        assert_eq!(drag_of(true, false, true, true), Drag::None);
        assert_eq!(drag_of(false, false, false, false), Drag::None);
    }

    #[test]
    fn a_notch_is_one_step_in_every_unit() {
        use egui::{vec2, MouseWheelUnit as U};
        for (unit, y, web, want) in [
            (U::Line, 1.0, false, Some(1.0)),
            (U::Line, -3.0, false, Some(-3.0)),
            (U::Line, 3.0, true, Some(1.0)),
            (U::Line, -6.0, true, Some(-2.0)),
            (U::Line, 1.0, true, Some(1.0)),
            (U::Line, 0.0, true, Some(0.0)),
            (U::Page, -1.0, true, Some(-1.0)),
            (U::Point, 120.0, true, Some(1.0)),
            (U::Point, 7.5, true, None),
        ] {
            assert_eq!(notches(unit, vec2(0.0, y), web), want, "{unit:?} {y} web {web}");
        }
    }

    #[test]
    fn view_cursor_table() {
        assert_eq!(cursor_for(Drag::Orbit, false, false, false), Some(C::Move));
        assert_eq!(cursor_for(Drag::Pan, false, false, false), Some(C::Grabbing));
        assert_eq!(cursor_for(Drag::Tool, false, true, false), None);
        assert_eq!(cursor_for(Drag::None, false, false, true), Some(C::PointingHand));
        assert_eq!(cursor_for(Drag::None, true, false, false), Some(C::Grab));
        // a tool owning the pointer keeps its own icon; shift does not promise a pan there
        assert_eq!(cursor_for(Drag::None, true, true, false), None);
        assert_eq!(cursor_for(Drag::None, false, false, false), None);
        // the cube stays a button while a drag runs elsewhere
        assert_eq!(cursor_for(Drag::Orbit, false, false, true), Some(C::Move));
    }

    #[test]
    fn family_canvas_table() {
        assert_eq!(canvas_cursor(false, Some(true)), Some(C::ResizeHorizontal));
        assert_eq!(canvas_cursor(false, Some(false)), Some(C::ResizeVertical));
        assert_eq!(canvas_cursor(true, Some(true)), Some(C::Grabbing));
        assert_eq!(canvas_cursor(false, None), None);
    }

    fn nav_of(unit: egui::MouseWheelUnit, ctrl: bool, pinch: Option<f32>) -> WheelNav {
        let ctx = egui::Context::default();
        let mods = if ctrl { egui::Modifiers::COMMAND } else { egui::Modifiers::NONE };
        let mut events = vec![egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, 40.0),
            modifiers: mods,
        }];
        if let Some(z) = pinch {
            events.push(egui::Event::Zoom(z));
        }
        let raw = egui::RawInput { events, modifiers: mods, ..Default::default() };
        let mut out = None;
        let _ = ctx.run(raw, |ctx| out = Some(ctx.input(read_wheel_nav)));
        out.unwrap()
    }

    #[test]
    fn touchpad_scroll_pans_and_pinch_zooms() {
        let n = nav_of(egui::MouseWheelUnit::Point, false, None);
        assert!(n.pan.y != 0.0 && n.zoom == 1.0, "{n:?}");
        let n = nav_of(egui::MouseWheelUnit::Point, false, Some(1.5));
        assert!(n.zoom > 1.4 && n.pan.y != 0.0, "{n:?}");
    }

    /// Two gestures in one slow frame: each event is read by its own mark.
    #[test]
    fn a_scroll_and_a_pinch_in_one_frame_stay_apart() {
        let ev = |y: f32| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, y),
            modifiers: egui::Modifiers::NONE,
        };
        let events = [ev(0.5), ev(0.25)];
        let n = wheel_events(&events, true, |k, all| (k, all) == (1, 2));
        assert_eq!(n.pan, egui::vec2(0.0, 0.5 * LINE_PT));
        assert!((n.zoom - (0.25 * LINE_PT / 200.0).exp()).abs() < 1e-6, "{n:?}");
        let n = wheel_events(&events, false, |_, _| true);
        assert!(n.pan == egui::Vec2::ZERO && n.zoom > 1.0, "a wheel has no marks: {n:?}");
    }

    /// A busy page gets several notches in one event.
    #[test]
    fn six_merged_notches_of_a_browser_wheel_are_six() {
        let n = |y: f32| notches(egui::MouseWheelUnit::Point, egui::vec2(0.0, y), true);
        assert_eq!(n(600.0), Some(6.0), "before the wheel is known");
        assert_eq!((n(120.0), n(600.0), n(-1200.0)), (Some(1.0), Some(5.0), Some(-10.0)));
        assert_eq!((n(-100.0), n(600.0), n(-1200.0)), (Some(-1.0), Some(6.0), Some(-12.0)));
        assert_eq!((n(240.0), n(300.0), n(601.0)), (Some(2.0), Some(3.0), None));
    }

    #[test]
    fn a_browser_wheel_notch_in_pixels_zooms_and_a_small_step_pans() {
        let nav = |dy: f32, dx: f32| {
            let ctx = egui::Context::default();
            let events = vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(dx, dy),
                modifiers: egui::Modifiers::NONE,
            }];
            let mut out = None;
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |c| out = Some(c.input(read_wheel_nav)));
            out.unwrap()
        };
        for dy in [100.0, -100.0, 120.0, 300.0] {
            let n = nav(dy, 0.0);
            assert!(n.pan == egui::Vec2::ZERO && n.zoom != 1.0, "{dy}: {n:?}");
        }
        for (dy, dx) in [(4.0, 0.0), (37.0, 0.0), (100.0, 3.0), (101.5, 0.0)] {
            let n = nav(dy, dx);
            assert!(n.pan != egui::Vec2::ZERO && n.zoom == 1.0, "{dy}/{dx}: {n:?}");
        }
    }

    /// A 2D canvas of 800 x 600 at 50 px per unit driven by real events: (centre, scale).
    fn canvas(s: crate::nav_scheme::Scheme, frames: Vec<(egui::Modifiers, Vec<egui::Event>)>) -> (ddc_geom::V2, f64) {
        crate::nav_scheme::set(s);
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut v = (ddc_geom::v2(0.0, 0.0), 50.0);
        for (modifiers, events) in frames {
            let raw = egui::RawInput { screen_rect: Some(rect), modifiers, events, ..Default::default() };
            let _ = ctx.run(raw, |c| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(c, |ui| {
                    let r = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                    v = nav_2d(&r, ui, false, scroll_zoom(0.0025)).apply(v.0, v.1, rect.center(), (4.0, 3000.0));
                });
            });
        }
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
        v
    }

    fn drag_frames(m: egui::Modifiers, a: egui::Pos2, d: egui::Vec2) -> Vec<(egui::Modifiers, Vec<egui::Event>)> {
        let btn = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: m };
        let mut f = vec![(m, vec![egui::Event::PointerMoved(a)]), (m, vec![]), (m, vec![btn(a, true)])];
        f.extend([0.02, 0.05, 0.3, 1.0].map(|k| (m, vec![egui::Event::PointerMoved(a + d * k)])));
        f.push((m, vec![btn(a + d, false)]));
        f
    }

    /// The world point under a screen point of `canvas`.
    fn world((c, s): (ddc_geom::V2, f64), p: egui::Pos2) -> (f64, f64) {
        (c.x + f64::from(p.x - 400.0) / s, c.y - f64::from(p.y - 300.0) / s)
    }

    fn same(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).hypot(a.1 - b.1) < 1e-3
    }

    #[test]
    fn in_a_2d_view_the_middle_drag_holds_the_point_and_ctrl_makes_it_a_zoom() {
        use crate::nav_scheme::{pro::DRAG_ZOOM_PER_PX, Scheme};
        let start = (ddc_geom::v2(0.0, 0.0), 50.0);
        let (a, d) = (egui::pos2(300.0, 200.0), egui::vec2(120.0, -80.0));
        for m in [egui::Modifiers::NONE, egui::Modifiers::SHIFT] {
            let v = canvas(Scheme::Pro, drag_frames(m, a, d));
            assert_eq!(v.1, 50.0);
            assert!(same(world(v, a + d), world(start, a)), "{m:?}: the point left the cursor: {v:?}");
        }
        let v = canvas(Scheme::Pro, drag_frames(egui::Modifiers::COMMAND, a, d));
        let want = 50.0 * f64::from(80.0 * DRAG_ZOOM_PER_PX).exp();
        assert!((v.1 - want).abs() < 0.01, "{} for {want}", v.1);
        assert!(same(world(v, a), world(start, a)), "the zoom is about the pressed point: {v:?}");
        for s in [Scheme::Game, Scheme::Classic] {
            let v = canvas(s, drag_frames(egui::Modifiers::COMMAND, a, d));
            assert!(v.1 == 50.0 && v.0.len() > 1.0, "{s:?}: {v:?}");
        }
    }

    #[test]
    fn in_a_2d_view_a_notch_is_one_step_about_the_cursor_and_nothing_follows() {
        use crate::nav_scheme::{pro::WHEEL_STEP, Scheme};
        use egui::{Modifiers as M, MouseWheelUnit as U};
        let (start, at) = ((ddc_geom::v2(0.0, 0.0), 50.0), egui::pos2(620.0, 140.0));
        let turn = |s, unit, delta, m: M, after: usize| {
            let mut f = vec![(m, vec![egui::Event::PointerMoved(at)]), (m, vec![])];
            f.push((m, vec![egui::Event::MouseWheel { unit, delta, modifiers: m }]));
            f.extend((0..after).map(|_| (m, vec![])));
            canvas(s, f)
        };
        for (unit, dy, m, n) in [
            (U::Line, 1.0, M::NONE, 1),
            (U::Line, -1.0, M::COMMAND, -1),
            (U::Point, 100.0, M::NONE, 1),
            (U::Point, -240.0, M::NONE, -2),
            (U::Line, 1.0, M::SHIFT, 0),
        ] {
            let v = turn(Scheme::Pro, unit, egui::vec2(0.0, dy), m, 0);
            let want = 50.0 * f64::from(WHEEL_STEP).powi(n);
            assert!((v.1 - want).abs() < 0.01, "{unit:?} {dy} {m:?}: {} for {want}", v.1);
            assert!(same(world(v, at), world(start, at)), "{unit:?} {dy} {m:?}: {v:?}");
            assert_eq!(v.1, turn(Scheme::Pro, unit, egui::vec2(0.0, dy), m, 20).1, "the zoom went on");
        }
        // a touchpad: two fingers pan
        let v = turn(Scheme::Pro, U::Point, egui::vec2(7.0, 12.0), M::NONE, 0);
        assert!(v.1 == 50.0 && same((v.0.x, v.0.y), (-7.0 / 50.0, 12.0 / 50.0)), "{v:?}");
        // the other schemes read the smoothed scroll: the zoom goes on after the notch
        for s in [Scheme::Game, Scheme::Classic] {
            let (now, later) = (turn(s, U::Line, egui::vec2(0.0, 1.0), M::NONE, 0).1, turn(s, U::Line, egui::vec2(0.0, 1.0), M::NONE, 20).1);
            assert!(later > now && now >= 50.0, "{s:?}: {now} {later}");
        }
    }

    #[test]
    fn mouse_wheel_still_zooms() {
        let n = nav_of(egui::MouseWheelUnit::Line, false, None);
        assert!(n.pan == egui::Vec2::ZERO && n.zoom > 1.0, "{n:?}");
    }

    #[test]
    fn ctrl_scroll_zooms_not_pans() {
        let n = nav_of(egui::MouseWheelUnit::Point, true, None);
        assert!(n.pan == egui::Vec2::ZERO && n.zoom > 1.0, "{n:?}");
    }

    /// What the browser hands egui for a pointer at `client` over a canvas at `left_top`: the point
    /// the model is drawn under that pixel, looked up by the same maths as the viewport.
    #[test]
    fn the_point_under_the_cursor_is_found_at_dpr_1_2_and_in_a_moved_canvas() {
        use ddc_render::{glam::Vec3, OrbitCamera};
        let css = (1280.0_f64, 800.0_f64);
        for dpr in [1.0_f64, 1.25, 2.0] {
            for left_top in [(0.0_f32, 0.0_f32), (120.0, 90.0)] {
                // a browser that left the store at the CSS size, and one that did it right
                for have in [(css.0 as u32, css.1 as u32), ((css.0 * dpr) as u32, (css.1 * dpr) as u32)] {
                    let px = backing_px(css, dpr, have).unwrap_or(have);
                    let pts = egui::vec2(px.0 as f32 / dpr as f32, px.1 as f32 / dpr as f32);
                    assert_eq!(pts, egui::vec2(css.0 as f32, css.1 as f32), "dpr {dpr} have {have:?}");
                    let cam = OrbitCamera::default();
                    let aspect = pts.x / pts.y;
                    let world = Vec3::new(1.5, -0.5, 0.8);
                    let n = cam.project(world, aspect);
                    // the page pixel where that point is drawn: egui point * (css per point = 1)
                    let client = egui::pos2(
                        left_top.0 + (n.x + 1.0) / 2.0 * pts.x,
                        left_top.1 + (1.0 - n.y) / 2.0 * pts.y,
                    );
                    let hover = client - egui::vec2(left_top.0, left_top.1);
                    let (x, y) = (hover.x / pts.x * 2.0 - 1.0, 1.0 - hover.y / pts.y * 2.0);
                    let ray = cam.ray(x, y, aspect);
                    let t = (world - ray.origin).dot(ray.dir);
                    assert!((ray.at(t) - world).length() < 1e-3, "dpr {dpr} {left_top:?} {have:?}");
                }
            }
        }
    }

    #[test]
    fn a_canvas_store_at_the_css_size_is_resized_and_a_right_one_is_left() {
        assert_eq!(backing_px((1280.0, 810.0), 2.0, (1280, 810)), Some((2560, 1620)));
        assert_eq!(backing_px((1280.0, 800.0), 1.25, (1280, 800)), Some((1600, 1000)));
        assert_eq!(backing_px((1280.0, 810.0), 2.0, (2560, 1620)), None);
        assert_eq!(backing_px((1280.0, 810.0), 2.0, (2559, 1621)), None);
        assert_eq!(backing_px((1280.0, 810.0), 1.0, (1280, 810)), None);
        assert_eq!(backing_px((0.0, 0.0), 2.0, (1, 1)), None);
        assert_eq!(backing_px((1280.0, 810.0), f64::NAN, (1, 1)), None);
    }

    /// Two fingers on a sheet, a section or a drafting view of the page (`attachTouch` sends them
    /// as wheel events) move it and pinch it, in every navigation scheme; before, they only zoomed.
    #[test]
    fn two_fingers_of_the_page_pan_and_pinch_a_view_that_zooms_by_the_wheel() {
        let read = |delta: egui::Vec2, ctrl: bool| {
            let modifiers = if ctrl { egui::Modifiers::COMMAND } else { Default::default() };
            let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers };
            let (ctx, mut out) = (egui::Context::default(), None);
            let raw = egui::RawInput { events: vec![wheel], modifiers, ..Default::default() };
            let mut k = Some(scroll_zoom(0.0025));
            let _ = ctx.run(raw, |c| out = k.take().map(|f| c.input(f)));
            out.unwrap()
        };
        crate::web_files::play(true);
        let (moved, pinched) = (read(egui::vec2(6.0, -9.0), false), read(egui::vec2(0.0, 12.0), true));
        crate::web_files::play(false);
        assert!(moved.pan != egui::Vec2::ZERO && moved.zoom == 1.0, "{moved:?}");
        assert!(pinched.pan == egui::Vec2::ZERO && pinched.zoom > 1.0, "{pinched:?}");
    }
}
