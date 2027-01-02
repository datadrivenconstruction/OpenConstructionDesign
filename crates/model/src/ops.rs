// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Operation journal. Design choice: an operation stores inverse SQL commands (JSON) rather than
//! old/new pairs, so undo is uniform across all tables; row snapshots are taken by `Inv::restore`.

use rusqlite::{params_from_iter, types::Value, Connection, OptionalExtension, Savepoint, Transaction};
use serde_json::Value as J;

use crate::{Error, Model};

/// Journal kind of the one recompute after held operations (`Model::settle_derived`); inside
/// `Model::step` or `Model::atomic` it merges into their record.
pub(crate) const SETTLE_KIND: &str = "derived_settle";

/// Recording of one operation: its own transaction, or inside `Model::atomic` a savepoint in that
/// transaction (a BEGIN there would fail). Without `commit` it rolls back when the value is dropped.
pub(crate) enum Scope<'c> {
    Tx(Transaction<'c>),
    Sp(Savepoint<'c>),
}

impl std::ops::Deref for Scope<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        match self {
            Scope::Tx(t) => t,
            Scope::Sp(s) => s,
        }
    }
}

impl Scope<'_> {
    pub(crate) fn commit(self) -> rusqlite::Result<()> {
        match self {
            Scope::Tx(t) => t.commit(),
            Scope::Sp(s) => s.commit(),
        }
    }
}

/// An ordinary transaction, except an already open one: this way a rollback outside `atomic` resets the change journal.
pub(crate) fn scope(db: &mut Connection) -> rusqlite::Result<Scope<'_>> {
    if db.is_autocommit() {
        db.transaction().map(Scope::Tx)
    } else {
        db.savepoint().map(Scope::Sp)
    }
}

/// Snapshots of rows changed inside a batch; undo restores them after deleting the new rows.
pub struct Snapshots(
    Inv,
    std::collections::HashSet<(String, String, i64)>,
    std::collections::HashMap<String, i64>,
    /// (table, rowid) already snapshotted in this batch.
    std::collections::HashSet<(String, i64)>,
    /// Marked table to the id ranges up to its mark that no row had ([`Snapshots::track_free_ids`]).
    Option<std::collections::HashMap<String, Vec<(i64, i64)>>>,
    /// Gap rules met by the copies of this batch.
    pub(crate) crate::gap_rule::GapCopy,
);

/// Whether id `r` lies in one of the ranges of [`free_ids`].
fn on_free(ranges: Option<&Vec<(i64, i64)>>, r: i64) -> bool {
    ranges.is_some_and(|f| f.get(f.partition_point(|x| x.1 < r)).is_some_and(|x| x.0 <= r))
}

/// Ranges of ids in 1..=max that no row of `table` has, in order.
fn free_ids(db: &Connection, table: &str, max: i64) -> Result<Vec<(i64, i64)>, Error> {
    let q = |what: &str, order: &str| format!("SELECT {what} FROM {table} WHERE rowid BETWEEN 1 AND ?1{order}");
    let n: i64 = db.query_row(&q("count(*)", ""), [max], |r| r.get(0))?;
    let mut out = vec![];
    if n >= max {
        return Ok(out);
    }
    let mut next = 1;
    let mut st = db.prepare(&q("rowid", " ORDER BY rowid"))?;
    let mut rows = st.query([max])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        if id > next {
            out.push((next, id - 1));
        }
        next = id.saturating_add(1);
    }
    Ok(out)
}

impl Snapshots {
    /// The `meta` value of `key` before it is changed; once per key and batch.
    pub(crate) fn meta(&mut self, key: &str, was: Option<Value>) {
        self.0 = std::mem::take(&mut self.0).meta(key, was);
    }

    /// Saves the rows `table WHERE col=id` (once per batch) before they are changed.
    pub fn save(&mut self, db: &Connection, table: &str, col: &str, id: i64) -> Result<(), Error> {
        if self.1.insert((table.into(), col.into(), id)) {
            // rows above the batch watermark are deleted by undo: a snapshot would bring them back
            let max = self.2.get(table).copied().unwrap_or(i64::MAX);
            // a row met again under another key (a door moved to a new wall part) keeps its first,
            // pre-batch snapshot: undo replays in order, so a later one would win
            let inv = std::mem::take(&mut self.0);
            let start = inv.0.len();
            let mut inv = inv.restore_upto(db, table, col, id, max)?;
            let new = inv.0.split_off(start);
            let seen = &mut self.3;
            // a row on an id that was free is of this batch too
            let free = self.4.as_ref().and_then(|f| f.get(table));
            inv.0.extend(new.into_iter().filter(|(_, args)| match args.first() {
                Some(Value::Integer(r)) => !on_free(free, *r) && seen.insert((table.to_string(), *r)),
                _ => true,
            }));
            self.0 = inv;
        }
        Ok(())
    }

    /// Batch watermarks known before the batch body runs (tables of `batch_in`).
    pub(crate) fn with_marks(marks: std::collections::HashMap<String, i64>) -> Self {
        Snapshots(Inv::default(), Default::default(), marks, Default::default(), None, Default::default())
    }

    /// For a batch that deletes rows and writes others: SQLite gives a new row the id after the
    /// highest one left, which may lie below the mark. Called before the first write; undo then
    /// also deletes the rows that stand on ids free until now.
    pub fn track_free_ids(&mut self, db: &Connection) -> Result<(), Error> {
        let mut free = std::collections::HashMap::new();
        for (table, max) in &self.2 {
            free.insert(table.clone(), free_ids(db, table, *max)?);
        }
        self.4 = Some(free);
        Ok(())
    }

    /// The inverse of the batch, deletes of rows on formerly free ids first.
    pub(crate) fn close(self, db: &Connection) -> Result<Inv, Error> {
        let mut first = Inv::default();
        let mut free: Vec<_> = self.4.into_iter().flatten().collect();
        free.sort();
        for (table, ranges) in free.into_iter().filter(|f| !f.1.is_empty()) {
            let mut st = db.prepare(&format!("SELECT rowid FROM {table} WHERE rowid BETWEEN ?1 AND ?2"))?;
            for (a, b) in ranges {
                for id in st.query_map([a, b], |r| r.get::<_, i64>(0))? {
                    first = first.sql(&format!("DELETE FROM {table} WHERE rowid=?1"), vec![Value::Integer(id?)]);
                }
            }
        }
        Ok(first.then(self.0))
    }

    /// Inverse command run before the snapshots: later edits of one batch undo first.
    pub(crate) fn push_front(&mut self, sql: &str, args: Vec<Value>) {
        self.0 .0.insert(0, (sql.to_string(), args));
    }

    /// Before the row `col=id` of `table` is written over or anew, where `col` is its INTEGER
    /// PRIMARY KEY and the id is given out by another table: such a row may be new and yet stand
    /// below the watermark. Undo deletes what stands there, then restores what stood there.
    pub fn save_over(&mut self, db: &Connection, table: &str, col: &str, id: i64) -> Result<(), Error> {
        self.watermark(db, table)?;
        if self.2.get(table).is_some_and(|&max| id > max) || !self.1.insert((table.into(), "over".into(), id)) {
            return Ok(());
        }
        self.save(db, table, col, id)?;
        // no row stood there, so no restore replaces this one; with free ids tracked the end of
        // the batch deletes it. Marked as seen, a later `save` by another column skips it
        if self.3.insert((table.to_string(), id)) && self.4.is_none() {
            self.push_front(&format!("DELETE FROM {table} WHERE {col}=?1"), vec![Value::Integer(id)]);
        }
        Ok(())
    }

    /// Rows of `table` inserted after this call are deleted by undo (before any restores):
    /// for tables outside the batch's list. Once per table per batch.
    pub fn watermark(&mut self, db: &Connection, table: &str) -> Result<(), Error> {
        if self.1.insert((table.into(), "rowid".into(), i64::MIN)) {
            let max: i64 = db.query_row(
                &format!("SELECT COALESCE(MAX(rowid),0) FROM {table}"),
                [],
                |r| r.get(0),
            )?;
            let mark = *self.2.entry(table.to_string()).or_insert(max);
            if let Some(free) = &mut self.4 {
                if !free.contains_key(table) {
                    free.insert(table.to_string(), free_ids(db, table, mark)?);
                }
            }
            let rest = std::mem::take(&mut self.0);
            self.0 = Inv::default()
                .sql(
                    &format!("DELETE FROM {table} WHERE rowid>?1"),
                    vec![Value::Integer(max)],
                )
                .then(rest);
        }
        Ok(())
    }

    /// Before the settings `keys` of `meta` are written: undo puts them back by key, as the ids of
    /// that table are given out outside the journal too.
    pub(crate) fn save_meta(&mut self, db: &Connection, keys: &[String]) -> Result<(), Error> {
        let mut inv = Inv::default();
        for key in keys {
            let was: Option<Value> =
                db.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional()?;
            inv = inv.meta(key, was);
        }
        let rest = std::mem::take(&mut self.0);
        self.0 = inv.then(rest);
        Ok(())
    }

    /// Inverse of a rewrite of rows the batch already changed: it undoes before the snapshots.
    pub(crate) fn push_first(&mut self, inv: Inv) {
        let inv = self.without_new_rows(inv);
        // these rows hold their pre-batch state now: a `save` after the rewrite must not win over it
        self.see(&inv);
        let cur = std::mem::take(&mut self.0);
        self.0 = inv.then(cur);
    }

