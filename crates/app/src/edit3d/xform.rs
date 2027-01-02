// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Move/rotate of the 3D selection using existing model operations. Order: move/rotate in
//! plan via the shared edit operation (`move/copy/rotate_elements`), then vertical and structural
//! elements via one batch edit (`apply_edits`), then the rest via their own `update_*`.
//! Returns the number of operations (one editor undo step reverts them); on error
//! the operations already done are rolled back.

use ddc_model::{Edit, Error, Model};
use ddc_render::glam::Vec3;

use super::grips::{ceiling_spec, elev, opening_row, wall_spec};
use super::math::{f3, rotate3, typed};
use crate::scene_origin::SceneOrigin;
use super::pick::{Cat, Target};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Xform {
    Move(Vec3),
    /// Rotation by `angle` (rad, counterclockwise when looking from the axis end) about an axis through `pivot`.
    Rotate {
        pivot: Vec3,
        axis: Vec3,
        angle: f32,
    },
    /// Mirror in the vertical plane through the plan line `a`→`b` (heights are ignored).
    Mirror { a: Vec3, b: Vec3 },
    /// Linear array: `count` placements in all, original included; copy `k` sits at `k * step`.
    Array { step: Vec3, count: u32 },
}

impl Xform {
    pub fn is_identity(&self) -> bool {
        match *self {
            Xform::Move(d) => d.length_squared() < 1e-12,
            Xform::Rotate { angle, .. } => angle.abs() < 1e-7,
            Xform::Mirror { a, b } => (b - a).truncate().length_squared() < 1e-12,
            Xform::Array { step, .. } => step.length_squared() < 1e-12,
        }
    }

    /// Image of a scene point (for preview).
    pub fn point(&self, p: Vec3) -> Vec3 {
        match *self {
            Xform::Move(d) => p + d,
            Xform::Rotate { pivot, axis, angle } => {
                super::math::v3(rotate3(f3(p), f3(pivot), f3(axis), angle as f64))
            }
            Xform::Mirror { a, b } => {
                let d = (b - a).truncate().normalize_or_zero();
                let r = (p - a).truncate();
                let along = d * r.dot(d);
                let m = a.truncate() + along + (along - r);
                Vec3::new(m.x, m.y, p.z)
            }
            // the preview of an array is its first copy
            Xform::Array { step, .. } => p + step,
        }
    }

    /// The transform that undoes this one.
    pub fn back(&self) -> Xform {
        match *self {
            Xform::Move(d) => Xform::Move(-d),
            Xform::Rotate { pivot, axis, angle } => Xform::Rotate { pivot, axis, angle: -angle },
            Xform::Mirror { .. } => *self,
            Xform::Array { step, .. } => Xform::Move(-step),
        }
    }

    fn vertical(&self) -> Option<f64> {
        match *self {
            Xform::Rotate { axis, angle, .. } if axis.normalize_or_zero().z.abs() > 0.999 => {
                Some(angle as f64 * axis.z.signum() as f64)
            }
            _ => None,
        }
    }
}

fn bad(s: &str) -> Error {
    Error::Invalid(s.into())
}

fn rot2(p: (f64, f64), c: (f64, f64), a: f64) -> (f64, f64) {
    let (s, k) = a.sin_cos();
    let (x, y) = (p.0 - c.0, p.1 - c.1);
    (c.0 + x * k - y * s, c.1 + x * s + y * k)
}

/// Our target from a model edit target (for copies).
pub fn from_modify(t: ddc_model::Target) -> Option<Target> {
    use ddc_model::Target as T;
    Some(match t {
        T::Wall(i) => Target::new(Cat::Wall, i),
        T::Opening(i) => Target::new(Cat::Opening, i),
        T::Curtain(i) => Target::new(Cat::Curtain, i),
        T::Slab(i) => Target::new(Cat::Slab, i),
        T::Room(i) => Target::new(Cat::Room, i),
        T::Component(i) => Target::new(Cat::Comp, i),
        T::Solid(i) => Target::new(Cat::Ext(crate::scene_ids::EXT_SOLID), i),
        T::Mass(i) => Target::new(Cat::Ext(crate::scene_ids::EXT_MASS), i),
        T::Topo(i) => Target::new(Cat::Ext(crate::scene_ids::EXT_TOPO), i),
        T::Roof(i) => Target::new(Cat::Roof, i),
        T::Stair(i) => Target::new(Cat::Stair, i),
        T::Railing(i) => Target::new(Cat::Railing, i),
        T::Column(i) => Target::new(Cat::Column, i),
        T::Beam(i) => Target::new(Cat::Beam, i),
        T::Ceiling(i) => Target::new(Cat::Ceiling, i),
        T::MepRun(i) => Target::new(Cat::Mep, i),
        _ => return None,
    })
}

/// Stairs and railings move in 3D by their own values; their copies are the plan operation's.
fn datum(t: &Target) -> Option<ddc_model::Target> {
    match t.cat {
        Cat::Stair => Some(ddc_model::Target::Stair(t.id)),
        Cat::Railing => Some(ddc_model::Target::Railing(t.id)),
        _ => None,
    }
}

/// Kinds without a plan target of their own (`Target::modify`) that the plan operation takes: with
/// it goes what is on them, and their copies keep their data.
fn shared(t: &Target) -> Option<ddc_model::Target> {
    use ddc_model::Target as T;
    match t.cat {
        Cat::Column => Some(T::Column(t.id)),
        Cat::Beam => Some(T::Beam(t.id)),
        Cat::Roof => Some(T::Roof(t.id)),
        Cat::Ceiling => Some(T::Ceiling(t.id)),
        _ => None,
    }
}

