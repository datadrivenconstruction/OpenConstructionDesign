// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pieces of one straight or curved wall made one wall: the counterpart of the split. What a
//! piece holds keeps its place; pieces that are not the same wall are refused with the reason.

use ddc_geom::arc::ArcAxis;
use rusqlite::{params, types::Value, Connection, OptionalExtension};
use std::collections::HashSet;
use std::f64::consts::TAU;

use super::{
    add, arc_of, axis_len, carry, cross, dot, len, level_walls, me, parse_refs, pinned, pinned_on, save, scale,
    sub, unit, wall_row, ModifyError, Target, WallRow, JOIN_TOL, P,
};
use crate::annot::refs_text;
use crate::ops::Snapshots;
use crate::walls::{parse_top_profile, top_profile_text};
use crate::{DimRef, Error, Model};

/// The endless line or the full circle the pieces lie on, stations counted from the first one.
enum Track {
    Line(P, P),
    Arc(ArcAxis),
}

/// A piece on the track: from station `lo` to `hi`; `turned` runs against the first piece.
#[derive(Clone, Copy)]
struct Piece {
    id: i64,
    lo: f64,
    hi: f64,
    turned: bool,
}

fn why<T>(key: &'static str, wall: i64) -> Result<T, Error> {
    me(ModifyError::Line(key, format!("wall {wall}")))
}

impl Track {
    fn of(w: &WallRow, id: i64) -> Result<Track, Error> {
        if w.bulge != 0.0 {
            return Ok(Track::Arc(arc_of(w, Target::Wall(id))?));
        }
        if len(sub(w.b, w.a)) < 1e-9 {
            return me(ModifyError::Degenerate(Target::Wall(id)));
        }
        Ok(Track::Line(w.a, unit(sub(w.b, w.a))))
    }

    /// Where the wall lies on the track, `None` when it does not.
    fn span(&self, id: i64, w: &WallRow) -> Option<Piece> {
        match self {
            Track::Line(o, u) => {
                let on = |p: P| cross(*u, sub(p, *o)).abs() <= JOIN_TOL;
                if w.bulge != 0.0 || !on(w.a) || !on(w.b) {
                    return None;
                }
                let (a, b) = (dot(sub(w.a, *o), *u), dot(sub(w.b, *o), *u));
                Some(Piece { id, lo: a.min(b), hi: a.max(b), turned: a > b })
            }
            Track::Arc(x) => {
                let own = arc_of(w, Target::Wall(id)).ok().filter(|_| w.bulge != 0.0)?;
                let on = |p: ddc_geom::V2| ((p - x.center).len() - x.radius).abs() <= JOIN_TOL;
                if !on(own.a) || !on(own.b) || !on(own.point_at(own.length() / 2.0)) {
                    return None;
                }
                let turned = own.sigma() != x.sigma();
                let first = (if turned { own.b } else { own.a }) - x.center;
                let lo = self.turn((first.y.atan2(first.x) - x.start) * x.sigma());
                Some(Piece { id, lo: lo * x.radius, hi: lo * x.radius + own.length(), turned })
            }
        }
    }

    /// An angle from 0 to a full turn; what falls just short of a full turn is 0.
    fn turn(&self, a: f64) -> f64 {
        let eps = if let Track::Arc(x) = self { JOIN_TOL / x.radius } else { 0.0 };
        let a = a.rem_euclid(TAU);
        if a > TAU - eps { 0.0 } else { a }
    }

    fn point(&self, s: f64) -> P {
        match self {
            Track::Line(o, u) => add(*o, scale(*u, s)),
            Track::Arc(x) => {
                let p = x.point_at(s);
                (p.x, p.y)
            }
        }
    }

