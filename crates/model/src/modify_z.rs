// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Copies that also rise: a typical floor copied up by whole storeys is one operation and one
//! undo step. Solids, masses and terrains lift as a whole; level-hosted elements move to the
//! level at the new elevation when there is one, else keep their level and gain the offset.

use rusqlite::{params, Connection, OptionalExtension};

use super::{apply, ordered, table_of, validate, with_parts, Target};
use crate::{Error, Model};

type P3 = (f64, f64, f64);

/// Two elevations closer than this (1 mm) are the same level.
const SAME: f64 = 1e-3;

impl Model {
    /// Copies with offsets `[dx, dy, dz]` metres, one copy per offset. A `dz` of zero is a
    /// plan copy; a rise needs every target to be a kind that can rise (not a view, a
    /// dimension or a room separator).
    pub fn copy_elements_z(&mut self, ts: &[Target], vs: &[P3]) -> Result<Vec<Target>, Error> {
        if vs.iter().any(|v| !(v.0.is_finite() && v.1.is_finite() && v.2.is_finite())) {
            return Err(Error::Invalid("copy: offset is not finite".into()));
        }
        self.modify("wall_copy", |db, s| {
            validate(db, ts)?;
            if vs.is_empty() {
                return Err(Error::Invalid("copy: no offsets".into()));
            }
            if vs.iter().any(|v| v.2.abs() > SAME) {
                alone_hosted(db, ts)?;
            }
            let mut out = vec![];
            for v in vs {
                let made = apply(db, s, ts, super::Xf::translate((v.0, v.1)), true)?;
                if v.2.abs() > SAME {
                    rise(db, s, &made, v.2)?;
                }
                out.extend(made);
            }
            super::openings_clear(db, &out, &[])?;
            Ok(out)
        })
    }
}

/// Raises freshly made copies by `dz`.
fn rise(db: &Connection, s: &mut crate::ops::Snapshots, made: &[Target], dz: f64) -> Result<(), Error> {
    let mut shifted = vec![];
    for &t in &ordered(&with_parts(db, made)?) {
        match t {
            Target::Solid(id) => crate::solids::lift(db, id, dz)?,
            Target::Mass(id) => {
                s.push(crate::mass::shift_in(db, id, (0.0, 0.0, dz))?);
                shifted.push(id);
            }
            Target::Topo(id) => crate::topo::lift_in(db, id, dz)?,
            // hosted pieces went up with their wall (see `raise_row`)
            Target::Opening(_) => {}
            Target::Component(c) => {
                let host: Option<i64> =
                    db.query_row("SELECT host_wall FROM comp WHERE id=?1", [c], |r| r.get(0))?;
                if host.is_none() {
                    raise_row(db, "comp", c, dz)?;
                }
            }
            Target::MepRun(id) => {
                raise_row(db, "mep_run", id, dz)?;
                raise_points(db, id, dz)?;
            }
            Target::View(_) | Target::Dim(_) | Target::RoomSep(_) => {
                return Err(Error::Invalid("copy up: a view, a dimension or a room separator does not rise".into()))
            }
            other => {
                let (table, id) = table_of(other);
                raise_row(db, table, id, dz)?;
            }
        }
    }
    if !shifted.is_empty() {
        s.push(crate::mass::follow_shifted(db, &shifted)?);
    }
    Ok(())
}

