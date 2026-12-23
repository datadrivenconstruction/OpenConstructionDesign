// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which bodies a cut goes through, the plane of each of its faces and where one face ends the
//! fill of another. The fills themselves are `ddc_render::caps`.

use std::sync::Arc;

use ddc_render::caps::{self, Plane};
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, Clip, HalfSpace, Scene, SceneMesh};

/// Faces of the cut: six of the box, then the plane at any angle.
pub const FACES: usize = 7;


/// The half-space behind each face: the six of the box in the order -x, +x, -y, +y, -z, +z of
/// its own axes, then the plane.
pub fn faces(cut: &Clip) -> [Option<HalfSpace>; FACES] {
    let mut all = cut.half_spaces();
    let mut out = [None; FACES];
    if cut.bx.is_some() {
        for o in out.iter_mut().take(6) {
            *o = all.next();
        }
    }
    out[6] = all.next();
    out
}

/// A body to cut: a base-scene mesh, or placement `inst` of the group `src - meshes.len()`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Item {
    pub src: u32,
    pub inst: u32,
}

pub const NO_INST: u32 = u32::MAX;

/// Meshes without fill: lines, datums, see-through shells and rooms.
pub fn cappable(m: &SceneMesh) -> bool {
    let t = m.tag;
    t & 0x8000_0000 == 0 && !ddc_render::scene::is_datum(t) && t & 0x2000_0000 == 0
}

/// The widest contour gap closed, m: a ten-thousandth of the model, 0.1 mm to 1 cm.
pub fn gap_for(b: &Aabb) -> f64 {
    (f64::from((b.max - b.min).length()) * 1e-4).clamp(1e-4, 0.01)
}

/// The plane of each face. An upright box keeps its exact axis planes; the normals of the others
/// stay bit-equal while only the distance moves, so their fills can ride along a drag.
pub fn planes(cut: &Clip) -> [Option<Plane>; FACES] {
    let turned = cut.turn != 0.0;
    let hs = faces(cut);
    std::array::from_fn(|i| {
        let h = hs[i]?;
        if let (Some(b), false) = (cut.bx.filter(|_| i < 6), turned) {
            let side = if i % 2 == 0 { b.min } else { b.max };
            return Some(Plane::axis(i / 2, side[i / 2]));
        }
        // a box face looks along its axis on both sides, as the upright ones do
        let s = if i < 6 && i % 2 == 0 { -1.0 } else { 1.0 };
        Some(Plane {
            normal: [h.n.x, h.n.y, h.n.z].map(|v| f64::from(v) * s),
            // rounded: moving one face of a turned box must not jitter the others
            dist: (f64::from(h.d) * s * 1e5).round() / 1e5,
        })
    })
}

/// The part of a fill kept by all of `others`; `None`: nothing is.
fn clip_to(m: &SceneMesh, others: &[HalfSpace]) -> Option<SceneMesh> {
    let mut out = SceneMesh {
        element: m.element,
        tag: m.tag,
        positions: vec![],
        triangles: vec![],
    };
    for t in &m.triangles {
        let mut poly: Vec<Vec3> = t.map(|i| Vec3::from(m.positions[i as usize])).to_vec();
        for h in others {
            poly = h.cut(&poly);
            if poly.is_empty() {
                break;
            }
        }
        for i in 1..poly.len().saturating_sub(1) {
            let base = out.positions.len() as u32;
            out.positions
                .extend([poly[0], poly[i], poly[i + 1]].map(|p| p.to_array()));
            out.triangles.push([base, base + 1, base + 2]);
        }
    }
    (!out.triangles.is_empty()).then_some(out)
}

pub fn item_box(base: &Scene, i: Item) -> Option<Aabb> {
    if i.inst == NO_INST {
        return base.boxes().get(i.src as usize).copied();
    }
    let g = base
        .instanced
        .get((i.src as usize).checked_sub(base.meshes.len())?)?;
    Some(g.world_bounds(g.inst.get(i.inst as usize)?))
}

pub fn element_of(base: &Scene, i: Item) -> Option<u32> {
    if i.inst == NO_INST {
        return base.meshes.get(i.src as usize).map(|m| m.element);
    }
    let g = base
        .instanced
        .get((i.src as usize).checked_sub(base.meshes.len())?)?;
    Some(g.inst.get(i.inst as usize)?.element)
}

/// Calls `f` for every body the plane meets within the cut: (item, element, tag).
pub fn met(base: &Scene, plane: &Plane, region: &Clip, mut f: impl FnMut(Item, u32, u32)) {
    let n = base.meshes.len();
    for (i, (m, mb)) in base.meshes.iter().zip(base.boxes()).enumerate() {
        if cappable(m) && plane.meets(mb) && region.may_show(mb) {
            f(
                Item {
                    src: i as u32,
                    inst: NO_INST,
                },
                m.element,
                m.tag,
            );
        }
    }
    for (g, grp) in base
        .instanced
        .iter()
        .enumerate()
        .filter(|(_, g)| cappable(&g.proto))
    {
        for (k, inst) in grp.inst.iter().enumerate() {
            let wb = grp.world_bounds(inst);
            if plane.meets(&wb) && region.may_show(&wb) {
                f(
                    Item {
                        src: (n + g) as u32,
                        inst: k as u32,
                    },
                    inst.element,
                    grp.proto.tag,
                );
            }
        }
    }
}

/// The mesh of a body in world coordinates.
pub fn body(base: &Scene, i: Item) -> Option<Arc<SceneMesh>> {
    if i.inst == NO_INST {
        return base.meshes.get(i.src as usize).cloned();
    }
    let grp = base
        .instanced
        .get((i.src as usize).checked_sub(base.meshes.len())?)?;
    let inst = grp.inst.get(i.inst as usize)?;
    // a mirrored placement flips the winding: the nonzero winding rule tolerates it
    Some(Arc::new(SceneMesh {
        element: inst.element,
        tag: grp.proto.tag,
        positions: grp
            .proto
            .positions
            .iter()
            .map(|p| inst.m.transform_point3(Vec3::from(*p)).into())
            .collect(),
        triangles: grp.proto.triangles.clone(),
    }))
}

/// The whole box of a body is kept by all of `others`: its fill needs no trimming.
pub fn untrimmed(bb: &Aabb, cut: &Clip, others: &[HalfSpace]) -> bool {
    if cut.turn == 0.0 && cut.plane.is_none() {
        return cut.holds(bb);
    }
    others.iter().all(|h| {
        (0..8).all(|c| {
            h.keeps(Vec3::new(
                if c & 1 == 0 { bb.min.x } else { bb.max.x },
                if c & 2 == 0 { bb.min.y } else { bb.max.y },
                if c & 4 == 0 { bb.min.z } else { bb.max.z },
            ))
        })
    })
}

/// The fill where the other faces of the cut end it; `None`: nothing is left.
pub fn trim(m: &SceneMesh, cut: &Clip, others: &[HalfSpace]) -> Option<SceneMesh> {
    match cut.bx {
        Some(b) if cut.turn == 0.0 && cut.plane.is_none() => caps::clip_to_box(
            m,
            &[b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z],
        ),
        _ => clip_to(m, others),
    }
}
