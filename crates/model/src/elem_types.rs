// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Types of stairs, railings and curtain walls: a named type shared by many elements, as wall and
//! slab types are (their layered tables stay as they are). One table `elem_type(kind, name)`,
//! one nullable column `etype` on each typed element table; a type belongs to one kind.
//! The IFC type objects (IfcStairType, IfcRailingType, IfcCurtainWallType) are made from it.

use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Model};

/// Element tables that carry a type; the table name is the kind.
pub const KINDS: [&str; 3] = ["stair", "railing", "curtain_wall"];

/// A type with the number of elements of it.
#[derive(Clone, Debug, PartialEq)]
pub struct ElemType {
    pub id: i64,
    pub kind: String,
    pub name: String,
    pub count: usize,
}

fn kind_ok(kind: &str) -> Result<&'static str, Error> {
    KINDS
        .iter()
        .copied()
        .find(|k| *k == kind)
        .ok_or_else(|| Error::Invalid(format!("no types for {kind}; kinds: {}", KINDS.join(", "))))
}

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS elem_type(id INTEGER PRIMARY KEY, kind TEXT NOT NULL,
            name TEXT NOT NULL, UNIQUE(kind, name));",
    )?;
    for t in KINDS {
        let n: i64 = db.query_row(
            "SELECT count(*) FROM pragma_table_info(?1) WHERE name='etype'",
            [t],
            |r| r.get(0),
        )?;
        if n == 0 {
            db.execute_batch(&format!("ALTER TABLE {t} ADD COLUMN etype INTEGER"))?;
        }
    }
    Ok(())
}

/// Type `name` of `kind`, made when new. Used by importers that hold a bare connection.
pub fn put_elem_type(db: &Connection, kind: &str, name: &str) -> Result<i64, Error> {
    let kind = kind_ok(kind)?;
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("a type needs a name".into()));
    }
    db.execute(
        "INSERT OR IGNORE INTO elem_type(kind, name) VALUES (?1, ?2)",
        params![kind, name],
    )?;
    Ok(db.query_row(
        "SELECT id FROM elem_type WHERE kind=?1 AND name=?2",
        params![kind, name],
        |r| r.get(0),
    )?)
}

/// Gives element `id` of `kind` the type `ty` (`None`: no type).
pub fn put_elem_type_of(
    db: &Connection,
    kind: &str,
    id: i64,
    ty: Option<i64>,
) -> Result<(), Error> {
    let kind = kind_ok(kind)?;
    if let Some(t) = ty {
        let k: Option<String> = db
            .query_row("SELECT kind FROM elem_type WHERE id=?1", [t], |r| r.get(0))
            .optional()?;
        match k {
            None => return Err(Error::Invalid(format!("no such type {t}"))),
            Some(k) if k != kind => {
                return Err(Error::Invalid(format!(
                    "type {t} is a {k} type, not a {kind} type"
                )))
            }
            _ => {}
        }
    }
    if db.execute(
        &format!("UPDATE {kind} SET etype=?1 WHERE id=?2"),
        params![ty, id],
    )? == 0
    {
        return Err(Error::Invalid(format!("no such {kind} {id}")));
    }
    Ok(())
}

impl Model {
    /// Type `name` of `kind` (stair, railing, curtain_wall); the existing one when the name is taken.
    pub fn elem_type_add(&mut self, kind: &str, name: &str) -> Result<i64, Error> {
        kind_ok(kind)?;
        self.op("elem_type_add", |db| {
            let before: i64 = db.query_row("SELECT count(*) FROM elem_type", [], |r| r.get(0))?;
            let id = put_elem_type(db, kind, name)?;
            let inv = if db
                .query_row("SELECT count(*) FROM elem_type", [], |r| r.get::<_, i64>(0))?
                > before
            {
                Inv::default().delete("elem_type", "id", id)
            } else {
                Inv::default()
            };
            Ok((id, id, inv))
        })
    }

