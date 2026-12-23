// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family taken apart for a workshop drawing: each nested part (every copy) and the family's
//! own bodies, each where it stands, with its sizes and its round holes.

use super::build::{placements, Tf};
use super::{Axis, Built, Family, FamilyError, Lod, Profile, Resolved, Shape};
use crate::math::{v3, V3};
use crate::mesh::Mesh;

/// A round void as a workshop drills it.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// Where the drill enters, family coordinates.
    pub at: V3,
    /// Unit direction of the axis.
    pub axis: V3,
    pub diameter: f64,
    pub depth: f64,
    pub through: bool,
    /// Name of the void that drills it.
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct PlacedPart {
    /// Name of the nest; the family's own name for its own bodies.
    pub name: String,
    pub family: String,
    pub ty: Option<String>,
    /// Equal for parts that are one item of the parts list.
    pub key: String,
    /// Box of the part by itself, m.
    pub size: [f64; 3],
    /// Bodies less their voids, m³.
    pub volume: f64,
    /// (material name, gross volume) of each solid body.
    pub bodies: Vec<(String, f64)>,
    /// Voids cut out, where the part stands.
    pub mesh: Mesh,
    pub holes: Vec<Hole>,
}

fn unit_of(a: Axis) -> V3 {
    match a {
        Axis::X => v3(1.0, 0.0, 0.0),
        Axis::Y => v3(0.0, 1.0, 0.0),
        Axis::Z => v3(0.0, 0.0, 1.0),
    }
}

fn along(p: V3, a: Axis) -> f64 {
    p.dot(unit_of(a))
}

/// Round voids of `f`, in the coordinates of its built body (`o` is its origin, `bb` its box).
fn holes(f: &Family, r: &Resolved, o: V3, bb: [V3; 2]) -> Result<Vec<Hole>, FamilyError> {
    let mut out = vec![];
    for s in f.solids.iter().filter(|s| s.void && !r.hidden.contains(&s.name)) {
        let Shape::Extrude { profile: Profile::Circle([x, y, rad]), dir, range } = &s.shape else { continue };
        let chain = f.ext.chain(&s.name, &s.pattern);
        let gerr = |msg: String| FamilyError::Geometry { solid: s.name.clone(), msg };
        for env in chain.copies(r).map_err(gerr)? {
            let val = |e: &super::expr::Expr| e.eval(&|n| env.nums.get(n).copied()).map(|q| q.v).map_err(gerr);
            let (c1, c2, radius) = (val(x)?, val(y)?, val(rad)?);
            let (a, b) = (val(&range[0])?, val(&range[1])?);
            let p = match dir {
                Axis::Z => v3(c1, c2, 0.0),
                Axis::X => v3(0.0, c1, c2),
                Axis::Y => v3(c1, 0.0, c2),
            };
            for tf in placements(chain.patterns(), &env, &s.name)? {
                let (start, end) = (tf.p3(p + unit_of(*dir) * a) - o, tf.p3(p + unit_of(*dir) * b) - o);
                let d = end - start;
                if d.len() <= 1e-9 || radius <= 0.0 {
                    continue;
                }
                let u = d * (1.0 / d.len());
                // only a hole along x, y or z is measured against the box of the part
                let Some(k) = [Axis::X, Axis::Y, Axis::Z].into_iter().find(|k| along(u, *k).abs() > 1.0 - 1e-9) else {
                    continue;
                };
                let (from, to) = (along(start, k).min(along(end, k)), along(start, k).max(along(end, k)));
                let (lo, hi) = (from.max(along(bb[0], k)), to.min(along(bb[1], k)));
                if hi - lo <= 1e-9 {
                    continue;
                }
                let through = from <= along(bb[0], k) + 1e-9 && to >= along(bb[1], k) - 1e-9;
                // enters at the face it reaches out of, the far one first
                let top = to >= along(bb[1], k) - 1e-9;
                let entry = if top { hi } else { lo };
                let at = start + unit_of(k) * (entry - along(start, k));
                let axis = unit_of(k) * if top { -1.0 } else { 1.0 };
                out.push(Hole { at, axis, diameter: 2.0 * radius, depth: hi - lo, through, name: s.name.clone() });
            }
        }
    }
    Ok(out)
}

fn bodies_of(b: &Built) -> Vec<(String, f64)> {
    b.parts.iter().filter(|p| !p.void).map(|p| (p.material.clone(), p.volume)).collect()
}

fn moved(mesh: &Mesh, tf: &Tf, o: V3) -> Mesh {
    let mut out = mesh.clone();
    for p in &mut out.positions {
        *p = tf.p3(*p) - o;
    }
    if tf.mirrored() {
        for t in &mut out.triangles {
            t.swap(1, 2);
        }
    }
    out
}

fn size_of(b: &Built) -> [f64; 3] {
    [b.bbox[1].x - b.bbox[0].x, b.bbox[1].y - b.bbox[0].y, b.bbox[1].z - b.bbox[0].z]
}

impl Family {
    /// The parts of the family for the resolved values, in the order of the text: first its own
    /// bodies (if it has any), then the nests.
    pub fn placed_parts(&self, r: &Resolved) -> Result<Vec<PlacedPart>, FamilyError> {
        let mut out = vec![];
        let origin = self.ext.origin_at(r)?;
        if self.solids.iter().any(|s| !s.void) {
            let mut own = self.clone();
            own.ext.nests.clear();
            let b = own.build(r, Lod::Fine)?;
            let shown = own.build_shown(r, Lod::Fine)?;
            out.push(PlacedPart {
                name: self.name.clone(),
                family: self.name.clone(),
                ty: None,
                key: self.name.clone(),
                size: size_of(&b),
                volume: b.volume,
                bodies: bodies_of(&b),
                holes: holes(self, r, origin, b.bbox)?,
                mesh: shown.mesh,
            });
        }
        for n in self.ext.nests.iter().filter(|n| !r.hidden.contains(&n.name)) {
            for (p, tfs) in self.ext.nest_copies(n, r)? {
                if tfs.is_empty() {
                    continue;
                }
                let mut cr = p.family.resolve(&p.values, &[])?;
                cr.sag = r.sag;
                let b = p.family.build(&cr, Lod::Fine)?;
                let shown = p.family.build_shown(&cr, Lod::Fine)?;
                let co = p.family.ext.origin_at(&cr)?;
                let own = holes(&p.family, &cr, co, b.bbox)?;
                let zero = v3(0.0, 0.0, 0.0);
                for tf in &tfs {
                    let tf = tf.after(&Tf::stood(p.at, p.rot));
                    let placed = own
                        .iter()
                        .map(|h| Hole {
                            at: tf.p3(h.at) - origin,
                            axis: tf.p3(h.axis) - tf.p3(zero),
                            ..h.clone()
                        })
                        .collect();
                    out.push(PlacedPart {
                        name: n.name.clone(),
                        family: p.family.name.clone(),
                        ty: p.ty.clone(),
                        key: format!("{}|{:?}|{:?}", p.family.name, p.ty, p.values),
                        size: size_of(&b),
                        volume: b.volume,
                        bodies: bodies_of(&b),
                        mesh: moved(&shown.mesh, &tf, origin),
                        holes: placed,
                    });
                }
            }
        }
        Ok(out)
    }
}
