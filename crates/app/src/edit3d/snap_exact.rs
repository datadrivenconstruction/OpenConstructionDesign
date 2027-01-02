// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2027 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A point snapped in 3D read from the model. The scene is f32: 500 km from zero its vertices are up
//! to 16 mm per axis off the model, so the snapped feature is looked up again in f64, on the element the mark shows.

use super::snap::{Snap, SnapKind};
use crate::editor::Editor;
use crate::scene_origin::SceneOrigin;
use ddc_geom::{v2, V2};
use ddc_render::glam::Vec3;

/// Plan model coordinates of the corner, edge middle or edge of the marked element, or of the grid
/// line, under `s` in a scene with its zero at `zero`; the nearest one, `None` when none lies within
/// the scene's rounding (the scene point then stands).
pub fn exact(ed: &Editor, s: &Snap, zero: SceneOrigin) -> Option<(f64, f64)> {
    let [x, y, _] = zero.to_world(s.p);
    let at = v2(x, y);
    let big = s.p.x.abs().max(s.p.y.abs());
    // one and a half steps of the f32 scene at this distance
    let tol = (1.5 * f64::from(f32::from_bits(big.to_bits() + 1) - big)).max(1e-5);
    let mut best: Option<(f64, V2)> = None;
    let mut take = |p: V2| {
        let d = (p - at).len();
        if d <= tol && best.is_none_or(|b| d < b.0) {
            best = Some((d, p));
        }
    };
    let on = |a: V2, b: V2| {
        let d = b - a;
        let len2 = d.x * d.x + d.y * d.y;
        (len2 > 1e-12).then(|| a + d * (((at.x - a.x) * d.x + (at.y - a.y) * d.y) / len2).clamp(0.0, 1.0))
    };
    if s.kind == SnapKind::GridLine {
        for g in ed.model.grids().unwrap_or_default() {
            if g.spec.bulge.abs() < 1e-9 {
                if let Some(p) = on(v2(g.spec.a.0, g.spec.a.1), v2(g.spec.b.0, g.spec.b.1)) {
                    take(p);
                }
            }
        }
    } else if matches!(s.kind, SnapKind::Vertex | SnapKind::Mid | SnapKind::Edge) {
        for ring in crate::selection::outlines(ed, s.of?.sel()?) {
            for (i, &a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                match s.kind {
                    SnapKind::Vertex => take(a),
                    SnapKind::Mid => take((a + b) * 0.5),
                    _ => {
                        if let Some(p) = on(a, b) {
                            take(p);
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, p)| (p.x, p.y))
}

/// The model plan point of `p`, when the mark of `snap` stands there.
pub fn at(ed: &Editor, snap: Option<&Snap>, p: Vec3) -> Option<(f64, f64)> {
    let s = snap?;
    ((p - s.p).truncate().length() < 1e-4).then(|| exact(ed, s, ed.scene_origin())).flatten()
}

/// Scene point `p` in model metres, with the plan position of the element when `snap` marks it.
pub fn model(ed: &Editor, snap: Option<&Snap>, p: Vec3) -> [f64; 3] {
    let [x, y, z] = ed.scene_origin().to_world(p);
    let (x, y) = at(ed, snap, p).unwrap_or((x, y));
    [x, y, z]
}

/// `p` in model metres, with the plan position it was clicked at when that is in `held`.
pub fn held(held: &[(Vec3, (f64, f64))], p: Vec3, zero: SceneOrigin) -> [f64; 3] {
    let [x, y, z] = zero.to_world(p);
    let (x, y) = held.iter().rev().find(|h| h.0.truncate() == p.truncate()).map_or((x, y), |h| h.1);
    [x, y, z]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit3d::create::{Create, Ctx, Kind, New, Step};
    use crate::edit3d::pick::{Cat, Target};
    use crate::edit3d::plane::WorkPlane;
    use crate::editor::Sel;

    const FAR: [f64; 3] = [0.0, 500_000.0, 5_000_000.0];

    fn snap(kind: SnapKind, p: Vec3, wall: Option<i64>) -> Snap {
        Snap { kind, p, px: 0.0, refs: [None, None], of: wall.map(|id| Target::new(Cat::Wall, id)) }
    }

    /// A wall 1.6 m thick (its two faces stay apart in the coarsest scene) on the active level,
    /// `shift` metres beside y = `far`; returns its id and its outline in model metres.
    fn wall(ed: &mut Editor, far: f64, shift: f64) -> (i64, Vec<V2>) {
        let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 1.6 }];
        let t = ed.model.add_wall_type(&format!("W exact {shift}"), &layer).unwrap();
        let y = far + 0.456 + shift;
        let spec = ddc_model::WallSpec {
            a: (far + 0.123, y),
            b: (far + 6.137, y),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        };
        let id = ed.model.add_wall(&spec).unwrap();
        ed.reload().unwrap();
        (id, crate::selection::outlines(ed, Sel::Wall(id)).into_iter().flatten().collect())
    }

    #[test]
    fn a_wall_drawn_from_a_snapped_face_corner_starts_exactly_on_it_far_from_zero() {
        let zero = SceneOrigin::default();
        for far in FAR {
            let mut ed = Editor::new_in_memory().unwrap();
            let (id, ring) = wall(&mut ed, far, 0.0);
            let wp = WorkPlane::level(ed.level, 0.0);
            let ctx = Ctx { level: ed.level, wall_type: 1, height: 3.0, close_tol: 0.05, levels: vec![] };
            assert!(ring.len() >= 4, "{ring:?}");
            for &corner in &ring {
                let p = zero.to_scene([corner.x, corner.y, 0.0]);
                let s = snap(SnapKind::Vertex, p, Some(id));
                assert_eq!(exact(&ed, &s, zero), Some((corner.x, corner.y)), "{far}");
                let mut c = Create::new(Kind::Wall);
                c.hold(p, exact(&ed, &s, zero).unwrap());
                c.click(&ctx, &wp, p).unwrap();
                let next = zero.to_scene([far + 3.0, far + 9.0, 0.0]);
                let Step::Done(New::Wall(w)) = c.click(&ctx, &wp, next).unwrap() else { panic!() };
                assert_eq!(w.a, (corner.x, corner.y), "{far}: no remainder");
            }
            // a free click is what the scene says
            let p = zero.to_scene([ring[0].x, ring[0].y, 0.0]);
            let mut c = Create::new(Kind::Wall);
            c.click(&ctx, &wp, p).unwrap();
            let Step::Done(New::Wall(w)) = c.click(&ctx, &wp, p + Vec3::Y * 4.0).unwrap() else { panic!() };
            assert!((w.a.0 - f64::from(p.x)).abs() < 1e-4 && (w.a.1 - f64::from(p.y)).abs() < 1e-4, "{far}: {:?}", w.a);
        }
    }

    #[test]
    fn a_snapped_corner_of_an_upper_storey_is_not_taken_from_the_wall_below() {
        let zero = SceneOrigin::default();
        for far in FAR {
            let mut ed = Editor::new_in_memory().unwrap();
            wall(&mut ed, far, 0.0);
            let upper = ed.model.add_level("Upper", 3.0).unwrap();
            ed.reload().unwrap();
            ed.set_level(upper);
            let (id, ring) = wall(&mut ed, far, 0.01);
            for &corner in &ring {
                let s = snap(SnapKind::Vertex, zero.to_scene([corner.x, corner.y, 0.0]), Some(id));
                assert_eq!(exact(&ed, &s, zero), Some((corner.x, corner.y)), "{far}");
            }
        }
    }

    /// Drags the end grip of `wall` or beam to a snapped face corner of the other wall, 500 km away.
    #[test]
    fn a_wall_end_and_a_beam_end_dragged_to_a_snapped_corner_land_exactly_on_it() {
        use crate::edit3d::grips::{self, grips_of, Role3};
        let far = 500_000.0;
        let mut ed = Editor::new_in_memory().unwrap();
        let (other, ring) = wall(&mut ed, far, 0.0);
        let (id, _) = wall(&mut ed, far, 40.0);
        let member = ed.model.add_catalog_member_type("R 400x400").unwrap();
        let beam = ed
            .model
            .add_beam(&ddc_model::BeamSpec {
                top_level: None,
                level: ed.level,
                member_type: member,
                a: (far + 0.123, far + 20.0, 3.0),
                b: (far + 6.137, far + 20.0, 3.0),
                bulge: 0.0,
                yjust: ddc_model::Just::Center,
                zjust: ddc_model::Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: ddc_model::BeamJoin::default(),
                join_end: ddc_model::BeamJoin::default(),
            })
            .unwrap();
        ed.reload().unwrap();
        let zero = ed.scene_origin();
        let corner = ring[0];
        let to = zero.to_scene([corner.x, corner.y, 0.0]);
        let mut e = crate::edit3d::Edit3d::default();
        e.snap = Some(snap(SnapKind::Vertex, to, Some(other)));
        // the beam first: a wall ending at the corner joins there, and the corner is gone
        let g = grips_of(&ed.model, zero, Target::new(Cat::Beam, beam))
            .into_iter()
            .find(|g| g.role == Role3::End3(1))
            .expect("end grip of the beam");
        let z = g.pos.z;
        e.commit_grip(&mut ed, g, to.with_z(z));
        let b = ed.model.beam(beam).unwrap();
        assert_eq!((b.b.0, b.b.1), (corner.x, corner.y), "beam end");
        ed.reload().unwrap();
        let end = zero.to_scene([far + 6.137, far + 40.456, 0.0]);
        let g = grips_of(&ed.model, zero, Target::new(Cat::Wall, id))
            .into_iter()
            .find(|g| matches!(g.role, Role3::Plan(_)) && (g.pos - end).truncate().length() < 0.1)
            .expect("end grip of the wall");
        let z = g.pos.z;
        e.commit_grip(&mut ed, g, to.with_z(z));
        let w = grips::wall_spec(&ed.model, id).unwrap();
        assert_eq!(w.b, (corner.x, corner.y), "wall end");
    }

    /// What measuring and service runs read of a clicked mark, 500 km away.
    #[test]
    fn a_marked_corner_is_measured_in_model_numbers_and_stays_so_in_the_kept_chain() {
        let far = 500_000.0;
        let mut ed = Editor::new_in_memory().unwrap();
        let (id, ring) = wall(&mut ed, far, 0.0);
        let zero = ed.scene_origin();
        for &corner in &ring {
            let p = zero.to_scene([corner.x, corner.y, 0.0]);
            let s = snap(SnapKind::Vertex, p, Some(id));
            let w = model(&ed, Some(&s), p);
            assert_eq!((w[0], w[1]), (corner.x, corner.y));
            let on = at(&ed, Some(&s), p).unwrap();
            let h = held(&[(p, on)], p, zero);
            assert_eq!((h[0], h[1]), (corner.x, corner.y));
            // off the mark the scene says where the point is
            assert_eq!(at(&ed, Some(&s), p + Vec3::X), None);
        }
    }

    #[test]
    fn a_point_of_a_linked_model_or_of_another_element_stays_where_the_scene_has_it() {
        let zero = SceneOrigin::default();
        for far in FAR {
            let mut ed = Editor::new_in_memory().unwrap();
            let (_, ring) = wall(&mut ed, far, 0.0);
            let (other, _) = wall(&mut ed, far, 40.0);
            let p = zero.to_scene([ring[0].x, ring[0].y, 0.0]);
            for kind in [SnapKind::Vertex, SnapKind::Mid, SnapKind::Edge] {
                // a body of a linked model has no element of this one
                assert_eq!(exact(&ed, &snap(kind, p, None), zero), None, "{far} {kind:?}");
                assert_eq!(exact(&ed, &snap(kind, p, Some(other)), zero), None, "{far} {kind:?}");
            }
        }
    }
}
