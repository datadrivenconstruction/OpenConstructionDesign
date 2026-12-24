// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edits of a live session as changed table rows. Temporary triggers note every row a transaction
//! touches, whatever wrote it (tool, command, assistant, undo, redo), with the row as it was; a
//! rollback takes the notes back too. Derived tables do not travel: the receiver recomputes them.
//!
//! New elements get numbers no other participant gives out. Numbers go in blocks of [`BLOCK`]; the
//! blocks whose place modulo [`BLOCK`] is `slot` belong to participant `slot`. Inside its block a
//! participant counts up by one, as SQLite does; when the highest row is someone else's it goes on
//! in its next free block. One range per participant cannot work: SQLite gives a new row
//! `max(rowid)+1`, and the highest row may be someone else's.
//! A number is not given twice, even after its row was deleted: another participant may still
//! refer to it. To enter a block in a table with `id INTEGER PRIMARY KEY` a placeholder row one
//! below it is put before the insert and removed after it, so `last_insert_rowid` is right; in the
//! others nothing refers to the row number and the new row is renumbered.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params_from_iter, types::Value, Connection, OptionalExtension};

use crate::{Error, Model};

/// Numbers in a block, and participant numbers in use at one time.
pub const BLOCK: i64 = 1024;

/// The participant whose block `id` is in; 0: given out outside a session.
pub fn participant_of(id: i64) -> i64 {
    id / BLOCK % BLOCK
}

/// Caches, and records of this copy of the file and its user: never sent and never missed.
const OWN: &[&str] = &[
    "op", "mesh_proto", "mesh_geo", "comp_thumb", "gid_gen", "ai_chat", "ai_audit",
    "ai_policy",
];

/// Written by the recompute too, but holding what the user drew.
const DRAWN: &[&str] = &["wall_spline", "wall_spline_piece"];

/// Content written outside the undo journal, or tied to files of this computer: not shared yet,
/// an edit of it in a session is reported by [`RowDelta::refused`].
const REFUSED: &[&str] = &[
    "ai_option", "ai_option_merge", "calc_run", "calc_blob", "underlay", "fam_doc", "model_link",
];

/// `meta` key: the highest number seen per table, so that a copy of the file goes on above it.
const HIGH_KEY: &str = "live:high";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Shared,
    Own,
    Refused,
}

fn class(t: &str) -> Class {
    if t.starts_with("sqlite_") || OWN.contains(&t) || (crate::regen::is_derived(t) && !DRAWN.contains(&t)) {
        Class::Own
    } else if REFUSED.contains(&t) || t.starts_with("src_") {
        Class::Refused
    } else {
        Class::Shared
    }
}

/// One row: `old` before the edit and `new` after it (`None`: no such row), values in the order
/// of [`RowDelta::cols`]. Rows of `meta` go by key; the number means nothing there.
#[derive(Clone, Debug, PartialEq)]
pub struct RowEdit {
    pub table: String,
    pub rowid: i64,
    pub old: Option<Vec<Value>>,
    pub new: Option<Vec<Value>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowDelta {
    pub cols: BTreeMap<String, Vec<String>>,
    pub rows: Vec<RowEdit>,
    /// Tables written that a session does not share.
    pub refused: BTreeSet<String>,
}

impl RowDelta {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.refused.is_empty()
    }

    /// The edit that takes this one back.
    pub fn inverse(&self) -> RowDelta {
        let mut d = self.clone();
        for r in &mut d.rows {
            std::mem::swap(&mut r.old, &mut r.new);
        }
        d
    }
}

fn q(n: &str) -> String {
    format!("\"{}\"", n.replace('"', "\"\""))
}

fn lit(t: &str) -> String {
    format!("'{}'", t.replace('\'', "''"))
}

struct Table {
    name: String,
    cols: Vec<String>,
    /// `id INTEGER PRIMARY KEY`: the row number is the element's number.
    id: Option<String>,
    /// Unique keys, the primary key of a table without a number included.
    uniq: Vec<Vec<String>>,
    /// (column, NOT NULL, text) of every column.
    kind: Vec<(String, bool, bool)>,
}

