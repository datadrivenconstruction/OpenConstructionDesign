// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The content checksum a save writes: equal content, per-type raw-byte hashing, files of
//! releases with the old text hash, and the cost of hashing a large mesh blob.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rusqlite::Connection;

use super::*;
use crate::file::{stamp_checksum, stamp_is, verify_file, Verified, CHECKSUM_KEY, CHECKSUM_KEY_V2};
use crate::{LayerSpec, WallSpec};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "ddc-hash-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p.join(name)
}

/// A saved file with one wall; returns its path.
fn saved() -> PathBuf {
    let p = tmp("a.ddc");
    let mut m = Model::open(p.to_str().unwrap()).unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let t = m
        .add_wall_type("t", &[LayerSpec { material: "brick".into(), thickness: 0.2 }])
        .unwrap();
    let w = WallSpec {
        a: (0.0, 0.0),
        b: (5.0, 0.0),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: t,
        offset0: None,
    };
    m.add_wall(&w).unwrap();
    m.snapshot_to(p.with_file_name("b.ddc")).unwrap();
    p.with_file_name("b.ddc")
}

fn meta(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT CAST(value AS TEXT) FROM meta WHERE key = ?1", [key], |r| r.get(0)).ok()
}

fn put_mesh(db: &Connection, blob: &[u8]) {
    db.execute(
        "INSERT INTO mesh(level, category, name, positions, indices) VALUES(NULL, 'c', 'm', ?1, ?2)",
        rusqlite::params![blob, &blob[..16]],
    )
    .unwrap();
}

#[test]
fn same_content_gives_the_same_hash_and_one_changed_byte_changes_it() {
    let m1 = Model::open(":memory:").unwrap();
    let m2 = Model::open(":memory:").unwrap();
    let blob: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
    put_mesh(&m1.db, &blob);
    put_mesh(&m2.db, &blob);
    let h = content_hash_db(&m1.db).unwrap();
    assert_eq!(h, content_hash_db(&m2.db).unwrap());
    assert_eq!(h, content_hash_db(&m1.db).unwrap(), "repeatable");
    let mut other = blob.clone();
    other[999] ^= 1;
    m2.db.execute("UPDATE mesh SET positions = ?1", [&other]).unwrap();
    assert_ne!(h, content_hash_db(&m2.db).unwrap());
    // a blob and the same bytes as text are different values
    m2.db.execute("UPDATE mesh SET positions = ?1", [&blob]).unwrap();
    assert_eq!(h, content_hash_db(&m2.db).unwrap());
    m2.db.execute("UPDATE mesh SET positions = CAST(positions AS TEXT)", []).unwrap();
    assert_ne!(h, content_hash_db(&m2.db).unwrap(), "type is part of the hash");
}

#[test]
fn field_boundaries_and_lengths_are_part_of_the_hash() {
    let a = Model::open(":memory:").unwrap();
    let b = Model::open(":memory:").unwrap();
    for (m, cat, name) in [(&a, "ab", "c"), (&b, "a", "bc")] {
        m.db.execute(
            "INSERT INTO mesh(level, category, name, positions, indices) VALUES(NULL, ?1, ?2, x'00', x'00')",
            [cat, name],
        )
        .unwrap();
    }
    assert_ne!(content_hash_db(&a.db).unwrap(), content_hash_db(&b.db).unwrap());
    // 0.0 and -0.0 are different stored bits only in a column without numeric affinity:
    // `meta.value` is INTEGER and stores both as 0, `prop.value` has no type and keeps the sign
    let z = Model::open(":memory:").unwrap();
    let stored = || z.db.query_row("SELECT value FROM prop WHERE key = 'note'", [], |r| r.get::<_, f64>(0)).unwrap();
    let h0 = content_hash_db(&z.db).unwrap();
    z.db.execute("INSERT INTO prop(kind, ref, key, value, unit) VALUES('wall', 1, 'note', 0.0, '')", []).unwrap();
    assert_eq!(stored().to_bits(), 0.0f64.to_bits());
    let h1 = content_hash_db(&z.db).unwrap();
    z.db.execute("UPDATE prop SET value = -0.0 WHERE key = 'note'", []).unwrap();
    assert_eq!(stored().to_bits(), (-0.0f64).to_bits(), "the column keeps the sign");
    let h2 = content_hash_db(&z.db).unwrap();
    assert!(h0 != h1 && h1 != h2);
    z.db.execute("UPDATE prop SET value = 0.0 WHERE key = 'note'", []).unwrap();
    assert_eq!(content_hash_db(&z.db).unwrap(), h1, "only the value moved the hash");
    let m = Model::open(":memory:").unwrap();
    let m0 = content_hash_db(&m.db).unwrap();
    m.db.execute("INSERT INTO meta(key, value) VALUES('note', 1)", []).unwrap();
    let m1 = content_hash_db(&m.db).unwrap();
    m.db.execute("UPDATE meta SET value = 2 WHERE key = 'note'", []).unwrap();
    let m2 = content_hash_db(&m.db).unwrap();
    assert!(m0 != m1 && m1 != m2);
}

