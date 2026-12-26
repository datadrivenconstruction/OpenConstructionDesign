// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Beams stay on what carries them: a beam end on a moved column goes with the column, one on a
//! moved straight wall goes to where the beam's line meets the wall in its new place. Carried at
//! both ends it moves as a whole. Beams on walls that are only dragged along by a join stay.

use super::*;

/// What a beam end rests on.
#[derive(Clone, Copy)]
enum On {
    Column,
    /// Wall axis before the move: start, direction, length.
    Wall { a: P, u: P, len: f64 },
}

/// A beam outside the move with an end, or both, on something that moves.
pub(super) struct Carried {
    beam: i64,
    ends: [Option<On>; 2],
    a: P,
    b: P,
    arc: bool,
}

struct WallBody {
    a: P,
    u: P,
    len: f64,
    /// Faces left of the axis, bottom and top.
    y: (f64, f64),
    z: (f64, f64),
}

fn wall_body(db: &Connection, id: i64) -> Result<Option<WallBody>, Error> {
    let (a, b, bulge, off, t, z0, h): (P, P, f64, Option<f64>, f64, f64, f64) = db.query_row(
        "SELECT w.ax,w.ay,w.bx,w.by,w.bulge,w.offset0, \
         COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0), \
         l.elevation+w.base_offset,w.height FROM wall w JOIN level l ON l.id=w.level WHERE w.id=?1",
        [id],
        |r| {
            Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
        },
    )?;
    let d = sub(b, a);
    if bulge.abs() > 1e-9 || len(d) < 1e-9 {
        return Ok(None);
    }
    let off = off.unwrap_or(-t / 2.0);
    Ok(Some(WallBody { a, u: unit(d), len: len(d), y: (off, off + t), z: (z0, z0 + h) }))
}

/// Beams carried by the columns and straight walls of `ts`, read before the move. Beams that
/// move themselves and pinned ones are left out.
pub(super) fn carried(db: &Connection, ts: &[Target]) -> Result<Vec<Carried>, Error> {
    if !ts.iter().any(|t| matches!(t, Target::Column(_) | Target::Wall(_))) {
        return Ok(vec![]);
    }
    let lines = crate::structure::beam_lines(db)?;
    if lines.is_empty() {
        return Ok(vec![]);
    }
    let (mut cols, mut walls) = (vec![], vec![]);
    for t in ts {
        match t {
            Target::Column(c) => cols.extend(crate::structure::column_section(db, *c)?),
            Target::Wall(w) => walls.extend(wall_body(db, *w)?),
            _ => {}
        }
    }
    // the line may be the bottom of a beam laid on top; one at the foot belongs to what is below
    let at = |z: f64, (z0, z1): (f64, f64), depth: f64| z > z0 + JOIN_TOL && z <= z1 + depth + JOIN_TOL;
    let on = |p: P, z: f64, depth: f64| {
        let column = cols
            .iter()
            .any(|(r, z0, z1)| at(z, (*z0, *z1), depth) && ddc_geom::predicates::point_in_ring(v2(p.0, p.1), r) >= 0);
        if column {
            return Some(On::Column);
        }
        let wall = walls.iter().find(|w| {
            let d = sub(p, w.a);
            let (x, y) = (dot(d, w.u), cross(w.u, d));
            at(z, w.z, depth)
                && (-JOIN_TOL..=w.len + JOIN_TOL).contains(&x)
                && (w.y.0.min(0.0) - JOIN_TOL..=w.y.1.max(0.0) + JOIN_TOL).contains(&y)
        });
        wall.map(|w| On::Wall { a: w.a, u: w.u, len: w.len })
    };
    let mut out = vec![];
    let own: std::collections::HashSet<i64> = ts.iter().filter_map(|t| if let Target::Beam(b) = t { Some(*b) } else { None }).collect();
    for l in lines {
        if own.contains(&l.id) {
            continue;
        }
        let (a, b) = ((l.a.x, l.a.y), (l.b.x, l.b.y));
        let ends = [on(a, l.a.z, l.depth), on(b, l.b.z, l.depth)];
        if ends.iter().any(Option::is_some) && !pinned(db, "beam", l.id)? {
            out.push(Carried { beam: l.id, ends, a, b, arc: l.arc });
        }
    }
    Ok(out)
}

/// New place of the end `p` of a beam whose other end `q` stays: with the column, or where the
/// beam's line meets the moved wall. A line at a shallow angle, or one that misses the wall,
/// would run far along it, so there the end just goes with the wall.
fn end_at(on: On, p: P, q: P, arc: bool, v: P) -> P {
    let with = add(p, v);
    let On::Wall { a, u, len: l } = on else { return with };
    let d = sub(p, q);
    let across = cross(d, u);
    if arc || across.abs() < SHALLOW * len(d) {
        return with;
    }
    let at = add(q, scale(d, cross(sub(with, q), u) / across));
    match (-JOIN_TOL..=l + JOIN_TOL).contains(&dot(sub(at, add(a, v)), u)) {
        true => at,
        false => with,
    }
}

/// Sine of 15 degrees.
const SHALLOW: f64 = 0.2588;

/// Puts the carried ends in their new place after a move by `v`; heights stay. A beam left
/// without length refuses the move.
pub(super) fn follow(db: &Connection, s: &mut Snapshots, carried: &[Carried], v: P) -> Result<(), Error> {
    for c in carried {
        let e = match c.ends {
            [Some(_), Some(_)] => [add(c.a, v), add(c.b, v)],
            [Some(on), None] => [end_at(on, c.a, c.b, c.arc, v), c.b],
            [None, Some(on)] => [c.a, end_at(on, c.b, c.a, c.arc, v)],
            [None, None] => continue,
        };
        let was = sub(c.b, c.a);
        let now = sub(e[1], e[0]);
        if len(now) < 1e-3 || dot(now, was) <= 0.0 {
            return Err(Error::Invalid(format!("beam {}: the move would leave it without length", c.beam)));
        }
        if len(sub(e[0], c.a)) + len(sub(e[1], c.b)) < 1e-12 {
            continue;
        }
        save(db, s, Target::Beam(c.beam))?;
        db.execute(
            "UPDATE beam SET ax=?2,ay=?3,bx=?4,by=?5 WHERE id=?1",
            params![c.beam, e[0].0, e[0].1, e[1].0, e[1].1],
        )?;
    }
    Ok(())
}
