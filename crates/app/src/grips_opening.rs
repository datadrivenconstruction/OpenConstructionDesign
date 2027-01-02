// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plan grips and flips for a placed door or window: slide along its wall, width by its jambs,
//! flip hand, flip facing.

use crate::fault::Said as _;
use crate::editor::{Editor, OpFn, Sel};
use crate::grips::{Change, Grip, Kind, Role};
use crate::shell::EditorApp;
use crate::opening_tool::{butting, HostWall, OpeningType, PlaceError, Stands};
use crate::temp_dims::TempDim;
use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol, V2};
use ddc_model::{Error, Model, OpeningSpec, Swing};
use std::sync::Arc;

/// Distance of the flip handles from the opening centre, m.
const FACING_OFF: f64 = 0.55;
const HAND_OFF: f64 = 0.3;
const EPS: f64 = 1e-6;
/// Smallest width a jamb can be dragged to, m.
const MIN_WIDTH: f64 = 0.05;

struct Row {
    wall: i64,
    spec: OpeningSpec,
    swing: Swing,
}

fn row(m: &Model, id: i64) -> Result<Row, Error> {
    Ok(m.sql().query_row(
        "SELECT wall, along, width, sill, height, kind, swing_side, swing_hinge \
         FROM opening WHERE id=?1",
        [id],
        |r| {
            Ok(Row {
                wall: r.get(0)?,
                spec: OpeningSpec {
                    along: r.get(1)?,
                    width: r.get(2)?,
                    sill: r.get(3)?,
                    height: r.get(4)?,
                    kind: r.get(5)?,
                },
                swing: Swing {
                    side: r.get(6)?,
                    hinge: r.get(7)?,
                },
            })
        },
    )?)
}

/// Unit direction and length of a straight wall; None for an arc or a degenerate wall.
fn axis(m: &Model, wall: i64) -> Result<Option<(V2, V2, f64)>, Error> {
    if m.wall_bulge(wall)? != 0.0 {
        return Ok(None);
    }
    let (a, b): (V2, V2) =
        m.sql()
            .query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [wall], |r| {
                Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?)))
            })?;
    let len = (b - a).len();
    Ok((len > 1e-9).then(|| (a, (b - a) * (1.0 / len), len)))
}

fn left(u: V2) -> V2 {
    v2(-u.y, u.x)
}

/// The depth handle stands a quarter in from the first jamb, clear of the move handle.
fn depth_at(a: V2, u: V2, s: &OpeningSpec, y: f64) -> V2 {
    a + u * (s.along + s.width * 0.25) + left(u) * y
}

/// Grips of one opening: move along the wall; doors and windows also get their jambs,
/// the depth in the wall and the two flips.
/// Voids keep the slide drag and the panel only; in an arc wall every opening does, with its
/// distances to the ends and neighbours read along the arc.
pub fn grips(m: &Model, id: i64, view: &str) -> Result<Vec<Grip>, Error> {
    let r = row(m, id)?;
    let Some(line) = run(m, r.wall)? else {
        return Ok(vec![]);
    };
    let (a, u) = (line.a, line.u);
    let c = line.at(r.spec.along + r.spec.width / 2.0);
    let mk = |role, pos| Grip {
        kind: Kind::Opening,
        id,
        role,
        pos,
        view: view.to_string(),
    };
    let mut out = vec![mk(Role::Move, c)];
    if r.spec.kind != "void" && line.arc.is_none() {
        for k in [0, 1] {
            out.push(mk(Role::Side(k), a + u * (r.spec.along + r.spec.width * f64::from(k))));
        }
        let y = m.opening_frame_place(id)?.map_or(0.0, |p| p.y);
        out.push(mk(Role::Depth, depth_at(a, u, &r.spec, y)));
        out.push(mk(Role::FlipFacing, c + left(u) * FACING_OFF));
        out.push(mk(Role::FlipHand, c + u * (r.spec.width / 2.0 + HAND_OFF)));
    }
    Ok(out)
}

/// The axis of a wall read by the length along it: straight, or an arc.
struct Run {
    a: V2,
    u: V2,
    len: f64,
    arc: Option<ArcAxis>,
}

impl Run {
    fn at(&self, s: f64) -> V2 {
        self.arc.as_ref().map_or(self.a + self.u * s, |c| c.point_at(s))
    }

    fn param(&self, p: V2) -> f64 {
        self.arc.as_ref().map_or_else(|| (p - self.a).dot(self.u), |c| c.param_of(p))
    }

    fn off(&self, p: V2) -> f64 {
        self.arc.as_ref().map_or_else(|| left(self.u).dot(p - self.a), |c| (p - c.point_at(c.param_of(p))).len())
    }
}

fn run(m: &Model, wall: i64) -> Result<Option<Run>, Error> {
    if let Some((a, u, len)) = axis(m, wall)? {
        return Ok(Some(Run { a, u, len, arc: None }));
    }
    let bulge = m.wall_bulge(wall)?;
    let (a, b): (V2, V2) = m.sql().query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [wall], |r| {
        Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?)))
    })?;
    let arc = (bulge != 0.0).then(|| ArcAxis::new(a, b, bulge, Tol::default()).ok()).flatten();
    Ok(arc.map(|c| Run { a, u: v2(1.0, 0.0), len: c.length(), arc: Some(c) }))
}