    /// The rows `inv` restores count as snapshotted.
    fn see(&mut self, inv: &Inv) {
        for (sql, args) in &inv.0 {
            let table = sql.strip_prefix("INSERT OR REPLACE INTO ").and_then(|s| s.split_once("(rowid,"));
            if let (Some((table, _)), Some(Value::Integer(r))) = (table, args.first()) {
                self.3.insert((table.to_string(), *r));
            }
        }
    }

    /// Adds ready-made inverse commands (cascading deletes inside a batch).
    pub(crate) fn push(&mut self, inv: Inv) {
        let inv = self.without_new_rows(inv);
        if self.4.is_some() {
            // the id of such a row may be given to a new one, which a later `save` must not keep
            self.see(&inv);
        }
        let cur = std::mem::take(&mut self.0);
        self.0 = cur.then(inv);
    }

    /// Drops the restores of rows above a batch watermark, or on ids free before it, from a
    /// ready-made inverse, as `save` does: undo deletes those rows first, and a restore after it
    /// would bring them back.
    fn without_new_rows(&self, mut inv: Inv) -> Inv {
        inv.0.retain(|(sql, args)| {
            let Some(rest) = sql.strip_prefix("INSERT OR REPLACE INTO ") else {
                return true;
            };
            let Some((table, cols)) = rest.split_once('(') else {
                return true;
            };
            match (self.2.get(table), cols.starts_with("rowid,"), args.first()) {
                (Some(&max), true, Some(Value::Integer(r))) => {
                    *r <= max && !on_free(self.4.as_ref().and_then(|f| f.get(table)), *r)
                }
                _ => true,
            }
        });
        inv
    }

    /// An empty snapshot set for a single operation outside a batch (each row is snapshotted once).
    pub(crate) fn new() -> Self {
        Snapshots(Inv::default(), Default::default(), Default::default(), Default::default(), None, Default::default())
    }

    pub(crate) fn into_inv(self) -> Inv {
        self.0
    }
}

/// Inverse step with the table name as the only argument: drops the table only when it holds no
/// rows and no other table references it; rows written after the Add keep it ([`take_kept`]).
pub(crate) const DROP_IF_EMPTY: &str = "@drop_if_empty";

thread_local! {
    static KEPT: std::cell::RefCell<Vec<(String, i64)>> = const { std::cell::RefCell::new(vec![]) };
}

/// Tables an undo kept instead of dropping, with their row counts, since the last call.
pub(crate) fn take_kept() -> Vec<(String, i64)> {
    KEPT.with(|k| std::mem::take(&mut *k.borrow_mut()))
}

fn drop_if_empty(db: &Connection, args: &[Value]) -> Result<(), Error> {
    let Some(Value::Text(t)) = args.first() else {
        return Err(Error::Invalid("bad op log".into()));
    };
    let there: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='table' AND name=?1)",
        [t],
        |r| r.get(0),
    )?;
    if !there {
        return Ok(());
    }
    let tq = format!("\"{}\"", t.replace('"', "\"\""));
    let n: i64 = db.query_row(&format!("SELECT count(*) FROM main.{tq}"), [], |r| r.get(0))?;
    // a kept child still points at its parent: the parent stays too, empty
    let held: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master m, pragma_foreign_key_list(m.name, 'main') f          WHERE m.type='table' AND m.name<>?1 AND lower(f.\"table\")=lower(?1))",
        [t],
        |r| r.get(0),
    )?;
    if n > 0 {
        KEPT.with(|k| k.borrow_mut().push((t.clone(), n)));
    } else if !held {
        db.execute_batch(&format!("DROP TABLE main.{tq}"))?;
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Undo statements moved from one list to another on this thread.
    pub(crate) static MOVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Ends a restore statement in memory with the order its image was taken in; the journal drops it.
const STAMP: &str = "/*taken ";
static TAKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Default)]
pub(crate) struct Inv(Vec<(String, Vec<Value>)>);

