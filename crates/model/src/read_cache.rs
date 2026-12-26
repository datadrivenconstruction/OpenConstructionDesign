// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Answers of the reads that a window frame repeats, kept until the next write to the file.
//! Off until a window asks for it (`keep_reads`): headless callers always read the file.

use crate::{Error, Model};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;

/// (type of the answer, name of the read, its numeric arguments)
type Key = (TypeId, &'static str, i64, i64);
/// Moves when another connection commits; reads no table. The statement counter of the tests
/// leaves exactly this one out.
pub(crate) const OTHERS: &str = "PRAGMA data_version";

/// A selection of many elements one after another must not grow the store for ever.
const MOST: usize = 512;

#[derive(Default)]
struct Kept {
    on: bool,
    writes: u64,
    others: Option<i64>,
    answers: HashMap<Key, Box<dyn Any + Send>>,
}

#[derive(Default)]
pub(crate) struct Reads(RefCell<Kept>);

/// A word as a number of a key: its first eight bytes.
pub(crate) fn word(s: &str) -> i64 {
    let mut b = [0; 8];
    let n = s.len().min(8);
    b[..n].copy_from_slice(&s.as_bytes()[..n]);
    i64::from_le_bytes(b)
}

impl Model {
    /// Called by a window at the start of each frame: keep reads from here on, and drop them
    /// if another connection or process committed to the file since the last frame.
    pub fn keep_reads(&self) {
        let others: Option<i64> = self
            .db
            .prepare_cached(OTHERS)
            .and_then(|mut s| s.query_row([], |r| r.get(0)))
            .ok();
        let mut kept = self.reads.0.borrow_mut();
        kept.on = true;
        if others.is_none() || kept.others != others {
            kept.others = others;
            kept.answers.clear();
        }
    }

    /// `read()`, or its kept answer while nothing was written. Inside a transaction nothing is
    /// kept or served: a rollback does not change `total_changes`.
    pub fn read_cached<T: Clone + Send + 'static>(
        &self,
        what: &'static str,
        a: i64,
        b: i64,
        read: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        if !self.reads.0.borrow().on || !self.db.is_autocommit() {
            return read();
        }
        let key = (TypeId::of::<T>(), what, a, b);
        let now = self.db.total_changes();
        {
            let mut kept = self.reads.0.borrow_mut();
            if kept.writes != now || kept.answers.len() >= MOST {
                kept.writes = now;
                kept.answers.clear();
            }
            if let Some(v) = kept.answers.get(&key).and_then(|v| v.downcast_ref::<T>()) {
                return Ok(v.clone());
            }
        }
        // no borrow here: a read may use other kept reads
        let v = read()?;
        // a read that wrote leaves nothing: the answer may be older than what it wrote
        if self.db.total_changes() == now {
            let mut kept = self.reads.0.borrow_mut();
            kept.answers.insert(key, Box::new(v.clone()));
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use crate::Model;
    use std::cell::Cell;

    #[test]
    fn a_kept_read_lasts_until_the_next_write_and_never_inside_a_transaction() {
        let m = Model::open(":memory:").unwrap();
        let n = Cell::new(0);
        let get = |a| {
            m.read_cached("t", a, 0, || {
                n.set(n.get() + 1);
                Ok(n.get())
            })
            .unwrap()
        };
        assert_eq!(
            (get(0), get(0)),
            (1, 2),
            "nothing is kept before a window asks"
        );
        m.keep_reads();
        assert_eq!((get(0), get(0)), (3, 3));
        m.db.execute_batch("CREATE TEMP TABLE t(x); INSERT INTO t VALUES(1)")
            .unwrap();
        assert_eq!((get(0), get(0)), (4, 4));
        m.db.execute_batch("BEGIN; INSERT INTO t VALUES(2)")
            .unwrap();
        assert_eq!((get(0), get(0)), (5, 6));
        m.db.execute_batch("ROLLBACK").unwrap();
        assert_eq!((get(0), get(0)), (7, 7));
        for a in 1..=super::MOST as i64 {
            get(a);
        }
        assert!(m.reads.0.borrow().answers.len() <= super::MOST);
    }
}
