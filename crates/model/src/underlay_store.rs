// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Placed drawings (underlays) kept in the project file. The app owns their live state and
//! writes a snapshot here before every save; the geometry is an opaque compressed record.
//! Point cloud references are kept here too, as a JSON list in `meta`.
//! Outside the undo journal: underlay undo lives in the app session.

use rusqlite::{params, Connection, OptionalExtension};

use crate::{Error, Model};

pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS underlay(
    id INTEGER PRIMARY KEY,
    pos INTEGER NOT NULL,
    name TEXT NOT NULL,
    source TEXT,
    source_hash TEXT,
    level INTEGER NOT NULL,
    unit REAL NOT NULL,
    off_x REAL NOT NULL,
    off_y REAL NOT NULL,
    rot REAL NOT NULL,
    visible INTEGER NOT NULL,
    halftone INTEGER NOT NULL,
    layers TEXT NOT NULL,
    entities INTEGER NOT NULL,
    geom BLOB NOT NULL,
    sheets INTEGER NOT NULL DEFAULT 0
);
";

/// Bits of `sheets`.
const ON: i64 = 1;
const AS_DRAWN: i64 = 2;

/// Additive, by table existence; called from `schema::upgrade` on every open.
pub(crate) fn ensure(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    if !has_sheets(db)? {
        db.execute_batch("ALTER TABLE underlay ADD COLUMN sheets INTEGER NOT NULL DEFAULT 0")?;
    }
    Ok(())
}

/// Files written before the column keep their drawings off the sheets.
fn has_sheets(db: &Connection) -> Result<bool, Error> {
    let sql = "SELECT count(*) FROM pragma_table_info('underlay') WHERE name='sheets'";
    Ok(db.query_row(sql, [], |r| r.get::<_, i64>(0))? > 0)
}

/// One placed drawing as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct UnderlayRow {
    pub name: String,
    pub source: Option<String>,
    pub source_hash: Option<String>,
    pub level: i64,
    /// Meters per file unit.
    pub unit: f64,
    pub offset: (f64, f64),
    pub rot: f64,
    pub visible: bool,
    pub halftone: bool,
    /// On sheets and in print, and there grey and thin instead of as drawn.
    pub on_sheets: bool,
    pub print_grey: bool,
    /// Layer states, JSON written and read by the app.
    pub layers: String,
    /// Primitive count of `geom`: checked after the write.
    pub entities: i64,
    pub geom: Vec<u8>,
}

