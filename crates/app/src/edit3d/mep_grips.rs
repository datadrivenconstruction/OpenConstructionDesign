// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Network-run grips in the shared 3D grip system: axis vertices (`Role3::Ext(k)`, Ctrl for
//! vertical) and whole-run move (`Role3::Ext(MOVE)`). The result is `mep3d::dragged` (an f64 shift
//! added to the previous points) as one `update_mep_run` operation; copy-by-move uses the gizmo (Alt).

use crate::scene_origin::SceneOrigin;
use ddc_model::{Error, Model};
use ddc_render::glam::Vec3;

use super::grips::{Axis3, Grip3, Provider, Role3};
use super::pick::{Cat, Target};
use crate::grips3d::GripKind;

/// Role number of the run-move grip.
pub const MOVE: u32 = u32::MAX;
/// Role numbers of the end-stretch grips: they slide an end along its last leg, and the typed
/// dimension is that leg's length.
pub const STRETCH_START: u32 = u32::MAX - 1;
pub const STRETCH_END: u32 = u32::MAX - 2;
/// How far past the end a stretch grip stands, so it does not cover the vertex grip, m.
const STRETCH_OFF: f32 = 0.15;

pub struct MepGrips;

/// (which end, unit direction out of the run along its end leg) of a stretch grip.
fn stretch_of(g: &Grip3, s: &ddc_model::RunSpec) -> Option<(bool, (f64, f64, f64))> {
    let at_start = match g.role {
        Role3::Ext(STRETCH_START) => true,
        Role3::Ext(STRETCH_END) => false,
        _ => return None,
    };
    let n = s.points.len();
    if n < 2 {
        return None;
    }
    let (e, nb) = if at_start { (s.points[0], s.points[1]) } else { (s.points[n - 1], s.points[n - 2]) };
    let d = (e.0 - nb.0, e.1 - nb.1, e.2 - nb.2);
    let l = (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt();
    (l > 1e-9).then(|| (at_start, (d.0 / l, d.1 / l, d.2 / l)))
}

/// How far a stretch grip moved along its leg, m.
fn stretch_delta(g: &Grip3, u: (f64, f64, f64), to: Vec3) -> f64 {
    let (dx, dy, dz) = g.delta(to);
    dx * u.0 + dy * u.1 + dz * u.2
}

/// Hover text of a run grip.
pub fn hint(g: &Grip3) -> Option<String> {
    if g.target.cat != Cat::Mep {
        return None;
    }
    let k = match g.role {
        Role3::Ext(STRETCH_START | STRETCH_END) => "e3d.grip.mep_stretch",
        Role3::Ext(MOVE) => "e3d.grip.mep_move",
        Role3::Ext(_) => "e3d.grip.mep_vertex",
        _ => return None,
    };
    Some(crate::tr(k, &[]))
}

fn kind(r: &Role3) -> Option<GripKind> {
    match r {
        Role3::Ext(MOVE) => Some(GripKind::Move),
        Role3::Ext(k) => Some(GripKind::Vertex(*k as usize)),
        _ => None,
    }
}

impl Provider for MepGrips {
    fn key(&self) -> &'static str {
        "mep"
    }

    fn owns(&self, t: Target) -> bool {
        t.cat == Cat::Mep
    }

    fn grips(&self, m: &Model, o: SceneOrigin, t: Target) -> Result<Vec<Grip3>, Error> {
        let s = m.mep_run(t.id)?;
        let p = |q: &(f64, f64, f64)| o.to_scene([q.0, q.1, q.2]);
        let mut out: Vec<Grip3> = s
            .points
            .iter()
            .enumerate()
            .map(|(k, q)| {
                let pos = p(q);
                // the dimension is measured from the neighboring axis point
                let anchor = s
                    .points
                    .get(k.wrapping_sub(1))
                    .or(s.points.get(k + 1))
                    .map_or(pos, p);
                Grip3 {
                    target: t,
                    role: Role3::Ext(k as u32),
                    pos,
                    axis: Axis3::Plane(Vec3::Z),
                    anchor,
                }
            })
            .collect();
        for (role, at_start) in [(STRETCH_START, true), (STRETCH_END, false)] {
            let n = s.points.len();
            if n < 2 {
                break;
            }
            let (e, nb) = if at_start { (&s.points[0], &s.points[1]) } else { (&s.points[n - 1], &s.points[n - 2]) };
            let u = (p(e) - p(nb)).normalize_or_zero();
            if u == Vec3::ZERO {
                continue;
            }
            out.push(Grip3 {
                target: t,
                role: Role3::Ext(role),
                pos: p(e) + u * STRETCH_OFF,
                axis: Axis3::Line(u),
                anchor: p(nb) + u * STRETCH_OFF,
            });
        }
        if s.points.len() >= 2 {
            let pos = (p(&s.points[0]) + p(&s.points[1])) * 0.5;
            out.push(Grip3 {
                target: t,
                role: Role3::Ext(MOVE),
                pos,
                axis: Axis3::Plane(Vec3::Z),
                anchor: pos,
            });
        }
        Ok(out)
    }

    fn apply(&self, m: &mut Model, _o: SceneOrigin, g: &Grip3, to: Vec3) -> Result<(), Error> {
        if let Some((at_start, u)) = stretch_of(g, &m.mep_run(g.target.id)?) {
            let d = stretch_delta(g, u, to);
            return if d.abs() < 1e-9 { Ok(()) } else { m.mep_stretch_end(g.target.id, at_start, d) };
        }
        let k = kind(&g.role).ok_or_else(|| Error::Invalid("e3d.err.unsupported".into()))?;
        let s = m.mep_run(g.target.id)?;
        if let GripKind::Vertex(i) = k {
            if i >= s.points.len() {
                return Err(Error::Invalid("e3d.err.unsupported".into()));
            }
        }
        let s = crate::mep3d::dragged(&s, k, g.pos, to);
        m.mep_edit_run(g.target.id, &s)
    }

    fn preview(&self, m: &Model, o: SceneOrigin, g: &Grip3, to: Vec3) -> Result<Vec<Vec<Vec3>>, Error> {
        let cur = m.mep_run(g.target.id)?;
        let s = if let Some((at_start, u)) = stretch_of(g, &cur) {
            let total = ddc_model::run_axis_length(&cur) + stretch_delta(g, u, to);
            ddc_model::with_run_length(&cur, if at_start { 0 } else { 1 }, total)?
        } else if let Some(k) = kind(&g.role) {
            crate::mep3d::dragged(&cur, k, g.pos, to)
        } else {
            return Ok(vec![]);
        };
        let mut out = vec![s
            .points
            .iter()
            .map(|q| o.to_scene([q.0, q.1, q.2]))
            .collect()];
        // connected runs follow: ghosts only, the model is written on release
        out.extend(crate::mep_follow::run_ghosts(m, g.target.id, &s, o)?);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit3d::grips;

    fn run(ed: &mut crate::editor::Editor) -> i64 {
        crate::mep3d::demo(ed).unwrap();
        let mut ids: Vec<i64> = ed.model.mep_run_info().unwrap().keys().copied().collect();
        ids.sort_unstable();
        // flat and free: a branch tees into the main duct, which would block a lifted vertex
        ids.into_iter()
            .rev()
            .find(|&i| ed.model.mep_run(i).unwrap().slope == 0.0)
            .expect("a flat run")
    }

    #[test]
    fn mep_grips_go_through_the_shared_provider() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let id = run(&mut ed);
        let t = Target::new(Cat::Mep, id);
        let p = grips::provider_for(t).expect("mep provider");
        assert_eq!(
            p.key(),
            "mep",
            "one 3D grip system: the run is owned by the adapter"
        );
        let gs = grips::grips_of(&ed.model, crate::scene_origin::SceneOrigin::level(ed.elevation), t);
        let before = ed.model.mep_run(id).unwrap();
        assert_eq!(gs.len(), before.points.len() + 3, "vertices, the move grip and two end-stretch grips");
        let v0 = gs.iter().find(|g| g.role == Role3::Ext(0)).unwrap().clone();
        assert!(v0.lifts(), "Ctrl lifts a run vertex");
        // vertex: an f64 shift added to the previous point; one operation is one undo step
        let z0 = ed.elevation;
        let to = v0.pos + Vec3::new(0.5, 0.0, 0.25);
        let g = v0.clone();
        ed.run_op(crate::editor::OpFn(std::sync::Arc::new(
            move |m: &mut Model| grips::apply(m, crate::scene_origin::SceneOrigin::level(z0), &g, to),
        )))
        .unwrap();
        let after = ed.model.mep_run(id).unwrap();
        assert!((after.points[0].0 - before.points[0].0 - 0.5).abs() < 1e-6);
        assert!((after.points[0].2 - before.points[0].2 - 0.25).abs() < 1e-6);
        assert_eq!(after.points[1], before.points[1]);
        ed.undo();
        assert_eq!(ed.model.mep_run(id).unwrap().points, before.points);
        // whole-run move
        let mv = gs
            .iter()
            .find(|g| g.role == Role3::Ext(MOVE))
            .unwrap()
            .clone();
        let to = mv.pos + Vec3::new(0.0, 1.0, 0.0);
        grips::apply(&mut ed.model, crate::scene_origin::SceneOrigin::level(z0), &mv, to).unwrap();
        let moved = ed.model.mep_run(id).unwrap();
        for (a, b) in moved.points.iter().zip(&before.points) {
            assert!((a.1 - b.1 - 1.0).abs() < 1e-6 && (a.0 - b.0).abs() < 1e-9);
        }
    }

    #[test]
    fn the_end_grips_stretch_a_run_along_its_leg_and_undo_in_one_step() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let id = run(&mut ed);
        let t = Target::new(Cat::Mep, id);
        let before = ed.model.mep_run(id).unwrap();
        let len0 = ddc_model::run_axis_length(&before);
        let gs = grips::grips_of(&ed.model, crate::scene_origin::SceneOrigin::level(ed.elevation), t);
        assert_eq!(gs.len(), before.points.len() + 3, "vertices, move and two stretch grips");
        let st = gs.iter().find(|g| g.role == Role3::Ext(STRETCH_END)).unwrap().clone();
        let Axis3::Line(u) = &st.axis else { panic!("a stretch grip slides along a line") };
        let u = *u;
        // the typed dimension is the length of the end leg
        let (e, nb) = (before.points[before.points.len() - 1], before.points[before.points.len() - 2]);
        let leg = ((e.0 - nb.0).powi(2) + (e.1 - nb.1).powi(2) + (e.2 - nb.2).powi(2)).sqrt();
        assert!((st.value(st.pos) as f64 - leg).abs() < 1e-3, "{} vs {leg}", st.value(st.pos));
        assert!(hint(&st).is_some_and(|h| h != "e3d.grip.mep_stretch"), "the grip has a hover text");
        let z0 = ed.elevation;
        let to = st.pos + u * 0.5;
        let g = st.clone();
        ed.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut Model| grips::apply(m, crate::scene_origin::SceneOrigin::level(z0), &g, to))))
            .unwrap();
        let after = ed.model.mep_run(id).unwrap();
        assert!((ddc_model::run_axis_length(&after) - len0 - 0.5).abs() < 1e-4);
        assert_eq!(after.points[0], before.points[0], "the other end stays");
        ed.undo();
        assert_eq!(ed.model.mep_run(id).unwrap().points, before.points);
        // a drag that would leave less than the least end leg is refused with its reason
        let back = st.pos - u * (leg as f32 + 1.0);
        assert!(grips::preview(&ed.model, crate::scene_origin::SceneOrigin::level(z0), &st, back).is_err());
    }
}

