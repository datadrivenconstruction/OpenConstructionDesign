// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a value comes from (schema 57): a citation per value (url, page, quote, confidence and
//! an attached document), keyed like `value_src` (table of the row, row id, value name), so a
//! native property and a project parameter alike can carry one. Attached documents (PDF and
//! others) live in the project file (`attachment`). `value_src` says who set a value; this says
//! what it was read from. Every write is one undo step.

use rusqlite::{params, types::Value, Connection, OptionalExtension};

pub use ddc_geom::component::source::{Source, QUOTE_MAX};

use crate::ops::Inv;
use crate::{Error, Model};

const DDL: &str = "CREATE TABLE IF NOT EXISTS value_source(tbl TEXT NOT NULL, id INTEGER NOT NULL, \
     name TEXT NOT NULL, url TEXT, page INTEGER, quote TEXT, confidence REAL, attachment INTEGER, \
     PRIMARY KEY(tbl, id, name));
     CREATE TABLE IF NOT EXISTS attachment(id INTEGER PRIMARY KEY, name TEXT NOT NULL, \
     mime TEXT NOT NULL, data BLOB NOT NULL)";

/// `meta` key of the precise mode: family drafts must cite every dimension.
pub const PRECISE_KEY: &str = "precise_sources";

/// Largest attachment, bytes.
pub const ATTACHMENT_MAX: usize = 64 << 20;

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub id: i64,
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

fn txt(s: &str) -> Value {
    Value::Text(s.to_string())
}

/// Citations of deleted elements go with them, so that whatever takes the number next is not
/// cited. Undo restores them.
pub(crate) fn prune(db: &Connection) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    if !crate::rebar::has_table(db, "value_source")? {
        return Ok(inv);
    }
    let tables: Vec<String> = db
        .prepare_cached("SELECT DISTINCT tbl FROM value_source")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for t in &tables {
        let element = crate::phases::TRACKED.iter().chain(crate::gid_gen::UNTRACKED.iter()).any(|x| *x == t.as_str());
        if !element || !crate::rebar::has_table(db, t)? {
            continue;
        }
        let ids: Vec<i64> = db
            .prepare(&format!(
                "SELECT DISTINCT id FROM value_source WHERE tbl=?1 AND id NOT IN (SELECT id FROM \"{t}\")"
            ))?
            .query_map([t], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in ids {
            let row = vec![txt(t), Value::Integer(id)];
            inv = inv.then(Inv::default().restore_where(db, "value_source", "tbl=?1 AND id=?2", &row)?);
            db.execute("DELETE FROM value_source WHERE tbl=?1 AND id=?2", params![t, id])?;
        }
    }
    Ok(inv)
}

impl Model {
    /// Citation of value `name` on row (`tbl`, `id`).
    pub fn value_source(&self, tbl: &str, id: i64, name: &str) -> Result<Option<Source>, Error> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT url, page, quote, confidence, attachment FROM value_source \
                 WHERE tbl=?1 AND id=?2 AND name=?3",
            )?
            .query_row(params![tbl, id, name.trim()], |r| {
                Ok(Source {
                    url: r.get(0)?,
                    page: r.get(1)?,
                    quote: r.get(2)?,
                    confidence: r.get(3)?,
                    attachment: r.get(4)?,
                })
            })
            .optional()?)
    }

    /// Citations of row (`tbl`, `id`) by value name.
    pub fn value_sources_of(&self, tbl: &str, id: i64) -> Result<Vec<(String, Source)>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT name, url, page, quote, confidence, attachment FROM value_source \
             WHERE tbl=?1 AND id=?2 ORDER BY name",
        )?;
        let rows = st.query_map(params![tbl, id], |r| {
            Ok((
                r.get(0)?,
                Source {
                    url: r.get(1)?,
                    page: r.get(2)?,
                    quote: r.get(3)?,
                    confidence: r.get(4)?,
                    attachment: r.get(5)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Sets (`Some`) or clears (`None`) the citation of a value: one undo step.
    pub fn set_value_source(
        &mut self,
        tbl: &str,
        id: i64,
        name: &str,
        src: Option<&Source>,
    ) -> Result<(), Error> {
        let name = name.trim();
        if tbl.trim().is_empty() || name.is_empty() {
            return Err(Error::Invalid("value source needs a table and a value name".into()));
        }
        if let Some(s) = src {
            s.check().map_err(Error::Invalid)?;
            if let Some(a) = s.attachment {
                if self.attachment(a)?.is_none() {
                    return Err(Error::Invalid(format!("no attachment {a}")));
                }
            }
        }
        let cell = || vec![txt(tbl), Value::Integer(id), txt(name)];
        self.op("value_source", |db| {
            let key = "tbl=?1 AND id=?2 AND name=?3";
            let inv = Inv::default()
                .sql(&format!("DELETE FROM value_source WHERE {key}"), cell())
                .then(Inv::default().restore_where(db, "value_source", key, &cell())?);
            db.execute(&format!("DELETE FROM value_source WHERE {key}"), params![tbl, id, name])?;
            if let Some(s) = src {
                db.execute(
                    "INSERT INTO value_source(tbl, id, name, url, page, quote, confidence, \
                     attachment) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![tbl, id, name, s.url, s.page, s.quote, s.confidence, s.attachment],
                )?;
            }
            Ok(((), id, inv))
        })
    }

    /// Stores a document in the project file; returns its id. One undo step.
    pub fn add_attachment(&mut self, name: &str, mime: &str, data: &[u8]) -> Result<i64, Error> {
        if name.trim().is_empty() || data.is_empty() || data.len() > ATTACHMENT_MAX {
            return Err(Error::Invalid(format!(
                "attachment needs a name and 1..{ATTACHMENT_MAX} bytes"
            )));
        }
        self.op("attachment", |db| {
            db.execute(
                "INSERT INTO attachment(name, mime, data) VALUES (?1,?2,?3)",
                params![name.trim(), mime.trim(), data],
            )?;
            let id = db.last_insert_rowid();
            Ok((id, id, Inv::default().delete("attachment", "id", id)))
        })
    }

    pub fn attachment(&self, id: i64) -> Result<Option<Attachment>, Error> {
        Ok(self
            .db
            .prepare_cached("SELECT id, name, mime, data FROM attachment WHERE id=?1")?
            .query_row([id], |r| {
                Ok(Attachment {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    mime: r.get(2)?,
                    data: r.get(3)?,
                })
            })
            .optional()?)
    }

    /// Precise mode (off by default): family drafts must cite every dimension value.
    pub fn precise_sources(&self) -> bool {
        self.db
            .query_row("SELECT value FROM meta WHERE key=?1", [PRECISE_KEY], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok_and(|v| v != 0)
    }

    pub fn set_precise_sources(&mut self, on: bool) -> Result<(), Error> {
        if on == self.precise_sources() {
            return Ok(());
        }
        self.op("precise_sources", |db| {
            let key = [Value::Text(PRECISE_KEY.into())];
            let inv = Inv::default()
                .sql("DELETE FROM meta WHERE key=?1", key.to_vec())
                .then(Inv::default().restore_where(db, "meta", "key=?1", &key)?);
            db.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                params![PRECISE_KEY, on as i64],
            )?;
            Ok(((), 0, inv))
        })
    }
}

#[cfg(test)]
#[path = "value_source_tests.rs"]
mod tests;
