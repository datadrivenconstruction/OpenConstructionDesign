// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a live session must not do to the others' work: every way back of a step (undo, the
//! Undo of a toast, a revert) asks [`Model::live_blocks_back`]; a view-only participant cannot
//! write; an arriving edit is checked for rows left pointing at nothing, its own rows only.

use std::collections::BTreeMap;

use rusqlite::{params, types::Value, Connection, OptionalExtension};

use crate::live_rows::RowDelta;
use crate::{Error, Model};

/// Begins the message of a refused way back.
pub const BACK_REFUSED: &str = "live session: not taken back";
/// The message of a write refused to a view-only participant.
pub const VIEW_ONLY: &str = "live session: view only";

pub(crate) const TABLES: &str =
    "CREATE TEMP TABLE live_mark(start INTEGER NOT NULL, top INTEGER NOT NULL);
    CREATE TEMP TABLE live_mine(lo INTEGER, hi INTEGER, t TEXT, r INTEGER, born INTEGER);
    CREATE INDEX temp.live_mine_hi ON live_mine(hi);
    CREATE TEMP TABLE live_theirs(at INTEGER, who TEXT, t TEXT, r INTEGER, ref INTEGER);
    CREATE INDEX temp.live_theirs_row ON live_theirs(t, r);
    CREATE TEMP TABLE live_open(x INTEGER);
    INSERT INTO live_mark SELECT coalesce(max(seq),0), coalesce(max(seq),0) FROM main.op;";

pub(crate) const NAMES: [&str; 4] = ["live_mark", "live_mine", "live_theirs", "live_open"];

/// Foreign keys of one column: (column, table it points at, column there).
fn keys(db: &Connection, t: &str) -> Result<Vec<(String, String, String)>, Error> {
    let sql =
        "SELECT \"from\", \"table\", coalesce(\"to\",'id') FROM pragma_foreign_key_list(?1) f \
               WHERE (SELECT count(*) FROM pragma_foreign_key_list(?1) g WHERE g.id=f.id)=1";
    Ok(db
        .prepare_cached(sql)?
        .query_map([t], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?)
}

fn q(n: &str) -> String {
    format!("\"{}\"", n.replace('"', "\"\""))
}

fn at<'a>(cols: &[String], row: &'a [Value], name: &str) -> Option<&'a Value> {
    cols.iter().position(|c| c == name).and_then(|i| row.get(i))
}

impl Model {
    fn live_guarded(&self) -> Result<bool, Error> {
        let sql = "SELECT EXISTS(SELECT 1 FROM temp.sqlite_master WHERE name='live_mark')";
        Ok(self.db.prepare_cached(sql)?.query_row([], |r| r.get(0))?)
    }

    /// The own edit just taken: its rows belong to the undo steps made since the last call.
    pub(crate) fn live_note_mine(&mut self, d: &RowDelta) -> Result<(), Error> {
        let top = self.op_top()?;
        let prev: i64 = self
            .db
            .query_row("SELECT top FROM live_mark", [], |r| r.get(0))?;
        if top > prev {
            for r in d.rows.iter().filter(|r| r.table != "meta") {
                self.db.execute(
                    "INSERT INTO live_mine(lo,hi,t,r,born) VALUES(?1,?2,?3,?4,?5)",
                    params![prev, top, r.table, r.rowid, r.old.is_none()],
                )?;
            }
        }
        self.db.execute("UPDATE live_mark SET top=?1", [top])?;
        Ok(())
    }

    /// Step `seq` left the log: its number may be given out again.
    pub(crate) fn live_forget(&mut self, seq: i64) -> Result<(), Error> {
        if self.live_guarded()? {
            // a batch that reached further back keeps covering its earlier steps
            self.db
                .execute("DELETE FROM live_mine WHERE lo>=?1-1", [seq])?;
            self.db
                .execute("UPDATE live_mine SET hi=?1-1 WHERE hi>=?1", [seq])?;
            self.db
                .execute("UPDATE live_theirs SET at=?1-1 WHERE at>=?1", [seq])?;
            self.db
                .execute("UPDATE live_mark SET top=min(top,?1-1)", [seq])?;
        }
        Ok(())
    }

    /// Another participant's edit was applied: what it wrote and what it points at.
    pub(crate) fn live_note_theirs(&mut self, who: &str, d: &RowDelta) -> Result<(), Error> {
        if !self.live_guarded()? {
            return Ok(());
        }
        let top = self.op_top()?;
        let put = "INSERT INTO live_theirs(at,who,t,r,ref) VALUES(?1,?2,?3,?4,?5)";
        for r in d.rows.iter().filter(|r| r.table != "meta") {
            self.db
                .execute(put, params![top, who, r.table, r.rowid, false])?;
            let (Some(cols), Some(new)) = (d.cols.get(&r.table), &r.new) else {
                continue;
            };
            for (from, parent, _) in keys(&self.db, &r.table)? {
                if let Some(Value::Integer(i)) = at(cols, new, &from) {
                    self.db.execute(put, params![top, who, parent, i, true])?;
                }
            }
            // references by kind and number, which no foreign key declares
            if let (Some(Value::Text(k)), Some(Value::Integer(i))) =
                (at(cols, new, "kind"), at(cols, new, "ref"))
            {
                self.db.execute(put, params![top, who, k, i, true])?;
            }
        }
        Ok(())
    }

