// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rows kept beside an element by (table, id) go with the element: SQLite gives the highest
//! freed id to the next one, which must start clean. One rule for every table and every path
//! that deletes a row; a row that is there again after the operation keeps what it has.

use std::collections::BTreeMap;

use rusqlite::{types::Value, Connection, OptionalExtension};

use crate::analytical::ADJ_KINDS;
use crate::changes::RowKey;
use crate::mesh_edit::has_table;
use crate::ops::Inv;
use crate::Error;

/// Side tables keyed by the table and the id of their element.
const KEYED: [(&str, &str, &str); 3] = [("prop", "kind", "ref"), ("value_src", "tbl", "id"), ("elem_depth", "tbl", "id")];

/// Side rows of the rows an operation deleted go too. The inverse comes first in the undo of the
/// operation: what it restores is the state right before the delete.
pub(crate) fn prune(db: &Connection, gone: &[RowKey]) -> Result<Inv, Error> {
    let mut by: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for (t, id) in gone {
        by.entry(t).or_default().push(*id);
    }
    let mut inv = Inv::default();
    let mut side = vec![];
    for k in KEYED {
        if has_table(db, k.0)? {
            side.push(k);
        }
    }
    for (t, mut ids) in by {
        ids.sort_unstable();
        ids.dedup();
        let mut jobs: Vec<(&str, String)> = vec![];
        for (s, kind, id) in &side {
            let sql = format!("SELECT 1 FROM {s} WHERE {kind}=?1 LIMIT 1");
            if db.prepare_cached(&sql)?.query_row([t], |_| Ok(())).optional()?.is_some() {
                jobs.push((*s, format!("{kind}=?1 AND {id}=?2")));
            }
        }
        // the analytical model names its kinds its own way
        let adj = ADJ_KINDS.into_iter().find(|k| k.1 == t).map(|k| k.0);
        if jobs.is_empty() && adj.is_none() {
            continue;
        }
        // a table without a rowid has nothing of its own beside it
        let Ok(mut alive) = db.prepare(&format!("SELECT 1 FROM \"{}\" WHERE rowid=?1", t.replace('"', "\"\""))) else {
            continue;
        };
        for id in ids {
            if alive.exists([id])? {
                continue;
            }
            let key = [Value::Text(t.into()), Value::Integer(id)];
            for (s, cond) in &jobs {
                inv = take(db, s, cond, &key, inv)?;
            }
            if let Some(k) = adj {
                let keys = [Value::Text(crate::member_key(k, id)), Value::Text(crate::panel_key(k, id))];
                let named = [Value::Text(k.into()), Value::Integer(id)];
                for (s, cond, args) in [
                    ("analytical_adj", "kind=?1 AND ref=?2", &named),
                    ("an_override", "target IN (?1,?2)", &keys),
                ] {
                    if has_table(db, s)? {
                        inv = take(db, s, cond, args, inv)?;
                    }
                }
            }
        }
    }
    Ok(inv)
}

fn take(db: &Connection, table: &str, cond: &str, args: &[Value], inv: Inv) -> Result<Inv, Error> {
    let inv = inv.restore_where(db, table, cond, args)?;
    db.prepare_cached(&format!("DELETE FROM {table} WHERE {cond}"))?
        .execute(rusqlite::params_from_iter(args.iter()))?;
    Ok(inv)
}
