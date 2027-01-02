// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A level that goes: what `integrity::REFS` does not name but stands on it moves along to the
//! target level at its own height, or keeps the level from being deleted.

use rusqlite::types::Value;
use rusqlite::{params, Connection};

use crate::ops::Inv;
use crate::rebar::has_table;
use crate::Error;

/// Elements that stand on a level by their `level` column and hold it like the ones in `REFS`.
pub(crate) const HELD: [&str; 5] = ["freeform", "shell_elem", "gridshell", "steel_conn", "mesh"];

fn on(db: &Connection, table: &str, level: i64) -> Result<Vec<i64>, Error> {
    if !has_table(db, table)? {
        return Ok(vec![]);
    }
    let mut st = db.prepare(&format!("SELECT id FROM {table} WHERE level=?1 ORDER BY id"))?;
    let ids = st.query_map([level], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

/// The elements of [`HELD`] on `level`.
pub(crate) fn held(db: &Connection, level: i64) -> Result<Vec<(&'static str, i64)>, Error> {
    let mut out = vec![];
    for t in HELD {
        out.extend(on(db, t, level)?.into_iter().map(|i| (t, i)));
    }
    Ok(out)
}

/// Moves to level `to` what stands on `id` outside `REFS`, and lifts the solids, whose height is
/// inside their work plane; `dz` is the elevation of `id` over that of `to`. The caller holds the
/// snapshot of the solids.
pub(crate) fn carry(db: &Connection, mut inv: Inv, id: i64, to: i64, dz: f64) -> Result<Inv, Error> {
    let shift = dz.abs() > 1e-12;
    if shift {
        for s in on(db, "solid", id)? {
            crate::solids::lift(db, s, dz)?;
        }
    }
    let up = ddc_geom::math::v3(0.0, 0.0, dz);
    for f in on(db, "freeform", id)? {
        inv = inv.restore(db, "freeform", "id", f)?;
        let mut s = crate::freeform::read(db, f)?;
        s.level = to;
        if shift {
            s.surface = s.surface.translated(up);
        }
        crate::freeform::write(db, &s, Some(f))?;
    }
    for e in on(db, "shell_elem", id)? {
        inv = inv.restore(db, "shell_elem", "id", e)?;
        let mut s = crate::shell_elem::read(db, e)?;
        s.level = to;
        if shift {
            s.surface = s.surface.translated(up);
        }
        crate::shell_elem::write(db, &s, Some(e))?;
    }
    for g in on(db, "gridshell", id)? {
        inv = crate::gridshell::relevel(db, inv, g, to, dz)?;
    }
    if !on(db, "wall_spline", id)?.is_empty() {
        inv = inv.restore(db, "wall_spline", "level", id)?;
        db.execute("UPDATE wall_spline SET level=?1, base_offset=base_offset+?3 WHERE level=?2", params![to, id, dz])?;
    }
    // plan coordinates or absolute heights: the level alone changes
    for t in ["steel_conn", "elec_cable", "dim"] {
        if !on(db, t, id)?.is_empty() {
            inv = inv.restore(db, t, "level", id)?;
            if t == "dim" {
                // an element tagged on both plans keeps the tag of the plan that stays
                db.execute(
                    "DELETE FROM dim WHERE level=?2 AND kind='tag' \
                     AND refs IN (SELECT refs FROM dim WHERE level=?1 AND kind='tag')",
                    [to, id],
                )?;
            }
            db.execute(&format!("UPDATE {t} SET level=?1 WHERE level=?2"), [to, id])?;
        }
    }
    // a mesh can be large: its undo names the level only
    for m in on(db, "mesh", id)? {
        inv = inv.sql("UPDATE mesh SET level=?1 WHERE id=?2", vec![Value::Integer(id), Value::Integer(m)]);
        db.execute("UPDATE mesh SET level=?1 WHERE id=?2", [to, m])?;
    }
    // an instance stands at the height of its level, so it goes along between equal heights only
    if !shift && !on(db, "group_inst", id)?.is_empty() {
        inv = inv.restore(db, "group_inst", "level", id)?;
        db.execute("UPDATE group_inst SET level=?1 WHERE level=?2", [to, id])?;
    }
    Ok(inv)
}

impl crate::Model {
    /// Names of the groups on level `id` whose instances [`crate::Model::delete_level_into`]
    /// dissolves: a definition holds heights from its level, so the target must be as high.
    pub fn groups_lost_into(&self, id: i64, to: i64) -> Result<Vec<String>, Error> {
        let mut st = self.db.prepare(
            "SELECT DISTINCT g.name FROM group_inst i JOIN el_group g ON g.id=i.grp \
             JOIN level a ON a.id=i.level JOIN level b ON b.id=?2 \
             WHERE i.level=?1 AND abs(a.elevation-b.elevation)>1e-12 ORDER BY g.name",
        )?;
        let names = st.query_map([id, to], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(names)
    }
}

/// Dimensions and tags of a deleted plan go with it: a later level may take its id.
pub(crate) fn drop_dims(db: &Connection, inv: Inv, level: i64) -> Result<Inv, Error> {
    let inv = inv.restore(db, "dim", "level", level)?;
    db.execute("DELETE FROM dim WHERE level=?1", [level])?;
    Ok(inv)
}

#[cfg(test)]
#[path = "level_into_tests.rs"]
mod tests;
