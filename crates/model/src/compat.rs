// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Saving for an earlier release: a copy of the project in the format that release reads, and a
//! report of what that release has no place for. The schema of each release is the one its own
//! build wrote into a new project (`data/format/schema_<format>.sql`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use crate::{file, schema, Error, Model};

/// An earlier release a project can be saved for.
#[derive(Debug, PartialEq, Eq)]
pub struct Release {
    /// `major.minor`; every patch release of it reads the copy.
    pub name: &'static str,
    /// `meta.schema_version` written into the copy.
    pub schema: i64,
    ddl: &'static str,
}

/// Releases a copy can be saved for, oldest first. 1.6.0 wrote format 57; later 1.6 releases
/// read 57 too, so one copy serves the whole 1.6 line.
pub const RELEASES: &[Release] = &[
    Release { name: "1.6", schema: 57, ddl: include_str!("../data/format/schema_57.sql") },
    Release { name: "1.7", schema: 58, ddl: include_str!("../data/format/schema_58.sql") },
];

/// The release named `1.6`, `1.6.2` or `v1.7.0`.
pub fn release(name: &str) -> Option<&'static Release> {
    let t = name.trim().trim_start_matches(['v', 'V']);
    let mut parts = t.split('.');
    let mm = format!("{}.{}", parts.next()?, parts.next()?);
    if parts.any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    RELEASES.iter().find(|r| r.name == mm)
}

/// One table or column the release has no place for, with the rows (values) it held.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Dropped {
    pub table: String,
    /// `None`: the whole table.
    pub column: Option<String>,
    /// Rows of the table, or rows with a value in the column.
    pub rows: i64,
}

/// What [`Model::save_for_release`] wrote and what it left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReleaseCopyReport {
    pub release: String,
    pub schema: i64,
    /// Every table and column left out, empty ones too.
    pub dropped: Vec<Dropped>,
    /// Undo steps removed: the copy starts without undo history when a step touched a dropped
    /// table or column, since the earlier release could not undo it.
    pub undo_steps_cleared: i64,
    /// Meshes left out because their shared body is missing from the file.
    pub lost_meshes: Vec<i64>,
}

impl ReleaseCopyReport {
    /// Tables and columns whose data the copy lost.
    pub fn lost(&self) -> impl Iterator<Item = &Dropped> {
        self.dropped.iter().filter(|d| d.rows > 0)
    }

    /// One line per loss, then the undo note; one line saying nothing was lost otherwise.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .lost()
            .map(|d| match &d.column {
                None => format!("{}: {} rows not kept, release {} has no such table", d.table, d.rows, self.release),
                Some(c) => format!(
                    "{}.{c}: {} values not kept, release {} has no such column",
                    d.table, d.rows, self.release
                ),
            })
            .collect();
        if !self.lost_meshes.is_empty() {
            out.push(format!(
                "mesh {} not kept: its shared body is missing from the file",
                crate::mesh_body::id_list(&self.lost_meshes)
            ));
        }
        if self.undo_steps_cleared > 0 {
            out.push(format!("undo history cleared: {} steps", self.undo_steps_cleared));
        }
        if out.is_empty() {
            out.push(format!("saved for release {}: nothing left out", self.release));
        }
        out
    }
}

/// Tables with their columns, and the names of indexes, triggers and views.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) tables: BTreeMap<String, BTreeSet<String>>,
    pub(crate) others: BTreeSet<(String, String)>,
}

