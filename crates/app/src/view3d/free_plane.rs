// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The section plane at any angle: laid on a clicked face, pulled along its normal, turned about
//! the vertical by a handle or a typed angle. It cuts beside the section box.

use super::boxdrag::ray_line_param;
use crate::viewport::Viewport;
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, HalfSpace};
pub use ddc_view::section::{snapped, FreePlane, SNAP_DEG};
use egui::{Pos2, Rect, Sense, Vec2};

/// Screen length of the turn handle's arm, px.
const ARM_PX: f32 = 70.0;

/// The button: waits for a face; again: not after all; with such a plane on the view: it goes.
pub fn press(v: &mut Viewport) {
    if v.face_pick {
        v.face_pick = false;
    } else if v.free.is_some() {
        v.change_cut(|v| v.free = None);
    } else {
        v.face_pick = true;
    }
}

/// The section lies on the face hit at `point`; `toward_eye` is the face normal on the viewer's
/// side, which is what gets cut away. One undo step.
pub fn on_face(v: &mut Viewport, point: Vec3, toward_eye: Vec3) -> bool {
    let Some(p) = FreePlane::new(point, toward_eye) else {
        return false;
    };
    v.face_pick = false;
    v.change_cut(|v| {
        v.free = Some(p);
        v.nav.caps = true;
    });
    true
}

/// Sets the whole cut at once: the plane (kept side `n · p <= d`), the box, the plane's other side
/// and the section fill. One undo step. Scene coordinates.
pub fn set_cut(
    v: &mut Viewport,
    plane: Option<HalfSpace>,
    bx: Option<Aabb>,
    flip: bool,
    fill: bool,
) {
    let free = plane
        .and_then(|h| FreePlane::new(h.n * (h.d / h.n.length_squared()), h.n))
        .map(|p| if flip { p.flipped() } else { p });
    v.change_cut(|v| {
        v.free = free;
        v.section_box = bx;
        v.section_plane = None;
        v.turn = 0.0;
        v.nav.level_view = None;
        v.nav.caps = fill;
    });
    v.boxed.clear();
}

fn to_screen(v: &Viewport, rect: Rect, aspect: f32, p: Vec3) -> Option<Pos2> {
    let n = v.camera.project(p, aspect);
    (n.z > 0.0 && n.z < 1.0 && n.x.is_finite() && n.y.is_finite()).then(|| {
        Pos2::new(
            rect.min.x + (n.x + 1.0) * 0.5 * rect.width(),
            rect.min.y + (1.0 - n.y) * 0.5 * rect.height(),
        )
    })
}

/// The plane's handles: an arrow along the normal and, for a standing plane, a knob that turns
/// it. True when the pointer is on one of them (the click does not go to picking).
pub fn gizmo(v: &mut Viewport, ui: &mut egui::Ui, rect: Rect, aspect: f32) -> bool {
    let Some(p) = v.free else {
        return false;
    };
    let grip = p.grip();
    let Some(at) = pull_at(v, rect, aspect) else {
        return false;
    };
    let size = Vec2::splat(super::boxdrag::HIT_PX);
    let pull = ui.interact(
        Rect::from_center_size(at, size),
        ui.id().with("cut_pull"),
        Sense::drag(),
    );
    let mut busy = pull.hovered() || pull.dragged();
    // the handle may stand at the edge, away from its grip: the pull counts from the press
    let press = ui.input(|i| i.pointer.press_origin());
    let on_line = |v: &Viewport, q: Option<Pos2>| ray_line_param(&v.ray_at(q?)?, p.at, p.n);
    if pull.drag_started() {
        v.boxed.plane_grab = on_line(v, press).map(|t| (p.offset, t));
    }
    if pull.dragged() {
        let now = on_line(v, pull.interact_pointer_pos());
        if let Some(((from, t0), t)) = v.boxed.plane_grab.zip(now) {
            v.boxed.hold = true;
            (v.hovered, v.hover_range) = (None, None);
            let under = p.at + p.n * t0;
            let m_per_px = to_screen(v, rect, aspect, under)
                .zip(to_screen(v, rect, aspect, under + p.n))
                .map_or(0.0, |(a, b)| 1.0 / (b - a).length().max(1e-3));
            let exact = ui.input(|i| i.modifiers.shift);
            let by = if exact { t - t0 } else { super::boxdrag::stepped(t - t0, super::boxdrag::pull_step(m_per_px)) };
            v.change_cut(|v| v.free = Some(FreePlane { offset: from - by, ..p }));
        }
    }
    if p.turns() {
        if let Some(k) = knob_at(v, rect, aspect) {
            let r = ui.interact(
                Rect::from_center_size(k, size),
                ui.id().with("cut_turn"),
                Sense::drag(),
            );
            busy |= r.hovered() || r.dragged();
            // the bearing of the pointer about the grip, on the level of the grip
            let bearing = |v: &Viewport, q: Option<Pos2>| {
                let ray = v.ray_at(q?).filter(|r| r.dir.z.abs() > 1e-6)?;
                let d = ray.at((grip.z - ray.origin.z) / ray.dir.z) - grip;
                (d.truncate().length() > 1e-3).then(|| d.y.atan2(d.x).to_degrees())
            };
            if r.drag_started() {
                v.boxed.plane_grab = bearing(v, press).map(|a| (p.n.y.atan2(p.n.x).to_degrees(), a));
            }
            if r.dragged() {
                let now = bearing(v, r.interact_pointer_pos());
                if let Some(((from, a0), a)) = v.boxed.plane_grab.zip(now) {
                    let deg = snapped(from + a - a0);
                    v.boxed.hold = true;
                    v.change_cut(|v| v.free = Some(p.turned(deg)));
                }
            }
        }
    }
    busy
}

