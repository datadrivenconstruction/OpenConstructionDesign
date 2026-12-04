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
}
