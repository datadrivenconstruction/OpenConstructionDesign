// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Exact forms of a family body for exchange: extrusions, revolutions and sweeps along smooth
//! paths, each with its outline and placement, so an exporter can write swept solids instead of
//! triangles. Anything else (cuts, lofts, rounded or shelled bodies, meshes) has no exact form.

use super::{num, prof, Lod, Tf};
use super::super::{Axis, Family, Profile, Resolved, Shape, MODEL};
use crate::math::{v3, V2, V3};
use std::f64::consts::TAU;

/// Points per full turn of a curved outline: a polygon of 96 sides keeps 99.93 % of a circle.
const TURN: usize = 96;
/// Largest turn between two segments of a sweep path written as one swept solid: a reader
/// carries the outline over a joint without mitring it.
const MAX_JOINT: f64 = 0.18;

/// Placement of a local frame: origin, x axis and z axis, orthonormal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub o: V3,
    pub x: V3,
    pub z: V3,
}

/// Outline in the local (x, y) plane: counter-clockwise outer ring, holes, or a circle.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub outer: Vec<V2>,
    pub holes: Vec<Vec<V2>>,
    /// (centre, radius) when the outline is a full circle.
    pub circle: Option<(V2, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Exact {
    /// Outline extruded `depth` along the local z axis.
    Extrusion { outline: Outline, at: Frame, depth: f64 },
    /// Outline turned by `angle` (positive) about the local axis through the origin along
    /// `axis` (+y or -y), right-handed.
    Revolution { outline: Outline, at: Frame, angle: f64, axis: V2 },
    /// Circle (with an inner radius, 0 for none) swept along a smooth path.
    Disk { path: Vec<V3>, radius: f64, inner: f64 },
    /// Outline swept along a smooth path, its local x axis held towards `reference`.
    Sweep { outline: Outline, path: Vec<V3>, reference: V3 },
}

fn frame(o: V3, x: V3, z: V3, tf: &Tf) -> Frame {
    let m = |v: V3| tf.p3(v) - tf.p3(v3(0.0, 0.0, 0.0));
    Frame { o: tf.p3(o), x: m(x), z: m(z) }
}

fn outline(p: &Profile, r: &Resolved, name: &str) -> Option<Outline> {
    if matches!(p, Profile::Letters(_)) {
        return None;
    }
    let p = prof(p, r, TURN, name).ok()?;
    let mut outer = p.pts.clone();
    if crate::poly::area(&outer) < 0.0 {
        outer.reverse();
    }
    let holes = if p.hole.is_empty() { vec![] } else { vec![p.hole.clone()] };
    Some(Outline { outer, holes, circle: p.circle })
}

/// The path of a sweep, its curves at the finest level; None when it turns sharply anywhere.
fn smooth_path(path: &[super::outline::Item<3>], bend: Option<&super::Expr>, r: &Resolved, name: &str) -> Option<Vec<V3>> {
    let l = |e: &super::Expr| num(e, r, super::LENGTH, name).ok();
    let mut pts = match super::outline::plain(path) {
        Some(p) => p.iter().map(|q| Some(v3(l(&q[0])?, l(&q[1])?, l(&q[2])?))).collect::<Option<Vec<_>>>()?,
        None => super::outline::track(path, r, Lod::Fine.segments(), false, name).ok()?.pts,
    };
    if let Some(b) = bend {
        let rad = l(b)?;
        if rad.is_nan() || rad < 0.0 {
            return None;
        }
        pts = super::curved::bent(&pts, rad, Lod::Fine.segments());
    }
    pts.dedup_by(|a, b| (*a - *b).len() < 1e-9);
    if pts.len() < 2 {
        return None;
    }
    let dirs: Vec<V3> = pts.windows(2).map(|w| (w[1] - w[0]).normalized()).collect();
    let smooth = dirs.windows(2).all(|d| d[0].dot(d[1]).clamp(-1.0, 1.0).acos() <= MAX_JOINT);
    smooth.then_some(pts)
}

/// One solid copy in its own coordinates, then placed by `tf`.
fn one(sh: &Shape, r: &Resolved, tf: &Tf, name: &str) -> Option<Exact> {
    let l = |e: &super::Expr| num(e, r, super::LENGTH, name).ok();
    let (ex, ey, ez) = (v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0));
    match sh {
        Shape::Extrude { profile, dir, range } => {
            let outline = outline(profile, r, name)?;
            let (a, b) = (l(&range[0])?, l(&range[1])?);
            let (a, b) = (a.min(b), a.max(b));
            if b - a <= 1e-9 {
                return None;
            }
            // the profile axes of `Extrude`: z (x, y); x (y, z); y (x, z), the last a reflection
            let (at, outline) = match dir {
                Axis::Z => (frame(v3(0.0, 0.0, a), ex, ez, tf), outline),
                Axis::X => (frame(v3(a, 0.0, 0.0), ey, ex, tf), outline),
                Axis::Y => {
                    // local (x, z, -y) is right-handed; start at b and run back to a along -y
                    (frame(v3(0.0, b, 0.0), ex, ey * -1.0, tf), outline)
                }
            };
            Some(Exact::Extrusion { outline, at, depth: b - a })
        }
        Shape::Revolve { profile, axis, angle, dir, skin: None } => {
            let outline = outline(profile, r, name)?;
            let (ax, ay) = (l(&axis[0])?, l(&axis[1])?);
            let th = num(angle, r, super::ANGLE, name).ok()?;
            if th <= 1e-9 || th > TAU + 1e-9 {
                return None;
            }
            let pts = outline.outer.iter().chain(outline.holes.iter().flatten());
            if pts.clone().any(|q| q.x < -1e-9) {
                return None;
            }
            // profile (r, h): local x radial at angle 0, local y the axis; the turn is
            // counter-clockwise about +z, +x and (the y build being a reflection) about -y
            let at = match dir {
                Axis::Z => frame(v3(ax, ay, 0.0), ex, ey * -1.0, tf),
                Axis::X => frame(v3(0.0, ax, ay), ey, ez * -1.0, tf),
                Axis::Y => frame(v3(ax, 0.0, ay), ex, ez, tf),
            };
            let axis = crate::math::v2(0.0, if *dir == Axis::Y { -1.0 } else { 1.0 });
            Some(Exact::Revolution { outline, at, angle: th, axis })
        }
        // a curve, helix, loop or rounded edge has no exact form here: written from the mesh
        Shape::Sweep { profile, path, vary, bend, edges: None, more: None } if vary.is_empty() => {
            let pts: Vec<V3> = smooth_path(path, bend.as_ref(), r, name)?.into_iter().map(|p| tf.p3(p)).collect();
            if let Profile::Circle(a) = profile {
                let (cx, cy, rad) = (l(&a[0])?, l(&a[1])?, l(&a[2])?);
                return (cx.abs() < 1e-12 && cy.abs() < 1e-12 && rad > 0.0).then_some(Exact::Disk { path: pts, radius: rad, inner: 0.0 });
            }
            if let Profile::Ring(a) = profile {
                let v: Option<Vec<f64>> = a.iter().map(l).collect();
                let v = v?;
                if let [cx, cy, ro, ri] = v[..] {
                    let (ro, ri) = (ro.max(ri), ro.min(ri));
                    return (cx.abs() < 1e-12 && cy.abs() < 1e-12 && ri > 0.0).then_some(Exact::Disk { path: pts, radius: ro, inner: ri });
                }
                return None;
            }
            // other outlines: the build carries "up" along a level path; that is a fixed reference
            let raw = smooth_path(path, bend.as_ref(), r, name)?;
            if raw.iter().any(|p| (p.z - raw[0].z).abs() > 1e-9) {
                return None;
            }
            let o = outline(profile, r, name)?;
            // build point: left u, up v; with reference x = up and y = tangent x up = -left
            let swap = |q: &V2| crate::math::v2(q.y, -q.x);
            // a quarter turn: the outline keeps its winding
            let outer: Vec<V2> = o.outer.iter().map(swap).collect();
            let holes = o.holes.iter().map(|h| h.iter().map(swap).collect()).collect();
            let up = tf.p3(ez) - tf.p3(v3(0.0, 0.0, 0.0));
            Some(Exact::Sweep { outline: Outline { outer, holes, circle: None }, path: pts, reference: up })
        }
        _ => None,
    }
}

impl Family {
    /// Exact forms of the bodies shown in 3D at `lod`, in component coordinates, each with its
    /// index in `Built::parts`, and the
    /// indices in `Built::parts` of shown bodies without one (to be written from the mesh).
    /// None when a void cuts the family or no body has an exact form.
    pub fn exact_bodies(&self, r: &Resolved, lod: Lod) -> Option<(Vec<(u32, Exact)>, Vec<u32>)> {
        let (mut out, mut rest) = (vec![], vec![]);
        // every copy of every solid not hidden is one part, in this order
        let mut part = 0u32;
        for s in &self.solids {
            if r.hidden.contains(&s.name) {
                continue;
            }
            if s.void {
                return None;
            }
            let shown = s.vis & MODEL != 0 && s.vis & lod.bit() != 0;
            for c in self.copies_of(s, r, lod, false).ok()? {
                for tf in &c.tfs {
                    if shown {
                        match (!tf.mirrored()).then(|| one(&s.shape, &c.env, tf, &s.name)).flatten() {
                            Some(e) => out.push((part, e)),
                            None => rest.push(part),
                        }
                    }
                    part += 1;
                }
            }
        }
        (!out.is_empty()).then_some((out, rest))
    }
}
