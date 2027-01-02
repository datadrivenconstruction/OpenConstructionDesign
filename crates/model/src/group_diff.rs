// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A finished group edit carries to the other instances only the values that were edited.

use crate::clip::{Clip, ClipRows};
use crate::ops::Snapshots;
use crate::Error;
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use std::collections::{BTreeSet, HashMap};

fn row<'a>(clip: &'a Clip, table: &str, id: i64) -> Option<(&'a ClipRows, &'a Vec<Value>)> {
    let rows = &clip.tables.iter().find(|t| t.0 == table)?.1;
    let at = rows.cols.iter().position(|c| c == "id")?;
    let row = rows.rows.iter().find(|r| r[at] == Value::Integer(id))?;
    Some((rows, row))
}

fn props(clip: &Clip, kind: &str, id: i64) -> HashMap<String, Value> {
    let Some((_, rows)) = clip.tables.iter().find(|t| t.0 == "prop") else {
        return HashMap::new();
    };
    let col = |n: &str| rows.cols.iter().position(|c| c == n);
    let (Some(k), Some(r), Some(key), Some(value)) = (col("kind"), col("ref"), col("key"), col("value")) else {
        return HashMap::new();
    };
    rows.rows
        .iter()
        .filter(|x| x[r] == Value::Integer(id) && matches!(&x[k], Value::Text(t) if t == kind))
        .filter_map(|x| match &x[key] {
            Value::Text(name) => Some((name.clone(), x[value].clone())),
            _ => None,
        })
        .collect()
}

fn same(a: &Value, b: &Value, shift: f64) -> bool {
    match (a, b) {
        (Value::Real(a), Value::Real(b)) => (a + shift - b).abs() < 1e-9,
        _ => a == b,
    }
}

/// How far the edited instance stood from its definition: coordinates that differ by this did not change.
fn shift(col: &str, e: (f64, f64)) -> f64 {
    match col {
        "x" | "ax" | "bx" | "px" | "tx" => e.0,
        "y" | "ay" | "by" | "py" | "ty" => e.1,
        _ => 0.0,
    }
}

/// What one kept element of another instance held before the definition was pasted over it.
pub(crate) struct Own {
    kind: String,
    id: i64,
    cols: Vec<(String, Value)>,
    props: Vec<(String, Option<(Value, Value)>)>,
}

/// `member`: (table, key in the old definition, key in the new one, the other instance's element).
pub(crate) fn own_values(
    db: &Connection,
    old: &Clip,
    new: &Clip,
    e: (f64, f64),
    member: (&str, i64, i64, i64),
) -> Result<Own, Error> {
    let (kind, was, now, id) = member;
    let mut own = Own {
        kind: kind.to_string(),
        id,
        cols: vec![],
        props: vec![],
    };
    if let (Some((a_rows, a)), Some((b_rows, b))) = (row(old, kind, was), row(new, kind, now)) {
        for (i, col) in a_rows.cols.iter().enumerate() {
            // identity and level are the paste's business
            if col == "id" || col.ends_with("level") || matches!(col.as_str(), "wall" | "host_wall" | "host_slab" | "host_ceiling") {
                continue;
            }
            let Some(j) = b_rows.cols.iter().position(|c| c == col) else {
                continue;
            };
            if !same(&a[i], &b[j], shift(col, e)) {
                continue;
            }
            let live: Option<Value> = db
                .query_row(&format!("SELECT \"{col}\" FROM {kind} WHERE id=?1"), [id], |r| r.get(0))
                .optional()?;
            own.cols.extend(live.map(|v| (col.clone(), v)));
        }
    }
    let (a, b) = (props(old, kind, was), props(new, kind, now));
    let mut names: BTreeSet<String> = a.keys().chain(b.keys()).cloned().collect();
    let mut st = db.prepare_cached("SELECT key FROM prop WHERE kind=?1 AND ref=?2")?;
    for name in st.query_map(params![kind, id], |r| r.get::<_, String>(0))? {
        names.insert(name?);
    }
    for name in names {
        if a.get(&name) != b.get(&name) {
            continue;
        }
        let live: Option<(Value, Value)> = db
            .query_row(
                "SELECT value,unit FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
                params![kind, id, name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        own.props.push((name, live));
    }
    Ok(own)
}

/// Writes them back; only what the paste changed, so that undo sees every write.
pub(crate) fn restore(db: &Connection, s: &mut Snapshots, own: &Own) -> Result<(), Error> {
    let (kind, id) = (own.kind.as_str(), own.id);
    let changed: Vec<&(String, Value)> = {
        let mut out = vec![];
        for c in &own.cols {
            let now: Option<Value> = db
                .query_row(&format!("SELECT \"{}\" FROM {kind} WHERE id=?1", c.0), [id], |r| r.get(0))
                .optional()?;
            if now.is_some_and(|v| v != c.1) {
                out.push(c);
            }
        }
        out
    };
    if !changed.is_empty() {
        s.save(db, kind, "id", id)?;
        let set: Vec<String> = changed.iter().enumerate().map(|(i, c)| format!("\"{}\"=?{}", c.0, i + 1)).collect();
        let sql = format!("UPDATE {kind} SET {} WHERE id=?{}", set.join(","), changed.len() + 1);
        let args = changed.iter().map(|c| c.1.clone()).chain([Value::Integer(id)]);
        db.execute(&sql, params_from_iter(args))?;
    }
    for (name, value) in &own.props {
        let now: Option<Value> = db
            .query_row(
                "SELECT value FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
                params![kind, id, name],
                |r| r.get(0),
            )
            .optional()?;
        match (now, value) {
            (Some(n), Some((v, _))) if n != *v => {
                db.execute(
                    "UPDATE prop SET value=?4 WHERE kind=?1 AND ref=?2 AND key=?3",
                    params![kind, id, name, v],
                )?;
            }
            (Some(_), None) => {
                db.execute(
                    "DELETE FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
                    params![kind, id, name],
                )?;
            }
            // the paste took a property of this instance that the definition never had
            (None, Some((v, unit))) => {
                db.execute(
                    "INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,?3,?4,?5)",
                    params![kind, id, name, v, unit],
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}