impl Inv {
    pub fn sql(mut self, sql: &str, args: Vec<Value>) -> Self {
        self.0.push((sql.to_string(), args));
        self
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The setting `key` of `meta` as it was; `None`: there was none.
    pub(crate) fn meta(self, key: &str, was: Option<Value>) -> Self {
        let key = Value::Text(key.into());
        match was {
            Some(v) => self.sql(
                "INSERT INTO meta(key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                vec![key, v],
            ),
            None => self.sql("DELETE FROM meta WHERE key=?1", vec![key]),
        }
    }

    pub fn then(mut self, mut other: Inv) -> Self {
        #[cfg(test)]
        MOVED.with(|n| n.set(n.get() + other.0.len()));
        self.0.append(&mut other.0);
        self
    }

    pub fn delete(self, table: &str, col: &str, id: i64) -> Self {
        self.sql(
            &format!("DELETE FROM {table} WHERE {col}=?1"),
            vec![Value::Integer(id)],
        )
    }

    /// Snapshot of the rows `table WHERE col=id`: undo inserts them back.
    pub fn restore(self, db: &Connection, table: &str, col: &str, id: i64) -> Result<Self, Error> {
        self.restore_where(db, table, &format!("{col}=?1"), &[Value::Integer(id)])
    }

    /// [`Self::restore`] of the rows with rowid <= `max` only.
    pub fn restore_upto(
        self,
        db: &Connection,
        table: &str,
        col: &str,
        id: i64,
        max: i64,
    ) -> Result<Self, Error> {
        self.restore_where(
            db,
            table,
            &format!("{col}=?1 AND rowid<=?2"),
            &[Value::Integer(id), Value::Integer(max)],
        )
    }

    /// Snapshot of `table WHERE <cond>` (`?1..` bound from `args`): undo puts exactly these rows back.
    pub fn restore_where(
        mut self,
        db: &Connection,
        table: &str,
        cond: &str,
        args: &[Value],
    ) -> Result<Self, Error> {
        let mut st = db.prepare_cached(&format!(
            "SELECT rowid AS rowid_, * FROM {table} WHERE {cond} ORDER BY rowid"
        ))?;
        // rowid is preserved: otherwise the restored row would land above the watermark
        // of an earlier batch operation and be deleted by its undo
        let mut cols: Vec<String> = st.column_names().map(|c| c.to_string()).collect();
        cols[0] = "rowid".into();
        let n = cols.len();
        let ph = (1..=n)
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "INSERT OR REPLACE INTO {table}({}) VALUES ({ph}){STAMP}{}*/",
            cols.join(","),
            TAKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let rows = st.query_map(params_from_iter(args.iter()), |r| {
            (0..n)
                .map(|i| r.get::<_, Value>(i))
                .collect::<Result<Vec<_>, _>>()
        })?;
        for r in rows {
            self.0.push((sql.clone(), r?));
        }
        Ok(self)
    }

    /// Drops the restores of `table` rows above `max`, the highest row before the step: undo
    /// deletes those rows, and a restore taken by a later part of the step would bring one back.
    pub(crate) fn forget_above(&mut self, table: &str, max: i64) {
        self.0.retain(|(sql, args)| {
            let into = sql.strip_prefix("INSERT OR REPLACE INTO ").and_then(|s| s.split_once("(rowid,"));
            !matches!((into, args.first()), (Some((t, _)), Some(Value::Integer(r))) if t == table && *r > max)
        });
    }

    /// Values of `cols` the rows of `table` with this id are put back to.
    pub(crate) fn old_rows(&self, table: &str, id: i64, cols: &[&str]) -> Vec<Vec<Value>> {
        let head = format!("INSERT OR REPLACE INTO {table}(");
        let row = |(sql, args): &(String, Vec<Value>)| -> Option<Vec<Value>> {
            let names: Vec<&str> = sql.strip_prefix(&head)?.split_once(')')?.0.split(',').collect();
            let get = |c: &str| args.get(names.iter().position(|n| *n == c)?).cloned();
            if get("id") != Some(Value::Integer(id)) {
                return None;
            }
            cols.iter().map(|c| get(c)).collect()
        };
        self.0.iter().filter_map(row).collect()
    }

    /// Drops the restores that would write a property back exactly as it stands. Call it with the
    /// note complete and the rows final; a `prop` edited by any other statement keeps all of them.
    /// Elements keep theirs: a selective revert finds by them what a re-read may have hung on.
    pub(crate) fn drop_unchanged(&mut self, db: &Connection) -> Result<(), Error> {
        use std::collections::{HashMap, HashSet};
        fn name(rest: &str) -> Option<&str> {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
            // "OR": the head of a form not listed below, whose table is further on
            (end > 0 && &rest[..end] != "OR" && !rest[end..].starts_with('.')).then(|| &rest[..end])
        }
        // (table, columns) of a restore taken by `restore_where`
        fn image(sql: &str) -> Option<(&str, &str)> {
            let (head, _) = sql.split_once(STAMP)?;
            let (table, rest) = head.strip_prefix("INSERT OR REPLACE INTO ")?.split_once('(')?;
            let cols = rest.split_once(')')?.0;
            cols.starts_with("rowid,").then_some((table, cols))
        }
        let mut edited = HashSet::new();
        let mut marks: HashMap<&str, i64> = HashMap::new();
        let mut deleted = HashSet::new();
        let mut images: HashMap<(&str, i64), u32> = HashMap::new();
        for (sql, args) in &self.0 {
            let first = match args.first() {
                Some(Value::Integer(r)) => Some(*r),
                _ => None,
            };
            if let (Some((table, _)), Some(r)) = (image(sql), first) {
                *images.entry((table, r)).or_default() += 1;
                continue;
            }
            let heads = ["INSERT OR REPLACE INTO ", "INSERT OR IGNORE INTO ", "INSERT INTO ", "DELETE FROM ", "UPDATE "];
            // a statement of another shape may change any table
            let Some(rest) = heads.iter().find_map(|h| sql.strip_prefix(h)) else { return Ok(()) };
            let Some(table) = name(rest) else { return Ok(()) };
            match (&rest[table.len()..], first) {
                (" WHERE rowid>?1", Some(r)) if sql.starts_with("DELETE") => {
                    let m = marks.entry(table).or_insert(r);
                    *m = (*m).min(r);
                }
                (" WHERE rowid=?1", Some(r)) if sql.starts_with("DELETE") => {
                    deleted.insert((table, r));
                }
                _ => {
                    edited.insert(table);
                }
            }
        }
        let mut same = vec![false; self.0.len()];
        for (i, (sql, args)) in self.0.iter().enumerate() {
            let (Some((table, cols)), Some(Value::Integer(r))) = (image(sql), args.first()) else {
                continue;
            };
            if table != "prop"
                || edited.contains(table)
                || marks.get(table).is_some_and(|m| r > m)
                || deleted.contains(&(table, *r))
                || images[&(table, *r)] > 1
            {
                continue;
            }
            let mut st = db.prepare_cached(&format!("SELECT rowid, * FROM {table} WHERE rowid=?1"))?;
            // a column added since the image would keep its value without the restore
            if st.column_count() != args.len()
                || !st.column_names().skip(1).eq(cols.split(',').skip(1))
            {
                continue;
            }
            let mut rows = st.query([*r])?;
            let Some(row) = rows.next()? else { continue };
            let mut equal = true;
            for (n, was) in args.iter().enumerate() {
                equal &= match (row.get::<_, Value>(n)?, was) {
                    (Value::Real(a), Value::Real(b)) => a.to_bits() == b.to_bits(),
                    (a, b) => a == *b,
                };
            }
            same[i] = equal;
        }
        let mut same = same.into_iter();
        self.0.retain(|_| same.next() != Some(true));
        Ok(())
    }

    /// Parts of one step list their snapshots of a row in either order, and undo replays top to
    /// bottom: the last restore of a row takes the image saved first, the state before the step.
    pub(crate) fn encode(&self) -> String {
        // (table, rowid) -> (stamp and place of the oldest image, place of the last restore)
        let mut rows = std::collections::HashMap::new();
        for (i, (sql, args)) in self.0.iter().enumerate() {
            let (Some((head, taken)), Some(Value::Integer(r))) = (sql.split_once(STAMP), args.first()) else {
                continue;
            };
            let Some((table, _)) = head.split_once('(') else { continue };
            let taken: u64 = taken.trim_end_matches("*/").parse().unwrap_or(u64::MAX);
            let row = rows.entry((table, *r)).or_insert((taken, i, i));
            if taken < row.0 {
                (row.0, row.1) = (taken, i);
            }
            row.2 = i;
        }
        let first: std::collections::HashMap<usize, usize> = rows.values().map(|r| (r.2, r.1)).collect();
        let items = (0..self.0.len()).map(|i| {
            let (s, a) = &self.0[*first.get(&i).unwrap_or(&i)];
            J::Array(vec![
                J::String(s.split_once(STAMP).map_or(s.as_str(), |x| x.0).to_string()),
                J::Array(a.iter().map(to_json).collect()),
            ])
        });
        J::Array(items.collect()).to_string()
    }
}

pub(crate) fn to_json(v: &Value) -> J {
    match v {
        Value::Integer(i) => J::from(*i),
        Value::Real(f) => serde_json::Number::from_f64(*f).map_or(J::Null, J::Number),
        Value::Text(s) => J::String(s.clone()),
        // blobs (mesh geometry) as {"blob": hex}: older logs never held one
        Value::Blob(b) => {
            let mut s = String::with_capacity(b.len() * 2);
            for x in b {
                s.push(char::from(HEX[(x >> 4) as usize]));
                s.push(char::from(HEX[(x & 15) as usize]));
            }
            serde_json::json!({ "blob": s })
        }
        Value::Null => J::Null,
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

pub(crate) fn from_json(j: &J) -> Value {
    match j {
        J::Number(n) if n.is_i64() => Value::Integer(n.as_i64().unwrap_or(0)),
        J::Number(n) => Value::Real(n.as_f64().unwrap_or(0.0)),
        J::String(s) => Value::Text(s.clone()),
        J::Object(o) => match o.get("blob").and_then(J::as_str) {
            Some(h) => {
                let d = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
                Value::Blob(
                    h.as_bytes()
                        .chunks_exact(2)
                        .map(|p| (d(p[0]) << 4) | d(p[1]))
                        .collect(),
                )
            }
            None => Value::Null,
        },
        _ => Value::Null,
    }
}

pub(crate) struct Meta<'a> {
    pub name: Option<&'a str>,
    pub old: Option<f64>,
    pub new: Option<f64>,
}

pub(crate) fn log(
    db: &Connection,
    kind: &str,
    element: i64,
    meta: Meta,
    inv: &Inv,
) -> Result<(), Error> {
    // stamped here: the trigger `op_stamp` would write the row, undo commands and all, a second time
    db.execute(
        &format!("INSERT INTO op(element, kind, name, old, new, inv, actor, ts, stamp) VALUES (?1,?2,?3,?4,?5,?6,?7,ddc_now({}),random())", crate::clock::NEXT_SEQ),
        rusqlite::params![
            element,
            kind,
            meta.name,
            meta.old,
            meta.new,
            inv.encode(),
            crate::journal::USER
        ],
    )?;
    Ok(())
}

/// Geometry of an "orphaned" dimension is a memory of its former attachment and cannot be derived
/// from the model: undo restores it, otherwise a dimension temporarily attached to a wall with the same id loses it.
pub(crate) fn orphan_dims(db: &Connection) -> Result<Inv, Error> {
    let mut st = db.prepare_cached("SELECT dim, geom FROM dim_geo WHERE orphan=1")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Value>(1)?)))?;
    let mut inv = Inv::default();
    for r in rows {
        let (d, g) = r?;
        inv = inv.sql(
            "INSERT OR REPLACE INTO dim_geo(dim,orphan,geom) VALUES (?1,1,?2)",
            vec![Value::Integer(d), g],
        );
    }
    Ok(inv)
}

/// Memory of orphaned or unavailable measurements (last value, fallback points): not derivable
/// from the model, so undo brings it back like a dimension's.
pub(crate) fn orphan_measures(db: &Connection) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    if !crate::measure::has_geo(db)? {
        return Ok(inv);
    }
    let mut st = db.prepare_cached(
        "SELECT measure,state,value,geom,fb,reason FROM measure_geo WHERE state<>'live'",
    )?;
    let rows = st.query_map([], |r| {
        (0..6)
            .map(|i| r.get::<_, Value>(i))
            .collect::<rusqlite::Result<Vec<Value>>>()
    })?;
    for r in rows {
        inv = inv.sql(
            "INSERT OR REPLACE INTO measure_geo(measure,state,value,geom,fb,reason) VALUES (?1,?2,?3,?4,?5,?6)",
            r?,
        );
    }
    Ok(inv)
}