#[test]
fn the_hash_walks_the_tables_a_merge_compares() {
    let m = Model::open(":memory:").unwrap();
    let s = tables::load(&m.db, &[]).unwrap();
    let mut want: Vec<String> = s.tables.iter().map(|t| t.name.clone()).collect();
    want.extend(s.children.iter().map(|c| c.spec.table.to_string()));
    want.sort();
    assert!(want.iter().any(|n| n == "mesh") && want.iter().any(|n| n == "prop"));
    assert_eq!(tables::content_names(&m.db).unwrap(), want);
}

#[test]
fn hand_placed_marks_have_a_sum_of_their_own() {
    let p = saved();
    let db = Connection::open(&p).unwrap();
    let plain = content_hash_db(&db).unwrap();
    db.execute("INSERT INTO view_hand(vkind, ref, key, dx, dy) VALUES('3d', 0, 'level:A', 1.0, 0.0)", []).unwrap();
    assert_eq!(content_hash_db(&db).unwrap(), plain, "the main sum is the same with and without marks");
    drop(db);
    stamp_checksum(&p).unwrap();
    assert_eq!(verify_file(&p).unwrap(), Verified::Ok);
    let edit = |sql: &str| Connection::open(&p).unwrap().execute(sql, []).unwrap();
    edit("UPDATE view_hand SET dx = 2.0");
    assert!(matches!(verify_file(&p).unwrap(), Verified::Mismatch { .. }), "a changed mark is found");
    edit("DELETE FROM view_hand");
    assert!(matches!(verify_file(&p).unwrap(), Verified::Mismatch { .. }), "a removed mark is found");
    // saved last by another program: nothing to compare the marks with
    edit("UPDATE meta SET value = 'ddc 0.0.1' WHERE key = 'writer_stamp'");
    edit("INSERT INTO view_hand(vkind, ref, key, dx, dy) VALUES('3d', 0, 'level:A', 1.0, 0.0)");
    assert_eq!(verify_file(&p).unwrap(), Verified::MarksNotChecked);
}

#[test]
fn a_new_save_writes_the_v2_key_only_and_verifies() {
    let p = saved();
    stamp_checksum(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    assert!(meta(&db, CHECKSUM_KEY_V2).is_some());
    assert!(meta(&db, CHECKSUM_KEY).is_none(), "the old key is not kept");
    drop(db);
    assert_eq!(verify_file(&p).unwrap(), Verified::Ok);
    // damage after the stamp is found
    Connection::open(&p).unwrap().execute("UPDATE wall SET height = height + 1", []).unwrap();
    assert!(matches!(verify_file(&p).unwrap(), Verified::Mismatch { .. }));
}

#[test]
fn a_table_that_loses_all_its_rows_changes_the_sum() {
    let p = saved();
    stamp_checksum(&p).unwrap();
    assert_eq!(verify_file(&p).unwrap(), Verified::Ok);
    let db = Connection::open(&p).unwrap();
    let before = content_hash_db(&db).unwrap();
    assert_eq!(db.execute("DELETE FROM wall", []).unwrap(), 1, "the only wall");
    assert_ne!(content_hash_db(&db).unwrap(), before);
    drop(db);
    assert!(matches!(verify_file(&p).unwrap(), Verified::Mismatch { .. }));
}

#[test]
fn a_file_with_the_old_text_checksum_still_verifies() {
    let p = saved();
    {
        let db = Connection::open(&p).unwrap();
        db.execute("DELETE FROM meta WHERE key = ?1", [CHECKSUM_KEY_V2]).unwrap();
        let old = content_hash_db_legacy(&db).unwrap();
        db.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
            rusqlite::params![CHECKSUM_KEY, format!("{old:016x}")],
        )
        .unwrap();
    }
    assert_eq!(verify_file(&p).unwrap(), Verified::Ok, "old key, old method");
    Connection::open(&p).unwrap().execute("UPDATE wall SET height = height + 1", []).unwrap();
    assert!(matches!(verify_file(&p).unwrap(), Verified::Mismatch { .. }), "old files still catch damage");
    // saving it again moves it to the new key
    stamp_checksum(&p).unwrap();
    assert_eq!(verify_file(&p).unwrap(), Verified::Ok);
    assert!(meta(&Connection::open(&p).unwrap(), CHECKSUM_KEY).is_none());
}