    /// The pieces in order along the track, the first at its own station.
    fn order(&self, mut ps: Vec<Piece>) -> Result<Vec<Piece>, Error> {
        if let Track::Arc(x) = self {
            // the start is the piece from which all of them take the least of the circle
            let from = |k: usize| -> (Vec<Piece>, f64) {
                let at = |p: &Piece| self.turn((p.lo - ps[k].lo) / x.radius) * x.radius + ps[k].lo;
                let v: Vec<Piece> = ps.iter().map(|p| Piece { lo: at(p), hi: at(p) + p.hi - p.lo, ..*p }).collect();
                let end = v.iter().map(|p| p.hi).fold(f64::MIN, f64::max) - ps[k].lo;
                (v, end)
            };
            let all: Vec<_> = (0..ps.len()).map(from).collect();
            let Some((v, end)) = all.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)) else { return Ok(vec![]) };
            if end > TAU * x.radius - JOIN_TOL {
                return why("unite_circle", ps[0].id);
            }
            ps = v;
        }
        ps.sort_by(|a, b| a.lo.total_cmp(&b.lo));
        match ps.windows(2).find(|w| w[1].lo < w[0].hi - JOIN_TOL) {
            Some(w) => why("unite_overlap", w[1].id),
            None => Ok(ps),
        }
    }
}

/// The pieces in order, each free to be rewritten and on one line or circle with the first.
fn lay_out(db: &Connection, ids: &[i64]) -> Result<(Track, Vec<Piece>), Error> {
    let first = wall_row(db, ids[0])?;
    let way = Track::of(&first, ids[0])?;
    let mut ps = vec![];
    for &id in ids {
        crate::wall_spline::refuse_piece(db, id)?;
        let held = if pinned(db, "wall", id)? { Some(("wall", id)) } else { pinned_on(db, id)? };
        if let Some((kind, id)) = held {
            return Err(Error::Invalid(format!("{}: {kind} {id}", crate::groups::PINNED_MSG)));
        }
        match way.span(id, &wall_row(db, id)?) {
            Some(p) => ps.push(p),
            None => return why("unite_line", id),
        }
    }
    let ps = way.order(ps)?;
    // another wall standing in a gap would end up inside the joined one
    let level: i64 = db.query_row("SELECT level FROM wall WHERE id=?1", [ids[0]], |r| r.get(0))?;
    for (id, a, b, bulge) in level_walls(db, level)? {
        let Some(p) = (!ids.contains(&id)).then(|| way.span(id, &WallRow { a, b, bulge })).flatten() else { continue };
        let lo = match &way {
            Track::Arc(x) => way.turn((p.lo - ps[0].lo) / x.radius) * x.radius + ps[0].lo,
            Track::Line(..) => p.lo,
        };
        let hi = lo + p.hi - p.lo;
        let gap = |w: &[Piece]| w[1].lo - w[0].hi > JOIN_TOL;
        if ps.windows(2).any(|w| gap(w) && lo < w[1].lo - JOIN_TOL && hi > w[0].hi + JOIN_TOL) {
            return why("unite_overlap", id);
        }
    }
    Ok((way, ps))
}

/// Rows of a side table that belong to the wall, in a form to compare; a missing table has none.
fn side(db: &Connection, table: &str, cols: &str, cond: &str, wall: i64) -> Result<Vec<String>, Error> {
    if !crate::wall_edit::has_table(db, table)? {
        return Ok(vec![]);
    }
    let mut st = db.prepare(&format!("SELECT {cols} FROM {table} WHERE {cond}"))?;
    let n = st.column_count();
    let rows = st.query_map([wall], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>())?;
    let mut out = vec![];
    for r in rows {
        out.push(format!("{:?}", r?));
    }
    out.sort();
    Ok(out)
}

/// Thickness of a wall type whose layers are the same from both sides.
fn even_type(db: &Connection, wtype: i64) -> Result<Option<f64>, Error> {
    let layers: Vec<(String, f64)> = db
        .prepare_cached("SELECT material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos")?
        .query_map([wtype], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let same = layers.iter().zip(layers.iter().rev()).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-9);
    Ok(same.then(|| layers.iter().map(|l| l.1).sum()))
}