/// What is copied by one plan operation: `ts`, and the footings under its columns.
fn copied(m: &Model, ts: &[Target], plan: &[ddc_model::Target]) -> Result<Vec<ddc_model::Target>, Error> {
    use ddc_model::Target as T;
    let mut out = plan.to_vec();
    out.extend(ts.iter().filter_map(datum));
    out.extend(ts.iter().filter(|t| t.cat == Cat::Mep).map(|t| T::MepRun(t.id)));
    for c in ts.iter().filter(|t| t.cat == Cat::Column) {
        for f in m.footings_of_column(c.id)?.into_iter().map(T::Footing) {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    Ok(out)
}

fn room_spec(m: &Model, id: i64) -> Result<ddc_model::RoomSpec, Error> {
    let sql = "SELECT level,name,number,px,py,height FROM room WHERE id=?1";
    Ok(m.sql().query_row(sql, [id], |r| {
        Ok(ddc_model::RoomSpec {
            level: r.get(0)?,
            name: r.get(1)?,
            number: r.get(2)?,
            point: (r.get(3)?, r.get(4)?),
            height: r.get(5)?,
        })
    })?)
}

/// Where `s` stands `dz` higher: on a slope the height of a component lying in it counts along the normal.
fn lifted(m: &Model, s: &ddc_model::CompSpec, dz: f64) -> Result<(f64, f64, f64), Error> {
    let (x, y, off) = s.at;
    if let ddc_model::CompHost::Roof { id, plumb } = s.host {
        let plumb = m.stands_plumb(s.ctype, plumb)?;
        if let Some(at) = m.roof_lift(id, s.at, dz, plumb)? {
            return Ok(at);
        }
    }
    Ok((x, y, off + dz))
}

/// The height of a hosted component counts from its host: it rises with a host in `ts`.
fn on_one_of(host: ddc_model::CompHost, ts: &[Target]) -> bool {
    use ddc_model::CompHost as H;
    let has = |c: Cat, id: i64| ts.contains(&Target::new(c, id));
    match host {
        H::Wall(i) => has(Cat::Wall, i),
        H::Floor(i) => has(Cat::Slab, i),
        H::Ceiling(i) => has(Cat::Ceiling, i),
        H::Roof { id, .. } => has(Cat::Roof, id),
        H::None => false,
    }
}

/// Transform targets; `copy` copies (supported for plan edits, columns, beams,
/// roofs, ceilings). Ok(n) means n model operations were done.
/// Nothing done is an error (`e3d.err.noop` or `e3d.err.unsupported`): a tool record
/// with no changes does not become an undo step.
///
/// The points of `x` are model plan points here, heights above `z0`; see [`apply_at`].
pub fn apply(m: &mut Model, z0: f64, ts: &[Target], x: &Xform, copy: bool) -> Result<usize, Error> {
    apply_at(m, SceneOrigin::level(z0), ts, x, copy)
}

/// [`apply`] with the points of `x` in a scene whose zero is `o`.
pub fn apply_at(m: &mut Model, o: SceneOrigin, ts: &[Target], x: &Xform, copy: bool) -> Result<usize, Error> {
    apply_made(m, o, ts, x, copy, &mut vec![])
}

/// The copies of `ts` by `x`.
pub(crate) fn copies_at(m: &mut Model, o: SceneOrigin, ts: &[Target], x: &Xform) -> Result<Vec<ddc_model::Target>, Error> {
    let mut made = vec![];
    apply_made(m, o, ts, x, true, &mut made)?;
    Ok(made)
}

fn apply_made(
    m: &mut Model,
    o: SceneOrigin,
    ts: &[Target],
    x: &Xform,
    copy: bool,
    made: &mut Vec<ddc_model::Target>,
) -> Result<usize, Error> {
    // a group keeps a turn about a vertical axis only, and the plan operation writes it down
    if matches!(x, Xform::Rotate { .. }) && !copy && x.vertical().is_none() {
        let items: Vec<(String, i64)> = ts
            .iter()
            .filter_map(|t| crate::clip_tools::pick_item(*t))
            .collect();
        let refs: Vec<(&str, i64)> = items.iter().map(|i| (i.0.as_str(), i.1)).collect();
        m.reject_group_turn(&refs)?;
    }
    // mass history does not store rotation: refuse with an explanation, the model is untouched
    if matches!(x, Xform::Rotate { .. })
        && ts.iter().any(|t| t.cat == Cat::Ext(crate::scene_ids::EXT_MASS))
    {
        return Err(bad("elem.no.mass_turn"));
    }
    // rollback goes to this journal mark, not by a count of ops: a miscount must never undo
    // an edit made before this one
    let mark = m.op_top()?;
    let mut n = 0;
    let keys = if copy { super::gap_live::keys(ts) } else { vec![] };
    let gaps = m.gap_mark(&keys)?;
    let mut done = run(m, o, ts, x, copy, &mut n, made);
    if let Some(g) = gaps.as_ref().filter(|_| done.is_ok() && n > 0) {
        done = m.copy_gap_rules(&keys, g, &[]).map(|op| n += usize::from(op));
    }
    match done {
        Ok(()) if n == 0 => {
            let none = ts.iter().all(|t| !supported(t.cat));
            Err(bad(if none && !x.is_identity() {
                "e3d.err.unsupported"
            } else {
                "e3d.err.noop"
            }))
        }
        Ok(()) => Ok(n),
        Err(e) => match m.rollback_to(mark) {
            Ok(_) => Err(e),
            Err(u) => Err(Error::Invalid(format!("{e}; rollback failed: {u}"))),
        },
    }
}

/// Categories the gizmo moves (a panel with its curtain wall, external ones via their own provider).
pub fn supported(c: Cat) -> bool {
    match c {
        Cat::Panel => false,
        Cat::Ext(code) => {
            super::pick::native_ext(code) || super::pick::ext_plan_target(code, 0).is_some()
        }
        _ => true,
    }
}

/// Foundation and framing families (and ramps) live in the plan: they take part in horizontal
/// moves, turns, mirrors and arrays through the shared model operations, but have no height of
/// their own to shift. Solids, masses and terrains lift, so they are not plan-only.
fn plan_only(t: &Target) -> bool {
    matches!(t.cat, Cat::Ext(c) if !super::pick::native_ext(c)) && t.modify().is_some()
}

/// The selection as the plan operation moves it.
pub(super) fn plan_targets(ts: &[Target]) -> Vec<ddc_model::Target> {
    ts.iter().filter_map(|t| t.modify().or_else(|| shared(t))).collect()
}

/// Every kind the model knows, with those a 3D move writes by their own values.
fn model_targets(ts: &[Target]) -> Vec<ddc_model::Target> {
    let own = |t: &Target| match t.cat {
        Cat::Mep => Some(ddc_model::Target::MepRun(t.id)),
        _ => datum(t),
    };
    ts.iter().filter_map(|t| t.modify().or_else(|| shared(t)).or_else(|| own(t))).collect()
}

fn in_a_group(m: &Model, ts: &[Target]) -> Result<bool, Error> {
    for (kind, id) in ts.iter().filter_map(|t| crate::clip_tools::pick_item(*t)) {
        if m.group_of(&kind, id)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Mirror and array reuse the plan operations, so every target must have one.
fn all_plan(ts: &[Target]) -> Result<Vec<ddc_model::Target>, Error> {
    let plan: Vec<ddc_model::Target> = ts.iter().filter_map(|t| t.modify()).collect();
    if plan.len() != ts.len() {
        return Err(bad("e3d.err.unsupported"));
    }
    Ok(plan)
}

/// Kinds of `ts` the transform leaves in place, without repeats.
pub fn skipped(ts: &[Target]) -> Vec<Cat> {
    let mut out: Vec<Cat> = vec![];
    for t in ts.iter().filter(|t| !supported(t.cat)) {
        if !out.contains(&t.cat) {
            out.push(t.cat);
        }
    }
    out
}

/// Status text for a transform that touched only part of the selection, as the plan tools say it.
pub fn partial_note(ts: &[Target], x: &Xform, copy: bool) -> Option<String> {
    let cats = skipped(ts);
    if cats.is_empty() {
        return None;
    }
    let mut names: Vec<String> = vec![];
    for c in cats {
        let n = crate::tr(&format!("e3d.cat.{}", c.key()), &[]);
        if !names.contains(&n) {
            names.push(n);
        }
    }
    let op = match (x, copy) {
        (Xform::Rotate { .. }, _) => "rotate",
        (Xform::Move(_), true) => "copy",
        (Xform::Move(_), false) => "move",
        (Xform::Mirror { .. }, _) => "mirror",
        (Xform::Array { .. }, _) => "array",
    };
    let kinds = names.join(", ");
    Some(crate::tr("mt.partial", &[("op", op), ("kinds", kinds.as_str())]))
}

/// Runs alone go through the network follow-up: joins follow, and an end on a device connector
/// refuses. The same with other targets, which move after them: only their devices may be left.
fn write_runs(m: &mut Model, ts: &[Target], edits: &[(i64, ddc_model::RunSpec)]) -> Result<(), Error> {
    match edits {
        [] => Ok(()),
        [(id, r)] if ts.len() == 1 => m.mep_edit_run(*id, r),
        _ if edits.len() == ts.len() => m.mep_edit_runs(edits),
        _ => m.mep_edit_runs_with(edits, &model_targets(ts)),
    }
}

fn run(
    m: &mut Model,
    o: SceneOrigin,
    ts: &[Target],
    x: &Xform,
    copy: bool,
    n: &mut usize,
    made: &mut Vec<ddc_model::Target>,
) -> Result<(), Error> {
    if x.is_identity() || ts.is_empty() {
        return Ok(());
    }
    let mut plan_ts = plan_targets(ts);
    let mut edits: Vec<Edit> = vec![];
    let plan_at = |p: Vec3| {
        let q = o.to_world(p);
        (q[0], q[1])
    };
    match *x {
        Xform::Move(d) => {
            let (dx, dy, dz) = (typed(d.x), typed(d.y), typed(d.z));
            let flat = dx.abs() + dy.abs() > 1e-9;
            let lift = dz.abs() > 1e-9;
            if lift && ts.iter().any(plan_only) {
                return Err(bad("e3d.err.plan_only"));
            }
            // a move by whole storeys goes onto the level there, as a copy to a level does
            let up = |m: &Model, level: i64| match copy {
                true => Ok(None),
                false => m.level_by_step(level, dz),
            };
            // targets the vertical applies to: the originals or their copies
            let mut zs: Vec<Target> = ts.to_vec();
            // runs move first: a device moved afterwards finds no run at its old connector
            if !copy {
                let mut runs = vec![];
                for t in ts.iter().filter(|t| t.cat == Cat::Mep) {
                    let mut r = m.mep_run(t.id)?;
                    r.points
                        .iter_mut()
                        .for_each(|q| *q = (q.0 + dx, q.1 + dy, q.2 + dz));
                    r.level = up(m, r.level)?.unwrap_or(r.level);
                    runs.push((t.id, r));
                    *n += 1;
                }
                write_runs(m, ts, &runs)?;
            }
            // solids, masses and terrains lift together in one model operation
            let mut lifted: Vec<ddc_model::Target> = vec![];
            if flat && !copy && !plan_ts.is_empty() {
                m.move_elements(&plan_ts, (dx, dy))?;
                *n += 1;
            }
            let mv = if copy { copied(m, ts, &plan_ts)? } else { vec![] };
            if !mv.is_empty() {
                let new = m.copy_openings_raised(&mv, (dx, dy, if lift { dz } else { 0.0 }))?;
                *n += 1;
                zs.retain(|t| t.cat == Cat::Mesh);
                zs.extend(new.iter().copied().filter_map(from_modify));
                made.extend(new);
            }
            // everything the plan operation takes is in place by now; its height is left
            let holes: Vec<i64> = zs.iter().filter(|t| t.cat == Cat::Opening).map(|t| t.id).collect();
            for t in &zs {
                let id = t.id;
                match t.cat {
                    Cat::Ext(e) if lift && super::pick::native_ext(e) => {
                        lifted.extend(t.modify());
                    }
                    Cat::Wall if lift => {
                        let mut spec = wall_spec(m, id)?;
                        match up(m, spec.level)? {
                            Some(l) => spec.level = l,
                            None => spec.base_offset += dz,
                        }
                        edits.push(Edit::Wall {
                            id,
                            spec,
                            bulge: m.wall_bulge(id)?,
                        });
                    }
                    // a copied one has its height already
                    Cat::Opening if lift && !copy => {
                        let (wall, mut spec) = opening_row(m, id)?;
                        if !zs.contains(&Target::new(Cat::Wall, wall)) {
                            spec.sill += dz;
                            m.opening_fits(wall, &spec)?;
                            m.opening_under_top(wall, Some(id), &spec)?;
                            m.opening_free(id, &spec, &holes)?;
                            edits.push(Edit::Opening { id, wall, spec });
                        }
                    }
                    Cat::Slab if lift => {
                        let (level, slab_type, offset): (i64, i64, f64) = m.sql().query_row(
                            "SELECT level, stype, offset FROM slab WHERE id=?1",
                            [id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )?;
                        let (level, offset) = match up(m, level)? {
                            Some(l) => (l, offset),
                            None => (level, offset + dz),
                        };
                        edits.push(Edit::Slab { id, level, slab_type, offset });
                    }
                    Cat::Curtain if lift => {
                        let (level, name, base): (i64, String, f64) = m.sql().query_row(
                            "SELECT level, name, base_offset FROM curtain_wall WHERE id=?1",
                            [id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )?;
                        let (level, base_offset) = match up(m, level)? {
                            Some(l) => (l, base),
                            None => (level, base + dz),
                        };
                        edits.push(Edit::CurtainProps { id, level, name, base_offset });
                    }
                    Cat::Column if lift => {
                        let mut spec = m.column(id)?;
                        match up(m, spec.level)? {
                            Some(l) => {
                                spec.level = l;
                                if let Some(t) = spec.top_level {
                                    match up(m, t)? {
                                        Some(t) => spec.top_level = Some(t),
                                        None => spec.top_offset += dz,
                                    }
                                }
                            }
                            None => {
                                spec.base_offset += dz;
                                spec.top_offset += dz;
                            }
                        }
                        edits.push(Edit::Column { id, spec });
                    }
                    Cat::Beam if lift => {
                        let mut spec = m.beam(id)?;
                        match up(m, spec.level)? {
                            Some(l) => {
                                spec.level = l;
                                if let Some(t) = spec.top_level {
                                    spec.top_level = up(m, t)?.or(Some(t));
                                }
                            }
                            None => {
                                spec.a.2 += dz;
                                spec.b.2 += dz;
                            }
                        }
                        edits.push(Edit::Beam { id, spec });
                    }
                    // a room has no height of its own: it only goes from level to level
                    Cat::Room if lift && !copy => {
                        let mut spec = room_spec(m, id)?;
                        if let Some(l) = up(m, spec.level)? {
                            spec.level = l;
                            edits.push(Edit::Room { id, spec });
                        }
                    }
                    _ => {}
                }
            }
            if !edits.is_empty() {
                // lifting a copied floor must not take the walls still standing on the original
                if copy {
                    m.apply_edits_as_stated(&edits)?;
                } else {
                    m.apply_edits(&edits)?;
                }
                *n += 1;
            }
            if !lifted.is_empty() {
                m.lift_elements(&lifted, dz)?;
                *n += 1;
            }
            let sh = |p: (f64, f64)| (p.0 + dx, p.1 + dy);
            for t in &zs {
                let id = t.id;
                match t.cat {
                    Cat::Roof if lift => {
                        let mut r = m.roof(id)?;
                        match up(m, r.level)? {
                            Some(l) => r.level = l,
                            None => r.offset += dz,
                        }
                        m.update_roof(id, &r)?;
                        *n += 1;
                    }
                    Cat::Ceiling if lift => {
                        let mut c = ceiling_spec(m, id)?;
                        match up(m, c.level)? {
                            Some(l) => c.level = l,
                            None => c.height += dz,
                        }
                        m.update_ceiling(id, &c)?;
                        *n += 1;
                    }
                    Cat::Stair if !copy => {
                        let mut s = m.stair(id)?;
                        s.origin = sh(s.origin);
                        match up(m, s.level)? {
                            Some(l) => {
                                s.level = l;
                                match up(m, s.top_level)? {
                                    Some(t) => s.top_level = t,
                                    None => s.top_offset += dz,
                                }
                            }
                            None => {
                                s.base_offset += dz;
                                s.top_offset += dz;
                            }
                        }
                        m.update_stair(id, &s)?;
                        *n += 1;
                    }
                    Cat::Railing if !copy => {
                        let p = m.railing_path(id)?;
                        // a hosted railing follows its host
                        if !p.is_empty() && m.railing_follows(id)?.is_none() {
                            let p: Vec<_> =
                                p.iter().map(|q| (q.0 + dx, q.1 + dy, q.2 + dz)).collect();
                            m.set_railing_path(id, &p)?;
                            *n += 1;
                        }
                    }
                    Cat::Comp if lift => {
                        let mut s = m.component(id)?;
                        if !on_one_of(s.host, &zs) {
                            let to = if s.host == ddc_model::CompHost::None { up(m, s.level)? } else { None };
                            match to {
                                Some(l) => s.level = l,
                                None => s.at = self::lifted(m, &s, dz)?,
                            }
                            // the pipes and ducts at a copy are those of the original
                            if copy {
                                m.update_component(id, &s)?;
                            } else {
                                m.mep_update_device(id, &s)?;
                            }
                            *n += 1;
                        }
                    }
                    Cat::Mep if copy && lift => {
                        let mut r = m.mep_run(id)?;
                        r.points.iter_mut().for_each(|q| q.2 += dz);
                        m.update_mep_run(id, &r)?;
                        *n += 1;
                    }
                    Cat::Mesh if !copy => {
                        m.move_mesh(id, (dx, dy, dz))?;
                        *n += 1;
                    }
                    // a copy is in place in plan already; only its height is left
                    Cat::Stair if lift => {
                        let mut s = m.stair(id)?;
                        s.base_offset += dz;
                        s.top_offset += dz;
                        m.update_stair(id, &s)?;
                        *n += 1;
                    }
                    Cat::Railing if lift => {
                        let p = m.railing_path(id)?;
                        if !p.is_empty() && m.railing_follows(id)?.is_none() {
                            let p: Vec<_> = p.iter().map(|q| (q.0, q.1, q.2 + dz)).collect();
                            m.set_railing_path(id, &p)?;
                            *n += 1;
                        }
                    }
                    Cat::Mesh if copy => return Err(bad("e3d.err.copy")),
                    _ => {}
                }
            }
            if lift && !copy && m.follow_storey(&model_targets(ts), dz)? {
                *n += 1;
            }
        }
        Xform::Mirror { a, b } => {
            let plan = all_plan(ts)?;
            made.extend(m.mirror_elements(&plan, plan_at(a), plan_at(b), copy)?);
            *n += 1;
        }
        Xform::Array { step, count } => {
            if count < 2 {
                return Err(bad("e3d.err.array_count"));
            }
            if step.z.abs() > 1e-6 && ts.iter().any(plan_only) {
                return Err(bad("e3d.err.plan_only"));
            }
            let plan = all_plan(ts)?;
            let vs: Vec<(f64, f64)> = (1..count)
                .map(|k| (typed(step.x) * k as f64, typed(step.y) * k as f64))
                .collect();
            made.extend(m.copy_elements(&plan, &vs)?);
            *n += 1;
        }
        Xform::Rotate { pivot, axis, angle } => {
            let Some(a) = x.vertical() else {
                return tilt(m, o, ts, pivot, axis, angle as f64, copy, n, made);
            };
            let c = plan_at(pivot);
            let r2 = |p: (f64, f64)| rot2(p, c, a);
            let turn = [[a.cos(), -a.sin()], [a.sin(), a.cos()]];
            // a group turns as one: by the operation that writes its turn down
            let grouped = !copy && in_a_group(m, ts)?;
            if grouped {
                plan_ts = model_targets(ts);
            }
            if !copy && !grouped {
                let mut runs = vec![];
                for t in ts.iter().filter(|t| t.cat == Cat::Mep) {
                    let mut r = m.mep_run(t.id)?;
                    r.map_plan(turn, r2);
                    runs.push((t.id, r));
                    *n += 1;
                }
                write_runs(m, ts, &runs)?;
            }
            if copy {
                plan_ts = copied(m, ts, &plan_ts)?;
            }
            if !plan_ts.is_empty() {
                made.extend(m.rotate_elements(&plan_ts, c, a, copy)?);
                *n += 1;
            }
            for t in ts {
                let id = t.id;
                match t.cat {
                    Cat::Mesh => return Err(bad("e3d.err.unsupported")),
                    _ if grouped => {}
                    Cat::Stair if !copy => {
                        let mut s = m.stair(id)?;
                        s.origin = r2(s.origin);
                        s.angle += a;
                        m.update_stair(id, &s)?;
                        *n += 1;
                    }
                    Cat::Railing if !copy => {
                        let p = m.railing_path(id)?;
                        if !p.is_empty() && m.railing_follows(id)?.is_none() {
                            let p: Vec<_> = p
                                .iter()
                                .map(|q| {
                                    let r = r2((q.0, q.1));
                                    (r.0, r.1, q.2)
                                })
                                .collect();
                            m.set_railing_path(id, &p)?;
                            *n += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

/// Rotation about a non-vertical axis: only beams (ends in 3D) and columns (they become tilted).
#[allow(clippy::too_many_arguments)]
fn tilt(
    m: &mut Model,
    o: SceneOrigin,
    ts: &[Target],
    pivot: Vec3,
    axis: Vec3,
    angle: f64,
    copy: bool,
    n: &mut usize,
    made: &mut Vec<ddc_model::Target>,
) -> Result<(), Error> {
    if ts.iter().any(|t| !matches!(t.cat, Cat::Beam | Cat::Column)) {
        return Err(bad("e3d.err.tilt"));
    }
    // the plan has no such turn: a copy is made in place, then turned
    let turned: Vec<Target> = if copy {
        let mv: Vec<_> = ts.iter().filter_map(shared).collect();
        *n += 1;
        let new = m.copy_elements(&mv, &[(0.0, 0.0)])?;
        made.extend(new.iter().copied());
        new.into_iter().filter_map(from_modify).collect()
    } else {
        ts.to_vec()
    };
    let (pv, ax) = (o.to_world(pivot), f3(axis));
    let rot = |p: [f64; 3]| rotate3(p, pv, ax, angle);
    let mut edits = vec![];
    for t in &turned {
        let id = t.id;
        if t.cat == Cat::Beam {
            let mut b = m.beam(id)?;
            let e = elev(m, b.level)?;
            let go = |p: (f64, f64, f64)| {
                let q = rot([p.0, p.1, p.2 + e]);
                (q[0], q[1], q[2] - e)
            };
            b.a = go(b.a);
            b.b = go(b.b);
            edits.push(Edit::Beam { id, spec: b });
        } else {
            let mut c = m.column(id)?;
            let eb = elev(m, c.level)?;
            let et = elev(m, c.top_level.unwrap_or(c.level))?;
            let top_xy = c.top_at.unwrap_or(c.at);
            let base = rot([c.at.0, c.at.1, eb + c.base_offset]);
            let top = rot([top_xy.0, top_xy.1, et + c.top_offset]);
            if top[2] - base[2] < 0.01 {
                return Err(bad("e3d.err.upside_down"));
            }
            c.at = (base[0], base[1]);
            c.base_offset = base[2] - eb;
            c.top_at = Some((top[0], top[1]));
            c.top_offset = top[2] - et;
            edits.push(Edit::Column { id, spec: c });
        }
    }
    m.apply_edits(&edits)?;
    *n += 1;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ddc_model::{BeamJoin, BeamSpec, ColumnSpec, Just, LayerSpec, WallSpec};

    pub(crate) struct T {
        pub m: Model,
        pub lv: i64,
        pub top: i64,
        pub wt: i64,
        pub mt: i64,
    }

    pub(crate) fn base() -> T {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let top = m.add_level("L2", 3.0).unwrap();
        let layer = [LayerSpec {
            material: "c".into(),
            thickness: 0.2,
        }];
        let wt = m.add_wall_type("W", &layer).unwrap();
        let mt = m.add_catalog_member_type("R 400x400").unwrap();
        T { m, lv, top, wt, mt }
    }

    pub(crate) fn wall(t: &mut T, a: (f64, f64), b: (f64, f64)) -> i64 {
        t.m.add_wall(&WallSpec {
            a,
            b,
            level: t.lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t.wt,
            offset0: None,
        })
        .unwrap()
    }

    pub(crate) fn column(t: &mut T, at: (f64, f64)) -> i64 {
        t.m.add_column(&ColumnSpec {
            level: t.lv,
            top_level: Some(t.top),
            member_type: t.mt,
            structural: true,
            at,
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap()
    }

    pub(crate) fn beam(t: &mut T, a: (f64, f64, f64), b: (f64, f64, f64)) -> i64 {
        t.m.add_beam(&BeamSpec {
            top_level: None,
            level: t.lv,
            member_type: t.mt,
            a,
            b,
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::default(),
            join_end: BeamJoin::default(),
        })
        .unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// The scene's zero is the model point 1000;500 at height 3: a pivot or an axis at the scene
    /// point 2;1 is the model point 1002;501.
    #[test]
    fn turns_and_mirrors_stand_right_with_the_scene_away_from_zero() {
        let o = SceneOrigin { x: 1000.0, y: 500.0, z: 3.0 };
        let turn = |axis, angle| Xform::Rotate { pivot: Vec3::new(2.0, 1.0, 0.0), axis, angle };
        let quarter = std::f32::consts::FRAC_PI_2;
        let mut t = base();
        let c = column(&mut t, (1005.0, 501.0));
        let ts = [Target::new(Cat::Column, c)];
        apply_at(&mut t.m, o, &ts, &turn(Vec3::Z, quarter), false).unwrap();
        let at = t.m.column(c).unwrap().at;
        assert!(near(at.0, 1002.0) && near(at.1, 504.0), "{at:?}");

        // about the X axis through 1002;501 at height 3: one metre above goes one metre to -Y
        let b = beam(&mut t, (1002.0, 501.0, 4.0), (1006.0, 501.0, 4.0));
        let ts = [Target::new(Cat::Beam, b)];
        apply_at(&mut t.m, o, &ts, &turn(Vec3::X, quarter), false).unwrap();
        let s = t.m.beam(b).unwrap();
        for (p, x) in [(s.a, 1002.0), (s.b, 1006.0)] {
            assert!(near(p.0, x) && near(p.1, 500.0) && near(p.2, 3.0), "{p:?}");
        }

        // mirrored in the line x = 1002
        let w = wall(&mut t, (1003.0, 502.0), (1006.0, 502.0));
        let ts = [Target::new(Cat::Wall, w)];
        let x = Xform::Mirror { a: Vec3::new(2.0, 0.0, 0.0), b: Vec3::new(2.0, 5.0, 0.0) };
        apply_at(&mut t.m, o, &ts, &x, false).unwrap();
        let s = wall_spec(&t.m, w).unwrap();
        let mut xs = [s.a.0, s.b.0];
        xs.sort_by(f64::total_cmp);
        assert!(near(xs[0], 998.0) && near(xs[1], 1001.0), "{:?} {:?}", s.a, s.b);
        assert!(near(s.a.1, 502.0) && near(s.b.1, 502.0));
    }

    #[test]
    fn move_3d_mixed_then_rollback_by_count() {
        let mut t = base();
        let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
        let c = column(&mut t, (1.0, 1.0));
        let b = beam(&mut t, (0.0, 2.0, 2.5), (4.0, 2.0, 2.5));
        let ts = [
            Target::new(Cat::Wall, w),
            Target::new(Cat::Column, c),
            Target::new(Cat::Beam, b),
        ];
        let n = apply(
            &mut t.m,
            0.0,
            &ts,
            &Xform::Move(Vec3::new(1.0, 0.5, 0.25)),
            false,
        )
        .unwrap();
        assert_eq!(n, 2, "plan move + one batch edit");
        let ws = wall_spec(&t.m, w).unwrap();
        assert!(near(ws.a.0, 1.0) && near(ws.a.1, 0.5) && near(ws.base_offset, 0.25));
        let cs = t.m.column(c).unwrap();
        assert!(near(cs.at.0, 2.0) && near(cs.base_offset, 0.25) && near(cs.top_offset, 0.25));
        let bs = t.m.beam(b).unwrap();
        assert!(near(bs.a.2, 2.75) && near(bs.b.0, 5.0));
        for _ in 0..n {
            t.m.undo().unwrap();
        }
        assert!(near(wall_spec(&t.m, w).unwrap().a.0, 0.0));
        assert!(near(t.m.column(c).unwrap().at.0, 1.0));
        assert!(near(t.m.beam(b).unwrap().a.2, 2.5));
    }

    #[test]
    fn rotate_about_z_turns_column_and_beam() {
        let mut t = base();
        let c = column(&mut t, (2.0, 0.0));
        let b = beam(&mut t, (1.0, 0.0, 3.0), (3.0, 0.0, 3.0));
        let x = Xform::Rotate {
            pivot: Vec3::ZERO,
            axis: Vec3::Z,
            angle: std::f32::consts::FRAC_PI_2,
        };
        let n = apply(
            &mut t.m,
            0.0,
            &[Target::new(Cat::Column, c), Target::new(Cat::Beam, b)],
            &x,
            false,
        )
        .unwrap();
        assert_eq!(n, 1);
        let cs = t.m.column(c).unwrap();
        assert!(cs.at.0.abs() < 1e-6 && near(cs.at.1, 2.0));
        assert!(near(cs.rotation, std::f64::consts::FRAC_PI_2));
        let bs = t.m.beam(b).unwrap();
        assert!(near(bs.b.1, 3.0) && near(bs.b.2, 3.0));
        // axis pointing down: the rotation goes the other way
        let back = Xform::Rotate {
            pivot: Vec3::ZERO,
            axis: Vec3::NEG_Z,
            angle: std::f32::consts::FRAC_PI_2,
        };
        apply(&mut t.m, 0.0, &[Target::new(Cat::Column, c)], &back, false).unwrap();
        assert!(near(t.m.column(c).unwrap().at.0, 2.0));
    }

    #[test]
    fn tilt_only_members_and_copy() {
        let mut t = base();
        let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
        let b = beam(&mut t, (0.0, 0.0, 3.0), (4.0, 0.0, 3.0));
        let tilt = Xform::Rotate {
            pivot: Vec3::new(0.0, 0.0, 3.0),
            axis: Vec3::NEG_Y,
            angle: std::f32::consts::FRAC_PI_8,
        };
        // a wall cannot be rotated this way, and nothing is written
        let before =
            t.m.sql()
                .query_row("SELECT COUNT(*) FROM op", [], |r| r.get::<_, i64>(0))
                .unwrap();
        assert!(apply(
            &mut t.m,
            0.0,
            &[Target::new(Cat::Wall, w), Target::new(Cat::Beam, b)],
            &tilt,
            false
        )
        .is_err());
        let after =
            t.m.sql()
                .query_row("SELECT COUNT(*) FROM op", [], |r| r.get::<_, i64>(0))
                .unwrap();
        assert_eq!(before, after);
        apply(&mut t.m, 0.0, &[Target::new(Cat::Beam, b)], &tilt, false).unwrap();
        let bs = t.m.beam(b).unwrap();
        assert!(bs.b.2 > 3.5, "end lifted: {:?}", bs.b);
        // copy by move: the original stays, and there are now two beams
        apply(
            &mut t.m,
            0.0,
            &[Target::new(Cat::Beam, b)],
            &Xform::Move(Vec3::Y),
            true,
        )
        .unwrap();
        let cnt: i64 =
            t.m.sql()
                .query_row("SELECT COUNT(*) FROM beam", [], |r| r.get(0))
                .unwrap();
        assert_eq!(cnt, 2);
        assert!(near(t.m.beam(b).unwrap().a.1, 0.0));
    }

    #[test]
    fn vertical_move_lifts_mass_and_terrain_in_one_step() {
        use crate::scene_ids::{EXT_MASS, EXT_TOPO};
        let mut t = base();
        let topo = t
            .m
            .add_toposolid(&ddc_model::TopoSpec {
                name: "t".into(),
                thickness: 1.0,
                material: "earth".into(),
                points: vec![(0.0, 0.0, 1.0), (5.0, 0.0, 1.0), (5.0, 5.0, 1.0), (0.0, 5.0, 1.0)],
                ..Default::default()
            })
            .unwrap();
        let mass = t
            .m
            .add_mass(&ddc_model::MassSpec {
                level: t.lv,
                name: "m".into(),
                void: false,
                inplace: false,
                form: ddc_model::Form::Cuboid {
                    lo: (0.0, 0.0, 0.0),
                    hi: (2.0, 2.0, 2.0),
                },
            })
            .unwrap();
        let ts = [
            Target::new(Cat::Ext(EXT_MASS), mass),
            Target::new(Cat::Ext(EXT_TOPO), topo),
        ];
        let n = apply(&mut t.m, 0.0, &ts, &Xform::Move(Vec3::Z * 0.5), false).unwrap();
        assert_eq!(n, 1, "no plan move, one lift");
        assert!(t.m.topo_points(topo).unwrap().iter().all(|p| near(p.1 .2, 1.5)));
        let top = |m: &Model| m.mass_body(mass).unwrap().bbox().unwrap().1.z;
        assert!(near(top(&t.m), 2.5));
        t.m.undo().unwrap();
        assert!(t.m.topo_points(topo).unwrap().iter().all(|p| near(p.1 .2, 1.0)));
        assert!(near(top(&t.m), 2.0));
    }

    #[test]
    fn a_component_on_a_slope_is_lifted_straight_up() {
        let mut t = base();
        let boards = [ddc_model::LayerSpec { material: "Wood".into(), thickness: 0.2 }];
        let slab_type = t.m.add_slab_type("Boards", &boards).unwrap();
        let roof = ddc_model::RoofSpec {
            level: t.lv,
            slab_type,
            offset: 0.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: ddc_model::RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)],
                slopes: vec![Some(30.0), None, None, None],
                mansard: None,
            },
        };
        let roof = t.m.add_roof(&roof).unwrap();
        let fam = t.m.load_library_family("Table").unwrap();
        let ctype = t.m.comp_types(fam).unwrap()[0].0;
        for (plumb, copy) in [(false, false), (true, false), (false, true)] {
            let mut s = ddc_model::CompSpec::at(t.lv, ctype, 5.0, 4.0);
            s.host = ddc_model::CompHost::Roof { id: roof, plumb: Some(plumb) };
            let c = t.m.add_component(&s).unwrap();
            let at = |m: &Model, c: i64| {
                let x = m.component_quantities(c).unwrap().placement.matrix();
                [x[3], x[7], x[11]]
            };
            let a = at(&t.m, c);
            apply(&mut t.m, 0.0, &[Target::new(Cat::Comp, c)], &Xform::Move(Vec3::Z * 0.5), copy).unwrap();
            let moved = match copy {
                true => t.m.sql().query_row("SELECT MAX(id) FROM comp", [], |r| r.get(0)).unwrap(),
                false => c,
            };
            assert_eq!(moved != c, copy);
            let b = at(&t.m, moved);
            assert!(near(b[0], a[0]) && near(b[1], a[1]) && near(b[2], a[2] + 0.5), "plumb {plumb}, copy {copy}: {a:?} to {b:?}");
        }
    }

    /// Slopes of 30 degrees from y = 0 and y = 8 meet at y = 4. Lying in the slope, a lift by 0.5 m
    /// moves the foot 0.5 sin 30 cos 30 = 0.2165 m uphill.
    #[test]
    fn a_lift_does_not_change_the_slope_a_component_lies_in() {
        let mut t = base();
        let boards = [ddc_model::LayerSpec { material: "Wood".into(), thickness: 0.2 }];
        let slab_type = t.m.add_slab_type("Boards", &boards).unwrap();
        let roof = ddc_model::RoofSpec {
            level: t.lv,
            slab_type,
            offset: 0.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: ddc_model::RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)],
                slopes: vec![Some(30.0), None, Some(30.0), None],
                mansard: None,
            },
        };
        let roof = t.m.add_roof(&roof).unwrap();
        let fam = t.m.load_library_family("Table").unwrap();
        let ctype = t.m.comp_types(fam).unwrap()[0].0;
        let mut lift = |y: f64, plumb: bool, dz: f32| {
            let mut s = ddc_model::CompSpec::at(t.lv, ctype, 5.0, y);
            s.host = ddc_model::CompHost::Roof { id: roof, plumb: Some(plumb) };
            let c = t.m.add_component(&s).unwrap();
            let done = apply(&mut t.m, 0.0, &[Target::new(Cat::Comp, c)], &Xform::Move(Vec3::Z * dz), false);
            let y: f64 = t.m.sql().query_row("SELECT y FROM comp WHERE id=?1", [c], |r| r.get(0)).unwrap();
            (done.map_err(|e| e.to_string()), y)
        };
        assert!(near(lift(3.0, false, 0.5).1, 3.216506));
        for (y, dz) in [(3.9, 0.5), (0.1, -0.5)] {
            let (done, at) = lift(y, false, dz);
            assert!(done.unwrap_err().contains("e3d.err.off_slope"), "from y = {y}");
            assert!(near(at, y), "it stays at {y}, not {at}");
        }
        let (done, at) = lift(3.9, true, 0.5);
        assert!(done.is_ok() && near(at, 3.9), "upright it goes up where it stands");
    }

    #[test]
    fn opening_follows_lifted_host_once() {
        let mut t = base();
        let w = wall(&mut t, (0.0, 0.0), (5.0, 0.0));
        let o =
            t.m.add_opening(
                w,
                &ddc_model::OpeningSpec {
                    along: 1.0,
                    width: 1.0,
                    sill: 0.9,
                    height: 1.2,
                    kind: "window".into(),
                },
            )
            .unwrap();
        let ts = [Target::new(Cat::Wall, w), Target::new(Cat::Opening, o)];
        apply(&mut t.m, 0.0, &ts, &Xform::Move(Vec3::Z * 0.5), false).unwrap();
        assert!(
            near(opening_row(&t.m, o).unwrap().1.sill, 0.9),
            "sill is relative to the wall"
        );
        apply(&mut t.m, 0.0, &ts[1..], &Xform::Move(Vec3::Z * 0.1), false).unwrap();
        assert!(near(opening_row(&t.m, o).unwrap().1.sill, 1.0));
        let p = Xform::Move(Vec3::X).point(Vec3::ZERO);
        assert_eq!(p, Vec3::X);
    }

    /// A window 0.9..2.1 under a small one 2.2..2.7 in a wall 3 m high: 1.0 down is under the
    /// floor, 0.2 up meets the small one, both go up 0.2 to 2.9, 0.4 more leaves the wall.
    #[test]
    fn a_lifted_window_stays_in_its_wall_and_off_the_next_one() {
        let mut t = base();
        let w = wall(&mut t, (0.0, 0.0), (5.0, 0.0));
        let mut add = |sill: f64, height: f64| {
            let o = ddc_model::OpeningSpec { along: 1.0, width: 1.0, sill, height, kind: "window".into() };
            Target::new(Cat::Opening, t.m.add_opening(w, &o).unwrap())
        };
        let ts = [add(0.9, 1.2), add(2.2, 0.5)];
        let mut lift = |ts: &[Target], dz: f32| apply(&mut t.m, 0.0, ts, &Xform::Move(Vec3::Z * dz), false).is_ok();
        assert!(!lift(&ts[..1], -1.0));
        assert!(!lift(&ts[..1], 0.2));
        assert!(lift(&ts, 0.2));
        assert!(!lift(&ts, 0.4));
        let sill = |k: usize| opening_row(&t.m, ts[k].id).unwrap().1.sill;
        assert!(near(sill(0), 1.1) && near(sill(1), 2.4));
    }

    /// The gable is 4.75 high over 3.5..4.5: a window 2.5..4.0 goes up by 0.75, not by 10.
    #[test]
    fn a_lifted_window_stays_under_the_slope_of_its_gable() {
        let mut t = base();
        let w = wall(&mut t, (0.0, 0.0), (8.0, 0.0));
        t.m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
        let o = ddc_model::OpeningSpec { along: 3.5, width: 1.0, sill: 2.5, height: 1.5, kind: "window".into() };
        let o = Target::new(Cat::Opening, t.m.add_opening(w, &o).unwrap());
        let mut lift = |dz: f32| apply(&mut t.m, 0.0, &[o], &Xform::Move(Vec3::Z * dz), false).is_ok();
        assert!(!lift(10.0));
        assert!(!lift(0.8));
        assert!(lift(0.75));
        assert!(near(opening_row(&t.m, o.id).unwrap().1.sill, 3.25));
    }

    /// A window 0.9..1.5 in a wall 3 m high: a copy 1.0 up stands at 1.9..2.5, 0.3 up it would lie
    /// on the window, 1.6 up its head would be at 3.1.
    #[test]
    fn a_window_is_copied_straight_up_in_its_wall() {
        let mut t = base();
        let w = wall(&mut t, (0.0, 0.0), (5.0, 0.0));
        let o = ddc_model::OpeningSpec { along: 1.0, width: 1.0, sill: 0.9, height: 0.6, kind: "window".into() };
        let o = Target::new(Cat::Opening, t.m.add_opening(w, &o).unwrap());
        let rows = |t: &T| -> Vec<(f64, f64)> {
            let mut st = t.m.sql().prepare("SELECT along,sill FROM opening ORDER BY id").unwrap();
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect();
            v
        };
        for dz in [0.3, 1.6, -1.0] {
            assert!(apply(&mut t.m, 0.0, &[o], &Xform::Move(Vec3::Z * dz), true).is_err(), "{dz}");
            assert_eq!(rows(&t).len(), 1);
        }
        let n = apply(&mut t.m, 0.0, &[o], &Xform::Move(Vec3::new(0.5, 0.0, 1.0)), true).unwrap();
        assert_eq!(n, 1, "one operation");
        let got = rows(&t);
        assert!(got.len() == 2 && near(got[0].1, 0.9) && near(got[1].0, 1.5) && near(got[1].1, 1.9), "{got:?}");
        t.m.undo().unwrap();
        assert_eq!(rows(&t).len(), 1);
        // with its wall it goes up in the wall
        apply(&mut t.m, 0.0, &[Target::new(Cat::Wall, w), o], &Xform::Move(Vec3::Z * 0.5), true).unwrap();
        let got = rows(&t);
        assert!(got.len() == 2 && near(got[1].1, 0.9), "{got:?}");
    }

    /// Up 0.4 m the spline wall stands at 0.4 on its level, up 3.0 m on the level there; its axis
    /// goes along, so its next edit leaves it there.
    #[test]
    fn a_spline_wall_is_lifted_with_all_its_pieces() {
        let mut t = base();
        let pts = [(0.0, 0.0), (4.0, 1.0), (8.0, -1.0), (12.0, 0.0)];
        let spec = ddc_model::SplineWallSpec::through(t.lv, t.wt, &pts, 3.0).unwrap();
        let s = t.m.add_spline_wall(&spec).unwrap();
        let ts: Vec<Target> = t.m.spline_wall_pieces(s).unwrap().into_iter().map(|w| Target::new(Cat::Wall, w)).collect();
        assert!(ts.len() >= 2);
        let stands = |m: &Model, level: i64, base: f64| {
            let sql = "SELECT count(*) FROM wall WHERE level=?1 AND abs(base_offset-?2)<1e-6";
            let n: i64 = m.sql().query_row(sql, (level, base), |r| r.get(0)).unwrap();
            assert_eq!(n, ts.len() as i64, "level {level}, base {base}");
            let axis = m.spline_wall(s).unwrap();
            assert!(axis.level == level && near(axis.base_offset, base), "{axis:?}");
        };
        let (lv, top) = (t.lv, t.top);
        for (dz, level, base) in [(0.4, lv, 0.4), (3.0, top, 0.0)] {
            assert_eq!(apply(&mut t.m, 0.0, &ts, &Xform::Move(Vec3::Z * dz), false).unwrap(), 1);
            stands(&t.m, level, base);
            let mut taller = t.m.spline_wall(s).unwrap();
            taller.height = 3.5;
            t.m.update_spline_wall(s, &taller).unwrap();
            stands(&t.m, level, base);
            t.m.undo().unwrap();
            t.m.undo().unwrap();
            stands(&t.m, lv, 0.0);
        }
        // one piece alone would tear the chain
        assert!(apply(&mut t.m, 0.0, &ts[..1], &Xform::Move(Vec3::Z * 0.4), false).is_err());
        stands(&t.m, lv, 0.0);
    }

    fn ext(kind: &str, id: i64) -> Target {
        Target::new(Cat::Ext(crate::editor::structx::code_of(kind).unwrap()), id)
    }

    pub(crate) fn footing(t: &mut T, column: Option<i64>, at: (f64, f64)) -> i64 {
        t.m.add_footing(&ddc_model::FootingSpec {
            level: t.lv,
            column,
            at,
            rotation: 0.0,
            round: false,
            steps: vec![ddc_model::FootingStep {
                w: 1.0,
                l: 1.0,
                h: 0.5,
            }],
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap()
    }

    fn raft(t: &mut T) -> i64 {
        t.m.add_raft(&ddc_model::RaftSpec {
            level: t.lv,
            ring: vec![(1.0, 0.0), (5.0, 0.0), (5.0, 4.0), (1.0, 4.0)],
            thickness: 0.4,
            edge_width: 0.0,
            edge_depth: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap()
    }

    fn rafts(t: &T) -> i64 {
        t.m.sql()
            .query_row("SELECT count(*) FROM raft", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn rotate_and_move_footing_in_3d() {
        let mut t = base();
        let f = footing(&mut t, None, (1.0, 2.0));
        let ts = [ext("footing", f)];
        let rot = Xform::Rotate {
            pivot: Vec3::ZERO,
            axis: Vec3::Z,
            angle: 0.5,
        };
        apply(&mut t.m, 0.0, &ts, &rot, false).unwrap();
        assert!(near(t.m.footing(f).unwrap().rotation, 0.5));
        apply(&mut t.m, 0.0, &ts, &Xform::Move(Vec3::new(1.0, 0.0, 0.0)), false).unwrap();
        let moved = t.m.footing(f).unwrap().at;
        let want = rot2((1.0, 2.0), (0.0, 0.0), 0.5);
        assert!(near(moved.0, want.0 + 1.0) && near(moved.1, want.1));
    }

    #[test]
    fn footing_has_no_height_to_lift() {
        let mut t = base();
        let f = footing(&mut t, None, (1.0, 2.0));
        let r = apply(&mut t.m, 0.0, &[ext("footing", f)], &Xform::Move(Vec3::Z), false);
        assert!(matches!(r, Err(Error::Invalid(k)) if k == "e3d.err.plan_only"));
        assert_eq!(t.m.footing(f).unwrap().at, (1.0, 2.0));
    }

    #[test]
    fn mirror_raft_across_a_vertical_plane() {
        let mut t = base();
        let r = raft(&mut t);
        let x = Xform::Mirror {
            a: Vec3::ZERO,
            b: Vec3::Y,
        };
        apply(&mut t.m, 0.0, &[ext("raft", r)], &x, false).unwrap();
        let ring = t.m.raft(r).unwrap().ring;
        assert!(ring.iter().all(|p| p.0 < 0.0), "{ring:?}");
        let xs: Vec<f64> = ring.iter().map(|p| p.0).collect();
        assert!(xs.iter().any(|v| near(*v, -5.0)) && xs.iter().any(|v| near(*v, -1.0)));
        // a mirror copy keeps the original
        apply(&mut t.m, 0.0, &[ext("raft", r)], &x, true).unwrap();
        assert_eq!(rafts(&t), 2);
    }

    #[test]
    fn array_raft_makes_count_minus_one_copies_in_one_op() {
        let mut t = base();
        let r = raft(&mut t);
        let x = Xform::Array {
            step: Vec3::new(0.0, 10.0, 0.0),
            count: 3,
        };
        let n = apply(&mut t.m, 0.0, &[ext("raft", r)], &x, false).unwrap();
        assert_eq!(n, 1);
        assert_eq!(rafts(&t), 3);
        t.m.undo().unwrap();
        assert_eq!(rafts(&t), 1, "one undo removes every copy");
        let one = Xform::Array {
            step: Vec3::Y,
            count: 1,
        };
        assert!(apply(&mut t.m, 0.0, &[ext("raft", r)], &one, false).is_err());
    }

    #[test]
    fn mirror_and_array_refuse_targets_without_plan_operations() {
        let mut t = base();
        let c = column(&mut t, (0.0, 0.0));
        let x = Xform::Mirror {
            a: Vec3::ZERO,
            b: Vec3::Y,
        };
        let r = apply(&mut t.m, 0.0, &[Target::new(Cat::Column, c)], &x, false);
        assert!(matches!(r, Err(Error::Invalid(k)) if k == "e3d.err.unsupported"));
    }

    #[test]
    fn copying_a_column_in_3d_brings_its_footing() {
        let mut t = base();
        let c = column(&mut t, (0.0, 0.0));
        let f = footing(&mut t, Some(c), (0.0, 0.0));
        let mv = Xform::Move(Vec3::new(2.0, 0.0, 0.0));
        apply(&mut t.m, 0.0, &[Target::new(Cat::Column, c)], &mv, true).unwrap();
        let cols: Vec<i64> = (1..=9).filter(|&i| i != c && t.m.column(i).is_ok()).collect();
        assert_eq!(cols.len(), 1);
        assert!(t.m.footings_of_column(cols[0]).unwrap().len() == 1, "copy keeps a footing");
        assert_eq!(t.m.footings_of_column(c).unwrap(), vec![f], "the original keeps its own");
    }

    #[test]
    fn hosted_footing_refuses_alone_and_rides_with_its_column() {
        let mut t = base();
        let c = column(&mut t, (0.0, 0.0));
        let f = footing(&mut t, Some(c), (0.0, 0.0));
        let mv = Xform::Move(Vec3::new(2.0, 0.0, 0.0));
        let alone = apply(&mut t.m, 0.0, &[ext("footing", f)], &mv, false);
        assert!(matches!(alone, Err(Error::Modify(_))), "{alone:?}");
        assert!(apply(&mut t.m, 0.0, &[ext("footing", f), Target::new(Cat::Column, c)], &mv, false).is_ok());
    }

    #[test]
    fn builtin_provider_owns_and_lists_grips_of_the_new_families() {
        use super::super::grips::{Builtin, Provider};
        let mut t = base();
        let f = footing(&mut t, None, (1.0, 2.0));
        let r = raft(&mut t);
        for tg in [ext("footing", f), ext("raft", r)] {
            assert!(Builtin.owns(tg));
            assert!(!Builtin.grips(&t.m, crate::scene_origin::SceneOrigin::level(0.0), tg).unwrap().is_empty());
        }
    }

    #[test]
    fn a_lone_pipe_on_a_device_is_not_torn_off_by_a_3d_move() {
        use ddc_model::{DeviceSpec, SystemKind};
        let mut t = base();
        let sa = t.m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        t.m.add_mep_run(&ddc_model::RunSpec::new(
            sa,
            t.lv,
            ddc_model::MepSection::new(
                ddc_model::MepDomain::Duct,
                ddc_model::MepShape::Round { d: 0.4 },
            ),
            vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)],
        ))
        .unwrap();
        let mut place = ddc_model::CompSpec::at(t.lv, 0, 3.0, 2.0);
        place.at.2 = 2.7;
        let p = t
            .m
            .mep_place(&DeviceSpec {
                family: "Supply Diffuser".into(),
                ty: "600x600".into(),
                place,
                system: Some(sa),
                flow: None,
            })
            .unwrap();
        let stub = p.runs[0];
        let before = t.m.mep_run(stub).unwrap();
        let ts = [Target::new(Cat::Mep, stub)];
        let r = apply(&mut t.m, 0.0, &ts, &Xform::Move(Vec3::new(0.0, 0.0, 0.5)), false);
        assert!(r.is_err(), "the end on the connector must not come loose");
        assert_eq!(t.m.mep_run(stub).unwrap(), before);
    }

    #[test]
    fn two_pipes_moved_in_3d_drag_the_pipe_joined_to_them() {
        use ddc_model::SystemKind;
        let mut t = base();
        let sa = t.m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let sec = ddc_model::MepSection::new(ddc_model::MepDomain::Duct, ddc_model::MepShape::Round { d: 0.1 });
        let ids: Vec<i64> = [((0.0, 0.0), (5.0, 0.0)), ((5.0, 0.0), (5.0, 5.0)), ((5.0, 5.0), (9.0, 5.0))]
            .iter()
            .map(|&(a, b)| {
                let pts = vec![(a.0, a.1, 3.0), (b.0, b.1, 3.0)];
                t.m.add_mep_run(&ddc_model::RunSpec::new(sa, t.lv, sec, pts)).unwrap()
            })
            .collect();
        let ts = [Target::new(Cat::Mep, ids[0]), Target::new(Cat::Mep, ids[1])];
        apply(&mut t.m, 0.0, &ts, &Xform::Move(Vec3::new(0.0, 2.0, 0.0)), false).unwrap();
        assert_eq!(t.m.mep_run(ids[2]).unwrap().points[0], (5.0, 7.0, 3.0));
    }

    #[test]
    fn roof_move_plan_eq_3d_skylight() {
        use crate::geom_props::tests::fixture;
        use ddc_model::{SkylightSpec, Target as MT};
        let sky = |m: &mut Model, roof: i64| {
            m.add_skylight(&SkylightSpec {
                roof,
                center: (33.0, 3.0),
                width: 0.8,
                length: 1.0,
                curb: 0.15,
            })
            .unwrap()
        };
        let (mut a, mut b) = (fixture(), fixture());
        let (ra, rb) = (a.ids["roof"], b.ids["roof"]);
        let (ka, kb) = (sky(&mut a.ed.model, ra), sky(&mut b.ed.model, rb));
        a.ed.model.move_elements(&[MT::Roof(ra)], (1.5, -0.5)).unwrap();
        let ts = [Target::new(Cat::Roof, rb)];
        apply(&mut b.ed.model, 0.0, &ts, &Xform::Move(Vec3::new(1.5, -0.5, 0.0)), false).unwrap();
        let (sa, sb) = (a.ed.model.skylight(ka).unwrap(), b.ed.model.skylight(kb).unwrap());
        assert_eq!(sa.center, sb.center);
        assert!((sb.center.0 - 34.5).abs() < 1e-9, "the skylight follows in 3D");
        // a pure lift keeps the plan position and shifts the roof offset
        let o = b.ed.model.roof(rb).unwrap().offset;
        apply(&mut b.ed.model, 0.0, &ts, &Xform::Move(Vec3::new(0.0, 0.0, 0.4)), false).unwrap();
        // the gizmo delta is f32: 0.4 arrives as 0.4000000059…
        assert!((b.ed.model.roof(rb).unwrap().offset - o - 0.4).abs() < 1e-6);
        assert_eq!(b.ed.model.skylight(kb).unwrap().center, sb.center);
    }

    #[test]
    fn a_stair_and_a_railing_are_copied_in_3d_as_in_plan() {
        use ddc_model::{RailingHost, RailingSpec, StairSpec};
        let mut t = base();
        let s = t.m.add_stair(&StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0)).unwrap();
        let path = RailingHost::Path(vec![(0.0, 5.0, 0.0), (3.0, 5.0, 0.0)]);
        let r = t.m.add_railing(&RailingSpec::new(t.lv, path)).unwrap();
        let ts = [Target::new(Cat::Stair, s), Target::new(Cat::Railing, r)];
        let ids = |m: &Model, table: &str| -> Vec<i64> {
            let mut st = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id")).unwrap();
            let v = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            v
        };
        apply(&mut t.m, 0.0, &ts, &Xform::Move(Vec3::new(10.0, 0.0, 0.5)), true).unwrap();
        let (stairs, rails) = (ids(&t.m, "stair"), ids(&t.m, "railing"));
        assert_eq!((stairs.len(), rails.len()), (2, 2));
        let (old, new) = (t.m.stair(s).unwrap(), t.m.stair(stairs[1]).unwrap());
        assert_eq!((old.origin, old.base_offset), ((0.0, 0.0), 0.0), "the original stays");
        assert!(near(new.origin.0, 10.0) && near(new.base_offset, 0.5) && near(new.top_offset, 0.5), "{new:?}");
        let p = t.m.railing_path(rails[1]).unwrap();
        assert!(near(p[0].0, 10.0) && near(p[0].1, 5.0) && near(p[0].2, 0.5), "{p:?}");
        let turn = Xform::Rotate { pivot: Vec3::ZERO, axis: Vec3::Z, angle: std::f32::consts::FRAC_PI_2 };
        apply(&mut t.m, 0.0, &ts, &turn, true).unwrap();
        assert_eq!((ids(&t.m, "stair").len(), ids(&t.m, "railing").len()), (3, 3));
    }
}

#[cfg(test)]
mod partial_tests {
    use super::*;

    #[test]
    fn a_wall_with_a_panel_names_the_panel_as_skipped() {
        let ts = [Target::new(Cat::Wall, 1), Target::new(Cat::Panel, 2), Target::new(Cat::Panel, 3)];
        assert_eq!(skipped(&ts), vec![Cat::Panel]);
        let note = partial_note(&ts, &Xform::Move(Vec3::X), false).unwrap();
        assert!(note.contains(&crate::tr("e3d.cat.curtain", &[])), "{note}");
        assert!(note.contains("move"), "{note}");
    }

    #[test]
    fn a_fully_moved_selection_says_nothing() {
        let ts = [Target::new(Cat::Wall, 1), Target::new(Cat::Slab, 2)];
        assert!(skipped(&ts).is_empty());
        assert!(partial_note(&ts, &Xform::Move(Vec3::X), true).is_none());
    }
}