/// A small file with tables whose reference order is not the order of their names.
const FIXTURE: &str = r#"
CREATE TABLE meta(key TEXT PRIMARY KEY, value INTEGER NOT NULL);
CREATE TABLE level(id INTEGER PRIMARY KEY, name TEXT NOT NULL, elevation REAL NOT NULL);
CREATE TABLE wall_type(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
CREATE TABLE wall(id INTEGER PRIMARY KEY, level INTEGER, wtype INTEGER, height REAL, note TEXT);
CREATE TABLE opening(id INTEGER PRIMARY KEY, wall INTEGER, width REAL);
CREATE TABLE mesh(id INTEGER PRIMARY KEY, level INTEGER, positions BLOB);
CREATE TABLE prop(kind TEXT, ref INTEGER, key TEXT, value, PRIMARY KEY(kind, ref, key));
CREATE TABLE wall_qty(wall INTEGER, volume REAL);
CREATE TABLE merge_peer(uid TEXT);
CREATE TABLE merge_map(uid TEXT);
CREATE TABLE view_phase(view TEXT, phase INTEGER);
CREATE TABLE view_option(view TEXT);
CREATE TABLE calc_settings(k TEXT);
INSERT INTO meta VALUES('title', 'House "A"'), ('grid', 7), ('project_uid', 'u-1'), ('view:plan', 3), ('schema_version', 61);
INSERT INTO level VALUES(1, 'L1', 0.0), (2, 'L2', 3.25);
INSERT INTO wall_type VALUES(5, 'brick');
INSERT INTO wall VALUES(10, 1, 5, 3.0, NULL), (11, 2, 5, 2.75, 'a\b');
INSERT INTO opening VALUES(20, 10, 0.9);
INSERT INTO mesh VALUES(30, 1, x'000102030405060708FF');
INSERT INTO prop VALUES('wall', 10, 'fire', 60), ('wall', 10, 'u', 0.24), ('wall', 11, 'mark', 'W-2');
INSERT INTO wall_qty VALUES(10, 1.5);
INSERT INTO view_phase VALUES('plan', 1);
"#;
/// Computed outside this code by a separate program from the released algorithm; that program also
/// gives the stored checksum of project files saved by 2.0.8.
const FIXTURE_2_0: &str = "636c888b823c115b";
/// The same after `content_checksum2` = [`FIXTURE_V2`] was added: 2.0.8 counts that key as content.
const FIXTURE_2_0_OVER_V2: &str = "df4a7558f2473f2e";
const FIXTURE_V2: &str = "6de08427265ee804";

fn fixture(stamps: &[(&str, &str)]) -> PathBuf {
    let p = tmp("fixture.ddc");
    let db = Connection::open(&p).unwrap();
    db.execute_batch(FIXTURE).unwrap();
    for s in stamps {
        db.execute("INSERT INTO meta(key, value) VALUES(?1, ?2)", [s.0, s.1]).unwrap();
    }
    p
}

#[test]
fn checksums_of_2_0_8_are_reproduced() {
    assert_eq!(verify_file(&fixture(&[(CHECKSUM_KEY, FIXTURE_2_0)])).unwrap(), Verified::Ok);
    let both = [(CHECKSUM_KEY, FIXTURE_2_0_OVER_V2), (CHECKSUM_KEY_V2, FIXTURE_V2)];
    assert_eq!(verify_file(&fixture(&both)).unwrap(), Verified::Ok, "saved by 2.0.8 over a new file");
}

#[test]
fn the_v2_checksum_is_pinned() {
    let p = fixture(&[(CHECKSUM_KEY_V2, FIXTURE_V2)]);
    let h = content_hash_db(&Connection::open(&p).unwrap()).unwrap();
    assert_eq!(format!("{h:016x}"), FIXTURE_V2);
    assert_eq!(verify_file(&p).unwrap(), Verified::Ok);
}

#[test]
fn a_new_file_saved_by_2_0_8_verifies_and_the_next_save_restamps_it() {
    let p = saved();
    stamp_checksum(&p).unwrap();
    {
        // 2.0.8: edits, copies all of meta, writes its own checksum and leaves the V2 key
        let db = Connection::open(&p).unwrap();
        db.execute("UPDATE wall SET height = height + 1", []).unwrap();
        let old = content_hash_db_legacy(&db).unwrap();
        db.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)",
            [CHECKSUM_KEY, format!("{old:016x}").as_str()],
        )
        .unwrap();
        assert!(meta(&db, CHECKSUM_KEY_V2).is_some(), "both keys are there");
    }
    assert_eq!(verify_file(&p).unwrap(), Verified::Ok);
    let next = p.with_file_name("next.ddc");
    let m = Model::open(p.to_str().unwrap()).unwrap();
    m.save_project_to(&next, &mut |_, _| Ok(())).unwrap();
    assert_eq!(verify_file(&next).unwrap(), Verified::Ok);
    let db = Connection::open(&next).unwrap();
    assert!(meta(&db, CHECKSUM_KEY).is_none() && meta(&db, CHECKSUM_KEY_V2).is_some());
    db.execute("UPDATE wall SET height = height + 1", []).unwrap();
    assert!(matches!(verify_file(&next).unwrap(), Verified::Mismatch { .. }));
}

