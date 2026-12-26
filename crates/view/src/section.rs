// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The section box, its faces and the section plane at any angle: geometry only. The renderer
//! cuts by the box and by [`FreePlane::half_space`] and fills the caps (`ddc_render::caps`).

use ddc_render::glam::Vec3;
use ddc_render::{Aabb, HalfSpace, Ray};

/// Minimum box size along any axis, m.
pub const MIN_SIZE: f32 = 0.05;
/// Box face: axis 0..3 and the upper (max) face flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    pub axis: usize,
    pub hi: bool,
}

pub const FACES: [Face; 6] = [
    Face { axis: 0, hi: false },
    Face { axis: 0, hi: true },
    Face { axis: 1, hi: false },
    Face { axis: 1, hi: true },
    Face { axis: 2, hi: false },
    Face { axis: 2, hi: true },
];

impl Face {
    /// Face coordinate along its axis.
    pub fn value(self, b: &Aabb) -> f32 {
        if self.hi {
            b.max[self.axis]
        } else {
            b.min[self.axis]
        }
    }

    /// Face centre in model space.
    pub fn center(self, b: &Aabb) -> Vec3 {
        let mut p = (b.min + b.max) * 0.5;
        p[self.axis] = self.value(b);
        p
    }
}

/// `v` turned about Z by `turn` radians.
pub fn about_z(v: Vec3, turn: f32) -> Vec3 {
    let (s, c) = turn.sin_cos();
    Vec3::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z)
}

/// Where the point `p` of the box stands when the box is turned about its centre.
pub fn turned_point(b: &Aabb, turn: f32, p: Vec3) -> Vec3 {
    let c = (b.min + b.max) * 0.5;
    c + about_z(p - c, turn)
}

/// The box after a face of the turned `start` moved: the centre shifts along the turned axis, so
/// the other faces stay where they were.
pub fn keep_in_place(start: &Aabb, mut now: Aabb, turn: f32) -> Aabb {
    let dc = (now.min + now.max) * 0.5 - (start.min + start.max) * 0.5;
    let shift = about_z(dc, turn) - dc;
    now.min += shift;
    now.max += shift;
    now
}

/// Parameter (m) of the axis point `origin + t * e_axis` nearest to the cursor ray. None if the ray
/// is almost parallel to the axis.
pub fn ray_axis_param(ray: &Ray, origin: Vec3, axis: usize) -> Option<f32> {
    let mut u = Vec3::ZERO;
    u[axis] = 1.0;
    ray_line_param(ray, origin, u)
}

/// The same along any unit direction `u`.
pub fn ray_line_param(ray: &Ray, origin: Vec3, u: Vec3) -> Option<f32> {
    let w0 = origin - ray.origin;
    let b = u.dot(ray.dir);
    let c = ray.dir.dot(ray.dir);
    let (d, e) = (u.dot(w0), ray.dir.dot(w0));
    let denom = c - b * b;
    if denom < 1e-6 * c.max(1e-12) {
        return None;
    }
    let t = (b * e - c * d) / denom;
    t.is_finite().then_some(t)
}

/// Snap a value to the nearest target within `tol` metres.
pub fn snap_value(v: f32, targets: &[f32], tol: f32) -> f32 {
    targets
        .iter()
        .copied()
        .filter(|t| (t - v).abs() <= tol)
        .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        .unwrap_or(v)
}

/// Box after moving face `face` by `delta` from `start`. A face never gets closer than `MIN_SIZE`
/// to the opposite one; `both` moves both opposite faces (size is preserved).
pub fn moved(start: &Aabb, face: Face, delta: f32, both: bool, targets: &[f32], tol: f32) -> Aabb {
    let mut b = *start;
    let v = snap_value(face.value(start) + delta, targets, tol);
    let a = face.axis;
    if both {
        let d = v - face.value(start);
        b.min[a] += d;
        b.max[a] += d;
    } else if face.hi {
        b.max[a] = v.max(b.min[a] + MIN_SIZE);
    } else {
        b.min[a] = v.min(b.max[a] - MIN_SIZE);
    }
    b
}

/// Moves a scene box down by `dz` (the scene's level elevation went up by it).
pub fn lower(b: &mut Aabb, dz: f32) {
    b.min.z -= dz;
    b.max.z -= dz;
}

/// Margin of the five outer faces around the model, m.
pub const PAD: f32 = 1.0;

/// Face of the cut for a view direction: the dominant axis; the half on the camera's side goes.
pub fn face_toward(fwd: Vec3) -> Face {
    let a = fwd.abs();
    let axis = if a.x >= a.y && a.x >= a.z {
        0
    } else if a.y >= a.z {
        1
    } else {
        2
    };
    // looking along +axis the camera is on the low side: the kept box starts at the plane
    Face {
        axis,
        hi: fwd[axis] < 0.0,
    }
}

/// Box of a plane at `at` along `face.axis`: the model bounds with a margin, `face` moved to the plane.
pub fn plane_box(bounds: Aabb, face: Face, at: f32) -> Aabb {
    let pad = Vec3::splat(PAD);
    let mut b = Aabb {
        min: bounds.min - pad,
        max: bounds.max + pad,
    };
    let a = face.axis;
    let v = at.clamp(b.min[a] + MIN_SIZE, b.max[a] - MIN_SIZE);
    if face.hi {
        b.max[a] = v;
    } else {
        b.min[a] = v;
    }
    b
}

/// A dragged turn this close to a quarter turn lands on it, degrees.
pub const SNAP_DEG: f32 = 3.0;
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

    /// The half space the picture and its fills are cut by: 2 mm onto the kept side, so that a
    /// plane laid on a face does not flicker with it.
    pub fn drawn_half_space(&self) -> HalfSpace {
        let mut h = self.half_space();
        h.d += 0.002 * h.n.length();
        h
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