pub(crate) fn shape(db: &Connection) -> Result<Shape, Error> {
    let names: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut tables = BTreeMap::new();
    for t in names {
        let cols: BTreeSet<String> = db
            .prepare("SELECT name FROM pragma_table_info(?1)")?
            .query_map([&t], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        tables.insert(t, cols);
    }
    let others = db
        .prepare(
            "SELECT type, name FROM sqlite_master WHERE type IN ('index','trigger','view') \
             AND sql IS NOT NULL",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(Shape { tables, others })
}

impl Release {
    /// The schema this release writes, as an empty in-memory database.
    pub(crate) fn empty_db(&self) -> Result<Connection, Error> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(self.ddl)?;
        Ok(db)
    }
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Model {
    /// Writes a copy of the project that `release` (`1.6`, `1.7`) opens: tables and columns
    /// this build added since are left out and listed in the report. The project itself is not
    /// changed. Refused for a file of a newer format than this build: it cannot tell what that
    /// file's extra tables hold.
    pub fn save_for_release(&self, dst: impl AsRef<Path>, release: &str) -> Result<ReleaseCopyReport, Error> {
        let rel = self::release(release).ok_or_else(|| {
            let known: Vec<&str> = RELEASES.iter().map(|r| r.name).collect();
            Error::Invalid(format!("no format for release '{release}': expected {}", known.join(" or ")))
        })?;
        let found = self.schema_version()?;
        if found > schema::VERSION {
            return Err(Error::NewerVersion { found, supported: schema::VERSION });
        }
        let dst = dst.as_ref();
        let work = file::tmp_path(dst);
        let res = (|| -> Result<ReleaseCopyReport, Error> {
            file::write_copy(&self.db, &work)?;
            let rep = {
                let mut db = Connection::open(&work)?;
                let rep = downgrade(&mut db, rel)?;
                file::quick(&db)?;
                db.execute_batch("VACUUM")?;
                rep
            };
            std::fs::rename(&work, dst)?;
            Ok(rep)
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&work);
        }
        res
    }
}

/// Drops from `db` every table, column, index and trigger `rel` does not have, in one
/// transaction. Tables made on first use count too: the release has no reader for them.
fn downgrade(db: &mut Connection, rel: &Release) -> Result<ReleaseCopyReport, Error> {
    let target = shape(&rel.empty_db()?)?;
    let have = shape(db)?;
    db.execute_batch("PRAGMA foreign_keys=OFF")?;
    let tx = db.transaction()?;
    let (shared_steps, lost_meshes) = match target.tables.contains_key("mesh_body") {
        true => (false, vec![]),
        false => crate::mesh_body::expand(&tx)?,
    };
    for (ty, name) in have.others.difference(&target.others) {
        tx.execute_batch(&format!("DROP {} IF EXISTS {}", ty.to_uppercase(), quote(name)))?;
    }
    let mut dropped = vec![];
    // no release reads an edged form: its solid goes over as the sharp extrusion
    let edged = tx.execute(
        "UPDATE solid SET def=json_set(json_remove(def,'$.edges'),'$.kind','extrusion') \
         WHERE CASE WHEN json_valid(def) THEN json_extract(def,'$.kind') END='edged'",
        [],
    )? as i64;
    if edged > 0 {
        // the stored volumes, areas and cuts are those of the chamfered bodies
        crate::solids::regenerate(&tx)?;
        dropped.push(Dropped { table: "solid".into(), column: Some("chamfered or rounded edges".into()), rows: edged });
    }
    for (t, cols) in &have.tables {
        match target.tables.get(t) {
            None => {
                let n: i64 = tx.query_row(&format!("SELECT count(*) FROM {}", quote(t)), [], |r| r.get(0))?;
                // shared bodies are written out into their meshes above: nothing of them is lost
                let rows = if t == "mesh_body" { 0 } else { n };
                tx.execute_batch(&format!("DROP TABLE {}", quote(t)))?;
                dropped.push(Dropped { table: t.clone(), column: None, rows });
            }
            Some(old) => {
                for c in cols.difference(old) {
                    let (qt, qc) = (quote(t), quote(c));
                    let rows: i64 =
                        tx.query_row(&format!("SELECT count(*) FROM {qt} WHERE {qc} IS NOT NULL"), [], |r| r.get(0))?;
                    tx.execute_batch(&format!("ALTER TABLE {qt} DROP COLUMN {qc}"))
                        .map_err(|e| Error::Invalid(format!("cannot leave out {t}.{c} for release {}: {e}", rel.name)))?;
                    dropped.push(Dropped { table: t.clone(), column: Some(c.clone()), rows });
                }
            }
        }
    }
    // a turned form is a kind the release cannot read: those forms are left out and counted
    let turned = format!("SELECT id FROM mass WHERE {}", crate::mass::IS_TURNED);
    let n: i64 = tx.query_row(&format!("SELECT count(*) FROM ({turned})"), [], |r| r.get(0))?;
    if n > 0 {
        if target.tables.contains_key("geom_join") {
            tx.execute(
                &format!("DELETE FROM geom_join WHERE (winner_kind='mass' AND winner IN ({turned})) OR (loser_kind='mass' AND loser IN ({turned}))"),
                [],
            )?;
        }
        for (t, col) in [("mass_paint", "mass"), ("mass_host", "mass"), ("mass_bool", "result"),
            ("mass_bool", "a"), ("mass_bool", "b"), ("mass_qty", "mass"), ("mass_cache", "mass"), ("mass", "id")]
        {
            if target.tables.contains_key(t) {
                tx.execute(&format!("DELETE FROM {t} WHERE {col} IN ({turned})"), [])?;
            }
        }
        dropped.push(Dropped { table: "mass".into(), column: Some("turned form".into()), rows: n });
    }
    // an undo step that writes a dropped table or column would fail in the earlier release
    let mut touched = n > 0 || shared_steps;
    for d in &dropped {
        let word = d.column.as_deref().unwrap_or(&d.table);
        let n: i64 = tx.query_row(
            "SELECT count(*) FROM op WHERE instr(inv, ?1) > 0 OR kind=?2 OR name=?1",
            rusqlite::params![word, d.table],
            |r| r.get(0),
        )?;
        touched |= n > 0;
    }
    touched |= tx.query_row("SELECT count(*) FROM op WHERE instr(inv, 'edged') > 0", [], |r| r.get::<_, i64>(0))? > 0;
    let undo_steps_cleared = if touched { tx.execute("DELETE FROM op", [])? as i64 } else { 0 };
    tx.execute("UPDATE meta SET value=?1 WHERE key='schema_version'", [rel.schema])?;
    tx.execute("DELETE FROM meta WHERE key IN ('min_reader', 'min_reader_for')", [])?;
    let seq: Option<i64> = tx
        .query_row("SELECT 1 FROM sqlite_master WHERE name='sqlite_sequence'", [], |r| r.get(0))
        .optional()?;
    if seq.is_some() {
        let gone: Vec<&str> = dropped.iter().filter(|d| d.column.is_none()).map(|d| d.table.as_str()).collect();
        for t in gone {
            tx.execute("DELETE FROM sqlite_sequence WHERE name=?1", [t])?;
        }
    }
    tx.commit()?;
    Ok(ReleaseCopyReport { release: rel.name.to_string(), schema: rel.schema, dropped, undo_steps_cleared, lost_meshes })
}

#[cfg(test)]
#[path = "compat_tests.rs"]
mod tests;