fn names(db: &Connection) -> Result<Vec<String>, Error> {
    let sql = "SELECT name FROM main.sqlite_master WHERE type='table' AND sql NOT LIKE '%WITHOUT ROWID%' \
               AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name";
    Ok(db.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

fn table(db: &Connection, name: &str) -> Result<Table, Error> {
    let info: Vec<(String, String, bool, i64)> = db
        .prepare("SELECT name, upper(type), \"notnull\", pk FROM pragma_table_info(?1) ORDER BY cid")?
        .query_map([name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let pk: Vec<&(String, String, bool, i64)> = info.iter().filter(|c| c.3 > 0).collect();
    let id = (pk.len() == 1 && pk[0].1 == "INTEGER").then(|| pk[0].0.clone());
    let idx: Vec<String> = db
        .prepare("SELECT name FROM pragma_index_list(?1) WHERE \"unique\"=1")?
        .query_map([name], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut uniq = vec![];
    for i in idx {
        let cols: Vec<Option<String>> = db
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")?
            .query_map([&i], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        uniq.push(cols.into_iter().flatten().collect());
    }
    Ok(Table {
        name: name.to_string(),
        cols: info.iter().map(|c| c.0.clone()).collect(),
        id,
        uniq,
        kind: info.iter().map(|c| (c.0.clone(), c.2, c.1.contains("TEXT") || c.1.contains("CHAR"))).collect(),
    })
}

/// Triggers noting the touched rows of `t`; the first note of a row keeps it as it was.
fn note_sql(t: &Table) -> String {
    let (tq, tl) = (q(&t.name), lit(&t.name));
    let img = |r: &str| {
        let v: Vec<String> = t.cols.iter().map(|c| format!("quote({r}.{})", q(c))).collect();
        format!("json_array({})", v.join(","))
    };
    // no OR IGNORE: inside a trigger the conflict clause of the outer statement wins over it
    let put = |r: &str, old: &str, from: &str| {
        format!(
            "INSERT INTO live_touched(t,r,old) SELECT {tl},{r},{old}{from} \
             NOT EXISTS(SELECT 1 FROM live_touched n WHERE n.t={tl} AND n.r={r});"
        )
    };
    let one = |r: &str, old: &str| put(r, old, " WHERE");
    let mut s = format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS {ai} AFTER INSERT ON main.{tq} BEGIN {ins} END;\n\
         CREATE TEMP TRIGGER IF NOT EXISTS {au} AFTER UPDATE ON main.{tq} BEGIN {del} {ins} END;\n\
         CREATE TEMP TRIGGER IF NOT EXISTS {ad} AFTER DELETE ON main.{tq} BEGIN {del} END;\n",
        ai = q(&format!("live_ai_{}", t.name)),
        au = q(&format!("live_au_{}", t.name)),
        ad = q(&format!("live_ad_{}", t.name)),
        ins = one("new.rowid", "NULL"),
        del = one("old.rowid", &img("old")),
    );
    // OR REPLACE removes the row holding the key without a delete trigger
    let mut keys: Vec<String> = t
        .uniq
        .iter()
        .filter(|u| !u.is_empty())
        .map(|u| u.iter().map(|c| format!("x.{0}=new.{0}", q(c))).collect::<Vec<_>>().join(" AND "))
        .map(|k| format!("({k})"))
        .collect();
    keys.push("x.rowid=new.rowid".into());
    for (tag, ev) in [("bi", "INSERT"), ("bu", "UPDATE")] {
        s.push_str(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS {n} BEFORE {ev} ON main.{tq} BEGIN {p} END;\n",
            n = q(&format!("live_{tag}_{}", t.name)),
            p = put("x.rowid", &img("x"), &format!(" FROM {tq} x WHERE ({}) AND", keys.join(" OR "))),
        ));
    }
    s
}

/// The highest number ever seen in a table.
fn seen_sql(tq: &str, tl: &str) -> String {
    format!(
        "max(coalesce((SELECT max(rowid) FROM {tq}),0),\
         coalesce((SELECT max(r) FROM live_touched WHERE t={tl}),0),\
         coalesce((SELECT r FROM live_high WHERE t={tl}),0))"
    )
}

/// The number after the highest one seen, or the start of the next free block of `slot`.
fn next_sql(tq: &str, tl: &str, slot: i64) -> String {
    let (all, own) = (BLOCK * BLOCK, slot * BLOCK);
    format!(
        "(SELECT CASE WHEN (m+1)/{BLOCK}%{BLOCK}={slot} THEN m+1 \
         WHEN m/{all}*{all}+{own}>m THEN m/{all}*{all}+{own} ELSE m/{all}*{all}+{own}+{all} END \
         FROM (SELECT {} AS m))",
        seen_sql(tq, tl)
    )
}

/// Whether the number SQLite gives by itself is new and the participant's own.
fn plain_sql(tq: &str, tl: &str, slot: i64) -> String {
    let top = format!("coalesce((SELECT max(rowid) FROM {tq}),0)");
    format!("(({top}+1)/{BLOCK}%{BLOCK}={slot} AND {top}>={})", seen_sql(tq, tl))
}

/// The number for a row that an operation numbers itself: `plain`, or in a session the next one
/// of this participant.
pub(crate) fn next_number(db: &Connection, t: &str, plain: i64) -> Result<i64, Error> {
    let slot: Option<i64> = match watching(db)? {
        true => db.query_row("SELECT max(slot) FROM live_tables", [], |r| r.get(0))?,
        false => None,
    };
    let Some(slot) = slot else { return Ok(plain) };
    let (tq, tl) = (q(t), lit(t));
    let sql = format!(
        "SELECT CASE WHEN {} THEN (SELECT max(rowid) FROM {tq})+1 ELSE {} END",
        plain_sql(&tq, &tl, slot),
        next_sql(&tq, &tl, slot)
    );
    Ok(db.query_row(&sql, [], |r| r.get(0))?)
}

fn watching(db: &Connection) -> Result<bool, Error> {
    let sql = "SELECT EXISTS(SELECT 1 FROM temp.sqlite_master WHERE name='live_touched')";
    Ok(db.prepare_cached(sql)?.query_row([], |r| r.get(0))?)
}

/// The tables an edit would make on its first use: the same set at every participant.
fn prepare(db: &Connection) -> Result<(), Error> {
    crate::wall_edit::ensure(db)?;
    crate::wall_types::ensure_archive(db)
}

/// Triggers taking new rows of `t` into a block of `slot`. `new.rowid` is -1 before an insert that
/// leaves the number to SQLite.
fn number_sql(t: &Table, slot: i64) -> String {
    let (tq, tl) = (q(&t.name), lit(&t.name));
    let next = next_sql(&tq, &tl, slot);
    let when = format!("new.rowid=-1 AND NOT {}", plain_sql(&tq, &tl, slot));
    let (b, a) = (q(&format!("live_nb_{}", t.name)), q(&format!("live_na_{}", t.name)));
    let Some(id) = &t.id else {
        return format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS {b} BEFORE INSERT ON main.{tq} WHEN {when} BEGIN \
             DELETE FROM live_seed WHERE t={tl}; INSERT INTO live_seed(t,r) SELECT {tl},{next}; END;\n\
             CREATE TEMP TRIGGER IF NOT EXISTS {a} AFTER INSERT ON main.{tq} \
             WHEN EXISTS(SELECT 1 FROM live_seed WHERE t={tl}) BEGIN \
             INSERT INTO live_touched(t,r,old) SELECT {tl},new.rowid,NULL WHERE \
             NOT EXISTS(SELECT 1 FROM live_touched n WHERE n.t={tl} AND n.r=new.rowid); \
             UPDATE {tq} SET rowid=(SELECT r FROM live_seed WHERE t={tl}) WHERE rowid=new.rowid; \
             DELETE FROM live_seed WHERE t={tl}; END;\n"
        );
    };
    // the placeholder copies the new row; one column of every unique key is changed
    let odd: BTreeSet<&str> = t
        .uniq
        .iter()
        .filter_map(|u| {
            let k = |c: &&String| t.kind.iter().find(|x| x.0 == **c).map_or(2, |x| u8::from(x.1) + u8::from(!x.2));
            u.iter().filter(|c| *c != id).min_by_key(k).map(String::as_str)
        })
        .collect();
    let cols: Vec<&(String, bool, bool)> = t.kind.iter().filter(|c| c.0 != *id).collect();
    let vals: Vec<String> = cols
        .iter()
        .map(|(c, notnull, text)| match (odd.contains(c.as_str()), notnull, text) {
            (false, ..) => format!("new.{}", q(c)),
            (true, false, _) => "NULL".into(),
            (true, true, true) => format!("'~'||new.{}", q(c)),
            (true, true, false) => "-s.r".into(),
        })
        .collect();
    let list: String = cols.iter().map(|c| format!(",{}", q(&c.0))).collect();
    let vals: String = vals.iter().map(|v| format!(",{v}")).collect();
    // a row whose key exists is ignored or replaced: no placeholder, it would be left behind
    let taken: Vec<String> = t
        .uniq
        .iter()
        .filter(|u| !u.is_empty())
        .map(|u| {
            let w: Vec<String> = u.iter().map(|c| format!("{0}=new.{0}", q(c))).collect();
            format!(" AND NOT EXISTS(SELECT 1 FROM {tq} WHERE {})", w.join(" AND "))
        })
        .collect();
    format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS {b} BEFORE INSERT ON main.{tq} WHEN {when}{taken} BEGIN \
         DELETE FROM live_seed WHERE t={tl}; INSERT INTO live_seed(t,r) SELECT {tl},{next}-1; \
         INSERT INTO {tq}({idq}{list}) SELECT s.r{vals} FROM live_seed s WHERE s.t={tl}; END;\n\
         CREATE TEMP TRIGGER IF NOT EXISTS {a} AFTER INSERT ON main.{tq} \
         WHEN new.rowid=(SELECT r+1 FROM live_seed WHERE t={tl}) BEGIN \
         DELETE FROM {tq} WHERE rowid=new.rowid-1; DELETE FROM live_seed WHERE t={tl}; END;\n",
        taken = taken.concat(),
        idq = q(id),
    )
}

/// A value as SQLite's `quote()` writes it (exact for every number).
fn unquote(s: &str) -> Option<Value> {
    if s == "NULL" {
        return Some(Value::Null);
    }
    if let Some(t) = s.strip_prefix('\'') {
        return Some(Value::Text(t.strip_suffix('\'')?.replace("''", "'")));
    }
    if let Some(h) = s.strip_prefix("X'") {
        let h = h.strip_suffix('\'')?.as_bytes();
        let d = |c: u8| (c as char).to_digit(16);
        return h
            .chunks(2)
            .map(|p| Some(((d(p[0])? << 4) | d(*p.get(1)?)?) as u8))
            .collect::<Option<Vec<u8>>>()
            .map(Value::Blob);
    }
    if let Ok(i) = s.parse::<i64>() {
        return Some(Value::Integer(i));
    }
    s.parse::<f64>().ok().map(Value::Real)
}

fn meta_shared(cols: &[String], row: &Option<Vec<Value>>) -> bool {
    let k = cols.iter().position(|c| c == "key");
    match (k, row) {
        (Some(i), Some(v)) => matches!(&v[i], Value::Text(k) if crate::compare::content_meta_key(k)),
        _ => false,
    }
}

impl Model {
    /// Starts noting changed rows; with `slot` (1..[`BLOCK`]) new rows get that participant's numbers.
    pub fn live_watch(&mut self, slot: Option<u16>) -> Result<(), Error> {
        if slot.is_some_and(|s| s == 0 || i64::from(s) >= BLOCK) {
            return Err(Error::Invalid("live session: bad participant number".into()));
        }
        self.live_unwatch()?;
        prepare(&self.db)?;
        self.watch(slot)?;
        // what a session keeps for its ways back; the journal probe watches without it
        Ok(self.db.execute_batch(crate::live_guard::TABLES)?)
    }

    /// Makes the tables a session makes on first use: before two models are compared.
    pub(crate) fn live_prepare(&mut self) -> Result<(), Error> {
        prepare(&self.db)
    }

    /// Whether changed rows are noted: false after the model was opened anew.
    pub fn live_watching(&self) -> bool {
        watching(&self.db).unwrap_or(false)
    }

    fn watch(&mut self, slot: Option<u16>) -> Result<(), Error> {
        self.db.execute_batch(
            "CREATE TEMP TABLE live_touched(t TEXT NOT NULL, r INTEGER NOT NULL, old TEXT, PRIMARY KEY(t,r)) WITHOUT ROWID;
             CREATE TEMP TABLE live_seed(t TEXT PRIMARY KEY, r INTEGER NOT NULL) WITHOUT ROWID;
             CREATE TEMP TABLE live_high(t TEXT PRIMARY KEY, r INTEGER NOT NULL) WITHOUT ROWID;
             CREATE TEMP TABLE live_tables(t TEXT PRIMARY KEY, slot INTEGER) WITHOUT ROWID;",
        )?;
        let high: Option<String> =
            self.db.query_row("SELECT value FROM meta WHERE key=?1", [HIGH_KEY], |r| r.get(0)).optional()?;
        for (t, r) in high.map_or(Ok(BTreeMap::<String, i64>::new()), |j| serde_json::from_str(&j))? {
            self.db.execute("INSERT INTO live_high(t,r) VALUES(?1,?2)", rusqlite::params![t, r])?;
        }
        for n in names(&self.db)? {
            self.live_table(&n, slot.map(i64::from))?;
        }
        Ok(())
    }

    fn live_table(&self, n: &str, slot: Option<i64>) -> Result<(), Error> {
        let c = class(n);
        if c != Class::Own {
            let t = table(&self.db, n)?;
            let mut sql = note_sql(&t);
            if let (Some(s), Class::Shared, false) = (slot, c, n == "meta") {
                sql.push_str(&number_sql(&t, s));
            }
            self.db.execute_batch(&sql)?;
        }
        self.db.execute("INSERT OR REPLACE INTO live_tables(t,slot) VALUES(?1,?2)", rusqlite::params![n, slot])?;
        Ok(())
    }

    pub fn live_unwatch(&mut self) -> Result<(), Error> {
        let old: Vec<String> = self
            .db
            .prepare("SELECT name FROM temp.sqlite_master WHERE type='trigger' AND name LIKE 'live\\___\\_%' ESCAPE '\\'")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for t in old {
            self.db.execute_batch(&format!("DROP TRIGGER temp.{}", q(&t)))?;
        }
        for t in ["live_touched", "live_seed", "live_high", "live_tables"].into_iter().chain(crate::live_guard::NAMES) {
            self.db.execute_batch(&format!("DROP TABLE IF EXISTS temp.{t}"))?;
        }
        Ok(())
    }

    /// The rows changed since the last call, as one edit; the notes start over.
    pub fn live_take(&mut self) -> Result<RowDelta, Error> {
        let mut d = RowDelta::default();
        // tables made since the last call: every row of theirs is new
        let slot: Option<i64> = self.db.query_row("SELECT max(slot) FROM live_tables", [], |r| r.get(0))?;
        let known: BTreeSet<String> = self
            .db
            .prepare("SELECT t FROM live_tables")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for n in names(&self.db)?.into_iter().filter(|n| !known.contains(n)) {
            if class(&n) != Class::Own {
                self.db.execute(
                    &format!("INSERT OR IGNORE INTO live_touched(t,r,old) SELECT ?1,rowid,NULL FROM main.{}", q(&n)),
                    [&n],
                )?;
            }
            self.live_table(&n, slot)?;
        }
        let notes: Vec<(String, i64, Option<String>)> = self
            .db
            .prepare("SELECT t,r,old FROM live_touched ORDER BY t,r")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let present: BTreeSet<String> = names(&self.db)?.into_iter().collect();
        for (t, rowid, old) in notes {
            if !d.cols.contains_key(&t) {
                let cols = if present.contains(&t) { table(&self.db, &t)?.cols } else { vec![] };
                d.cols.insert(t.clone(), cols);
            }
            let cols = &d.cols[&t];
            if cols.is_empty() {
                continue;
            }
            let old: Option<Vec<Value>> = match old {
                None => None,
                Some(j) => Some(
                    serde_json::from_str::<Vec<String>>(&j)?
                        .iter()
                        .map(|s| unquote(s).ok_or_else(|| Error::Invalid(format!("live session: value {s}"))))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
            };
            let list: Vec<String> = cols.iter().map(|c| q(c)).collect();
            let n = cols.len();
            if old.as_ref().is_some_and(|o| o.len() != n) {
                return Err(Error::Invalid(format!("live session: columns of {t} changed")));
            }
            let new = self
                .db
                .prepare_cached(&format!("SELECT {} FROM main.{} WHERE rowid=?1", list.join(","), q(&t)))?
                .query_row([rowid], |r| (0..n).map(|i| r.get(i)).collect::<rusqlite::Result<Vec<Value>>>())
                .optional()?;
            if old == new {
                continue;
            }
            if t == "meta" && !meta_shared(cols, &old) && !meta_shared(cols, &new) {
                continue;
            }
            if class(&t) == Class::Refused {
                d.refused.insert(t);
                continue;
            }
            d.rows.push(RowEdit { table: t, rowid, old, new });
        }
        d.cols.retain(|t, _| d.rows.iter().any(|r| r.table == *t));
        self.settle_notes()?;
        Ok(d)
    }

    /// Drops the notes; the numbers in them stay known, in the file too.
    fn settle_notes(&mut self) -> Result<(), Error> {
        let n = self.db.execute(
            "INSERT OR REPLACE INTO live_high(t,r) SELECT t,m FROM (SELECT t,max(r) AS m FROM live_touched \
             WHERE t<>'meta' GROUP BY t) n WHERE m>coalesce((SELECT h.r FROM live_high h WHERE h.t=n.t),0)",
            [],
        )?;
        let numbering: bool = self.db.query_row("SELECT max(slot) IS NOT NULL FROM live_tables", [], |r| r.get(0))?;
        if n > 0 && numbering {
            self.db.execute(
                "INSERT OR REPLACE INTO meta(key,value) SELECT ?1,json_group_object(t,r) FROM live_high",
                [HIGH_KEY],
            )?;
        }
        self.db.execute_batch("DELETE FROM live_touched")?;
        Ok(())
    }

    /// Writes an edit taken from another copy of the same model and recomputes the derived tables.
    /// In a session the own changes are taken first ([`Self::live_take`]).
    pub fn live_put(&mut self, d: &RowDelta) -> Result<(), Error> {
        let on = watching(&self.db)?;
        if on && self.db.query_row("SELECT EXISTS(SELECT 1 FROM live_touched)", [], |r| r.get(0))? {
            return Err(Error::Invalid("live session: own changes are not taken yet".into()));
        }
        self.cold_index()?;
        // the sender's cascades are rows of the edit already
        let fk: bool = self.db.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
        self.db.execute_batch("PRAGMA foreign_keys=OFF")?;
        let r = self.live_put_rows(d);
        if fk {
            self.db.execute_batch("PRAGMA foreign_keys=ON")?;
        }
        if on {
            self.settle_notes()?;
        }
        r
    }

    /// Rows both edits write: the same row, or rows of one table with the same unique key.
    pub fn live_meet(&self, a: &RowDelta, b: &RowDelta) -> Result<Vec<(String, i64)>, Error> {
        let mut out = vec![];
        for (t, cols) in a.cols.iter().filter(|(t, _)| b.cols.contains_key(*t)) {
            let mut keys = table(&self.db, t)?.uniq;
            if t == "meta" {
                keys.push(vec!["key".into()]);
            }
            let at = |cols: &[String], u: &[String]| -> Option<Vec<usize>> {
                u.iter().map(|c| cols.iter().position(|x| x == c)).collect()
            };
            // (row number, values of every unique key) before and after; NULL keys never meet
            let marks = |d: &RowDelta, cols: &[String]| -> Vec<(i64, BTreeSet<String>)> {
                d.rows
                    .iter()
                    .filter(|r| r.table == *t)
                    .map(|r| {
                        let mut m = BTreeSet::new();
                        for v in [&r.old, &r.new].into_iter().flatten() {
                            for (k, u) in keys.iter().enumerate() {
                                let Some(i) = at(cols, u).filter(|i| !i.is_empty()) else { continue };
                                let vals: Vec<&Value> = i.iter().filter_map(|i| v.get(*i)).collect();
                                if vals.len() == u.len() && !vals.contains(&&Value::Null) {
                                    m.insert(format!("{k}{vals:?}"));
                                }
                            }
                        }
                        (r.rowid, m)
                    })
                    .collect()
            };
            let (x, y) = (marks(a, cols), marks(b, &b.cols[t]));
            let (ids, seen): (BTreeSet<i64>, BTreeSet<&String>) =
                (y.iter().map(|r| r.0).collect(), y.iter().flat_map(|r| &r.1).collect());
            out.extend(
                x.iter()
                    .filter(|r| t != "meta" && ids.contains(&r.0) || r.1.iter().any(|k| seen.contains(k)))
                    .map(|r| (t.clone(), r.0)),
            );
        }
        Ok(out)
    }

    fn live_put_rows(&mut self, d: &RowDelta) -> Result<(), Error> {
        let tx = crate::ops::scope(&mut self.db)?;
        for (t, cols) in &d.cols {
            if class(t) != Class::Shared {
                return Err(Error::Invalid(format!("live session: table {t} is not shared")));
            }
            let mine = table(&tx, t)?.cols;
            if mine.is_empty() || cols.iter().any(|c| !mine.contains(c)) {
                return Err(Error::Invalid(format!("live session: table {t} differs here")));
            }
        }
        let key = |r: &RowEdit, v: &Option<Vec<Value>>| -> Option<Value> {
            let i = d.cols.get(&r.table)?.iter().position(|c| c == "key")?;
            v.as_ref().map(|v| v[i].clone())
        };
        for r in &d.rows {
            if r.table == "meta" {
                if let Some(k) = key(r, &r.old) {
                    tx.execute("DELETE FROM meta WHERE key=?1", [k])?;
                }
            } else {
                tx.prepare_cached(&format!("DELETE FROM main.{} WHERE rowid=?1", q(&r.table)))?.execute([r.rowid])?;
            }
        }
        for r in &d.rows {
            let Some(new) = &r.new else { continue };
            let Some(cols) = d.cols.get(&r.table) else { continue };
            if new.len() != cols.len() {
                return Err(Error::Invalid(format!("live session: row of {} is cut short", r.table)));
            }
            let id = table_id(&tx, &r.table)?;
            let mut list: Vec<String> = cols.iter().map(|c| q(c)).collect();
            let mut vals = new.clone();
            if id.is_none() && r.table != "meta" {
                list.push("rowid".into());
                vals.push(Value::Integer(r.rowid));
            }
            let marks = vec!["?"; list.len()].join(",");
            tx.prepare_cached(&format!("INSERT OR REPLACE INTO main.{}({}) VALUES({marks})", q(&r.table), list.join(",")))?
                .execute(params_from_iter(vals))?;
        }
        crate::struct_ext::clear_stash();
        crate::walls::LENIENT.with(|l| l.set(true));
        let regen = crate::regen::logged(&tx, &self.tracker, &mut self.regen);
        crate::walls::LENIENT.with(|l| l.set(false));
        regen?;
        crate::regen::seal(&tx, &self.regen, true)?;
        tx.commit()?;
        self.regen.promote(self.change_head());
        self.adopt_struct();
        Ok(())
    }
}

fn table_id(db: &Connection, t: &str) -> Result<Option<String>, Error> {
    Ok(db
        .prepare_cached(
            "SELECT max(name) FROM pragma_table_info(?1) WHERE pk>0 HAVING count(*)=1 AND max(upper(type))='INTEGER'",
        )?
        .query_row([t], |r| r.get(0))
        .optional()?
        .flatten())
}

/// Coverage of the journal by row edits, for a test run with `DDC_LIVE_LEDGER=<file>`: a sample of
/// every journal kind is sent to a copy of the model as it was, and the two are compared.
#[cfg(any(test, feature = "sql-count"))]
pub mod probe {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};

    use crate::Model;

    /// Samples per kind and process; larger models are not copied.
    const SAMPLES: u32 = 4;
    const MAX_PAGES: i64 = 1500;

    thread_local! {
        static BUSY: Cell<bool> = const { Cell::new(false) };
        static LABEL: RefCell<String> = const { RefCell::new(String::new()) };
    }

    /// Command under test, written into the ledger next to the kind.
    pub fn label(id: &str) {
        LABEL.with(|l| *l.borrow_mut() = id.to_string());
    }

    fn ledger() -> Option<&'static str> {
        static P: OnceLock<Option<String>> = OnceLock::new();
        P.get_or_init(|| std::env::var("DDC_LIVE_LEDGER").ok()).as_deref()
    }

    /// `DDC_LIVE_SLOT=<n>`: number the rows too and report the ones numbered past the session.
    fn slot() -> Option<u16> {
        std::env::var("DDC_LIVE_SLOT").ok()?.parse().ok()
    }

    pub(crate) struct Probe {
        kind: String,
        copy: Model,
    }

    pub(crate) fn before(m: &mut Model, kind: &str) -> Option<Probe> {
        static SEEN: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
        ledger()?;
        if BUSY.with(Cell::get) || !m.db.is_autocommit() {
            return None;
        }
        // a session of the test itself is left alone
        let live = "SELECT EXISTS(SELECT 1 FROM temp.sqlite_master WHERE name='live_touched')";
        if m.db.query_row(live, [], |r| r.get(0)).unwrap_or(true) {
            return None;
        }
        let pages: i64 = m.db.query_row("PRAGMA page_count", [], |r| r.get(0)).ok()?;
        if pages > MAX_PAGES {
            return None;
        }
        let key = format!("{}|{kind}", LABEL.with(|l| l.borrow().clone()));
        {
            let mut g = SEEN.get_or_init(Mutex::default).lock().ok()?;
            let n = g.entry(key).or_default();
            if *n >= SAMPLES {
                return None;
            }
            *n += 1;
        }
        BUSY.with(|b| b.set(true));
        let copy = m.to_bytes().and_then(|b| Model::from_bytes(&b));
        // the model under test keeps its schema: its own checks compare it
        let r = copy.and_then(|copy| m.watch(slot()).map(|()| copy));
        match r {
            Ok(copy) => Some(Probe { kind: kind.to_string(), copy }),
            Err(e) => {
                write(kind, &format!("setup: {e}"));
                BUSY.with(|b| b.set(false));
                None
            }
        }
    }

    impl Probe {
        pub(crate) fn after(mut self, m: &mut Model, ok: bool) {
            let r = m.live_take().and_then(|d| {
                if !ok {
                    return Ok(None);
                }
                if !d.refused.is_empty() {
                    return Ok(Some(format!("refused: {:?}", d.refused)));
                }
                if let (Some(s), true) = (slot(), self.kind != "undo") {
                    let own = |r: &&super::RowEdit| r.table != "meta" && r.old.is_none() && super::participant_of(r.rowid) != i64::from(s);
                    if let Some(r) = d.rows.iter().find(own) {
                        return Ok(Some(format!("number: {} {}", r.table, r.rowid)));
                    }
                }
                super::prepare(&self.copy.db)?;
                self.copy.live_put(&d)?;
                let full = Model::from_bytes(&m.to_bytes()?)?;
                super::prepare(&full.db)?;
                if self.copy.content_hash()? != full.content_hash()? {
                    let t = super::first_difference(&full.db, &self.copy.db)?;
                    return Ok(Some(format!("differs: {t}")));
                }
                // a cache of the recompute, filled in the order of the edits
                for db in [&full.db, &self.copy.db] {
                    db.execute("DELETE FROM join_cache", [])?;
                }
                let Some(t) = crate::regen::derived_diff(&full.db, &self.copy.db)? else {
                    return Ok(Some("same".into()));
                };
                // an edit may leave its own derived rows for later: a full recompute tells who is right
                crate::regen::full(&full.db)?;
                full.db.execute("DELETE FROM join_cache", [])?;
                Ok(Some(match crate::regen::derived_diff(&full.db, &self.copy.db)? {
                    Some(t) => format!("derived: {t}"),
                    None => format!("same, the author's own derived rows are late: {t}"),
                }))
            });
            let _ = m.live_unwatch();
            BUSY.with(|b| b.set(false));
            match r {
                Ok(Some(s)) => write(&self.kind, &s),
                Ok(None) => {}
                Err(e) => write(&self.kind, &format!("error: {e}")),
            }
        }
    }

    fn write(kind: &str, what: &str) {
        let Some(p) = ledger() else { return };
        let label = LABEL.with(|l| l.borrow().clone());
        let test = std::thread::current().name().unwrap_or_default().to_string();
        let what: String = what.replace(['\n', '\t'], " ").chars().take(300).collect();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = f.write_all(format!("{label}\t{kind}\t{what}\t{test}\n").as_bytes());
        }
    }
}

