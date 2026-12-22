// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The content checksum a save writes: equal content, per-type raw-byte hashing, files of
//! releases with the old text hash, and the cost of hashing a large mesh blob.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rusqlite::Connection;

use super::*;
use crate::file::{stamp_checksum, verify_file, Verified, CHECKSUM_KEY, CHECKSUM_KEY_V2};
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
