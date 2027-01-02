// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What one undo step did to element rows, measured on the model as it was just before and just
//! after the step, and what became of those rows since. Runs in a trial: nothing is kept.

use std::collections::HashMap;

use rusqlite::OptionalExtension;

use crate::{ElKey, Error, Model, RowKind};

/// Identity of one row of the undo log. A step that is undone and redone gets a new stamp, a step
/// that is reverted alone keeps its stamp and loses its inverse: both change the mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpMark {
    pub seq: i64,
    pub stamp: i64,
    pub len: i64,
}

impl OpMark {
    /// `now`, the row of the same number, is this step and still has its inverse: a step taken
    /// back on its own keeps an empty one.
    pub fn stands(&self, now: Option<OpMark>) -> bool {
        now.is_some_and(|n| n.stamp == self.stamp && (n.len > 2 || self.len <= 2))
    }

    /// [`OpMark::stands`] for the undo log of the project file `file`.
    pub fn stands_in(&self, file: &std::path::Path) -> Result<bool, Error> {
        let db = rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let now = db.query_row(&format!("{MARK} WHERE seq=?1"), [self.seq], mark_of).optional()?;
        Ok(self.stands(now))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpFate {
    /// Rows the step created, changed or deleted, in table then id order.
    pub rows: Vec<(ElKey, RowKind)>,
    /// Created and changed rows a newer step removed, with that step. A row that took the same
    /// number later is another element.
    pub gone: Vec<(ElKey, OpMark)>,
}

const MARK: &str = "SELECT seq, coalesce(stamp, 0), length(inv) FROM op";

fn mark_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<OpMark> {
    Ok(OpMark { seq: r.get(0)?, stamp: r.get(1)?, len: r.get(2)? })
}

impl Model {
    /// The undo-log row `seq` as it is now.
    pub fn op_mark(&self, seq: i64) -> Result<Option<OpMark>, Error> {
        Ok(self.db.query_row(&format!("{MARK} WHERE seq=?1"), [seq], mark_of).optional()?)
    }

    /// The undo-log row with `above` rows on top of it.
    pub fn op_mark_at(&self, above: usize) -> Result<Option<OpMark>, Error> {
        let sql = format!("{MARK} ORDER BY seq DESC LIMIT 1 OFFSET ?1");
        Ok(self.db.query_row(&sql, [above as i64], mark_of).optional()?)
    }

    /// Which of `keys` exist now. The tables must be element tables.
    pub fn rows_exist(&self, keys: &[ElKey]) -> Result<Vec<bool>, Error> {
        keys.iter()
            .map(|(t, id)| {
                let sql = format!("SELECT EXISTS(SELECT 1 FROM {} WHERE rowid=?1)", word(t)?);
                Ok(self.db.prepare_cached(&sql)?.query_row([id], |r| r.get(0))?)
            })
            .collect()
    }

    /// Rows in `tables` together.
    pub fn rows_count(&self, tables: &[&str]) -> Result<usize, Error> {
        let mut n = 0i64;
        for t in tables {
            let sql = format!("SELECT count(*) FROM {}", word(t)?);
            n += self.db.query_row(&sql, [], |r| r.get::<_, i64>(0))?;
        }
        Ok(n.max(0) as usize)
    }

    /// Level an element stands on; an opening stands on its wall's.
    pub fn row_level(&self, key: &ElKey) -> Option<i64> {
        let sql = match key.0.as_str() {
            "opening" => "SELECT w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1".to_string(),
            t => format!("SELECT level FROM {} WHERE id=?1", word(t).ok()?),
        };
        self.db.query_row(&sql, [key.1], |r| r.get::<_, Option<i64>>(0)).ok().flatten()
    }

    /// What step `seq` did to the rows of `tables`. `None` when the step is not in the log, or
    /// more than `max_newer` steps lie on top of it (each one is taken back in the trial).
    pub fn op_fate(&mut self, seq: i64, tables: &[&str], max_newer: usize) -> Result<Option<OpFate>, Error> {
        if self.op_mark(seq)?.is_none() {
            return Ok(None);
        }
        let newer: Vec<OpMark> = self
            .db
            .prepare(&format!("{MARK} WHERE seq>?1 ORDER BY seq DESC LIMIT ?2"))?
            .query_map([seq, max_newer as i64 + 1], mark_of)?
            .collect::<Result<_, _>>()?;
        if newer.len() > max_newer {
            return Ok(None);
        }
        let rows: Vec<(ElKey, RowKind)> = self.trial(|m| {
            m.rollback_to(seq)?;
            let mut keys = m.op_element_ids(seq)?;
            keys.retain(|k| tables.contains(&k.0.as_str()));
            keys.sort();
            keys.dedup();
            let after = m.rows_exist(&keys)?;
            m.rollback_to(seq - 1)?;
            let before = m.rows_exist(&keys)?;
            let kinds = before.into_iter().zip(after);
            Ok(keys
                .into_iter()
                .zip(kinds)
                .filter_map(|(k, was)| match was {
                    (false, true) => Some((k, RowKind::Created)),
                    (true, true) => Some((k, RowKind::Changed)),
                    (true, false) => Some((k, RowKind::Deleted)),
                    (false, false) => None,
                })
                .collect())
        })?;
        let live: Vec<ElKey> =
            rows.iter().filter(|r| r.1 != RowKind::Deleted).map(|r| r.0.clone()).collect();
        if newer.is_empty() || live.is_empty() {
            return Ok(Some(OpFate { rows, gone: vec![] }));
        }
        let gone: HashMap<ElKey, OpMark> = self.trial(|m| {
            let mut gone = HashMap::new();
            // newest first, so the step that removed the row is the last one noted
            for s in &newer {
                m.rollback_to(s.seq)?;
                for (k, there) in live.iter().zip(m.rows_exist(&live)?) {
                    if !there {
                        gone.insert(k.clone(), *s);
                    }
                }
            }
            Ok(gone)
        })?;
        let gone = live.into_iter().filter_map(|k| gone.get(&k).map(|s| (k, *s))).collect();
        Ok(Some(OpFate { rows, gone }))
    }
}

/// A table name goes into the statement only as one plain word.
fn word(t: &str) -> Result<&str, Error> {
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Ok(t)
    } else {
        Err(Error::Invalid(format!("bad table name {t}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Edit, LayerSpec, WallSpec};

    const T: [&str; 2] = ["wall", "opening"];

    /// The model with its level and wall type.
    fn model() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let layer = LayerSpec { material: "brick".into(), thickness: 0.2 };
        let wall_type = m.add_wall_type("W", &[layer]).unwrap();
        (m, level, wall_type)
    }

    fn spec(level: i64, wall_type: i64, x: f64, height: f64) -> WallSpec {
        WallSpec {
            a: (x, 0.0),
            b: (x + 4.0, 0.0),
            level,
            base_offset: 0.0,
            height,
            wall_type,
            offset0: None,
        }
    }

    fn key(id: i64) -> ElKey {
        ("wall".to_string(), id)
    }

    #[test]
    fn a_step_tells_created_changed_and_deleted_apart() {
        let (mut m, l, t) = model();
        let a = m.add_wall(&spec(l, t, 0.0, 3.0)).unwrap();
        let b = m.add_wall(&spec(l, t, 20.0, 3.0)).unwrap();
        let mut c = 0;
        let top = m.op_top().unwrap();
        m.atomic("wall_mixed", |m| {
            c = m.add_wall(&spec(l, t, 40.0, 3.0))?;
            m.apply_edits(&[Edit::Wall { id: a, spec: spec(l, t, 0.0, 3.4), bulge: 0.0 }])?;
            m.delete_items("wall_x", &[("wall", b)])
        })
        .unwrap();
        let seq = m.op_top().unwrap();
        assert!(seq > top);
        let f = m.op_fate(seq, &T, 10).unwrap().unwrap();
        let want = vec![
            (key(a), RowKind::Changed),
            (key(b), RowKind::Deleted),
            (key(c), RowKind::Created),
        ];
        let mut got = f.rows.clone();
        got.sort_by_key(|r| r.0 .1);
        assert_eq!(got, want);
        assert!(f.gone.is_empty());
        assert_eq!(m.op_top().unwrap(), seq, "the trial leaves the log alone");
        assert_eq!(m.rows_exist(&[key(a), key(b), key(c)]).unwrap(), [true, false, true]);
    }

    #[test]
    fn a_number_taken_again_is_another_element() {
        let (mut m, l, t) = model();
        let a = m.add_wall(&spec(l, t, 0.0, 3.0)).unwrap();
        let seq = m.op_top().unwrap();
        m.delete_items("wall_x", &[("wall", a)]).unwrap();
        let removed = m.op_mark(m.op_top().unwrap()).unwrap().unwrap();
        let again = m.add_wall(&spec(l, t, 9.0, 3.0)).unwrap();
        assert_eq!(again, a, "the number is free again");
        let f = m.op_fate(seq, &T, 10).unwrap().unwrap();
        assert_eq!(f.rows, vec![(key(a), RowKind::Created)]);
        assert_eq!(f.gone, vec![(key(a), removed)]);
        assert!(m.op_fate(seq, &T, 1).unwrap().is_none(), "two steps on top, one allowed");
        assert!(m.op_fate(seq + 100, &T, 10).unwrap().is_none());
    }

    #[test]
    fn marks_follow_the_log() {
        let (mut m, l, t) = model();
        let a = m.add_wall(&spec(l, t, 0.0, 3.0)).unwrap();
        let first = m.op_mark_at(0).unwrap().unwrap();
        m.add_wall(&spec(l, t, 9.0, 3.0)).unwrap();
        assert_eq!(m.op_mark_at(1).unwrap(), Some(first));
        assert_eq!(m.op_mark(first.seq).unwrap(), Some(first));
        assert_eq!(m.row_level(&key(a)), Some(l));
        assert_eq!(m.rows_count(&T).unwrap(), 2);
        assert!(m.rows_exist(&[("wall; DROP".to_string(), 1)]).is_err());
    }
}