/// The first shared table whose rows are not the same in two models.
#[cfg(any(test, feature = "sql-count"))]
fn first_difference(a: &Connection, b: &Connection) -> Result<String, Error> {
    let rows = |db: &Connection, t: &str| -> Result<Vec<String>, Error> {
        let mut st = db.prepare(&format!("SELECT rowid,* FROM {} ORDER BY rowid", q(t)))?;
        let n = st.column_count();
        let v = st
            .query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i).map(|v| format!("{v:?}"))).collect::<rusqlite::Result<Vec<_>>>())?
            .map(|r| r.map(|v| v.join("|")))
            .collect::<Result<_, _>>()?;
        Ok(v)
    };
    let theirs = names(b)?;
    for t in names(a)?.into_iter().filter(|t| class(t) == Class::Shared && t != "meta") {
        if !theirs.contains(&t) {
            return Ok(format!("{t} is missing"));
        }
        let (x, y) = (rows(a, &t)?, rows(b, &t)?);
        if x != y {
            let at = x.iter().zip(&y).position(|(p, r)| p != r).unwrap_or(x.len().min(y.len()));
            return Ok(format!("{t}: {} and {} rows, {:?} / {:?}", x.len(), y.len(), x.get(at), y.get(at)));
        }
    }
    Ok("meta or a table outside the shared ones".into())
}

#[cfg(test)]
#[path = "live_rows_tests.rs"]
mod tests;