fn has_table(db: &Connection) -> Result<bool, Error> {
    Ok(db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='underlay'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// (drawings, primitives) stored in the project file at `path`, read without a lock or upgrade:
/// a save checks with it that the file it wrote holds every drawing.
pub fn saved_underlays(path: &std::path::Path) -> Result<(i64, i64), Error> {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !has_table(&db)? {
        return Ok((0, 0));
    }
    Ok(db.query_row(
        "SELECT count(*), coalesce(sum(entities), 0) FROM underlay",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

impl Model {
    /// Total (drawings, primitives) held now.
    pub fn underlay_totals(&self) -> Result<(i64, i64), Error> {
        if !has_table(&self.db)? {
            return Ok((0, 0));
        }
        Ok(self.db.query_row(
            "SELECT count(*), coalesce(sum(entities), 0) FROM underlay",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Stored drawings in placement order; an older file without the table has none.
    pub fn underlays(&self) -> Result<Vec<UnderlayRow>, Error> {
        if !has_table(&self.db)? {
            return Ok(vec![]);
        }
        let sheets = if has_sheets(&self.db)? { "sheets" } else { "0" };
        let mut st = self.db.prepare(&format!(
            "SELECT name, source, source_hash, level, unit, off_x, off_y, rot, visible, halftone, \
             layers, entities, geom, {sheets} FROM underlay ORDER BY pos, id",
        ))?;
        let rows = st.query_map([], |r| {
            Ok(UnderlayRow {
                name: r.get(0)?,
                source: r.get(1)?,
                source_hash: r.get(2)?,
                level: r.get(3)?,
                unit: r.get(4)?,
                offset: (r.get(5)?, r.get(6)?),
                rot: r.get(7)?,
                visible: r.get::<_, i64>(8)? != 0,
                halftone: r.get::<_, i64>(9)? != 0,
                on_sheets: r.get::<_, i64>(13)? & ON != 0,
                print_grey: r.get::<_, i64>(13)? & AS_DRAWN == 0,
                layers: r.get(10)?,
                entities: r.get(11)?,
                geom: r.get(12)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Names of the drawings that the sheets of the window and the print show.
    pub fn underlays_on_sheets(&self) -> Result<Vec<String>, Error> {
        if !has_table(&self.db)? || !has_sheets(&self.db)? {
            return Ok(vec![]);
        }
        let mut st =
            self.db.prepare("SELECT name FROM underlay WHERE visible<>0 AND sheets&?1<>0 ORDER BY pos, id")?;
        let rows = st.query_map([ON], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Replaces every stored drawing with `rows`, in one transaction, then reads back counts
    /// and sizes: any mismatch is an error and nothing is changed.
    pub fn set_underlays(&mut self, rows: &[UnderlayRow]) -> Result<(), Error> {
        for r in rows {
            let nums = [r.unit, r.offset.0, r.offset.1, r.rot];
            if nums.iter().any(|v| !v.is_finite()) || r.geom.is_empty() {
                return Err(Error::Invalid(format!("drawing '{}' cannot be stored", r.name)));
            }
        }
        // a savepoint inside `atomic`: a plain transaction would refuse to nest
        let tx = crate::ops::scope(&mut self.db)?;
        ensure(&tx)?;
        tx.execute("DELETE FROM underlay", [])?;
        {
            let mut ins = tx.prepare(
                "INSERT INTO underlay(pos, name, source, source_hash, level, unit, off_x, off_y, \
                 rot, visible, halftone, layers, entities, geom, sheets) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?;
            for (k, r) in rows.iter().enumerate() {
                ins.execute(params![
                    k as i64,
                    r.name,
                    r.source,
                    r.source_hash,
                    r.level,
                    r.unit,
                    r.offset.0,
                    r.offset.1,
                    r.rot,
                    r.visible as i64,
                    r.halftone as i64,
                    r.layers,
                    r.entities,
                    r.geom,
                    if r.on_sheets { ON } else { 0 } | if r.print_grey { 0 } else { AS_DRAWN },
                ])?;
            }
        }
        let (n, ents, bytes): (i64, i64, i64) = tx.query_row(
            "SELECT count(*), coalesce(sum(entities), 0), coalesce(sum(length(geom)), 0) \
             FROM underlay",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let want_ents: i64 = rows.iter().map(|r| r.entities).sum();
        let want_bytes: i64 = rows.iter().map(|r| r.geom.len() as i64).sum();
        if (n, ents, bytes) != (rows.len() as i64, want_ents, want_bytes) {
            return Err(Error::Invalid("drawings were not written completely".into()));
        }
        tx.commit()?;
        Ok(())
    }

    /// Point cloud references (a JSON list the app writes and reads; the points stay in their
    /// files). `None` in a project that never had one. Stored in `meta`: no schema step, and an
    /// older reader keeps the key untouched.
    pub fn pointclouds_json(&self) -> Result<Option<String>, Error> {
        Ok(self
            .db
            .prepare_cached("SELECT value FROM meta WHERE key=?1")?
            .query_row([POINTCLOUDS], |r| r.get(0))
            .optional()?)
    }

    /// Replaces the stored references; `None` removes them.
    pub fn set_pointclouds_json(&self, json: Option<&str>) -> Result<(), Error> {
        match json {
            Some(j) => self.db.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                params![POINTCLOUDS, j],
            )?,
            None => self
                .db
                .execute("DELETE FROM meta WHERE key=?1", [POINTCLOUDS])?,
        };
        Ok(())
    }
}

const POINTCLOUDS: &str = "pointclouds";

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> UnderlayRow {
        UnderlayRow {
            name: name.into(),
            source: Some("C:/x/plan.dxf".into()),
            source_hash: Some("00ff".into()),
            level: 1,
            unit: 0.001,
            offset: (1.5, -2.0),
            rot: 0.25,
            visible: true,
            halftone: true,
            on_sheets: true,
            print_grey: name == "a",
            layers: "[]".into(),
            entities: 3,
            geom: vec![1, 2, 3, 4],
        }
    }

    #[test]
    fn rows_round_trip_in_order_and_replace() {
        let mut m = Model::open(":memory:").unwrap();
        assert!(m.underlays().unwrap().is_empty());
        let rows = vec![row("b"), row("a")];
        m.set_underlays(&rows).unwrap();
        assert_eq!(m.underlays().unwrap(), rows);
        m.set_underlays(&rows[1..]).unwrap();
        assert_eq!(m.underlays().unwrap(), rows[1..].to_vec());
        m.set_underlays(&[]).unwrap();
        assert!(m.underlays().unwrap().is_empty());
    }

    #[test]
    fn a_file_without_the_table_reads_none_and_takes_rows() {
        let mut m = Model::open(":memory:").unwrap();
        m.db.execute_batch("DROP TABLE underlay").unwrap();
        assert!(m.underlays().unwrap().is_empty());
        m.set_underlays(&[row("x")]).unwrap();
        assert_eq!(m.underlays().unwrap().len(), 1);
        ensure(&m.db).unwrap();
        assert_eq!(m.underlays().unwrap().len(), 1, "ensure keeps rows");
    }

    #[test]
    fn drawings_of_an_older_file_stay_off_the_sheets() {
        let mut m = Model::open(":memory:").unwrap();
        m.set_underlays(&[row("x")]).unwrap();
        m.db.execute_batch("ALTER TABLE underlay DROP COLUMN sheets").unwrap();
        let off = |m: &Model| m.underlays().unwrap().iter().all(|r| !r.on_sheets && r.print_grey);
        assert!(off(&m), "read without the column");
        assert!(m.underlays_on_sheets().unwrap().is_empty());
        ensure(&m.db).unwrap();
        ensure(&m.db).unwrap();
        assert!(off(&m), "and after the upgrade");
        let hidden = UnderlayRow { visible: false, ..row("y") };
        m.set_underlays(&[UnderlayRow { visible: true, ..row("x") }, hidden]).unwrap();
        assert!(!off(&m));
        assert_eq!(m.underlays_on_sheets().unwrap(), ["x"]);
    }

    #[test]
    fn point_cloud_references_round_trip_and_clear() {
        let m = Model::open(":memory:").unwrap();
        assert_eq!(m.pointclouds_json().unwrap(), None);
        m.set_pointclouds_json(Some("[{\"path\":\"a.las\"}]")).unwrap();
        m.set_pointclouds_json(Some("[]")).unwrap();
        assert_eq!(m.pointclouds_json().unwrap().as_deref(), Some("[]"));
        m.set_pointclouds_json(None).unwrap();
        assert_eq!(m.pointclouds_json().unwrap(), None);
    }

    #[test]
    fn bad_rows_change_nothing() {
        let mut m = Model::open(":memory:").unwrap();
        m.set_underlays(&[row("keep")]).unwrap();
        let mut bad = row("bad");
        bad.offset.0 = f64::INFINITY;
        assert!(m.set_underlays(&[row("n"), bad]).is_err());
        let mut empty = row("empty");
        empty.geom.clear();
        assert!(m.set_underlays(&[empty]).is_err());
        assert_eq!(m.underlays().unwrap()[0].name, "keep");
    }
}
