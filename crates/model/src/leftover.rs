// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The notes of an element (`prop`) go with it: SQLite gives the highest freed id to the next
//! one, which must start clean. A row that is there again at the end of the step keeps its own.
//! `value_src`, `elem_depth`, `analytical_adj` and `an_override` stay: a merge that brings a
//! deleted element back does not take them from the other file.

use std::collections::BTreeSet;

use rusqlite::{types::Value, Connection, OptionalExtension};

use crate::changes::RowKey;
use crate::mesh_edit::has_table;
use crate::ops::Inv;
use crate::Error;

const OF_ROW: &str = "kind=?1 AND ref=?2";

/// Notes of the rows deleted and not there again go too. The inverse comes first in the undo:
/// what it restores is the state right before the delete.
pub(crate) fn prune(db: &Connection, gone: &[RowKey]) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    if !has_table(db, "prop")? {
        return Ok(inv);
    }
    let rows: BTreeSet<(&str, i64)> = gone.iter().map(|(t, id)| (&**t, *id)).collect();
    let (mut table, mut noted) = ("", false);
    for (t, id) in rows {
        if t != table {
            table = t;
            noted = db
                .prepare_cached("SELECT 1 FROM prop WHERE kind=?1 LIMIT 1")?
                .query_row([t], |_| Ok(()))
                .optional()?
                .is_some();
        }
        if !noted {
            continue;
        }
        // a table without a rowid has no notes
        let sql = format!("SELECT 1 FROM \"{}\" WHERE rowid=?1", t.replace('"', "\"\""));
        let Ok(mut alive) = db.prepare_cached(&sql) else {
            continue;
        };
        if alive.exists([id])? {
            continue;
        }
        let key = [Value::Text(t.into()), Value::Integer(id)];
        inv = inv.restore_where(db, "prop", OF_ROW, &key)?;
        db.prepare_cached(&format!("DELETE FROM prop WHERE {OF_ROW}"))?
            .execute(rusqlite::params_from_iter(key.iter()))?;
    }
    Ok(inv)
}