    /// Renames a type; the new name must be free within its kind.
    pub fn elem_type_rename(&mut self, ty: i64, name: &str) -> Result<(), Error> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(Error::Invalid("a type needs a name".into()));
        }
        self.op("elem_type_rename", |db| {
            let inv = Inv::default().restore(db, "elem_type", "id", ty)?;
            let kind: String = db
                .query_row("SELECT kind FROM elem_type WHERE id=?1", [ty], |r| r.get(0))
                .optional()?
                .ok_or_else(|| Error::Invalid(format!("no such type {ty}")))?;
            let taken: Option<i64> = db
                .query_row(
                    "SELECT id FROM elem_type WHERE kind=?1 AND name=?2 AND id<>?3",
                    params![kind, name, ty],
                    |r| r.get(0),
                )
                .optional()?;
            if taken.is_some() {
                return Err(Error::Invalid(format!("a {kind} type named {name} exists")));
            }
            db.execute(
                "UPDATE elem_type SET name=?2 WHERE id=?1",
                params![ty, name],
            )?;
            Ok(((), ty, inv))
        })
    }

    /// Sets (or with `None` clears) the type of one element.
    pub fn set_elem_type(&mut self, kind: &str, id: i64, ty: Option<i64>) -> Result<(), Error> {
        let kind = kind_ok(kind)?;
        self.op("elem_type_set", |db| {
            let inv = Inv::default().restore(db, kind, "id", id)?;
            put_elem_type_of(db, kind, id, ty)?;
            Ok(((), id, inv))
        })
    }

    /// Types of `kind` with their element counts, by name.
    pub fn elem_types(&self, kind: &str) -> Result<Vec<ElemType>, Error> {
        let kind = kind_ok(kind)?;
        let mut q = self.db.prepare(&format!(
            "SELECT t.id, t.name, (SELECT count(*) FROM {kind} e WHERE e.etype=t.id) \
             FROM elem_type t WHERE t.kind=?1 ORDER BY t.name, t.id"
        ))?;
        let rows = q.query_map([kind], |r| {
            Ok(ElemType {
                id: r.get(0)?,
                kind: kind.to_string(),
                name: r.get(1)?,
                count: r.get::<_, i64>(2)? as usize,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Type of one element.
    pub fn elem_type_of(&self, kind: &str, id: i64) -> Result<Option<ElemType>, Error> {
        let kind = kind_ok(kind)?;
        let ty: Option<i64> = self
            .db
            .query_row(
                &format!("SELECT etype FROM {kind} WHERE id=?1"),
                [id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(match ty {
            Some(t) => self.elem_types(kind)?.into_iter().find(|x| x.id == t),
            None => None,
        })
    }

    /// Elements (ids) of a type.
    pub fn elem_type_members(&self, ty: i64) -> Result<Vec<i64>, Error> {
        let kind: Option<String> = self
            .db
            .query_row("SELECT kind FROM elem_type WHERE id=?1", [ty], |r| r.get(0))
            .optional()?;
        let Some(kind) = kind else { return Ok(vec![]) };
        let kind = kind_ok(&kind)?;
        let mut q = self
            .db
            .prepare(&format!("SELECT id FROM {kind} WHERE etype=?1 ORDER BY id"))?;
        let v = q
            .query_map([ty], |r| r.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_per_kind_named_and_counted() {
        let mut m = Model::open(":memory:").unwrap();
        let a = m.elem_type_add("stair", "Egress").unwrap();
        assert_eq!(
            m.elem_type_add("stair", " Egress ").unwrap(),
            a,
            "same name, same type"
        );
        let b = m.elem_type_add("railing", "Egress").unwrap();
        assert_ne!(a, b, "a name is free in every kind");
        assert!(m.elem_type_add("wall", "x").is_err());
        assert!(m.elem_type_add("stair", " ").is_err());
        let lv = m.add_level("L1", 0.0).unwrap();
        let l2 = m.add_level("L2", 3.0).unwrap();
        let st = m
            .add_stair(&crate::StairSpec::straight(lv, l2, (0.0, 0.0), 0.0))
            .unwrap();
        assert!(
            m.set_elem_type("stair", st, Some(b)).is_err(),
            "a railing type on a stair"
        );
        assert!(
            m.set_elem_type("stair", 99, Some(a)).is_err(),
            "no such stair"
        );
        m.set_elem_type("stair", st, Some(a)).unwrap();
        assert_eq!(m.elem_type_members(a).unwrap(), vec![st]);
        assert_eq!(m.elem_type_of("stair", st).unwrap().unwrap().name, "Egress");
        m.undo().unwrap();
        assert!(m.elem_type_of("stair", st).unwrap().is_none());
        m.set_elem_type("stair", st, Some(a)).unwrap();
        m.elem_type_rename(a, "Main").unwrap();
        assert_eq!(m.elem_types("stair").unwrap()[0].name, "Main");
        assert_eq!(m.elem_types("stair").unwrap()[0].count, 1);
        m.undo().unwrap();
        assert_eq!(m.elem_types("stair").unwrap()[0].name, "Egress");
    }
}
