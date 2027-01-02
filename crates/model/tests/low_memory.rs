// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Too little memory is not reported as damage: a page deletes damaged copies. The limit holds for the
//! whole process and cannot be raised again, so this file has one test.

use ddc_model::{Error, Model};
use rusqlite::{Connection, ErrorCode};

#[test]
fn too_little_memory_is_not_damage() {
    let bytes = Model::open(":memory:").unwrap().to_bytes().unwrap();
    assert!(Model::from_bytes(&bytes).is_ok(), "the bytes are whole");
    // SQLite's own limit: room for an empty database, not for the bytes beside it
    let small = Connection::open_in_memory().unwrap();
    small
        .execute_batch(&format!("PRAGMA hard_heap_limit={}", bytes.len()))
        .unwrap();
    Connection::open_in_memory().expect("an empty database still opens");
    match Model::from_bytes(&bytes) {
        Err(Error::Db(e)) => assert_eq!(e.sqlite_error_code(), Some(ErrorCode::OutOfMemory), "{e}"),
        Err(e) => panic!("said to be something else: {e}"),
        Ok(_) => panic!("the limit did not hold"),
    }
}
