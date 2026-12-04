// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Keynotes: a project table of code -> note text, and a code on elements. The table is the
//! project properties `prop(kind 'keynote', ref 0, key code, value text)`, a code on an element
//! is `prop(kind table, ref id, key 'keynote', value code)`, so both are undoable with
//! `set_prop`. A tag on a wall, door, window or component shows the code (`annot_tags`).

use rusqlite::{params, types::Value, Connection, OptionalExtension};

use crate::{Error, Model, PropWrite};

const TABLE: &str = "keynote";
/// The property key of an element's keynote code.
pub const KEYNOTE_KEY: &str = "keynote";
/// Longest code, characters.
pub const MAX_CODE: usize = 20;
/// Longest note, characters.
pub const MAX_TEXT: usize = 300;
/// Tables whose elements take a keynote.
pub const KEYNOTE_TABLES: [&str; 8] = ["wall", "opening", "slab", "roof", "ceiling", "col", "beam", "comp"];

fn invalid<T>(m: String) -> Result<T, Error> {
    Err(Error::Invalid(m))
}

/// The keynote code of an element row, if it has one.
pub(crate) fn keynote_code(db: &Connection, table: &str, id: i64) -> Result<Option<String>, Error> {
    Ok(db
        .prepare_cached("SELECT CAST(value AS TEXT) FROM prop WHERE kind=?1 AND ref=?2 AND key=?3")?
        .query_row(params![table, id, KEYNOTE_KEY], |r| r.get(0))
        .optional()?)
}

fn check_code(code: &str) -> Result<(), Error> {
    let n = code.chars().count();
    if n == 0 || n > MAX_CODE || code.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return invalid(format!("keynote code {code:?} needs 1 to {MAX_CODE} characters without spaces, such as 09.21"));
    }
    Ok(())
}

impl Model {
    /// The keynote table: (code, text) in code order.
    pub fn keynotes(&self) -> Result<Vec<(String, String)>, Error> {
        let mut st = self.db.prepare(
            "SELECT key, CAST(value AS TEXT) FROM prop WHERE kind=?1 AND ref=0 ORDER BY key",
        )?;
        let rows = st.query_map([TABLE], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The keynote code of an element, if it has one.
    pub fn keynote_of(&self, table: &str, id: i64) -> Result<Option<String>, Error> {
        keynote_code(&self.db, table, id)
    }

    /// Elements that carry `code`: (table, id) in table and id order.
    pub fn keynote_users(&self, code: &str) -> Result<Vec<(String, i64)>, Error> {
        let mut st = self.db.prepare(
            "SELECT kind, ref FROM prop WHERE key=?1 AND CAST(value AS TEXT)=?2 AND ref>0 ORDER BY kind, ref",
        )?;
        let rows = st.query_map(params![KEYNOTE_KEY, code], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Adds or rewrites the note of `code`; with `None` removes it, which is refused while an
    /// element carries the code. One undo step.
    pub fn set_keynote(&mut self, code: &str, text: Option<&str>) -> Result<(), Error> {
        let code = code.trim();
        check_code(code)?;
        match text.map(str::trim) {
            Some(t) => {
                let n = t.chars().count();
                if n == 0 || n > MAX_TEXT {
                    return invalid(format!("keynote text needs 1 to {MAX_TEXT} characters"));
                }
                self.set_prop(TABLE, 0, code, Some((Value::Text(t.to_string()), "")))
            }
            None => {
                if !self.keynotes()?.iter().any(|k| k.0 == code) {
                    let known: Vec<String> = self.keynotes()?.into_iter().map(|k| k.0).collect();
                    return invalid(format!("no keynote {code}; the table has: {}", known.join(", ")));
                }
                let users = self.keynote_users(code)?;
                if !users.is_empty() {
                    return invalid(format!(
                        "keynote {code} is used by {} elements, such as {}:{}; clear them first",
                        users.len(),
                        users[0].0,
                        users[0].1
                    ));
                }
                self.set_prop(TABLE, 0, code, None)
            }
        }
    }

    /// Gives elements the keynote `code` (it must be in the table), or with `None` takes it off.
    /// The count of elements changed; one undo step.
    pub fn assign_keynote(&mut self, items: &[(&str, i64)], code: Option<&str>) -> Result<usize, Error> {
        let code = code.map(str::trim);
        if let Some(c) = code {
            let known = self.keynotes()?;
            if !known.iter().any(|k| k.0 == c) {
                let names: Vec<&str> = known.iter().map(|k| k.0.as_str()).collect();
                return invalid(format!("no keynote {c}; the table has: {}", names.join(", ")));
            }
        }
        let mut todo: Vec<(&str, i64)> = vec![];
        for &(t, id) in items {
            if !KEYNOTE_TABLES.contains(&t) {
                return invalid(format!("{t} takes no keynote; the kinds are: {}", KEYNOTE_TABLES.join(", ")));
            }
            let n: i64 = self.db.query_row(&format!("SELECT count(*) FROM {t} WHERE id=?1"), [id], |r| r.get(0))?;
            if n == 0 {
                return invalid(format!("no such {t} {id}"));
            }
            if keynote_code(&self.db, t, id)?.as_deref() != code && !todo.contains(&(t, id)) {
                todo.push((t, id));
            }
        }
        if todo.is_empty() {
            return Ok(0);
        }
        let sets: Vec<PropWrite<'_>> = todo
            .iter()
            .map(|&(t, id)| PropWrite {
                kind: t,
                id,
                key: KEYNOTE_KEY,
                value: code.map(|c| (Value::Text(c.to_string()), "")),
            })
            .collect();
        self.set_props(&sets)?;
        Ok(todo.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(m: &mut Model) -> i64 {
        let level = m.add_level("L1", 0.0).unwrap();
        let layer = crate::LayerSpec { material: "brick".into(), thickness: 0.2 };
        let wtype = m.add_wall_type("w", &[layer]).unwrap();
        m.add_wall(&crate::WallSpec {
            a: (0.0, 0.0),
            b: (3.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wtype,
            offset0: None,
        })
        .unwrap()
    }

    #[test]
    fn table_assign_and_remove_undo() {
        let mut m = Model::open(":memory:").unwrap();
        let w = wall(&mut m);
        m.set_keynote("09.21", Some("Gypsum board")).unwrap();
        assert_eq!(m.keynotes().unwrap(), vec![("09.21".to_string(), "Gypsum board".to_string())]);
        assert!(m.assign_keynote(&[("wall", w)], Some("99")).unwrap_err().to_string().contains("09.21"));
        assert_eq!(m.assign_keynote(&[("wall", w)], Some("09.21")).unwrap(), 1);
        assert_eq!(m.assign_keynote(&[("wall", w)], Some("09.21")).unwrap(), 0);
        assert_eq!(m.keynote_of("wall", w).unwrap().as_deref(), Some("09.21"));
        assert!(m.set_keynote("09.21", None).unwrap_err().to_string().contains("used by 1"));
        m.undo().unwrap();
        assert_eq!(m.keynote_of("wall", w).unwrap(), None);
        assert!(m.set_keynote("09 21", Some("x")).is_err());
    }
}
