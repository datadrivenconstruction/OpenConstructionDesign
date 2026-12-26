// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Answers of the reads that a window frame repeats, kept until the next write to the file.

use crate::{Error, Model};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;

/// (type of the answer, name of the read, its numeric arguments)
type Key = (TypeId, &'static str, i64, i64);

#[derive(Default)]
pub(crate) struct Reads(RefCell<(u64, HashMap<Key, Box<dyn Any + Send>>)>);

impl Model {
    /// `read()`, or its kept answer while nothing was written. Inside a transaction nothing is
    /// kept or served: a rollback does not change `total_changes`.
    pub fn read_cached<T: Clone + Send + 'static>(
        &self,
        what: &'static str,
        a: i64,
        b: i64,
        read: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        if !self.db.is_autocommit() {
            return read();
        }
        let now = self.db.total_changes();
        let key = (TypeId::of::<T>(), what, a, b);
        {
            let mut kept = self.reads.0.borrow_mut();
            if kept.0 != now {
                *kept = (now, HashMap::new());
            }
            if let Some(v) = kept.1.get(&key).and_then(|v| v.downcast_ref::<T>()) {
                return Ok(v.clone());
            }
        }
        // no borrow here: a read may use other kept reads
        let v = read()?;
        self.reads.0.borrow_mut().1.insert(key, Box::new(v.clone()));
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
        let get = || {
            m.read_cached("t", 0, 0, || {
                n.set(n.get() + 1);
                Ok(n.get())
            })
            .unwrap()
        };
        assert_eq!((get(), get()), (1, 1));
        m.db.execute_batch("CREATE TEMP TABLE t(x); INSERT INTO t VALUES(1)")
            .unwrap();
        assert_eq!((get(), get()), (2, 2));
        m.db.execute_batch("BEGIN; INSERT INTO t VALUES(2)")
            .unwrap();
        assert_eq!((get(), get()), (3, 4));
        m.db.execute_batch("ROLLBACK").unwrap();
        assert_eq!((get(), get()), (5, 5));
    }
}