/// Layers the same from both sides with the axis in the middle, in every part of a stacked wall:
/// such a wall may be turned round.
fn two_sided(db: &Connection, wall: i64) -> Result<bool, Error> {
    let (wtype, off): (i64, Option<f64>) =
        db.query_row("SELECT wtype, offset0 FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let Some(total) = even_type(db, wtype)? else { return Ok(false) };
    if (crate::walls::wall_offset0_or_centred(off, total) + total / 2.0).abs() > 1e-6 {
        return Ok(false);
    }
    if !crate::wall_edit::has_table(db, "wall_stack")? {
        return Ok(true);
    }
    let parts: Vec<(i64, f64)> = db
        .prepare("SELECT p.wtype, p.offset FROM stack_part p JOIN wall_stack w ON w.stack=p.stack WHERE w.wall=?1")?
        .query_map([wall], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (t, offset) in parts {
        if offset.abs() > 1e-6 || even_type(db, t)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Refuses pieces that are not the same wall, naming what differs.
fn same(db: &Connection, ids: &[i64]) -> Result<(), Error> {
    let first_phase = crate::phases::first(db)?;
    let phase = |id: i64| -> Result<(Option<i64>, Option<i64>), Error> {
        let q = "SELECT created, demolished FROM elem_phase WHERE kind='wall' AND ref=?1";
        let row = db.query_row(q, [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        Ok(row.unwrap_or((first_phase, None)))
    };
    let nums = |id: i64| -> Result<[f64; 7], Error> {
        let q = "SELECT level, base_offset, height, COALESCE(offset0, -(SELECT total(thickness) FROM wall_type_layer l \
                 WHERE l.wtype=w.wtype)/2.0), COALESCE(lean,0), COALESCE(top_scale,1), wtype FROM wall w WHERE id=?1";
        let get = |r: &rusqlite::Row, i: usize| r.get::<_, f64>(i);
        Ok(db.query_row(q, [id], |r| {
            Ok([r.get::<_, i64>(0)? as f64, get(r, 1)?, get(r, 2)?, get(r, 3)?, get(r, 4)?, get(r, 5)?, r.get::<_, i64>(6)? as f64])
        })?)
    };
    let k = ids[0];
    let (a, at) = (nums(k)?, phase(k)?);
    let tops = [
        ("wall", "COALESCE(top_roof,0), COALESCE(top_auto,0)", "id=?1"),
        ("wall_attach", "side, slab", "wall=?1"),
        ("wall_attach_level", "level, offset", "wall=?1"),
        ("mass_host", "mass, face, role, level", "kind='wall' AND ref=?1"),
    ];
    for &n in &ids[1..] {
        let b = nums(n)?;
        let far = |r: std::ops::Range<usize>| r.into_iter().any(|i| (a[i] - b[i]).abs() > 1e-6);
        if far(6..7) || side(db, "wall_stack", "stack", "wall=?1", k)? != side(db, "wall_stack", "stack", "wall=?1", n)? {
            return why("unite_type", n);
        }
        if far(0..3) {
            return why("unite_height", n);
        }
        if far(3..6) {
            return why("unite_side", n);
        }
        for (t, cols, cond) in tops {
            if side(db, t, cols, cond, k)? != side(db, t, cols, cond, n)? {
                return why("unite_top", n);
            }
        }
        let owner = [("option_member", "option_id"), ("group_member", "inst")];
        let mut other = phase(n)? != at;
        for (t, c) in owner {
            other |= side(db, t, c, "kind='wall' AND ref=?1", k)? != side(db, t, c, "kind='wall' AND ref=?1", n)?;
        }
        if other {
            return why("unite_state", n);
        }
    }
    for &id in ids {
        if !side(db, "wall_profile", "wall", "wall=?1", id)?.is_empty() {
            return why("unite_top", id);
        }
    }
    Ok(())
}

/// Height of a top line at `x`; past its ends the end height.
fn height_at(t: &[P], x: f64) -> f64 {
    let k = t.partition_point(|p| p.0 < x);
    match (k.checked_sub(1).map(|i| t[i]), t.get(k)) {
        (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0),
        (_, Some(b)) => b.1,
        (a, None) => a.map_or(0.0, |a| a.1),
    }
}

/// Top line of a piece, `None` when flat, its station and length.
type Top = (Option<Vec<P>>, f64, f64);

/// The top lines of the pieces as one, each cut to its piece; `None` when every top is flat.
pub(super) fn one_top(tops: &[Top], height: f64) -> Option<String> {
    if tops.iter().all(|t| t.0.is_none()) {
        return None;
    }
    let mut out: Vec<P> = vec![];
    for (top, at, l) in tops {
        let flat = vec![(0.0, height), (*l, height)];
        let t = top.as_ref().unwrap_or(&flat);
        out.push((*at, height_at(t, 0.0)));
        out.extend(t.iter().filter(|p| p.0 > 1e-9 && p.0 < l - 1e-9).map(|p| (p.0 + at, p.1)));
        out.push((at + l, height_at(t, *l)));
    }
    out.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
    // a point in the middle of a straight run says nothing
    let mut k = 1;
    while k + 1 < out.len() {
        let (a, p, b) = (out[k - 1], out[k], out[k + 1]);
        let step = p.0 - a.0 < 1e-9 || b.0 - p.0 < 1e-9;
        if !step && (a.1 + (b.1 - a.1) * (p.0 - a.0) / (b.0 - a.0) - p.1).abs() < 1e-7 {
            out.remove(k);
        } else {
            k += 1;
        }
    }
    Some(top_profile_text(&out))
}

/// Rules on the pieces: on a line with the joined wall they hold for it, a length or a spacing
/// along one piece would not.
fn rules(db: &Connection, s: &mut Snapshots, ids: &[i64]) -> Result<(), Error> {
    let rows: Vec<(i64, String, String, Option<f64>)> = db
        .prepare("SELECT id, kind, walls, value FROM constraint_rule WHERE kind<>'measure' ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let tops = |id: i64| -> Vec<(String, Option<u64>)> {
        let of = rows.iter().filter(|r| r.1 == "top_level");
        let mut v: Vec<_> = of
            .filter_map(|r| {
                let (w, level) = r.2.split_once(' ')?;
                (w.parse() == Ok(id)).then(|| (level.to_string(), r.3.map(f64::to_bits)))
            })
            .collect();
        v.sort();
        v
    };
    for (id, kind, walls, _) in &rows {
        let named: Vec<i64> = walls.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        // the numbers after the first are walls only in rules between walls
        let between = matches!(kind.as_str(), "lock_dist" | "eq" | "align" | "parallel" | "perp");
        let on: Vec<bool> = named.iter().enumerate().map(|(k, w)| (k == 0 || between) && ids.contains(w)).collect();
        if kind == "level_gap" || !on.contains(&true) {
            continue;
        }
        if matches!(kind.as_str(), "lock_len" | "dist" | "dist_step") {
            return me(ModifyError::Line("rule", id.to_string()));
        }
        if kind == "top_level" {
            if ids.iter().any(|w| tops(*w) != tops(ids[0])) {
                return me(ModifyError::Line("rule", id.to_string()));
            }
            continue;
        }
        s.save(db, "constraint_rule", "id", *id)?;
        if on.iter().filter(|x| **x).count() > 1 {
            db.execute("DELETE FROM constraint_rule WHERE id=?1", [id])?;
            continue;
        }
        let text: Vec<String> =
            named.iter().zip(&on).map(|(w, on)| if *on { ids[0] } else { *w }.to_string()).collect();
        db.execute("UPDATE constraint_rule SET walls=?2 WHERE id=?1", params![id, text.join(" ")])?;
    }
    Ok(())
}

/// What a reference to one of the pieces reads once they are one wall; a joint that is no longer
/// an end stays as the point it was.
fn renamed(db: &Connection, r: &DimRef, ps: &[Piece]) -> Result<Option<DimRef>, Error> {
    let k = ps[0].id;
    let at = |w: i64| ps.iter().position(|p| p.id == w);
    let end = |w: i64, end: u8| match at(w) {
        Some(i) if (i == 0 && end == 0) || (i + 1 == ps.len() && end == 1) => Some(true),
        Some(_) => Some(false),
        None => None,
    };
    let point = || -> Result<Option<DimRef>, Error> { Ok(crate::annot::ref_point(db, r)?.map(DimRef::Point)) };
    Ok(match *r {
        DimRef::WallEnd { wall, face, end: e } => match end(wall, e) {
            Some(true) => Some(DimRef::WallEnd { wall: k, face, end: e }),
            Some(false) => point()?,
            None => None,
        },
        DimRef::AxisEnd { wall, end: e } => match end(wall, e) {
            Some(true) => Some(DimRef::AxisEnd { wall: k, end: e }),
            Some(false) => point()?,
            None => None,
        },
        DimRef::AxisLine { wall } if at(wall).is_some() => Some(DimRef::AxisLine { wall: k }),
        DimRef::ArcFace { wall, face } if at(wall).is_some() => Some(DimRef::ArcFace { wall: k, face }),
        DimRef::WallLevel { wall, top } if at(wall).is_some() => Some(DimRef::WallLevel { wall: k, top }),
        DimRef::GridAt { grid, wall, side } if at(wall).is_some() => Some(DimRef::GridAt { grid, wall: k, side }),
        _ => None,
    })
}

/// Dimensions, tags and measurements on the pieces read the joined wall and stay where they are.
fn notes(db: &Connection, s: &mut Snapshots, way: &Track, ps: &[Piece]) -> Result<(), Error> {
    let dims: Vec<(i64, String, bool)> = db
        .prepare("SELECT id, refs, kind='tag' FROM dim")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mid = |lo: f64, hi: f64| way.point((lo + hi) / 2.0);
    let now = mid(ps[0].lo, ps[ps.len() - 1].hi);
    for (id, refs, tag) in dims {
        if tag {
            // a tag is placed from the middle of its wall
            let Some(p) = ps.iter().find(|p| refs == format!("H w {}", p.id)) else { continue };
            let d = sub(mid(p.lo, p.hi), now);
            s.save(db, "dim", "id", id)?;
            db.execute(
                "UPDATE dim SET refs=?2, dx=dx+?3, dy=dy+?4, annot_ex=annot_ex+?3, annot_ey=annot_ey+?4 WHERE id=?1",
                params![id, format!("H w {}", ps[0].id), d.0, d.1],
            )?;
            continue;
        }
        let mut rs = parse_refs(&refs)?;
        let mut hit = false;
        for r in &mut rs {
            if let Some(n) = renamed(db, r, ps)?.filter(|n| n != r) {
                *r = n;
                hit = true;
            }
        }
        if hit {
            s.save(db, "dim", "id", id)?;
            db.execute("UPDATE dim SET refs=?2 WHERE id=?1", params![id, refs_text(&rs)])?;
        }
    }
    crate::measure::rename_refs(db, s, &|r| renamed(db, r, ps))?;
    let ids: Vec<i64> = ps.iter().map(|p| p.id).collect();
    crate::measure::join_boxes(db, s, &ids, matches!(way, Track::Line(..)))
}

/// Cuts, joins, linked outlines, issues and values that name piece `n` name the wall `k`.
fn repoint(db: &Connection, s: &mut Snapshots, k: i64, n: i64) -> Result<(), Error> {
    let has = |t: &str| crate::wall_edit::has_table(db, t);
    db.execute("INSERT OR IGNORE INTO solid_host(solid,kind,ref) SELECT solid,kind,?1 FROM solid_host WHERE kind='wall' AND ref=?2", [k, n])?;
    // a value only this piece has is not lost; its keys and numbers are its own
    db.execute(
        "INSERT OR IGNORE INTO prop(kind,ref,key,value,unit) SELECT kind,?1,key,value,unit FROM prop \
         WHERE kind='wall' AND ref=?2 AND key NOT IN (?3,?4,?5)",
        params![k, n, crate::keys::KEY_PROP, crate::keys::MINTED_PROP, crate::keys::IMPORT_MADE_PROP],
    )?;
    if has("pparam_val")? {
        s.watermark(db, "pparam_val")?;
        db.execute("INSERT OR IGNORE INTO pparam_val(param,kind,ref,value) SELECT param,kind,?1,value FROM pparam_val WHERE kind='wall' AND ref=?2", [k, n])?;
    }
    if has("geom_join")? {
        s.watermark(db, "geom_join")?;
        for (me, my, other, its) in [("winner", "winner_kind", "loser", "loser_kind"), ("loser", "loser_kind", "winner", "winner_kind")] {
            s.save(db, "geom_join", me, n)?;
            // not with itself, and not against an order the wall already has
            db.execute(
                &format!(
                    "INSERT OR IGNORE INTO geom_join({my},{me},{its},{other}) SELECT 'wall',?1,{its},{other} FROM geom_join g \
                     WHERE {my}='wall' AND {me}=?2 AND NOT ({its}='wall' AND {other}=?1) \
                     AND NOT EXISTS(SELECT 1 FROM geom_join h WHERE h.{its}='wall' AND h.{other}=?1 AND h.{my}=g.{its} AND h.{me}=g.{other})"
                ),
                [k, n],
            )?;
            db.execute(&format!("DELETE FROM geom_join WHERE {my}='wall' AND {me}=?1"), [n])?;
        }
    }
    if has("boundary_link")? {
        s.save(db, "boundary_link", "wall", n)?;
        db.execute("UPDATE boundary_link SET wall=?1 WHERE wall=?2", [k, n])?;
    }
    if has("issue_elem")? {
        s.save(db, "issue_elem", "ref", n)?;
        db.execute("UPDATE issue_elem SET ref=?1, guid=NULL WHERE tbl='wall' AND ref=?2", [k, n])?;
    }
    Ok(())
}

/// Mouldings along the wall: what touches across the joint is one run again.
fn runs(db: &Connection, s: &mut Snapshots, k: i64, n: i64, at: f64) -> Result<bool, Error> {
    for (id, mut hosts) in crate::wall_frame::sweeps_on(db, n)? {
        if !hosts.contains(&k) {
            return Ok(false);
        }
        hosts.retain(|h| *h != n);
        s.save(db, "sweep", "id", id)?;
        db.execute("UPDATE sweep SET hosts=?2 WHERE id=?1", params![id, serde_json::to_string(&hosts)?])?;
    }
    if !crate::wall_edit::has_table(db, "wall_sweep")? {
        return Ok(true);
    }
    db.execute("UPDATE wall_sweep SET wall=?1, s0=s0+?3, s1=s1+?3 WHERE wall=?2", params![k, n, at])?;
    type Run = (i64, f64, f64, String);
    let all: Vec<Run> = db
        .prepare("SELECT id, s0, s1, reveal||' '||left_||' '||profile FROM wall_sweep WHERE wall=?1 ORDER BY s0, id")?
        .query_map([k], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut kept: Vec<Run> = vec![];
    for r in all {
        match kept.iter_mut().find(|q| q.3 == r.3 && (q.2 - at).abs() < 1e-6 && (r.1 - at).abs() < 1e-6) {
            Some(q) => {
                q.2 = r.2;
                db.execute("DELETE FROM wall_sweep WHERE id=?1", [r.0])?;
                db.execute("UPDATE wall_sweep SET s1=?2 WHERE id=?1", params![q.0, r.2])?;
            }
            None => kept.push(r),
        }
    }
    Ok(true)
}

/// Strip footings of the pieces: the same under both is one, which follows the joined wall.
fn footings(db: &Connection, s: &mut Snapshots, k: i64, n: i64) -> Result<bool, Error> {
    let cols = "level, width, depth, ecc, top_offset, material, COALESCE(etype,0)";
    if side(db, "strip_footing", cols, "wall=?1", k)? != side(db, "strip_footing", cols, "wall=?1", n)? {
        return Ok(false);
    }
    let ids: Vec<i64> =
        db.prepare("SELECT id FROM strip_footing WHERE wall=?1")?.query_map([n], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for id in ids {
        if carry::has_bars(db, "strip_footing", id)? {
            return Ok(false);
        }
        s.save(db, "strip_footing", "id", id)?;
        db.execute("DELETE FROM strip_footing WHERE id=?1", [id])?;
        for t in ["prop", "elem_phase"] {
            if crate::wall_edit::has_table(db, t)? {
                s.save(db, t, "ref", id)?;
                db.execute(&format!("DELETE FROM {t} WHERE kind='strip_footing' AND ref=?1"), [id])?;
            }
        }
    }
    Ok(true)
}

fn unite_in(db: &Connection, s: &mut Snapshots, ids: &[i64]) -> Result<i64, Error> {
    let (_, ps) = lay_out(db, ids)?;
    for p in ps.iter().filter(|p| p.turned) {
        if !two_sided(db, p.id)? {
            return why("unite_side", p.id);
        }
        s.push_first(crate::walls::flip_in(db, p.id)?);
    }
    let (way, ps) = lay_out(db, ids)?;
    let order: Vec<i64> = ps.iter().map(|p| p.id).collect();
    same(db, &order)?;
    let (k, last) = (order[0], ps[ps.len() - 1]);
    for &id in &order {
        save(db, s, Target::Wall(id))?;
        if crate::wall_edit::has_table(db, "wall_join")? {
            s.save(db, "wall_join", "wall", id)?;
        }
    }
    rules(db, s, &order)?;
    notes(db, s, &way, &ps)?;
    let mut long = axis_len(&wall_row(db, k)?, Target::Wall(k))?;
    let mut lines: [Vec<Top>; 2] = [vec![], vec![]];
    let mut own_core = false;
    let height: f64 = db.query_row("SELECT height FROM wall WHERE id=?1", [k], |r| r.get(0))?;
    for p in &ps {
        let (top, core): (Option<String>, Option<String>) =
            db.query_row("SELECT top_profile, top_core FROM wall WHERE id=?1", [p.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let (top, core) = (top.as_deref().and_then(parse_top_profile), core.as_deref().and_then(parse_top_profile));
        let (at, l) = (p.lo - ps[0].lo, p.hi - p.lo);
        own_core |= core.is_some();
        // a core without a line of its own follows the top
        lines[1].push((core.or_else(|| top.clone()), at, l));
        lines[0].push((top, at, l));
    }
    for p in &ps[1..] {
        let (n, at) = (p.id, p.lo - ps[0].lo);
        let l = p.hi - p.lo;
        if !runs(db, s, k, n, at)?
            || !footings(db, s, k, n)?
            || !carry::unite_bars(db, s, k, n, at)?
            || !crate::floor_loads::unite(db, s, "wall", (k, long), (n, at, l))?
        {
            return why("unite_carries", n);
        }
        long = at + l;
        db.execute("UPDATE opening SET wall=?1, along=along+?3 WHERE wall=?2", params![k, n, at])?;
        db.execute("UPDATE comp SET host_wall=?1, x=x+?3 WHERE host_wall=?2", params![k, n, at])?;
        repoint(db, s, k, n)?;
    }
    if crate::wall_edit::has_table(db, "wall_join")? {
        db.execute("DELETE FROM wall_join WHERE wall=?1 AND end_=1", [k])?;
        db.execute("UPDATE wall_join SET wall=?1 WHERE wall=?2 AND end_=1", [k, last.id])?;
    }
    let end = wall_row(db, last.id)?.b;
    let bulge = match &way {
        Track::Line(..) => 0.0,
        Track::Arc(x) => (x.sigma() * long / x.radius / 4.0).tan(),
    };
    if crate::walls::check_bulge(wall_row(db, k)?.a, end, bulge).is_err() {
        return why("unite_circle", k);
    }
    db.execute(
        "UPDATE wall SET bx=?2, by=?3, bulge=?4, axis_kind=(?4<>0), top_profile=?5, top_core=?6 WHERE id=?1",
        params![k, end.0, end.1, bulge, one_top(&lines[0], height), if own_core { one_top(&lines[1], height) } else { None }],
    )?;
    for p in &ps[1..] {
        // undone first: a turned piece comes back before it is turned back
        s.push_first(crate::walls::drop_wall_row(db, crate::ops::Inv::default(), p.id)?);
    }
    Ok(k)
}

impl Model {
    /// Makes the pieces `walls` of one line or one circle a single wall, a gap between them closed,
    /// and returns it: the piece at the start, running like the first of `walls`. Openings, hosted
    /// elements, dimensions and tags stay where they are; one undo step.
    pub fn unite_walls(&mut self, walls: &[i64]) -> Result<i64, Error> {
        let mut seen = HashSet::new();
        let ids: Vec<i64> = walls.iter().copied().filter(|w| seen.insert(*w)).collect();
        if ids.len() < 2 {
            return Err(Error::Invalid("joining needs at least two walls".into()));
        }
        self.modify("wall_unite", |db, s| unite_in(db, s, &ids))
    }
}

#[cfg(test)]
#[path = "modify_unite_tests.rs"]
mod tests;