    /// Why step `seq` cannot be taken back in this session: (who, what changed since). `who` is
    /// empty for a step older than the session. None outside a session.
    pub fn live_blocks_back(&self, seq: i64) -> Result<Option<(String, String)>, Error> {
        if !self.live_guarded()? {
            return Ok(None);
        }
        let start: i64 = self
            .db
            .query_row("SELECT start FROM live_mark", [], |r| r.get(0))?;
        if seq <= start {
            return Ok(Some((String::new(), format!("step {seq}"))));
        }
        // an added row is also taken from the others when theirs points at it
        let sql = "SELECT o.who, m.t || ' #' || m.r FROM live_mine m JOIN live_theirs o \
                   ON o.t=m.t AND o.r=m.r AND o.at>=?1 AND (o.ref=0 OR m.born) \
                   WHERE m.lo<?1 AND m.hi>=?1 LIMIT 1";
        Ok(self
            .db
            .query_row(sql, [seq], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    pub(crate) fn live_check_back(&self, seq: i64) -> Result<(), Error> {
        match self.live_blocks_back(seq)? {
            Some((who, what)) => Err(Error::Invalid(format!(
                "{BACK_REFUSED}, {what} was changed since by {who}"
            ))),
            None => Ok(()),
        }
    }

    /// A view-only participant: writes to what the session shares fail from now on.
    pub fn live_view_only(&mut self) -> Result<(), Error> {
        let tables: Vec<String> = self
            .db
            .prepare("SELECT t FROM live_tables WHERE t<>'meta'")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for t in tables {
            for (tag, ev) in [("li", "INSERT"), ("lu", "UPDATE"), ("ld", "DELETE")] {
                self.db.execute_batch(&format!(
                    "CREATE TEMP TRIGGER IF NOT EXISTS {n} BEFORE {ev} ON main.{tq} \
                     WHEN NOT EXISTS(SELECT 1 FROM live_open) BEGIN SELECT RAISE(ABORT,'{VIEW_ONLY}'); END;",
                    n = q(&format!("live_{tag}_{t}")),
                    tq = q(&t),
                ))?;
            }
        }
        Ok(())
    }

    /// Runs `f` with the view-only lock open: for what arrives from the others.
    pub(crate) fn live_unlocked<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let watching = self.live_guarded().unwrap_or(false);
        if watching {
            let _ = self.db.execute("INSERT INTO live_open(x) VALUES(1)", []);
        }
        let out = f(self);
        if watching {
            let _ = self.db.execute("DELETE FROM live_open", []);
        }
        out
    }

    /// Whether `d`, just written, leaves a row pointing at nothing. Looks at the rows of `d` and
    /// at what points at the rows it removed, not at the whole model.
    pub(crate) fn live_dangles(&self, d: &RowDelta) -> Result<bool, Error> {
        let mut children: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
        if d.rows.iter().any(|r| r.new.is_none()) {
            let tables: Vec<String> = self
                .db
                .prepare_cached("SELECT name FROM main.sqlite_master WHERE type='table'")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for t in tables {
                for (from, parent, to) in keys(&self.db, &t)? {
                    children
                        .entry(parent)
                        .or_default()
                        .push((t.clone(), from, to));
                }
            }
        }
        let has = |t: &str, col: &str, v: &Value| -> Result<bool, Error> {
            let sql = format!(
                "SELECT EXISTS(SELECT 1 FROM main.{} WHERE {}=?1)",
                q(t),
                q(col)
            );
            Ok(self.db.prepare_cached(&sql)?.query_row([v], |r| r.get(0))?)
        };
        for r in &d.rows {
            let Some(cols) = d.cols.get(&r.table) else {
                continue;
            };
            if let Some(new) = &r.new {
                for (from, parent, to) in keys(&self.db, &r.table)? {
                    let Some(v) = at(cols, new, &from).filter(|v| **v != Value::Null) else {
                        continue;
                    };
                    if !has(&parent, &to, v)? {
                        return Ok(true);
                    }
                }
            } else if let Some(old) = &r.old {
                for (child, from, to) in children.get(&r.table).into_iter().flatten() {
                    let Some(v) = at(cols, old, to).filter(|v| **v != Value::Null) else {
                        continue;
                    };
                    if has(child, from, v)? && !has(&r.table, to, v)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
}
