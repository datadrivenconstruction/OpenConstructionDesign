// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The section plane at any angle: laid on a clicked face, pulled along its normal, turned about
//! the vertical by a handle or a typed angle. It cuts beside the section box.

use super::boxdrag::ray_line_param;
use crate::viewport::Viewport;
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, HalfSpace};
use egui::{Pos2, Rect, Sense, Vec2};

/// A dragged turn this close to a quarter turn lands on it, degrees.
pub const SNAP_DEG: f32 = 3.0;
/// Screen length of the turn handle's arm, px.
const ARM_PX: f32 = 70.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreePlane {
    /// Unit normal towards the side that is cut away.
    pub n: Vec3,
    /// The point the plane was laid on (the pivot of the offset).
    pub at: Vec3,
    /// How far the plane stands from `at`, into the model, m.
    pub offset: f32,
}

impl FreePlane {
    pub fn new(at: Vec3, out: Vec3) -> Option<Self> {
        Some(Self {
            n: out.try_normalize()?,
            at,
            offset: 0.0,
        })
    }

    pub fn half_space(&self) -> HalfSpace {
        HalfSpace {
            n: self.n,
            d: self.n.dot(self.at) - self.offset,
        }
    }

    /// The point of the plane its handles stand on.
    pub fn grip(&self) -> Vec3 {
        self.at - self.n * self.offset
    }

    /// The other side is cut; the plane stays.
    pub fn flipped(self) -> Self {
        Self {
            n: -self.n,
            offset: -self.offset,
            ..self
        }
    }

    /// A floor or ceiling face has no angle about the vertical.
    pub fn turns(&self) -> bool {
        self.n.truncate().length() > 0.02
    }

    /// Direction of the normal in plan, degrees from +X, 0..360.
    pub fn angle(&self) -> f32 {
        self.n.y.atan2(self.n.x).to_degrees().rem_euclid(360.0)
    }

    /// Turned about the vertical through the grip so the normal looks at `deg`; the tilt stays.
    pub fn turned(self, deg: f32) -> Self {
        let grip = self.grip();
        let flat = self.n.truncate().length();
        let (s, c) = deg.to_radians().sin_cos();
        let n = Vec3::new(c * flat, s * flat, self.n.z).normalize_or(self.n);
        Self {
            n,
            at: grip + n * self.offset,
            offset: self.offset,
        }
    }

    /// The scene's level elevation went up by `dz`: the plane stays in the model.
    pub fn lower(&mut self, dz: f32) {
        self.at.z -= dz;
    }
}

/// A turn near a quarter turn snaps to it.
pub fn snapped(deg: f32) -> f32 {
    let q = (deg / 90.0).round() * 90.0;
    if (deg - q).abs() <= SNAP_DEG {
        q.rem_euclid(360.0)
    } else {
        deg.rem_euclid(360.0)
    }
}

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
    });
    v.nav.caps = fill;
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
    let Some(at) = to_screen(v, rect, aspect, grip) else {
        return false;
    };
    let pal = crate::overlay::pal(v.dark);
    let painter = ui.painter_at(rect);
    let step = to_screen(v, rect, aspect, grip + p.n).map_or(Vec2::ZERO, |e| e - at);
    let size = Vec2::splat(crate::overlay::BOX_HANDLE_PX);
    let pull = ui.interact(
        Rect::from_center_size(at, size),
        ui.id().with("cut_pull"),
        Sense::drag(),
    );
    let mut busy = pull.hovered() || pull.dragged();
    if pull.dragged() {
        // the point of the normal's line nearest to the cursor
        let ray = pull.interact_pointer_pos().and_then(|q| v.ray_at(q));
        if let Some(t) = ray.and_then(|r| ray_line_param(&r, p.at, p.n)) {
            v.boxed.hold = true;
            v.change_cut(|v| v.free = Some(FreePlane { offset: -t, ..p }));
        }
    }
    crate::overlay::grip(&painter, at, crate::overlay::Grip::Arrows(step), busy, pal);
    if p.turns() {
        let along = Vec3::Z.cross(p.n).normalize_or(Vec3::X);
        // screen length of a metre here: the least foreshortened of the three axes
        let per_m = [Vec3::X, Vec3::Y, Vec3::Z]
            .into_iter()
            .filter_map(|u| to_screen(v, rect, aspect, grip + u))
            .fold(1.0f32, |m, e| m.max((e - at).length()));
        let knob = grip + along * (ARM_PX / per_m);
        if let Some(k) = to_screen(v, rect, aspect, knob) {
            let r = ui.interact(
                Rect::from_center_size(k, size),
                ui.id().with("cut_turn"),
                Sense::drag(),
            );
            let hot = r.hovered() || r.dragged();
            busy |= hot;
            if r.dragged() {
                let ray = r.interact_pointer_pos().and_then(|q| v.ray_at(q));
                if let Some(ray) = ray.filter(|r| r.dir.z.abs() > 1e-6) {
                    let d = ray.at((grip.z - ray.origin.z) / ray.dir.z) - grip;
                    if d.truncate().length() > 1e-3 {
                        // the knob stands a quarter turn ahead of the normal
                        let deg = snapped(d.y.atan2(d.x).to_degrees() - 90.0);
                        v.boxed.hold = true;
                        v.change_cut(|v| v.free = Some(p.turned(deg)));
                    }
                }
            }
            painter.line_segment([at, k], egui::Stroke::new(1.2, pal.selection));
            crate::overlay::grip(
                &painter,
                k,
                crate::overlay::Grip::Arrows(Vec2::ZERO),
                hot,
                pal,
            );
        }
    }
    busy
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
