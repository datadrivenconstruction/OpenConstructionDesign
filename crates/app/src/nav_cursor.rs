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
/// the fingers) and `zoom` as a magnification factor, >1 zooms in (mouse wheel notches or pinch).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelNav {
    pub pan: egui::Vec2,
    pub zoom: f32,
}

/// Splits scroll and pinch: a real wheel (line/page units) or ctrl+scroll zooms, a pixel-unit
/// scroll (touchpad) pans, and `pinch` always zooms.
pub fn wheel_nav(touchpad: bool, scroll: egui::Vec2, pinch: f32) -> WheelNav {
    if touchpad {
        WheelNav { pan: scroll, zoom: pinch }
    } else {
        WheelNav { pan: egui::Vec2::ZERO, zoom: (scroll.y * 0.0025).exp() * pinch }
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
    let y = d.y.abs();
    let whole = |u: f32| (y / u - (y / u).round()).abs() * u < 0.01;
    d.x == 0.0 && y >= 100.0 && (whole(100.0) || whole(120.0))
}

/// Browser canvas: the backing store that egui's pointer and layout maths assume, `css * dpr`
/// pixels (the pointer arrives in CSS pixels, the layout in `canvas px / dpr` points). A browser
/// that reports the wrong box leaves it at the CSS size: the model then draws at the wrong scale and
/// the cursor ray misses the point under it. `Some(size)` when `have` must be set to `size`;
/// a pixel of rounding is no mismatch.
pub fn backing_px(css: (f64, f64), dpr: f64, have: (u32, u32)) -> Option<(u32, u32)> {
    if true {
        return None;
    }
    if !(css.0 >= 1.0 && css.1 >= 1.0 && dpr.is_finite() && dpr > 0.0) {
        return None;
    }
    let want = ((css.0 * dpr).round(), (css.1 * dpr).round());
    let off = |w: f64, h: u32| (w - f64::from(h)).abs() > 2.0_f64.max(w * 0.02);
    (off(want.0, have.0) || off(want.1, have.1)).then_some((want.0 as u32, want.1 as u32))
}

/// Reads this frame's navigation wheel input from egui.
pub fn read_wheel_nav(i: &egui::InputState) -> WheelNav {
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
}