fn columns(db: &Connection, table: &str) -> Result<Vec<String>, Error> {
    let mut st = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let v = st.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn level_elev(db: &Connection, id: i64) -> Result<f64, Error> {
    db.query_row("SELECT elevation FROM level WHERE id=?1", [id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no level {id}")))
}

fn level_at(db: &Connection, z: f64) -> Result<Option<i64>, Error> {
    Ok(db
        .query_row("SELECT id FROM level WHERE ABS(elevation-?1)<?2 ORDER BY id LIMIT 1", params![z, SAME], |r| r.get(0))
        .optional()?)
}

/// Columns a lift in place grows; `None` for a kind with no height of its own.
fn held(t: Target) -> Option<&'static [&'static str]> {
    Some(match t {
        Target::Wall(_) | Target::Curtain(_) => &["base_offset"],
        Target::Slab(_) | Target::Roof(_) => &["offset"],
        Target::Ceiling(_) => &["height"],
        Target::Column(_) | Target::Stair(_) | Target::Shaft(_) => &["base_offset", "top_offset"],
        // a ramp without a top level measures its top from the base
        Target::Ramp(_) => &["base_offset"],
        Target::Beam(_) | Target::Brace(_) | Target::Truss(_) => &["az", "bz"],
        Target::BeamSystem(_) | Target::Component(_) => &["z"],
        Target::Footing(_) | Target::StripFooting(_) | Target::Raft(_) => &["top_offset"],
        Target::Opening(_) => &["sill"],
        Target::Railing(_) | Target::MepRun(_) | Target::Mesh(_) => &[],
        _ => return None,
    })
}

/// One element up by `dz` on its own level. What stands on a host in `all` rises with that host.
pub(super) fn raise_held(db: &Connection, t: Target, all: &[Target], dz: f64) -> Result<(), Error> {
    let no = || Err(Error::Modify(super::ModifyError::Unsupported("vertical move", t)));
    let Some(cols) = held(t) else { return no() };
    if crate::struct_xf::rides_along(db, t, all)? || crate::datum_xf::rides_along(db, t, all)? {
        return Ok(());
    }
    let (table, id) = table_of(t);
    // the triggers leave heights a host sets free; a lift by hand is refused for every kind
    if crate::groups::is_pinned_in(db, table, id)? {
        return Err(Error::Invalid(format!("{}: {table} {id}", crate::groups::PINNED_MSG)));
    }
    // the host sets the height of these
    if let Some((what, hosts)) = host_of(db, t, all)? {
        return Err(Error::Invalid(format!("{what} {hosts}: lift {hosts} instead")));
    }
    match t {
        Target::Opening(_) => {
            let (wall, sill, top, height): (i64, f64, f64, f64) = db.query_row(
                "SELECT o.wall,o.sill,o.sill+o.height,w.height FROM opening o \
                 JOIN wall w ON w.id=o.wall WHERE o.id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            if all.contains(&Target::Wall(wall)) {
                return Ok(());
            }
            if sill + dz < -SAME || top + dz > height + SAME {
                return Err(Error::OpeningOutsideHost { kind: "wall", host: wall });
            }
        }
        Target::Component(_) => {
            let wall: Option<i64> =
                db.query_row("SELECT host_wall FROM comp WHERE id=?1", [id], |r| r.get(0))?;
            if wall.is_some_and(|w| all.contains(&Target::Wall(w))) {
                return Ok(());
            }
        }
        Target::Railing(_) => {
            db.execute("UPDATE railing_vertex SET z=z+?2 WHERE railing=?1", params![id, dz])?;
        }
        Target::MepRun(_) => raise_points(db, id, dz)?,
        Target::Mesh(_) => crate::meshes::xf_mesh(db, id, [[1.0, 0.0], [0.0, 1.0]], (0.0, 0.0), dz)?,
        Target::Ramp(_) => {
            let sql = "UPDATE ramp SET top_offset=top_offset+?2 WHERE id=?1 AND top_level IS NOT NULL";
            db.execute(sql, params![id, dz])?;
        }
        Target::Wall(_) => {
            db.execute("UPDATE comp SET z=z+?2 WHERE host_wall=?1", params![id, dz])?;
        }
        _ => {}
    }
    for c in cols {
        db.execute(&format!("UPDATE {table} SET {c}={c}+?2 WHERE id=?1"), params![id, dz])?;
    }
    Ok(())
}

/// The elements outside `all` that set the height of `t`: ("footing 3 stands under", "column 5").
fn host_of(db: &Connection, t: Target, all: &[Target]) -> Result<Option<(String, String)>, Error> {
    type Ends = (Option<String>, Option<i64>, Option<String>, Option<i64>);
    let one = |sql: &str, id: i64| -> Result<Option<i64>, Error> {
        Ok(db.query_row(sql, [id], |r| r.get(0))?)
    };
    Ok(match t {
        Target::Footing(id) => one("SELECT col FROM iso_footing WHERE id=?1", id)?
            .map(|c| (format!("footing {id} stands under"), format!("column {c}"))),
        Target::Railing(id) => crate::edge_host::host_of(db, id)?
            .map(|(k, h)| (format!("railing {id} stands on"), format!("{k} {h}"))),
        Target::Brace(id) => {
            let (ha, ra, hb, rb): Ends = db.query_row(
                "SELECT host_a,ref_a,host_b,ref_b FROM brace WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            let mut names: Vec<String> = vec![];
            for (h, r) in [(ha, ra), (hb, rb)] {
                let Some(r) = r else { continue };
                let (word, host) = match h.as_deref() {
                    Some("column") => ("column", Target::Column(r)),
                    _ => ("beam", Target::Beam(r)),
                };
                let name = format!("{word} {r}");
                if !all.contains(&host) && !names.contains(&name) {
                    names.push(name);
                }
            }
            (!names.is_empty()).then(|| (format!("brace {id} is fixed to"), names.join(" and ")))
        }
        _ => None,
    })
}

fn raise_points(db: &Connection, id: i64, dz: f64) -> Result<(), Error> {
    let text: String = db.query_row("SELECT points FROM mep_run WHERE id=?1", [id], |r| r.get(0))?;
    let pts =
        crate::mep::parse_points(&text).ok_or_else(|| Error::Invalid(format!("run {id}: bad points")))?;
    let up: Vec<P3> = pts.into_iter().map(|p| (p.0, p.1, p.2 + dz)).collect();
    db.execute("UPDATE mep_run SET points=?2 WHERE id=?1", params![id, crate::mep::points_text(&up)])?;
    Ok(())
}

/// Columns that hold a height above the level, per table: what grows when no level is there.
fn offsets(table: &str) -> &'static [&'static str] {
    match table {
        "slab" | "roof" | "ceiling" => &["offset"],
        "comp" => &["z"],
        "beam" => &["az", "bz"],
        "mep_run" => &[],
        _ => &["base_offset", "top_offset"],
    }
}

/// A selected opening or component whose host wall is not selected would be copied onto the
/// same wall by `apply`; a rising copy refuses it.
fn alone_hosted(db: &Connection, ts: &[Target]) -> Result<(), Error> {
    for &t in ts {
        let host: Option<i64> = match t {
            Target::Opening(o) => Some(db.query_row("SELECT wall FROM opening WHERE id=?1", [o], |r| r.get(0))?),
            Target::Component(c) => db.query_row("SELECT host_wall FROM comp WHERE id=?1", [c], |r| r.get(0))?,
            _ => None,
        };
        if host.is_some_and(|h| !ts.contains(&Target::Wall(h))) {
            return Err(Error::Invalid("copy up: a door, window or fitting rises with its wall; select the wall too".into()));
        }
    }
    Ok(())
}

/// One row up by `dz`: onto the level there when it exists, else its own offsets grow. Pieces
/// hosted on a wall follow it.
fn raise_row(db: &Connection, table: &str, id: i64, dz: f64) -> Result<(), Error> {
    let cols = columns(db, table)?;
    let has = |c: &str| cols.iter().any(|x| x == c);
    if !has("level") {
        return Err(Error::Invalid(format!("copy up: {table} {id} has no level to rise on")));
    }
    let level: i64 = db.query_row(&format!("SELECT level FROM {table} WHERE id=?1"), [id], |r| r.get(0))?;
    let top: Option<i64> = if has("top_level") {
        db.query_row(&format!("SELECT top_level FROM {table} WHERE id=?1"), [id], |r| r.get(0))?
    } else {
        None
    };
    let base_to = level_at(db, level_elev(db, level)? + dz)?;
    let top_to = match top {
        Some(t) => level_at(db, level_elev(db, t)? + dz)?,
        None => None,
    };
    let mut onto = None;
    if let (Some(b), true) = (base_to, top.is_none() || top_to.is_some()) {
        db.execute(&format!("UPDATE {table} SET level=?2 WHERE id=?1"), params![id, b])?;
        if let Some(t) = top_to {
            db.execute(&format!("UPDATE {table} SET top_level=?2 WHERE id=?1"), params![id, t])?;
        }
        onto = Some(b);
    } else if table != "mep_run" {
        let cols: Vec<&str> = offsets(table).iter().copied().filter(|c| has(c)).collect();
        if cols.is_empty() {
            return Err(Error::Invalid(format!(
                "copy up: {table} {id} has no level {dz} m above its own and no offset to rise by; add that level first"
            )));
        }
        for c in cols {
            db.execute(&format!("UPDATE {table} SET {c}={c}+?2 WHERE id=?1"), params![id, dz])?;
        }
    }
    if table == "wall" {
        match onto {
            Some(l) => db.execute("UPDATE comp SET level=?2 WHERE host_wall=?1", params![id, l])?,
            None => db.execute("UPDATE comp SET z=z+?2 WHERE host_wall=?1", params![id, dz])?,
        };
    }
    Ok(())
}