#[cfg(test)]
thread_local! {
    /// Gated clean-up passes run on this thread (tests prove they skip untouched tables).
    pub(crate) static PASSES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[inline]
fn pass_ran() {
    #[cfg(test)]
    PASSES.with(|c| c.set(c.get() + 1));
}

impl Model {
    /// One operation = one transaction: the change + a journal entry (+ wall regeneration).
    pub(crate) fn op<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&Connection) -> Result<(T, i64, Inv), Error>,
    ) -> Result<T, Error> {
        let again = || Error::Invalid("the edit of an operation runs once".into());
        let (mut f, mut out) = (Some(f), None);
        self.op_run(kind, &mut |db| {
            let (v, element, inv) = f.take().ok_or_else(again)?(db)?;
            out = Some(v);
            Ok((element, inv))
        })?;
        out.ok_or_else(again)
    }

    /// The work of [`Self::op`] around the edit. Not generic: every caller of `op` would get its
    /// own copy of all passes, several megabytes in the browser program.
    #[inline(never)]
    fn op_run(
        &mut self,
        kind: &str,
        f: &mut dyn FnMut(&Connection) -> Result<(i64, Inv), Error>,
    ) -> Result<(), Error> {
        let _all = crate::perf::span("model.op");
        // only a copy that can be thrown away has a stop: its caller takes the whole change back
        if self.stop.is_some() && ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        crate::struct_ext::clear_stash();
        crate::rebar::note_moved(None);
        let headroom = self.well_headroom(kind)?;
        let derives = crate::derives(kind) || self.moves_wells(kind)?;
        // a phase edit moves nothing, only which walls stand in the lining of a roof
        let recount = derives || crate::lining::follows(&self.db, kind)?;
        if recount {
            self.cold_index()?;
        }
        let tx = scope(&mut self.db)?;
        // before the edit: a new element must not find the row of a gone one with its number
        let stale = if self.depth_swept { Inv::default() } else { crate::depth::prune(&tx)? };
        let start = crate::changes::tx_mark(&self.tracker);
        // free bars of strip footings as they lie before the edit
        let strip_bars = crate::rebar::strip_bars(&tx)?;
        let pre = crate::perf::span("model.op.pre");
        let orphans = if derives {
            orphan_dims(&tx)?.then(orphan_measures(&tx)?)
        } else {
            Inv::default()
        };
        if recount && !self.regen.held {
            self.regen.remember(&tx)?;
        }
        crate::phases::begin(&tx)?;
        crate::mep::clash_begin(&tx)?;
        let rec_mark = crate::xlsx_rec::mark(&tx)?;
        let tapers = crate::roof_edge::taper_marks(&tx)?;
        drop(pre);
        let body = crate::perf::span("model.op.body");
        let guarded = self.group_guard.begin(&tx, kind)?;
        let footed = crate::footings::on_host_level(&tx)?;
        let (element, inv) = f(&tx)?;
        let inv = inv.then(stale);
        drop(body);
        let guarded = self.group_guard.body_done(&tx, &self.tracker, start, guarded)?;
        let after_body = crate::changes::tx_mark(&self.tracker);
        let moved = crate::changes::tx_rows(&self.tracker, start, &["col", "beam", "brace", "wall"]);
        let inv = crate::steel_conn::follow_levels(&tx, &moved)?.then(inv);
        let inv = if moved.contains_key("col") || moved.contains_key("wall") {
            crate::footings::follow_host_level(&tx, &footed)?.then(inv)
        } else {
            inv
        };
        // the component of a door or window goes with its opening and stays linked to it
        let wrote = crate::changes::tx_rows(&self.tracker, start, &["opening", "comp"]);
        let inv = crate::opening_comp::after_op(&tx, &wrote, inv)?;
        // whoever wrote an opening: a wall top trimmed below it goes back up
        let inv = crate::roof_auto::sync_openings(&tx, inv, wrote.get("opening").into_iter().flatten().copied(), None)?;
        // roof layers, material conductivity and level elevation change the roof underside and the load-bearing layer;
        // a slab above a wall and a roof cutout (dormer, shaft, lantern) also affect wall tops
        let inv = if matches!(
            kind,
            "level_edit" | "material_add" | "material_edit" | "material_replace" | "host_opening_add" | "host_opening_edit" | "host_opening_delete" | "shaft_add" | "shaft_edit" | "roof_skylight"
                | "roof_ext" | "roof_join"
        ) || kind.starts_with("slab_")
            || kind.starts_with("shell_")
            || kind.starts_with("freeform_")
        {
            let roofs = match kind {
                "shell_add" | "shell_edit" => vec![-element],
                "slab_add" | "slab_slope" | "slab_boundary" => vec![crate::roof_auto::slab_roof(element)],
                // an edited host moves the shells on it: the walls beside them follow at once
                _ if kind.starts_with("freeform_") => tx
                    .prepare_cached("SELECT -id FROM shell_elem WHERE host=?1 AND kind='roof'")?
                    .query_map([element], |r| r.get(0))?
                    .collect::<Result<Vec<i64>, _>>()?,
                _ => vec![],
            };
            crate::roof_auto::sync_batch(&tx, inv, &[], &[], &roofs)?
        } else {
            inv
        };
        let inv = crate::roof_auto::curtains_after_op(&tx, kind, &self.tracker, start, inv)?;
        let passes = crate::perf::span("model.op.passes");
        // railings follow the hosts written so far; those of a deleted host go before the cascades
        let rows = crate::changes::tx_rows(&self.tracker, start, &crate::edge_host::WATCH);
        let inv = crate::edge_host::after_op(&tx, &rows, derives, inv)?;
        let followed = crate::changes::tx_mark(&self.tracker);
        // related distributions and host tags: their snapshots come first (undo runs in order)
        let inv = if derives {
            // relayout first, as before the gating: the cascade sees what it deleted
            let rl = crate::constraints::relayout(&tx)?;
            let casc = if crate::changes::touch_of(&self.tracker).any_deleted() {
                pass_ran();
                crate::annot::cascade(&tx)?
            } else {
                Inv::default()
            };
            rl.then(casc).then(inv)
        } else {
            inv
        };
        let inv = crate::mass::after_op(&tx, kind, inv)?.then(orphans);
        let inv = crate::groups::after_op(&tx, inv)?;
        // outline edges linked to walls follow them in the same step
        let touch = crate::changes::touch_of(&self.tracker);
        let linked = ["wall", "slab_vertex"];
        let written = crate::changes::tx_rows(&self.tracker, start, &linked);
        let mut blocked = vec![];
        let inv = crate::boundary_link::after_op(&tx, &touch, &written, &mut blocked, inv)?;
        self.floor_follow.blocked.extend(blocked);
        // and the hosts the passes above moved: a floor linked to walls, a form, a group copy
        let rows = crate::changes::tx_rows(&self.tracker, followed, &crate::edge_host::WATCH);
        let inv = crate::edge_host::after_op(&tx, &rows, derives, inv)?;
        let inv = crate::roof_edge::taper_follow(&tx, &tapers, inv)?;
        let rows = crate::changes::tx_rows(&self.tracker, start, &["wall", "slab", "roof"]);
        let inv = crate::roof_edge::sweeps_follow(&tx, &rows, inv)?;
        let placed = crate::groups::placed_tables(&tx)?;
        let placed: Vec<&str> = placed.iter().map(String::as_str).collect();
        let rows = crate::changes::tx_rows(&self.tracker, start, &placed);
        let inv = crate::groups::anchors_follow(&tx, kind, &rows, inv)?;
        // the wells of stairs and ramps, once everything that stands over them is in place
        let rows = crate::changes::tx_rows(&self.tracker, start, &crate::stair_well::follow::WATCH);
        let (inv, wells) = crate::stair_well::follow::after_op(&tx, &rows, headroom, inv)?;
        let inv = if wells {
            // a group left without members goes with the well it held
            let inv = crate::groups::after_op(&tx, inv)?;
            crate::roof_auto::sync_batch(&tx, inv, &[], &[], &[])?
        } else {
            inv
        };
        // solid attachments to deleted hosts are removed in the same entry
        let inv = if crate::changes::touch_of(&self.tracker).deleted(&crate::floor_loads::HOST_TABLES) {
            inv.then(crate::floor_loads::prune(&tx)?)
        } else {
            inv
        };
        // only tables this operation deleted from or wrote to can leave dangling rows
        let t = crate::changes::touch_of(&self.tracker);
        let inv = if derives {
            let s = if t.deleted(&["wall", "slab", "roof", "solid"]) || t.touched(&["solid_host"]) {
                { pass_ran(); crate::solids::prune_hosts(&tx)? }
            } else {
                Inv::default()
            };
            let r = if crate::rebar::hosts_changed(&t) {
                { pass_ran(); crate::rebar::prune_hosts(&tx)? }
            } else {
                Inv::default()
            };
            inv.then(s).then(r)
        } else {
            inv
        };
        // connections of deleted components and systems go away in the same entry (undo restores them)
        let inv = if crate::changes::touch_of(&self.tracker).deleted(&["comp", "mep_system", "mep_run"])
            || t.touched(&["mep_port"])
        {
            pass_ran();
            inv.then(crate::mep::prune_ports(&tx)?)
        } else {
            inv
        };
        let inv = if t.deleted(&["comp", "mep_system"]) {
            pass_ran();
            inv.then(crate::mep::prune_circuits(&tx)?)
        } else {
            inv
        };
        // locks of deleted rows go with them (a reused rowid starts unlocked)
        let inv = if t.any_deleted() {
            pass_ran();
            inv.then(crate::groups::prune_locks(&tx)?).then(crate::scope::prune(&tx)?).then(crate::gap_rule::prune(&tx)?).then(crate::view_hidden::prune(&tx)?)
                .then(crate::view_hand::prune(&tx)?).then(crate::value_source::prune(&tx)?)
                .then(crate::depth::prune(&tx)?)
        } else {
            inv
        };
        let inv = if t.any_deleted() { crate::views3d::prune(&tx, inv)? } else { inv };
        // XLSX created-row records of deleted elements: same entry, so undo keeps the pairing;
        // before `settle`, which empties the row journal this reads
        let inv = crate::xlsx_rec::prune(&tx, rec_mark, inv)?;
        // the cascade of phases/parameters of deleted rows and the phase of new elements, in the same entry
        // generations of reused ids, before `phases::settle` empties the row journal
        let inv = crate::gid_gen::settle(&tx, inv, &self.tracker, start)?;
        let inv = crate::phases::settle(&tx, inv)?;
        drop(passes);
        // regeneration overrides (fallback geometry behind hosts) are undone first
        let held = recount
            && self.regen.held
            && !crate::constraints::any_dist(&tx)?;
        let inv = if held {
            // `settle_derived` recomputes once for the rows of every held operation
            self.regen.owed = true;
            crate::regen::mark_owed(&tx)?;
            inv
        } else if recount {
            let _r = crate::perf::span("model.op.regen");
            crate::regen::logged(&tx, &self.tracker, &mut self.regen)?.then(inv)
        } else {
            inv
        };
        let _fin = crate::perf::span("model.op.log_commit");
        let inv = if recount && !held { self.regen.with_old(&tx, inv)? } else { inv };
        let inv = crate::rebar::strips_after(&tx, strip_bars)?.then(inv);
        // clash pairs of deleted elements (status, comment) follow the elements themselves
        let mut inv = crate::mep::clash_gone(&tx, inv)?;
        self.group_guard.passes_done(&tx, &self.tracker, after_body, guarded)?;
        // a known file read again leaves most rows as they were, and their images were most of the note
        if kind == "wall_import_ifc" {
            inv.drop_unchanged(&tx)?;
        }
        let meta = Meta {
            name: None,
            old: None,
            new: None,
        };
        log(&tx, kind, element, meta, &inv)?;
        crate::regen::seal(&tx, &self.regen, recount && !held)?;
        if ddc_geom::cancel::before_commit() {
            drop(tx);
            return Err(self.gave_up());
        }
        tx.commit()?;
        self.depth_swept = true;
        if recount {
            self.regen.promote(self.change_head());
        }
        self.adopt_struct();
        Ok(())
    }

    /// A batch operation over `d_*`: any number of inserts = one journal entry and one undo.
    /// The inverse command deletes rows with rowid above the previous maximum of each table.
    /// Edits of existing rows inside a batch are not rolled back: a batch only adds.
    pub fn batch<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&Connection) -> Result<T, Error>,
    ) -> Result<T, Error> {
        const TABLES: [&str; 11] = [
            "d_layer",
            "d_ltype",
            "d_block",
            "d_line",
            "d_polyline",
            "d_arc",
            "d_text",
            "d_insert",
            "d_vertex",
            "d_attdef",
            "d_attr",
        ];
        self.batch_in(kind, &TABLES, |db, _| f(db))
    }

    /// A batch over levels, wall and slab types, walls, openings, slabs, rooms, meshes, external references and properties (BIM import): one undo,
    /// quantities are recomputed in the same transaction. `kind` starts with "wall".
    pub fn batch_walls<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&Connection) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.batch_walls_edit(kind, |db, _| f(db))
    }

    /// Like [`Self::batch_walls`], but edits of existing rows are undoable too: before UPDATE/DELETE
    /// the caller saves the rows via [`Snapshots::save`].
    pub fn batch_walls_edit<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&Connection, &mut Snapshots) -> Result<T, Error>,
    ) -> Result<T, Error> {
        // regeneration is keyed by `derives(kind)` (1ee6bbdb), so any deriving prefix
        // (roof re-import, slab, ...) keeps quantities fresh in the same transaction
        if !crate::derives(kind) {
            return Err(Error::Invalid(
                "wall batch kind must start with 'wall' or another deriving prefix".into(),
            ));
        }
        const TABLES: [&str; 31] = [
            "level",
            "wall_type",
            "wall_type_layer",
            "wall",
            "opening",
            "slab_type",
            "slab_type_layer",
            "slab",
            "slab_vertex",
            "room",
            "room_sep",
            "mesh",
            "ext_ref",
            "prop",
            "curtain_wall",
            "curtain_panel",
            "grid",
            "ref_plane",
            "comp_family",
            "comp_type",
            "comp",
            "member_type",
            "col",
            "beam",
            "roof",
            "roof_vertex",
            "mep_system",
            "mep_run",
            "ceiling",
            "ceiling_vertex",
            "solid",
        ];
        self.batch_in(kind, &TABLES, f)
    }

    pub(crate) fn batch_in<T>(
        &mut self,
        kind: &str,
        tables: &[&str],
        f: impl FnOnce(&Connection, &mut Snapshots) -> Result<T, Error>,
    ) -> Result<T, Error> {
        // rowid grows monotonically even for tables with a composite key, so a per-table watermark
        // also undoes children added to already existing parents.
        let mut gaps = crate::gap_rule::GapCopy::default();
        let out = self.op(kind, |db| {
            let mut before = vec![];
            for t in tables {
                before.push(db.query_row(
                    &format!("SELECT COALESCE(MAX(rowid),0) FROM {t}"),
                    [],
                    |r| r.get::<_, i64>(0),
                )?);
            }
            let mut snaps = Snapshots::with_marks(
                tables.iter().map(|t| t.to_string()).zip(before.iter().copied()).collect(),
            );
            let out = f(db, &mut snaps)?;
            gaps = std::mem::take(&mut snaps.5);
            let mut inv = Inv::default();
            for (t, max) in tables.iter().zip(before).rev() {
                // a table the batch added no rows to needs no watermark: with dozens of
                // tables the journal row would outgrow the edit itself
                let now: i64 = db.query_row(
                    &format!("SELECT COALESCE(MAX(rowid),0) FROM {t}"),
                    [],
                    |r| r.get(0),
                )?;
                if now <= max {
                    continue;
                }
                inv = inv.sql(
                    &format!("DELETE FROM {t} WHERE rowid>?1"),
                    vec![Value::Integer(max)],
                );
            }
            Ok((out, 0, inv.then(snaps.close(db)?)))
        })?;
        if !gaps.is_empty() {
            self.gap_copy = gaps;
        }
        Ok(out)
    }

    /// Operations from here on write their rows but leave the recompute of derived tables
    /// (joins, rooms, quantities) to [`Self::settle_derived`]: a long run of operations then
    /// recomputes each neighbourhood once instead of once per operation. Undo still recomputes.
    pub fn hold_derived(&mut self) {
        if !self.regen.held {
            let top = self.db.query_row("SELECT COALESCE(MAX(seq), 0) FROM op", [], |r| r.get(0));
            self.regen.held_after = top.ok();
        }
        self.regen.held = true;
    }

    /// Ends [`Self::hold_derived`]: one recompute for the rows of every held operation, logged
    /// as one more journal record (its undo commands run first, as an operation's own recompute
    /// does). The derived tables end as they would have op by op. Nothing held: no record.
    pub fn settle_derived(&mut self) -> Result<(), Error> {
        self.regen.held = false;
        let held_after = self.regen.held_after.take();
        if !std::mem::take(&mut self.regen.owed) {
            return Ok(());
        }
        self.settle_in(false, held_after)
    }

    /// Under a hold, for a step that reads derived tables: the owed recompute now, the hold
    /// goes on. Nothing owed: nothing runs.
    pub fn settle_owed(&mut self) -> Result<(), Error> {
        if !self.regen.held || !self.regen.owed {
            return Ok(());
        }
        let settled = self.settle_derived();
        self.hold_derived();
        settled
    }

    /// `quiet`: for a file whose last session ended between held operations and their
    /// recompute. The undo commands join the last operation's record, so the undo steps stay.
    pub(crate) fn settle_in(&mut self, quiet: bool, held_after: Option<i64>) -> Result<(), Error> {
        let _s = crate::perf::span("model.settle_derived");
        crate::struct_ext::clear_stash();
        let res = (|| -> Result<(), Error> {
            let tx = scope(&mut self.db)?;
            // dimension geometry is still as before the held operations: undo brings it back
            let orphans = orphan_dims(&tx)?.then(orphan_measures(&tx)?);
            if !quiet {
                self.regen.remember(&tx)?;
            }
            let strip_bars = crate::rebar::strip_bars(&tx)?;
            let inv = crate::regen::logged(&tx, &self.tracker, &mut self.regen)?.then(orphans);
            let inv = crate::rebar::strips_after(&tx, strip_bars)?.then(inv);
            if quiet {
                join_top(&tx, &inv)?;
                crate::regen::seal(&tx, &self.regen, true)?;
                if ddc_geom::cancel::before_commit() {
                    return Err(Error::Cancelled);
                }
                tx.commit()?;
                return Ok(());
            }
            let meta = Meta {
                name: None,
                old: None,
                new: None,
            };
            let marked = self.regen.has_snapshot();
            let mut inv = self.regen.with_old(&tx, inv)?;
            if let (true, Some(seq)) = (marked, held_after) {
                inv = crate::old_figures::held_note(inv, seq);
            }
            log(&tx, SETTLE_KIND, 0, meta, &inv)?;
            crate::regen::seal(&tx, &self.regen, true)?;
            if ddc_geom::cancel::before_commit() {
                return Err(Error::Cancelled);
            }
            tx.commit()?;
            Ok(())
        })();
        if res.is_err() {
            // the rows stay: the next recompute is a full one
            self.forget_built();
            return res;
        }
        self.regen.promote(self.change_head());
        self.adopt_struct();
        Ok(())
    }

    /// `f` with the derived tables recomputed once at its end ([`Self::hold_derived`]); also
    /// after an error or a panic in `f`, so they never stay behind the rows it wrote.
    pub fn with_derived_held<T>(
        &mut self,
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.regen.held {
            // the outer hold settles
            return f(self);
        }
        self.hold_derived();
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut *self)));
        let settled = self.settle_derived();
        match run {
            Ok(Ok(v)) => settled.map(|()| v),
            Ok(Err(e)) => Err(e),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    /// Tables the last [`Self::undo`] kept instead of dropping (name, rows): rows written
    /// after the Add that created them. Taken once; empty when every created table went.
    pub fn undo_kept(&self) -> Vec<(String, i64)> {
        take_kept()
    }

    /// After an undo down to step `seq` that put old figures back: nothing is computed till the
    /// next step.
    fn kept_old(&mut self, seq: i64) {
        let opened = Some(self.change_head());
        self.regen = self.regen.old_again(opened, seq);
        self.adopt_struct();
    }

    pub fn undo(&mut self) -> Result<(), Error> {
        let _s = crate::perf::span("model.undo");
        self.depth_swept = false;
        self.cold_index()?;
        let tx = scope(&mut self.db)?;
        let (seq, inv, kind): (i64, String, String) = tx
            .query_row(
                "SELECT seq, inv, kind FROM op ORDER BY seq DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Error::NothingToUndo,
                e => e.into(),
            })?;
        // only this step's notes: a failed earlier undo rolled its own back
        take_kept();
        let mark = crate::changes::tx_mark(&self.tracker);
        run_inv_counted(&tx, &inv, Some(&*self.tracker), true)?;
        tx.execute("DELETE FROM op WHERE seq=?1", [seq])?;
        crate::ai_audit::note_undo(&tx, seq)?;
        crate::struct_ext::clear_stash();
        if crate::old_figures::replaced_old(&inv) {
            crate::regen::set_stamp(&tx, 0)?;
            tx.commit()?;
            self.kept_old(seq);
            return Ok(());
        }
        if self.regen.has_old() {
            crate::regen::set_stamp(&tx, 0)?;
            if keeps_figures(&self.tracker, &kind, mark) {
                tx.commit()?;
                self.adopt_struct();
                return Ok(());
            }
            // all of it and said, also while the check runs: never old and new figures mixed
            self.regen = crate::regen::Index::old_at(None);
        }
        crate::walls::LENIENT.with(|l| l.set(true));
        let regen = crate::regen::logged(&tx, &self.tracker, &mut self.regen);
        crate::walls::LENIENT.with(|l| l.set(false));
        regen?;
        crate::regen::seal(&tx, &self.regen, true)?;
        if ddc_geom::cancel::before_commit() {
            drop(tx);
            return Err(self.gave_up());
        }
        tx.commit()?;
        self.regen.promote(self.change_head());
        self.adopt_struct();
        Ok(())
    }

    /// Undoes every entry newer than `seq` in one transaction with one recompute at the end:
    /// a rollback of n entries costs one regeneration, not n.
    pub(crate) fn undo_to(&mut self, seq: i64) -> Result<usize, Error> {
        let _s = crate::perf::span("model.undo_to");
        ddc_geom::cancel::shielded(|| self.undo_to_now(seq))
    }

    fn undo_to_now(&mut self, seq: i64) -> Result<usize, Error> {
        self.depth_swept = false;
        self.cold_index()?;
        let tx = scope(&mut self.db)?;
        let mut n = 0;
        // `restored`: a step brought old figures back; `dirty`: one older than that computed
        let (mut restored, mut dirty) = (false, false);
        let (mut held_after, mut last) = (None, seq);
        loop {
            let top = tx.query_row(
                "SELECT seq, inv, kind FROM op WHERE seq>?1 ORDER BY seq DESC LIMIT 1",
                [seq],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            );
            let (s, inv, kind) = match top {
                Ok(t) => t,
                Err(rusqlite::Error::QueryReturnedNoRows) => break,
                Err(e) => return Err(e.into()),
            };
            take_kept();
            let mark = crate::changes::tx_mark(&self.tracker);
            run_inv(&tx, &inv, Some(&*self.tracker))?;
            tx.execute("DELETE FROM op WHERE seq=?1", [s])?;
            crate::ai_audit::note_undo(&tx, s)?;
            last = s;
            if crate::old_figures::replaced_old(&inv) {
                (restored, dirty) = (true, false);
                held_after = crate::old_figures::held_after(&inv);
            } else {
                dirty |= !(held_after.is_some_and(|h| s > h) || keeps_figures(&self.tracker, &kind, mark));
            }
            n += 1;
        }
        if n == 0 {
            return Ok(0);
        }
        crate::struct_ext::clear_stash();
        if !dirty && (restored || self.regen.has_old()) {
            crate::regen::set_stamp(&tx, 0)?;
            tx.commit()?;
            if restored {
                self.kept_old(last);
            } else {
                self.adopt_struct();
            }
            return Ok(n);
        }
        if restored || self.regen.has_old() {
            // some step here may have changed what figures are made of: all of it again
            crate::regen::set_stamp(&tx, 0)?;
            self.regen = crate::regen::Index::old_at(None);
        }
        crate::walls::LENIENT.with(|l| l.set(true));
        let regen = crate::regen::logged(&tx, &self.tracker, &mut self.regen);
        crate::walls::LENIENT.with(|l| l.set(false));
        regen?;
        crate::regen::seal(&tx, &self.regen, true)?;
        tx.commit()?;
        self.regen.promote(self.change_head());
        self.adopt_struct();
        Ok(n)
    }
}