#[test]
fn a_checksum_that_reads_as_a_number_still_matches() {
    let m = Model::open(":memory:").unwrap();
    for text in ["0000001234567890", "1234567890123e45", "00000000000000ab"] {
        m.db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", [CHECKSUM_KEY_V2, text]).unwrap();
        assert!(stamp_is(&m.db, CHECKSUM_KEY_V2, text).unwrap(), "{text}");
        assert!(!stamp_is(&m.db, CHECKSUM_KEY_V2, "0000001234567891").unwrap(), "{text}");
    }
}

#[test]
fn a_flip_of_bit_63_is_not_undone_by_the_next_word() {
    let (hi, both) = (1u64 << 63, (1u64 << 63) | (1 << 31));
    let two = |a: u64, b: u64| {
        let mut h = Sum(1);
        h.word(a);
        h.word(b);
        h.0
    };
    assert_ne!(two(5, 6), two(5 ^ hi, 6 ^ both), "word");
    let m = Model::open(":memory:").unwrap();
    let mut blob: Vec<u8> = (0..64).collect();
    put_mesh(&m.db, &blob);
    let h = content_hash_db(&m.db).unwrap();
    // little endian: bit 63 of word 2, bits 63 and 31 of word 3
    for i in [23, 31, 27] {
        blob[i] ^= 0x80;
    }
    m.db.execute("UPDATE mesh SET positions = ?1", [&blob]).unwrap();
    assert_ne!(h, content_hash_db(&m.db).unwrap(), "blob");
}

#[test]
fn neither_checksum_key_counts_as_content() {
    let p = saved();
    let db = Connection::open(&p).unwrap();
    let before = content_hash_db(&db).unwrap();
    for k in [CHECKSUM_KEY, CHECKSUM_KEY_V2] {
        db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, 'x')", [k]).unwrap();
    }
    assert_eq!(content_hash_db(&db).unwrap(), before);
}

/// 8 MB mesh blob. The text path builds ~5x the bytes as `Debug` text and hashes that;
/// the raw path must stay far below it and under a fixed bound on any CI machine.
#[test]
fn hashing_a_large_blob_is_fast_and_far_below_the_text_path() {
    let m = Model::open(":memory:").unwrap();
    let blob: Vec<u8> = (0..8usize << 20).map(|i| (i.wrapping_mul(2654435761) >> 7) as u8).collect();
    put_mesh(&m.db, &blob);
    let t = Instant::now();
    let fast = content_hash_db(&m.db).unwrap();
    let fast_ms = t.elapsed().as_millis();
    let t = Instant::now();
    let slow = content_hash_db_legacy(&m.db).unwrap();
    let slow_ms = t.elapsed().as_millis();
    assert_ne!(fast, slow, "two methods, two values");
    assert!(fast_ms < 1000, "8 MB blob took {fast_ms} ms");
    assert!(
        fast_ms * 10 < slow_ms,
        "raw-byte hash {fast_ms} ms is not 10x below the text hash {slow_ms} ms"
    );
}