/// Where the pull arrow of the plane stands, if it is in the picture.
pub fn pull_at(v: &Viewport, rect: Rect, aspect: f32) -> Option<Pos2> {
    to_screen(v, rect, aspect, v.free?.grip()).map(|q| super::boxdrag::keep_inside(q, rect))
}

/// Where the turn knob of a standing plane is.
pub fn knob_at(v: &Viewport, rect: Rect, aspect: f32) -> Option<Pos2> {
    let p = v.free.filter(|p| p.turns())?;
    let grip = p.grip();
    let at = to_screen(v, rect, aspect, grip)?;
    let along = Vec3::Z.cross(p.n).normalize_or(Vec3::X);
    // screen length of a metre here: the least foreshortened of the three axes
    let per_m = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .filter_map(|u| to_screen(v, rect, aspect, grip + u))
        .fold(1.0f32, |m, e| m.max((e - at).length()));
    to_screen(v, rect, aspect, grip + along * (ARM_PX / per_m)).map(|q| super::boxdrag::keep_inside(q, rect))
}

/// The plane's handles, drawn over the model.
pub fn paint(v: &Viewport, ui: &egui::Ui, rect: Rect, aspect: f32) {
    let (Some(p), Some(at)) = (v.free, pull_at(v, rect, aspect)) else {
        return;
    };
    let pal = crate::overlay::pal(v.dark);
    let painter = ui.painter_at(rect);
    let step = to_screen(v, rect, aspect, p.grip() + p.n).map_or(Vec2::ZERO, |e| e - at);
    let pointer = ui.input(|i| i.pointer.latest_pos());
    let knob = |q: Pos2, dir: Vec2| {
        let hot = pointer.is_some_and(|m| m.distance(q) <= super::boxdrag::HIT_PX * 0.5);
        let fill = if hot { pal.selection.gamma_multiply(0.35) } else { pal.elevated };
        painter.circle(q, if hot { 15.0 } else { 12.0 }, fill, egui::Stroke::new(2.0, pal.selection));
        crate::overlay::grip(&painter, q, crate::overlay::Grip::Arrows(dir), hot, pal);
    };
    if let Some(k) = knob_at(v, rect, aspect) {
        painter.line_segment([at, k], egui::Stroke::new(2.0, pal.selection));
        knob(k, Vec2::ZERO);
    }
    let hot = pointer.is_some_and(|m| m.distance(at) <= super::boxdrag::HIT_PX * 0.5);
    super::boxdrag::arrow(&painter, at, step, hot, pal);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thirty_degrees_turn_flip_and_snap() {
        let p = FreePlane::new(Vec3::new(2.0, 1.0, 0.0), Vec3::X)
            .unwrap()
            .turned(30.0);
        assert!((p.angle() - 30.0).abs() < 1e-4);
        assert!(p.half_space().keeps(Vec3::new(1.0, 1.0, 0.0)));
        assert!(!p.half_space().keeps(Vec3::new(3.0, 1.0, 0.0)));
        let f = p.flipped();
        assert!((f.half_space().d + p.half_space().d).abs() < 1e-5);
        assert_eq!(snapped(88.0), 90.0);
        assert_eq!(snapped(359.0), 0.0);
        assert!((snapped(30.0) - 30.0).abs() < 1e-6);
    }
}