/// Refuses a new place or size that runs into a wall standing against the host at a corner or a T.
/// Touching its face passes, and so does an opening that already stood in it.
pub(crate) fn butts_anew(m: &Model, wall: i64, was: &OpeningSpec, now: &OpeningSpec) -> Result<(), Error> {
    match butt_of(m, wall, was, now)? {
        Some(other) => Err(Error::Invalid(PlaceError::Butts { wall: other }.to_string())),
        None => Ok(()),
    }
}

/// The wall [`butts_anew`] refuses for.
pub(crate) fn butt_of(m: &Model, wall: i64, was: &OpeningSpec, now: &OpeningSpec) -> Result<Option<i64>, Error> {
    let mut st = m.sql().prepare(
        "SELECT id, ax, ay, bx, by, height, offset0, bulge, base_offset, \
         EXISTS(SELECT 1 FROM elem_phase WHERE kind='wall' AND ref=wall.id AND demolished IS NOT NULL), \
         COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=wall.wtype),0) \
         FROM wall WHERE level=(SELECT level FROM wall WHERE id=?1)",
    )?;
    let mut stands = Stands::new();
    let walls = st
        .query_map([wall], |r| {
            let (a, b) = (v2(r.get(1)?, r.get(2)?), v2(r.get(3)?, r.get(4)?));
            let (height, total): (f64, f64) = (r.get(5)?, r.get(10)?);
            let (half, bulge) = (total / 2.0, r.get(7)?);
            let mid = ddc_model::wall_offset0_or_centred(r.get(6)?, total) + half;
            let run = ddc_geom::arc::axis_length(a, b, bulge);
            stands.insert(r.get(0)?, (!r.get::<_, bool>(9)?).then_some(r.get(8)?));
            Ok(HostWall { id: r.get(0)?, a, b, height, half, mid, peak: height, top: None, roofed: false, run, bulge })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let Some(host) = walls.iter().find(|w| w.id == wall) else {
        return Ok(None);
    };
    let hit = |s: &OpeningSpec| {
        let t = OpeningType { width: s.width, sill: s.sill, height: s.height, ..OpeningType::door() };
        butting(host, &walls, &stands, s.along, &t)
    };
    Ok(hit(now).filter(|&other| hit(was) != Some(other)))
}

/// The slid opening must not overlap a neighbour in the same wall.
fn check_free(m: &Model, id: i64, wall: i64, s: &OpeningSpec) -> Result<(), Error> {
    let n: i64 = m.sql().query_row(
        "SELECT count(*) FROM opening WHERE wall=?1 AND id<>?2 AND along < ?4 AND along + width > ?3 \
         AND sill < ?6 AND sill + height > ?5",
        rusqlite::params![wall, id, s.along + EPS, s.along + s.width - EPS, s.sill + EPS, s.sill + s.height - EPS],
        |r| r.get(0),
    )?;
    if n > 0 {
        return Err(Error::Invalid(format!(
            "opening {id} would overlap another opening"
        )));
    }
    Ok(())
}

pub fn compute(m: &Model, g: &Grip, to: V2) -> Result<Change, Error> {
    let id = g.id;
    let r = row(m, id)?;
    let line = run(m, r.wall)?.filter(|l| l.arc.is_none() || g.role == Role::Move);
    let line = line.ok_or_else(|| Error::Invalid(format!("opening {id}: wall {} is curved", r.wall)))?;
    let (a, u, len) = (line.a, line.u, line.len);
    let (mut spec, mut swing) = (r.spec, r.swing);
    let was = spec.clone();
    match g.role {
        Role::Move => {
            let t = line.param(to) - spec.width / 2.0;
            let e = if line.arc.is_some() { m.opening_margin(r.wall, spec.width)? } else { 0.0 };
            spec.along = t.clamp(e, (len - spec.width - e).max(e));
            check_free(m, id, r.wall, &spec)?;
        }
        // the other jamb stays
        Role::Side(k) if spec.kind != "void" => {
            let end = spec.along + spec.width;
            let t = (to - a).dot(u);
            if k == 0 {
                spec.along = t.clamp(0.0, (end - MIN_WIDTH).max(0.0));
                spec.width = end - spec.along;
            } else {
                spec.width = (t - spec.along).clamp(MIN_WIDTH, (len - spec.along).max(MIN_WIDTH));
            }
            check_free(m, id, r.wall, &spec)?;
        }
        Role::Depth if spec.kind != "void" => {
            let (rv, y) = m.opening_reveal_at(id, (to - a).dot(left(u)))?;
            let p0 = a + u * spec.along + left(u) * y;
            return Ok(Change::Reveal(id, rv, p0, p0 + u * spec.width));
        }
        Role::FlipHand => swing.hinge = !swing.hinge,
        Role::FlipFacing => swing.side = !swing.side,
        _ => return Err(Error::Invalid("not an opening grip".into())),
    }
    butts_anew(m, r.wall, &was, &spec)?;
    let (p0, p1) = (line.at(spec.along), line.at(spec.along + spec.width));
    Ok(Change::Opening(id, spec.clone(), swing, p0, p1))
}

/// Clear gaps of the moved opening along its wall, as temporary dimensions a person can type into:
/// from the previous neighbour (wall start or the opening before) to its near jamb, and from the
/// next neighbour (wall end or the opening after) to its far jamb. `to` is where the centre is dragged.
pub fn gaps(m: &Model, g: &Grip, to: V2) -> Vec<TempDim> {
    let go = || -> Result<Vec<TempDim>, Error> {
        let r = row(m, g.id)?;
        let line = run(m, r.wall)?.ok_or_else(|| Error::Invalid("no wall axis".into()))?;
        let (w, len) = (r.spec.width, line.len);
        let e = if line.arc.is_some() { m.opening_margin(r.wall, w)? } else { 0.0 };
        let along = (line.param(to) - w / 2.0).clamp(e, (len - w - e).max(e));
        let (mut lo, mut hi) = (0.0_f64, len);
        let mut st = m
            .sql()
            .prepare("SELECT along, width FROM opening WHERE wall=?1 AND id<>?2 AND sill < ?4 AND sill + height > ?3")?;
        let (z0, z1) = (r.spec.sill + EPS, r.spec.sill + r.spec.height - EPS);
        let others = st.query_map(rusqlite::params![r.wall, g.id, z0, z1], |x| Ok((x.get::<_, f64>(0)?, x.get::<_, f64>(1)?)))?;
        for o in others {
            let (oa, ow) = o?;
            if oa + ow <= along + w / 2.0 {
                lo = lo.max(oa + ow);
            } else {
                hi = hi.min(oa);
            }
        }
        let at = |t: f64| line.at(t);
        let mk = |from: f64, jamb: f64| TempDim {
            a: at(from),
            b: at(jamb),
            value: (jamb - from).abs(),
        };
        Ok(vec![mk(lo, along), mk(hi, along + w)])
    };
    go().unwrap_or_default()
}

/// From the outer face of the wall to the outer face of the frame dragged to `to`.
pub fn depth_gap(m: &Model, g: &Grip, to: V2) -> Vec<TempDim> {
    let go = || -> Result<Vec<TempDim>, Error> {
        let r = row(m, g.id)?;
        let (Some((a, u, _)), Some(p)) = (axis(m, r.wall)?, m.opening_frame_place(g.id)?) else { return Ok(vec![]) };
        let (_, y) = m.opening_reveal_at(g.id, (to - a).dot(left(u)))?;
        let value = y - p.frame / 2.0 - p.faces.0;
        let at = |s: f64| depth_at(a, u, &r.spec, s);
        Ok(if value < 0.0 { vec![] } else { vec![TempDim { a: at(p.faces.0), b: at(p.faces.0 + value), value }] })
    };
    go().unwrap_or_default()
}

/// Where to drop the Move grip so that the typed `gap` holds: the jamb next to the reference stays
/// `value` away from it, on the side the dimension was drawn from. None for any other dimension.
pub fn retarget(m: &Model, g: &Grip, d: &TempDim, value: f64) -> Option<V2> {
    if g.kind != Kind::Opening || !matches!(g.role, Role::Move | Role::Depth) {
        return None;
    }
    let r = row(m, g.id).ok()?;
    let line = run(m, r.wall).ok()??;
    let (a, u) = (line.a, line.u);
    if g.role == Role::Depth {
        let p = m.opening_frame_place(g.id).ok()??;
        return Some(depth_at(a, u, &r.spec, p.faces.0 + value + p.frame / 2.0));
    }
    let on_axis = |p: V2| line.off(p).abs() < 1e-6;
    if !on_axis(d.a) || !on_axis(d.b) {
        return None;
    }
    let (ta, tb) = (line.param(d.a), line.param(d.b));
    let (jl, jr) = (r.spec.along, r.spec.along + r.spec.width);
    let from_left = ta <= tb + EPS;
    // the dimension ends on one of its own jambs
    if !((tb - jl).abs() < 1e-6 && from_left || (tb - jr).abs() < 1e-6 && !from_left) {
        return None;
    }
    let w = r.spec.width;
    let centre = if from_left { ta + value + w / 2.0 } else { ta - value - w / 2.0 };
    Some(line.at(centre))
}

pub fn write(m: &mut Model, id: i64, spec: &OpeningSpec, swing: Swing) -> Result<(), Error> {
    let wall = row(m, id)?.wall;
    m.opening_under_top(wall, Some(id), spec)?;
    m.update_opening_with(id, spec, swing)
}

/// Flips the hinge side (`hand`) or the facing of doors and windows. The ribbon wraps it in
/// one journal record (`flip`); the assistant's Apply already runs inside one.
pub fn flip_each(m: &mut Model, ids: &[i64], hand: bool) -> Result<(), Error> {
    for &id in ids {
        let mut s = m.opening_swing(id)?;
        if hand {
            s.hinge = !s.hinge;
        } else {
            s.side = !s.side;
        }
        m.set_opening_swing(id, s)?;
    }
    Ok(())
}

/// `flip_each` as one journal record, so one undo step undoes every flip.
pub fn flip(m: &mut Model, ids: &[i64], hand: bool) -> Result<(), Error> {
    m.atomic("wall_opening_swing", |m| m.with_derived_held(|m| flip_each(m, ids, hand)))
}

#[cfg(test)]
mod flip_recompute_tests {
    use crate::editor::Editor;

    #[test]
    fn many_doors_flipped_are_recomputed_once() {
        let mut e = Editor::new_in_memory().unwrap();
        let t = e.types[0].id;
        let w = ddc_model::WallSpec { a: (0.0, 0.0), b: (20.0, 0.0), level: e.level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        let w = e.model.add_wall(&w).unwrap();
        let doors: Vec<i64> = (0..6)
            .map(|k| {
                let o = ddc_model::OpeningSpec { along: 1.0 + 3.0 * k as f64, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
                e.model.add_opening(w, &o).unwrap()
            })
            .collect();
        let before = e.model.opening_swing(doors[5]).unwrap();
        let (done, phases) = ddc_model::perf::scoped(|| super::flip(&mut e.model, &doors, true));
        done.unwrap();
        let recomputed: u64 = phases.iter().filter(|p| p.name == "regen.partial" || p.name == "regen.full").map(|p| p.calls).sum();
        assert_eq!(recomputed, 1, "one recompute for the whole flip");
        assert_ne!(e.model.opening_swing(doors[5]).unwrap(), before);
    }
}

/// The selection is doors and windows only: Space and F then turn them.
pub fn flippable(ed: &Editor) -> bool {
    let turns = |s: &Sel| matches!(s, Sel::Opening(id) if ed.opening(*id).is_some_and(|o| o.kind != crate::opening_tool::Kind::Void));
    !ed.selection.is_empty() && ed.selection.iter().all(turns)
}

/// Flips every selected door or window (hinge side or facing) in one undo step.
/// Returns the number of openings it changed.
pub fn flip_selected(ed: &mut Editor, hand: bool) -> usize {
    let ids: Vec<i64> = ed
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Opening(id) => ed.opening(*id),
            _ => None,
        })
        .filter(|o| o.kind != crate::opening_tool::Kind::Void)
        .map(|o| o.id)
        .collect();
    if ids.is_empty() {
        ed.status = Some(crate::tr("opening_grips.flip.none", &[]));
        return 0;
    }
    let n = ids.len();
    let f = OpFn(Arc::new(move |m: &mut Model| flip(m, &ids, hand)));
    match ed.run_op(f) {
        Ok(()) => {
            ed.status = Some(crate::tr("opening_grips.flip.done", &[("n", &n.to_string())]));
            n
        }
        Err(e) => {
            ed.status = Some(crate::tr("opening_grips.flip.fail", &[("why", &e.in_words())]));
            0
        }
    }
}

/// Three or more selected openings of one wall spread so that the clear gaps between neighbours
/// are equal; the outer two stay. One undo step.
pub fn space_selected(ed: &mut Editor, ids: &[i64]) -> bool {
    let mut os: Vec<_> = ids.iter().filter_map(|&id| ed.opening(id).copied()).collect();
    os.sort_by(|a, b| a.along.total_cmp(&b.along));
    let edits = spaced(&os, &ed.openings.iter().filter(|o| !ids.contains(&o.id)).copied().collect::<Vec<_>>());
    let Some(edits) = edits else {
        ed.say(crate::status::Severity::Refusal, crate::tr("opening_grips.space.no", &[]));
        return false;
    };
    // a pinned or locked one would leave the gaps unequal: none moves and the refusal is said
    let id = |e: &ddc_model::Edit| match e {
        ddc_model::Edit::Opening { id, .. } => *id,
        _ => 0,
    };
    let free: Vec<i64> = match ed.model.split_pinned(&edits).and_then(|(e, _)| ed.model.split_locked(&e)) {
        Ok((e, _)) => e.iter().map(id).collect(),
        Err(_) => return false,
    };
    if free.len() < edits.len() {
        let held = edits.into_iter().filter(|e| !free.contains(&id(e))).collect();
        let _ = crate::multi_edit::apply(ed, held, &[], "type_dialog.status.openings_changed");
        return false;
    }
    !edits.is_empty() && crate::multi_edit::apply(ed, edits, &[], "type_dialog.status.openings_changed").is_ok_and(|c| c.changed > 0)
}

/// The moves that even out `os`, sorted along their wall; None when they have no such places
/// (fewer than three, two walls, no room, or another opening of the wall in the way).
fn spaced(os: &[crate::opening_tool::Placed], others: &[crate::opening_tool::Placed]) -> Option<Vec<ddc_model::Edit>> {
    let (first, last) = (os.first()?, os.last()?);
    if os.len() < 3 || os.iter().any(|o| o.wall != first.wall) {
        return None;
    }
    let widths: f64 = os.iter().map(|o| o.width).sum();
    let gap = (last.along + last.width - first.along - widths) / (os.len() - 1) as f64;
    if gap < -1e-9 {
        return None;
    }
    let mut at = first.along + first.width + gap;
    let mut edits = vec![];
    for o in &os[1..os.len() - 1] {
        // one above another is no clash
        let hit = |p: &crate::opening_tool::Placed| {
            p.wall == o.wall
                && at < p.along + p.width - 1e-9
                && p.along < at + o.width - 1e-9
                && o.sill < p.sill + p.height - 1e-9
                && p.sill < o.sill + o.height - 1e-9
        };
        if others.iter().any(hit) {
            return None;
        }
        if (o.along - at).abs() > 1e-9 {
            edits.push(ddc_model::Edit::Opening {
                id: o.id,
                wall: o.wall,
                spec: OpeningSpec {
                    along: at,
                    width: o.width,
                    height: o.height,
                    sill: o.sill,
                    kind: o.kind.model_name().into(),
                },
            });
        }
        at += o.width + gap;
    }
    Some(edits)
}

pub fn register(app: &mut EditorApp) {
    app.register_command("edit.flip_hand", |a| {
        flip_selected(&mut a.ed, true);
    });
    app.register_command("edit.flip_facing", |a| {
        flip_selected(&mut a.ed, false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grips::{apply, grips as all_grips};
    use ddc_model::WallSpec;

    fn spec(along: f64, kind: &str) -> OpeningSpec {
        OpeningSpec {
            along,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
            kind: kind.into(),
        }
    }

    /// Editor with one 10 m wall and two openings: a door at 1.0 and a window at 6.0.
    fn setup() -> (Editor, i64, i64, i64) {
        let mut e = Editor::new_in_memory().unwrap();
        let (lv, wt) = (e.level, e.types[0].id);
        let w = e
            .model
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (10.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        let d = e.model.add_opening(w, &spec(1.0, "door")).unwrap();
        let o = e.model.add_opening(w, &spec(6.0, "window")).unwrap();
        e.reload().unwrap();
        (e, w, d, o)
    }

    fn find(m: &Model, id: i64, role: Role) -> Grip {
        all_grips(m, Kind::Opening, id)
            .unwrap()
            .into_iter()
            .find(|g| g.role == role)
            .unwrap_or_else(|| panic!("{role:?}"))
    }

    #[test]
    fn door_and_window_have_move_and_both_flips_void_only_move() {
        let (mut e, w, d, _) = setup();
        let v = e.model.add_opening(w, &spec(8.0, "void")).unwrap();
        let roles = |m: &Model, id| -> Vec<Role> {
            all_grips(m, Kind::Opening, id)
                .unwrap()
                .into_iter()
                .map(|g| g.role)
                .collect()
        };
        let r = roles(&e.model, d);
        assert!(r.contains(&Role::Move) && r.contains(&Role::FlipHand));
        assert!(r.contains(&Role::FlipFacing));
        assert_eq!(roles(&e.model, v), vec![Role::Move]);
        e.model.set_wall_bulge(w, 0.3).unwrap();
        assert_eq!(roles(&e.model, d), vec![Role::Move], "an arc wall has no jamb or depth handles");
    }

    #[test]
    fn move_grip_slides_along_wall_clamped_and_refuses_overlap() {
        let (mut e, _, d, _) = setup();
        let g = find(&e.model, d, Role::Move);
        assert!((g.pos.x - 1.45).abs() < 1e-9 && g.pos.y.abs() < 1e-9);
        apply(&mut e.model, &g, v2(3.45, 1.0)).unwrap();
        assert!((row(&e.model, d).unwrap().spec.along - 3.0).abs() < 1e-9);
        let g = find(&e.model, d, Role::Move);
        apply(&mut e.model, &g, v2(-5.0, 0.0)).unwrap();
        assert!(row(&e.model, d).unwrap().spec.along.abs() < 1e-9);
        let g = find(&e.model, d, Role::Move);
        apply(&mut e.model, &g, v2(99.0, 0.0)).unwrap();
        let end = row(&e.model, d).unwrap().spec.along;
        assert!((end - 9.1).abs() < 1e-9, "clamped to the wall end: {end}");
        // onto the window at 6.0..6.9
        assert!(compute(&e.model, &g, v2(6.45, 0.0)).is_err());
    }

    #[test]
    fn a_jamb_changes_the_width_and_the_other_jamb_stays() {
        let (mut e, _, d, o) = setup();
        let at = |e: &Editor| {
            let s = row(&e.model, d).unwrap().spec;
            (s.along, s.along + s.width)
        };
        let near = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9;
        for (k, x, want) in [(1, 2.2, (1.0, 2.2)), (0, 0.5, (0.5, 2.2)), (0, -3.0, (0.0, 2.2)), (0, 9.0, (2.15, 2.2))] {
            let g = find(&e.model, d, Role::Side(k));
            let f = OpFn(Arc::new(move |m: &mut Model| apply(m, &g, v2(x, 0.4))));
            e.run_op(f).unwrap();
            assert!(near(at(&e), want), "{k} {x}: {:?}", at(&e));
        }
        // a typed width
        let g = find(&e.model, d, Role::Side(1));
        let dim = crate::grips::dims(&e.model, &g, g.pos).unwrap()[0];
        crate::grips::apply_value(&mut e.model, &g, &dim, 1.1).unwrap();
        assert!(near(at(&e), (2.15, 3.25)), "{:?}", at(&e));
        // into the window at 6.0..6.9, and a window jamb past the wall end
        let g = find(&e.model, d, Role::Side(1));
        assert!(compute(&e.model, &g, v2(6.5, 0.0)).is_err());
        let g = find(&e.model, o, Role::Side(1));
        apply(&mut e.model, &g, v2(40.0, 0.0)).unwrap();
        let s = row(&e.model, o).unwrap().spec;
        assert!((s.along + s.width - 10.0).abs() < 1e-9, "{s:?}");
    }

    #[test]
    fn typed_gaps_to_the_wall_end_and_the_neighbour_move_the_door() {
        let (mut e, _, d, _) = setup();
        let g = find(&e.model, d, Role::Move);
        let dims = crate::grips::dims(&e.model, &g, g.pos).unwrap();
        let has = |v: f64| dims.iter().position(|x| (x.value - v).abs() < 1e-9);
        let left = has(1.0).expect("gap to the wall start");
        has(4.1).expect("gap to the window");
        crate::grips::apply_value(&mut e.model, &g, &dims[left], 1.6).unwrap();
        assert!((row(&e.model, d).unwrap().spec.along - 1.6).abs() < 1e-9);
        let g = find(&e.model, d, Role::Move);
        let dims = crate::grips::dims(&e.model, &g, g.pos).unwrap();
        let right_now = dims.iter().find(|x| (x.value - 3.5).abs() < 1e-9).expect("gap to the window follows").clone();
        crate::grips::apply_value(&mut e.model, &g, &right_now, 3.0).unwrap();
        let along = row(&e.model, d).unwrap().spec.along;
        assert!((along - 2.1).abs() < 1e-9, "3.0 m clear to the window at 6.0: {along}");
        // typed zero: the door stands against the window
        let g = find(&e.model, d, Role::Move);
        let dims = crate::grips::dims(&e.model, &g, g.pos).unwrap();
        let r = dims.iter().find(|x| (x.value - 3.0).abs() < 1e-9).unwrap();
        assert!(crate::grips::apply_value(&mut e.model, &g, r, 0.0).is_ok(), "zero gap is a door against the window");
        assert!((row(&e.model, d).unwrap().spec.along - 5.1).abs() < 1e-9);
    }

    #[test]
    fn a_gap_is_typed_in_one_undo_step() {
        let (mut e, _, d, _) = setup();
        let g = find(&e.model, d, Role::Move);
        let dims = crate::grips::dims(&e.model, &g, g.pos).unwrap();
        let left = dims.iter().find(|x| (x.value - 1.0).abs() < 1e-9).unwrap().clone();
        let f = OpFn(Arc::new(move |m: &mut Model| crate::grips::apply_value(m, &g, &left, 2.5)));
        e.run_op(f).unwrap();
        assert!((row(&e.model, d).unwrap().spec.along - 2.5).abs() < 1e-9);
        e.undo();
        assert!((row(&e.model, d).unwrap().spec.along - 1.0).abs() < 1e-9);
    }

    #[test]
    fn one_undo_gives_the_old_width_back() {
        let (mut e, _, d, _) = setup();
        let g = find(&e.model, d, Role::Side(0));
        let f = OpFn(Arc::new(move |m: &mut Model| apply(m, &g, v2(0.4, 0.0))));
        e.run_op(f).unwrap();
        assert!((e.opening(d).unwrap().width - 1.5).abs() < 1e-9);
        e.undo();
        let s = row(&e.model, d).unwrap().spec;
        assert!((s.along - 1.0).abs() < 1e-9 && (s.width - 0.9).abs() < 1e-9, "{s:?}");
    }

    #[test]
    fn the_depth_grip_moves_the_frame_across_the_wall() {
        let (mut e, w, d, _) = setup();
        // the frame is 100 mm deep: a 200 mm wall leaves it 50 mm each way
        let thick = e.model.add_wall_type("two hundred", &[ddc_model::LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        e.model.set_wall_type(w, thick).unwrap();
        e.reload().unwrap();
        assert!(e.model.opening_frame_place(d).unwrap().is_none(), "a plain door stands on the axis");
        let g = find(&e.model, d, Role::Depth);
        // a quarter of 0.9 m from the first jamb, on the axis
        assert!((g.pos - v2(1.225, 0.0)).len() < 1e-9, "{:?}", g.pos);
        let h = g.clone();
        e.run_op(OpFn(Arc::new(move |m: &mut Model| apply(m, &h, v2(3.0, 0.02))))).unwrap();
        let r = e.model.opening_reveal(d).unwrap().unwrap();
        assert!(r.from == Some(ddc_model::DepthFrom::Axis) && (r.offset - 0.02).abs() < 1e-9, "{r:?}");
        let s = row(&e.model, d).unwrap().spec;
        assert!((s.along - 1.0).abs() < 1e-9 && (s.width - 0.9).abs() < 1e-9, "{s:?}");
        let g = find(&e.model, d, Role::Depth);
        assert!((g.pos - v2(1.225, 0.02)).len() < 1e-9, "{:?}", g.pos);
        // typed: 10 mm from the outer face of the wall to the frame
        let dims = crate::grips::dims(&e.model, &g, g.pos).unwrap();
        assert_eq!(dims.len(), 1);
        crate::grips::apply_value(&mut e.model, &g, &dims[0], 0.01).unwrap();
        let p = e.model.opening_frame_place(d).unwrap().unwrap();
        assert!((p.y - p.frame / 2.0 - p.faces.0 - 0.01).abs() < 1e-4, "{p:?}");
        assert!(e.model.walls_with_reveal(e.level).unwrap().is_empty(), "wall {w} keeps its square hole");
        let v = e.model.add_opening(w, &spec(8.0, "void")).unwrap();
        assert!(all_grips(&e.model, Kind::Opening, v).unwrap().iter().all(|g| g.role != Role::Depth));
    }

    #[test]
    fn flip_grips_toggle_swing_and_keep_position() {
        let (mut e, _, d, _) = setup();
        let g = find(&e.model, d, Role::FlipHand);
        apply(&mut e.model, &g, g.pos).unwrap();
        let r = row(&e.model, d).unwrap();
        assert_eq!(r.swing, Swing { side: false, hinge: true });
        assert!((r.spec.along - 1.0).abs() < 1e-9);
        let g = find(&e.model, d, Role::FlipFacing);
        apply(&mut e.model, &g, g.pos).unwrap();
        assert_eq!(row(&e.model, d).unwrap().swing, Swing { side: true, hinge: true });
    }

    #[test]
    fn selected_opening_shows_grips_and_grip_flip_is_one_undo_step() {
        let (mut e, _, d, _) = setup();
        e.selection = vec![Sel::Opening(d)];
        let vis = crate::grips::visible(&e);
        assert!(vis.iter().any(|g| g.kind == Kind::Opening && g.role == Role::FlipHand));
        let g = find(&e.model, d, Role::FlipHand);
        let f = OpFn(Arc::new(move |m: &mut Model| apply(m, &g, g.pos)));
        e.run_op(f).unwrap();
        assert!(e.opening(d).unwrap().flip.hinge);
        e.undo();
        assert_eq!(e.model.opening_swing(d).unwrap(), Swing::default());
        e.redo();
        assert!(e.opening(d).unwrap().flip.hinge);
    }

    #[test]
    fn selected_openings_get_equal_gaps_and_the_outer_two_stay() {
        let (mut e, w, d, o) = setup();
        let mid = e.model.add_opening(w, &spec(2.1, "window")).unwrap();
        e.reload().unwrap();
        assert!(!space_selected(&mut e, &[d, o]), "two have nothing to even out");
        assert!(space_selected(&mut e, &[o, d, mid]));
        let at = |e: &Editor, id| e.opening(id).unwrap().along;
        // 1.0..1.9 and 6.0..6.9 stay: 5.9 less three widths of 0.9, halved, is 1.6 a side
        assert!((at(&e, mid) - 3.5).abs() < 1e-9);
        assert_eq!((at(&e, d), at(&e, o)), (1.0, 6.0));
        e.undo();
        assert!((at(&e, mid) - 2.1).abs() < 1e-9);
    }

    #[test]
    fn an_opening_above_the_place_does_not_block_the_spacing() {
        let (mut e, w, d, o) = setup();
        let mid = e.model.add_opening(w, &spec(2.1, "window")).unwrap();
        let above = OpeningSpec { sill: 2.4, height: 0.4, ..spec(3.4, "window") };
        e.model.add_opening(w, &above).unwrap();
        e.reload().unwrap();
        assert!(space_selected(&mut e, &[d, mid, o]));
        assert!((e.opening(mid).unwrap().along - 3.5).abs() < 1e-9);
    }

    #[test]
    fn a_door_in_an_arc_wall_has_distances_along_the_arc_and_takes_a_typed_one() {
        let (mut e, w, d, _) = setup();
        e.model.set_wall_bulge(w, 0.2).unwrap();
        let margin = e.model.opening_margin(w, 0.9).unwrap();
        let g = find(&e.model, d, Role::Move);
        let dims = crate::grips::dims(&e.model, &g, g.pos).unwrap();
        let left = dims.iter().position(|x| (x.value - 1.0).abs() < 1e-6).expect("arc length to the wall start");
        dims.iter().find(|x| (x.value - 4.1).abs() < 1e-6).expect("arc length to the window");
        crate::grips::apply_value(&mut e.model, &g, &dims[left], 1.5 + margin).unwrap();
        assert!((row(&e.model, d).unwrap().spec.along - 1.5 - margin).abs() < 1e-6);
    }

    #[test]
    fn a_drag_stops_at_the_face_of_the_wall_across_and_touching_it_passes() {
        let (mut e, _, d, _) = setup();
        let (level, wall_type, half) = (e.level, e.types[0].id, e.types[0].thickness() / 2.0);
        let across = WallSpec { a: (5.0, 0.0), b: (5.0, 4.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        e.model.add_wall(&across).unwrap();
        let g = find(&e.model, d, Role::Move);
        apply(&mut e.model, &g, v2(5.0 - half - 0.45, 0.0)).unwrap();
        let g = find(&e.model, d, Role::Move);
        assert!(compute(&e.model, &g, v2(4.8, 0.0)).is_err());
        assert!((row(&e.model, d).unwrap().spec.along - (4.1 - half)).abs() < 1e-9);
    }

    #[test]
    fn a_pinned_opening_keeps_the_spacing_from_moving_any() {
        let (mut e, w, d, o) = setup();
        let a = e.model.add_opening(w, &spec(2.1, "window")).unwrap();
        let b = e.model.add_opening(w, &spec(4.9, "window")).unwrap();
        e.reload().unwrap();
        e.run_op(OpFn(Arc::new(move |m: &mut Model| m.pin(&[("opening", b)]).map(|_| ())))).unwrap();
        assert!(!space_selected(&mut e, &[d, a, b, o]));
        assert_eq!(e.opening(a).unwrap().along, 2.1);
        assert_eq!(e.opening(b).unwrap().along, 4.9);
    }

    #[test]
    fn shortcut_flip_hits_all_selected_in_one_step_and_skips_voids() {
        let (mut e, w, d, o) = setup();
        let v = e.model.add_opening(w, &spec(8.0, "void")).unwrap();
        e.reload().unwrap();
        assert_eq!(flip_selected(&mut e, false), 0, "nothing selected");
        e.selection = vec![Sel::Opening(d), Sel::Opening(o), Sel::Opening(v)];
        assert_eq!(flip_selected(&mut e, false), 2);
        let sw = |e: &Editor, id| e.model.opening_swing(id).unwrap();
        assert!(sw(&e, d).side && sw(&e, o).side && !sw(&e, v).side);
        assert!(!sw(&e, d).hinge);
        e.undo();
        assert_eq!(sw(&e, d), Swing::default());
        assert_eq!(sw(&e, o), Swing::default());
        e.redo();
        assert!(sw(&e, d).side && sw(&e, o).side);
        assert_eq!(flip_selected(&mut e, true), 2);
        assert!(sw(&e, d).hinge);
    }

    /// Vertex signature of every mesh of each element, in element order.
    fn scene_sig(e: &Editor) -> std::collections::BTreeMap<u32, Vec<i64>> {
        let mut out: std::collections::BTreeMap<u32, Vec<i64>> = Default::default();
        for m in &e.scene().meshes {
            let v = out.entry(m.element).or_default();
            v.extend(m.positions.iter().flat_map(|p| p.map(|c| (c as f64 * 1000.0).round() as i64)));
        }
        for v in out.values_mut() {
            v.sort_unstable();
        }
        out
    }

    #[test]
    fn flips_change_the_3d_fill_and_the_plan_symbol() {
        let (mut e, _, d, o) = setup();
        let sym = |e: &Editor, id: i64| {
            let p = e.opening(id).unwrap().clone();
            let h = e.host_of(p.wall).unwrap();
            crate::opening_tool::symbol(&h, p.along, p.width, p.kind, p.flip, &e.detail).lines
        };
        let base = scene_sig(&e);
        let sd = sym(&e, d);
        for hand in [true, false] {
            e.selection = vec![Sel::Opening(d), Sel::Opening(o)];
            assert_eq!(flip_selected(&mut e, hand), 2);
            let now = scene_sig(&e);
            assert_ne!(now, base, "hand={hand}: the 3D fill must change");
            // sorted vertex sets: a window is symmetric about its own centre, so only the door must differ
            let el = (e.walls.len()) as u32;
            assert_ne!(now[&el], base[&el], "hand={hand}: the door fill must change");
            assert_ne!(sym(&e, d), sd, "hand={hand}: the door plan symbol must change");
            if !hand {
                assert_ne!(now[&(el + 1)], base[&(el + 1)], "facing: the window sill must switch side");
            }
            e.undo();
            assert_eq!(scene_sig(&e), base, "undo restores the fill");
        }
    }

    #[test]
    fn a_profile_edit_keeps_the_3d_fill_of_both_openings() {
        let (mut e, w, d, o) = setup();
        let base = scene_sig(&e);
        let n = e.walls.len() as u32;
        assert!(base.contains_key(&n) && base.contains_key(&(n + 1)), "{:?}", base.keys());
        let len = e.model.wall_length(w).unwrap();
        let pts = vec![(0.0, 0.0), (len, 0.0), (len, 3.0), (len / 2.0, 4.5), (0.0, 3.0)];
        crate::wall_profile_ui::write(&mut e, w, Some(pts)).unwrap();
        let now = scene_sig(&e);
        for k in [n, n + 1] {
            assert_eq!(now.get(&k), base.get(&k), "opening element {k} lost or moved");
        }
        assert!(e.opening(d).is_some() && e.opening(o).is_some());
    }

    /// A door 2.1 high under a transom from 2.1 to 2.7: it slides and measures past the transom.
    #[test]
    fn a_door_slides_under_a_transom() {
        let (mut e, w, d, _) = setup();
        let transom = OpeningSpec { along: 1.0, width: 0.9, sill: 2.1, height: 0.6, kind: "window".into() };
        e.model.add_opening(w, &transom).unwrap();
        let g = find(&e.model, d, Role::Move);
        // centre 1.6: jambs 1.15 and 2.05, the next opening in its height starts at 6.0
        let to = v2(1.6, 0.0);
        let Change::Opening(_, s, ..) = compute(&e.model, &g, to).unwrap() else { panic!() };
        assert!((s.along - 1.15).abs() < 1e-9);
        let v: Vec<f64> = gaps(&e.model, &g, to).iter().map(|t| t.value).collect();
        assert!((v[0] - 1.15).abs() < 1e-9 && (v[1] - 3.95).abs() < 1e-9, "{v:?}");
    }

    #[test]
    fn strings_exist_in_both_locales_without_cyrillic_in_en() {
        for k in ["opening_grips.flip_hand", "opening_grips.flip_facing", "opening_grips.flip.done", "opening_grips.flip.none"] {
            let en = ddc_ui::i18n::Catalog::new(ddc_ui::i18n::Lang::En);
            let (a, b) = (
                en.t_in(ddc_ui::i18n::Lang::En, k),
                en.t_in(ddc_ui::i18n::Lang::Ru, k),
            );
            assert!(a != k && b != k, "{k}");
            assert!(!a.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)), "{k}");
        }
    }
}