/// Taking back a step of `kind` leaves old figures right: listed, and it wrote no row since
/// `mark` that a recompute reads (merged steps carry the kind of one of them).
fn keeps_figures(tracker: &std::sync::Mutex<crate::changes::Tracker>, kind: &str, mark: Option<(u64, usize)>) -> bool {
    crate::old_figures::KEEPS.contains(&kind)
        && mark.is_some_and(|m| crate::changes::quiet_since(tracker, m, crate::regen::unread))
}

/// Puts `inv` before the undo commands of the last operation.
fn join_top(db: &Connection, inv: &Inv) -> Result<(), Error> {
    let top: Option<(i64, String)> = db
        .query_row("SELECT seq, inv FROM op ORDER BY seq DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (Some((seq, old)), false) = (top, inv.is_empty()) else { return Ok(()) };
    if let (J::Array(mut a), J::Array(b)) = (serde_json::from_str::<J>(&inv.encode())?, serde_json::from_str::<J>(&old)?) {
        a.extend(b);
        db.execute("UPDATE op SET inv=?2 WHERE seq=?1", rusqlite::params![seq, J::Array(a).to_string()])?;
    }
    Ok(())
}

/// Executes the inverse commands of one journal entry.
/// `tracker`: the session's change record; with it an Add's undo keeps rows written after the
/// Add outside undo steps ([`crate::stage::drop_added`]).
pub(crate) fn run_inv(
    db: &Connection,
    inv: &str,
    tracker: Option<&std::sync::Mutex<crate::changes::Tracker>>,
) -> Result<(), Error> {
    run_inv_counted(db, inv, tracker, false)
}

/// `counted`: an undo the user waits for tells how far it is and stops on a cancel; a rollback
/// never does.
fn run_inv_counted(
    db: &Connection,
    inv: &str,
    tracker: Option<&std::sync::Mutex<crate::changes::Tracker>>,
    counted: bool,
) -> Result<(), Error> {
    let J::Array(stmts) = serde_json::from_str::<J>(inv)? else {
        return Err(Error::Invalid("bad op log".into()));
    };
    for (k, s) in stmts.iter().enumerate() {
        if counted {
            crate::tick::step("undo", k, stmts.len())?;
        }
        let sql = s[0].as_str().unwrap_or_default();
        let args: Vec<Value> = s[1]
            .as_array()
            .map_or(vec![], |a| a.iter().map(from_json).collect());
        if sql == crate::meshes::MESH_XF {
            crate::meshes::undo_xf(db, &args)?;
            continue;
        }
        if sql == crate::stage::DROP_ADDED {
            crate::stage::drop_added(db, &args, tracker)?;
            continue;
        }
        if sql == DROP_IF_EMPTY {
            drop_if_empty(db, &args)?;
            continue;
        }
        inv_sql_allowed(sql)?;
        db.execute(sql, params_from_iter(args.iter()))?;
    }
    Ok(())
}

/// The op log comes from the file, so a crafted file chooses this SQL. Only one plain row
/// edit may run: ATTACH or VACUUM INTO would write any file on disk.
pub(crate) fn inv_sql_allowed(sql: &str) -> Result<(), Error> {
    if crate::sql_guard::is_row_edit(sql) {
        Ok(())
    } else {
        let head: String = sql.trim().chars().take(40).collect();
        Err(Error::Corrupt(format!("op log holds a statement that is not a row edit: {head}")))
    }
}

/// Replays the steps of a journal entry that write one of `tables` on a copy of them; false when
/// one of them needs more than these tables.
pub(crate) fn replay_some(db: &Connection, inv: &str, tables: &[&str]) -> Result<bool, Error> {
    let J::Array(stmts) = serde_json::from_str::<J>(inv)? else {
        return Ok(false);
    };
    for s in &stmts {
        let sql = s[0].as_str().unwrap_or_default();
        let args: Vec<Value> = s[1].as_array().map_or(vec![], |a| a.iter().map(from_json).collect());
        if sql.starts_with('@') {
            if args.iter().any(|a| matches!(a, Value::Text(t) if tables.contains(&t.as_str()))) {
                return Ok(false);
            }
            continue;
        }
        let mut words = sql.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| !w.is_empty());
        let verbs = ["INSERT", "OR", "REPLACE", "IGNORE", "INTO", "DELETE", "FROM", "UPDATE", "main"];
        if !words.find(|w| !verbs.contains(w)).is_some_and(|t| tables.contains(&t)) {
            continue;
        }
        if inv_sql_allowed(sql).is_err() || db.execute(sql, params_from_iter(args.iter())).is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Rolls the file's journal back to entry `to` (it is kept, inclusive) without recomputing derived data:
/// the file copy becomes the state at that history point (the merge base).
pub(crate) fn rewind(db: &mut Connection, to: i64) -> Result<(), Error> {
    let tx = db.transaction()?;
    let rows: Vec<String> = tx
        .prepare("SELECT inv FROM op WHERE seq>?1 ORDER BY seq DESC")?
        .query_map([to], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for inv in &rows {
        run_inv(&tx, inv, None)?;
    }
    tx.execute("DELETE FROM op WHERE seq>?1", [to])?;
    tx.commit()?;
    take_kept();
    Ok(())
}

/// The journal operations after `before` are merged into one (`kind`): undo runs their inverse
/// commands from last to first.
pub(crate) fn merge_ops(db: &mut Connection, kind: &str, before: i64) -> Result<(), Error> {
    let _s = crate::perf::span("model.merge_ops");
    let tx = scope(db)?;
    type Row = (i64, String, Option<String>, Option<String>, Option<String>, Value);
    let rows: Vec<Row> = tx
        .prepare(
            "SELECT element, inv, actor, title, why, src FROM op WHERE seq>?1 ORDER BY seq DESC",
        )?
        .query_map([before], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })?
        .collect::<Result<_, _>>()?;
    if rows.len() < 2 {
        return Ok(());
    }
    let sealed = crate::regen::is_sealed(&tx)?;
    let mut all = vec![];
    for r in &rows {
        if let J::Array(mut a) = serde_json::from_str::<J>(&r.1)? {
            all.append(&mut a);
        }
    }
    let element = rows.last().map_or(0, |r| r.0);
    // provenance survives the merge: the newest row with an envelope, else the newest actor
    let keep = rows
        .iter()
        .find(|r| !matches!(r.5, Value::Null))
        .or_else(|| rows.iter().find(|r| r.2.is_some()));
    let (actor, title, why, src) = match keep {
        Some(r) => (r.2.clone(), r.3.clone(), r.4.clone(), r.5.clone()),
        None => (None, None, None, Value::Null),
    };
    let actor = actor.unwrap_or_else(|| crate::journal::USER.to_owned());
    tx.execute("DELETE FROM op WHERE seq>?1", [before])?;
    tx.execute(
        &format!("INSERT INTO op(element, kind, inv, actor, title, why, src, ts, stamp) VALUES (?1,?2,?3,?4,?5,?6,?7,ddc_now({}),random())", crate::clock::NEXT_SEQ),
        rusqlite::params![element, kind, J::Array(all).to_string(), actor, title, why, src],
    )?;
    if sealed {
        crate::regen::reseal(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod gating_tests {
    use super::PASSES;
    use crate::walls::{LayerSpec, WallSpec};
    use crate::Model;

    fn passes() -> u32 {
        PASSES.with(|c| c.get())
    }

    #[test]
    fn moving_a_wall_skips_prune_passes_deleting_runs_them() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "one",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.3,
                }],
            )
            .unwrap();
        let mut ids = vec![];
        for i in 0..200 {
            let y = i as f64 * 5.0;
            ids.push(
                m.add_wall(&WallSpec {
                    a: (0., y),
                    b: (4., y),
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: t,
                    offset0: None,
                })
                .unwrap(),
            );
        }
        let p0 = passes();
        m.set_wall_axis(ids[0], (0., 0.), (6., 0.)).unwrap();
        assert_eq!(passes(), p0, "a move deletes nothing: no prune pass runs");
        m.delete_wall(ids[1]).unwrap();
        assert!(passes() > p0, "a delete runs the passes");
    }
}

#[cfg(test)]
mod snapshot_mark_tests {
    use crate::Model;
    use rusqlite::types::Value;

    #[test]
    fn value_inserted_then_updated_in_one_batch_is_gone_after_undo() {
        let mut m = Model::open(":memory:").unwrap();
        m.batch_walls_edit("wall_snap_test", |db, s| {
            s.watermark(db, "pparam")?;
            db.execute(
                "INSERT INTO pparam(name, ptype, per_type, unit, grp) VALUES ('P','text',0,'','')",
                [],
            )?;
            let slot = (db.last_insert_rowid(), "wall".to_string(), 7);
            crate::source::write_uparam(db, s, &slot, &Value::Text("a".into()))?;
            crate::source::write_uparam(db, s, &slot, &Value::Text("b".into()))?;
            // prop is a batch table: a row inserted and then snapshotted by ref
            db.execute(
                "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',7,'k','a','')",
                [],
            )?;
            s.save(db, "prop", "ref", 7)?;
            db.execute("UPDATE prop SET value='b' WHERE ref=7", [])?;
            Ok(())
        })
        .unwrap();
        m.undo().unwrap();
        let n = |sql: &str| -> i64 { m.db.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(n("SELECT count(*) FROM pparam_val"), 0);
        assert_eq!(n("SELECT count(*) FROM pparam"), 0);
        assert_eq!(n("SELECT count(*) FROM prop WHERE ref=7"), 0);
    }
}

#[cfg(test)]
mod unchanged_note_tests {
    use crate::Model;

    /// A known file read again: the note keeps the rows that changed and no others, and undo
    /// still puts the changed ones back.
    #[test]
    fn a_reimport_notes_no_row_that_came_out_unchanged() {
        let mut m = Model::open(":memory:").unwrap();
        m.batch_walls("wall_seed_test", |db| {
            for (r, v) in [(7, "stays as it was"), (8, "before the file")] {
                db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',?1,'k',?2,'')", rusqlite::params![r, v])?;
            }
            Ok(())
        })
        .unwrap();
        m.batch_walls_edit("wall_import_ifc", |db, s| {
            for r in [7, 8] {
                s.save(db, "prop", "ref", r)?;
            }
            db.execute("UPDATE prop SET value=value WHERE ref=7", [])?;
            db.execute("UPDATE prop SET value='after the file' WHERE ref=8", [])?;
            Ok(())
        })
        .unwrap();
        let note: String = m.db.query_row("SELECT inv FROM op ORDER BY seq DESC LIMIT 1", [], |r| r.get(0)).unwrap();
        assert!(note.contains("before the file"), "{note}");
        assert!(!note.contains("stays as it was"), "{note}");
        m.undo().unwrap();
        let value = |r: i64| -> String { m.db.query_row("SELECT value FROM prop WHERE ref=?1", [r], |x| x.get(0)).unwrap() };
        assert_eq!((value(7), value(8)), ("stays as it was".into(), "before the file".into()));
    }

    /// The re-read hangs a door on a wall an agent's step made and leaves the wall itself as it
    /// was: taking that step back alone must still refuse, and the door keeps its wall.
    #[test]
    fn a_wall_a_reread_hung_a_door_on_is_not_reverted_from_under_it() {
        use crate::{LayerSpec, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let agent = crate::Provenance::by(ddc_ops::Actor::Agent { name: "agent".into() }, "A wall");
        let spec = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let (wall, seq) = m.atomic_with("wall_ai_plan", &agent, |m| m.add_wall(&spec)).unwrap();
        m.batch_walls_edit("wall_import_ifc", |db, s| {
            s.save(db, "wall", "id", wall)?;
            db.execute("INSERT INTO opening(wall,along,width,sill,height,kind) VALUES (?1,2.0,0.9,0.0,2.1,'door')", [wall])?;
            Ok(())
        })
        .unwrap();
        assert_ne!(m.revert_check(seq).unwrap(), crate::RevertCheck::Ready);
        assert!(m.revert_ai(&[seq]).is_err());
        let n: i64 = m.db.query_row("SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "the door and its wall stay");
    }

    /// An unchanged row that another command of the note deletes first still needs its restore.
    #[test]
    fn a_restore_after_a_delete_of_its_row_stays() {
        let mut m = Model::open(":memory:").unwrap();
        m.batch_walls("wall_seed_test", |db| {
            db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',7,'k','kept','')", [])?;
            Ok(())
        })
        .unwrap();
        m.batch_walls_edit("wall_import_ifc", |db, s| {
            s.push(super::Inv::default().sql("DELETE FROM prop WHERE ref=?1", vec![rusqlite::types::Value::Integer(7)]));
            s.save(db, "prop", "ref", 7)?;
            Ok(())
        })
        .unwrap();
        m.undo().unwrap();
        let n: i64 = m.db.query_row("SELECT count(*) FROM prop WHERE ref=7 AND value='kept'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }
}

#[cfg(test)]
mod note_cost_tests {
    use super::{log, merge_ops, Inv, Meta};
    use crate::Model;
    use rusqlite::types::Value;

    /// A step's row is written once, with a stamp of its own, and is the row the trigger made.
    #[test]
    fn a_step_is_written_once_and_stamped_as_by_the_trigger() {
        let mut m = Model::open(":memory:").unwrap();
        let n = |m: &Model, q: &str| -> i64 { m.db.query_row(q, [], |r| r.get(0)).unwrap() };
        let changes = |m: &Model| n(m, "SELECT total_changes()");
        let start = n(&m, "SELECT coalesce(max(seq),0) FROM op");
        let inv = |k: i64| Inv::default().sql("DELETE FROM level WHERE id=?1", vec![Value::Integer(k)]);
        let meta = || Meta { name: Some("n"), old: Some(1.0), new: Some(2.0) };

        let was = changes(&m);
        log(&m.db, "wall_a", 7, meta(), &inv(1)).unwrap();
        assert_eq!(changes(&m) - was, 1, "one write for a step");
        // the insert without a stamp, as any other writer makes it
        const PLAIN: &str = "INSERT INTO op(element,kind,name,old,new,inv,actor,ts) \
             SELECT element,kind,name,old,new,inv,actor,ts FROM op ORDER BY seq DESC LIMIT 1";
        let was = changes(&m);
        m.db.execute(PLAIN, []).unwrap();
        assert_eq!(changes(&m) - was, 2, "the trigger still stamps other writers");
        let alike = |m: &Model| {
            n(m, "SELECT count(DISTINCT quote(element)||quote(kind)||quote(name)||quote(old)||quote(new)||quote(inv)||quote(actor)||quote(title)||quote(why)||quote(src)) \
                  FROM (SELECT * FROM op ORDER BY seq DESC LIMIT 2)")
        };
        assert_eq!(alike(&m), 1);

        let was = changes(&m);
        merge_ops(&mut m.db, "wall_m", start).unwrap();
        assert_eq!(changes(&m) - was, 3, "two steps go, one comes");
        assert_eq!(n(&m, "SELECT count(*) FROM op") - start, 1);
        m.db.execute(PLAIN, []).unwrap();
        assert_eq!(alike(&m), 1);

        // merged with a later step, the merged row gets a new stamp
        let old = n(&m, "SELECT stamp FROM op ORDER BY seq DESC LIMIT 1");
        log(&m.db, "wall_b", 8, meta(), &inv(2)).unwrap();
        merge_ops(&mut m.db, "wall_m", start).unwrap();
        assert_ne!(n(&m, "SELECT stamp FROM op ORDER BY seq DESC LIMIT 1"), old);
        for _ in 0..20 {
            log(&m.db, "wall_c", 9, meta(), &inv(3)).unwrap();
        }
        assert_eq!(n(&m, "SELECT count(*) FROM op WHERE typeof(stamp)<>'integer'"), 0);
        assert_eq!(n(&m, "SELECT count(*)-count(DISTINCT stamp) FROM op"), 0);
    }
}

#[cfg(test)]
mod sec_undo_tests {
    use super::inv_sql_allowed;
    use crate::{Error, Model};

    #[test]
    fn sec_inv_sql_allows_row_edits_only() {
        for ok in [
            "DELETE FROM wall WHERE id=?1",
            "  insert or replace into prop(rowid, kind) VALUES (?1,?2);",
            "UPDATE level SET elevation=?2 WHERE id=?1",
            "REPLACE INTO prop(kind) VALUES (?1)",
            "UPDATE prop SET v='a; b' WHERE id=?1",
        ] {
            assert!(inv_sql_allowed(ok).is_ok(), "{ok}");
        }
        for bad in [
            "ATTACH DATABASE 'x.bat' AS z",
            "attach 'x' as z",
            "AtTaCh 'x' AS z",
            "UPDATE prop SET v='a' WHERE id=?1; AtTaCh 'x' AS z",
            "WITH g AS (SELECT 1) DELETE FROM wall",
            "VACUUM INTO 'x.db'",
            "PRAGMA writable_schema=ON",
            "DETACH z",
            "/* c */ ATTACH 'x' AS z",
            "DELETE FROM wall; ATTACH 'x' AS z",
            "CREATE TABLE z.t(a)",
            "DROP TABLE wall",
            "SELECT 1",
            "DELETE",
            "",
        ] {
            assert!(inv_sql_allowed(bad).is_err(), "{bad}");
        }
    }

    /// Three rows, the middle one deleted. The batch deletes the last and writes one anew: it gets
    /// the free id 2, below the mark, and the table ends no higher than it was.
    #[test]
    fn a_row_a_batch_puts_on_a_free_id_goes_with_the_undo() {
        const NEW: &str = "INSERT INTO room_sep(level,ax,ay,bx,by) VALUES (1,?1,0,1,1)";
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        for k in 1..=3 {
            m.db.execute(NEW, [k as f64]).unwrap();
            m.db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',?1,'a',1,'')", [k]).unwrap();
        }
        m.db.execute_batch("DELETE FROM room_sep WHERE id=2; DELETE FROM prop WHERE ref=2").unwrap();
        let all = |m: &Model| -> Vec<(i64, f64)> {
            let mut st = m
                .db
                .prepare("SELECT id, ax FROM room_sep UNION ALL SELECT 100+rowid, ref FROM prop WHERE kind='wall' ORDER BY 1")
                .unwrap();
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap();
            v
        };
        let before = all(&m);
        m.batch_walls_edit("wall_import_test", |db, s| {
            s.track_free_ids(db)?;
            s.save(db, "room_sep", "id", 3)?;
            s.save(db, "prop", "ref", 3)?;
            db.execute_batch("DELETE FROM room_sep WHERE id=3; DELETE FROM prop WHERE ref=3")?;
            db.execute(NEW, [9.0])?;
            db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',9,'a',1,'')", [])?;
            // neither may be kept as a row of before
            s.save(db, "room_sep", "level", 1)?;
            s.save(db, "prop", "ref", 9)
        })
        .unwrap();
        assert_eq!(all(&m), [(1, 1.0), (2, 9.0), (101, 1.0), (102, 9.0)]);
        m.undo().unwrap();
        assert_eq!(all(&m), before);
    }

    /// A row edited since on such an id keeps the older batch from being reverted alone.
    #[test]
    fn a_row_on_a_free_id_edited_since_holds_the_batch() {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        m.db.execute_batch(
            "INSERT INTO room_sep(id,level,ax,ay,bx,by) VALUES (1,1,1,0,1,1),(3,1,3,0,1,1);",
        )
        .unwrap();
        m.batch_walls_edit("wall_import_test", |db, s| {
            s.track_free_ids(db)?;
            db.execute("INSERT INTO room_sep(id,level,ax,ay,bx,by) VALUES (2,1,9,0,1,1)", [])?;
            Ok(())
        })
        .unwrap();
        let step: i64 = m.db.query_row("SELECT max(seq) FROM op", [], |r| r.get(0)).unwrap();
        m.batch_walls_edit("wall_edit_test", |db, s| {
            s.save(db, "room_sep", "id", 2)?;
            db.execute("UPDATE room_sep SET ax=5 WHERE id=2", [])?;
            Ok(())
        })
        .unwrap();
        let held = m.revert_check(step).unwrap();
        assert_eq!(held, crate::op_revert::RevertCheck::Conflict("room_sep".into()));
        assert!(m.revert_op(step).is_err());
        let ax: f64 = m.db.query_row("SELECT ax FROM room_sep WHERE id=2", [], |r| r.get(0)).unwrap();
        assert_eq!(ax, 5.0);
    }

    /// The import gives up row 5 and writes one on the free id 2; what is drawn next gets id 3.
    fn drawn_after_an_import() -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        m.db.execute_batch(
            "INSERT INTO room_sep(id,level,ax,ay,bx,by) VALUES (1,1,1,0,1,1),(5,1,5,0,1,1);",
        )
        .unwrap();
        m.batch_walls_edit("wall_import_test", |db, s| {
            s.track_free_ids(db)?;
            s.save(db, "room_sep", "id", 5)?;
            db.execute("DELETE FROM room_sep WHERE id=5", [])?;
            db.execute("INSERT INTO room_sep(level,ax,ay,bx,by) VALUES (1,9,0,1,1)", [])?;
            Ok(())
        })
        .unwrap();
        let step = m.db.query_row("SELECT max(seq) FROM op", [], |r| r.get(0)).unwrap();
        (m, step)
    }

    fn draw(m: &mut Model, x: f64) {
        m.batch_walls_edit("wall_draw_test", |db, _| {
            db.execute("INSERT INTO room_sep(level,ax,ay,bx,by) VALUES (1,?1,0,1,1)", [x])?;
            Ok(())
        })
        .unwrap();
    }

    fn seps(m: &Model) -> Vec<(i64, f64)> {
        let mut st = m.db.prepare("SELECT id, ax FROM room_sep ORDER BY id").unwrap();
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap();
        v
    }

    #[test]
    fn a_row_drawn_later_on_a_free_id_stays_when_the_import_alone_is_reverted() {
        let (mut m, step) = drawn_after_an_import();
        draw(&mut m, 7.0);
        assert_eq!(seps(&m), [(1, 1.0), (2, 9.0), (3, 7.0)]);
        m.revert_op(step).unwrap();
        assert_eq!(seps(&m), [(1, 1.0), (3, 7.0), (5, 5.0)]);
    }

    /// The imported row is deleted here and what is drawn next takes its id.
    #[test]
    fn a_row_drawn_in_place_of_an_imported_one_holds_the_import() {
        let (mut m, step) = drawn_after_an_import();
        m.batch_walls_edit("wall_delete_test", |db, s| {
            s.save(db, "room_sep", "id", 2)?;
            db.execute("DELETE FROM room_sep WHERE id=2", [])?;
            Ok(())
        })
        .unwrap();
        draw(&mut m, 7.0);
        assert_eq!(seps(&m), [(1, 1.0), (2, 7.0)]);
        let e = m.revert_op(step).unwrap_err().to_string();
        assert!(e.contains("revert refused"), "{e}");
        assert_eq!(seps(&m), [(1, 1.0), (2, 7.0)]);
    }

    /// A crafted file whose op log attaches a new database must not write that file on undo.
    #[test]
    fn sec_undo_of_a_crafted_op_log_writes_no_file() {
        let dir = std::env::temp_dir().join(format!("ddc-sec-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("dropped.bat");
        let _ = std::fs::remove_file(&target);
        let mut m = Model::open(":memory:").unwrap();
        let path = target.to_string_lossy().replace('\'', "''");
        let inv = serde_json::json!([
            [format!("ATTACH DATABASE '{path}' AS z"), []],
            ["CREATE TABLE z.t(a)", []],
            ["INSERT INTO z.t VALUES ('payload')", []]
        ])
        .to_string();
        m.sql()
            .execute("INSERT INTO op(element, kind, inv) VALUES (0, 'set', ?1)", [&inv])
            .unwrap();
        let r = m.undo();
        assert!(matches!(r, Err(Error::Corrupt(_))), "{r:?}");
        assert!(!target.exists(), "undo wrote {}", target.display());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
