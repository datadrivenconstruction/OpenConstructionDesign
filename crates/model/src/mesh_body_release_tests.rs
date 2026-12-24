// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Step 67 on files that published programs wrote: the upgrade, shared bodies, what stays
//! untouched when it cannot be done.

use std::fs;
use std::path::{Path, PathBuf};

use crate::mesh_body::{self, Bodies, SHARED_MIN_READER};
use crate::{open_project_copy, save_project_file, verify_file, Model, Verified};

/// Six equal boxes imported from IFC, saved by the published 2.1.0 (format 63).
const F210: &str = "furniture_2.1.0.ddc.z";
/// A house saved by the published 2.0.8.
const F208: &str = "house_2.0.8_annot.ddc.z";

fn unpack(tag: &str, name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ddc-step67-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/golden").join(name);
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib(&fs::read(src).unwrap()).expect("zlib");
    let file = dir.join("old.ddc");
    fs::write(&file, bytes).unwrap();
    (dir, file)
}

/// (stored format, whether `mesh_body` is there), read without opening the file as a model.
fn on_disk(p: &Path) -> (i64, bool) {
    let c = rusqlite::Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let v = c.query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0)).unwrap();
    let t = "SELECT count(*) FROM sqlite_master WHERE name='mesh_body' AND type='table'";
    let n: i64 = c.query_row(t, [], |r| r.get(0)).unwrap();
    (v, n == 1)
}

fn min_reader(m: &Model) -> i64 {
    m.sql().query_row("SELECT value FROM meta WHERE key='min_reader'", [], |r| r.get(0)).unwrap()
}

fn worlds(m: &Model) -> Vec<(Vec<u8>, Vec<u8>)> {
    let ids = m.meshes(None).unwrap();
    ids.iter().map(|i| mesh_body::world(m.sql(), *i).unwrap().unwrap()).collect()
}

/// Stores the meshes the way an import does.
fn share(m: &Model) {
    let db = m.sql();
    let mut bodies = Bodies::default();
    for id in m.meshes(None).unwrap() {
        let (pb, ib) = mesh_body::world(db, id).unwrap().unwrap();
        let world: Vec<[f64; 3]> = pb
            .chunks_exact(24)
            .map(|c| std::array::from_fn(|k| f64::from_le_bytes(c[k * 8..k * 8 + 8].try_into().unwrap())))
            .collect();
        let idx: Vec<u32> = ib.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let (p, i) = bodies.values(db, None, None, &world, &idx).unwrap();
        db.execute("UPDATE mesh SET positions=?2, indices=?3 WHERE id=?1", rusqlite::params![id, p, i]).unwrap();
        bodies.wrote(id);
    }
    assert!(bodies.refs > 0, "equal meshes were not shared");
    mesh_body::claim_reader(db).unwrap();
}

#[test]
fn a_2_1_0_project_is_backed_up_and_keeps_its_plain_meshes() {
    let (dir, file) = unpack("210", F210);
    assert_eq!(verify_file(&file).unwrap(), Verified::Ok, "as 2.1.0 left it");
    let before = fs::read(&file).unwrap();
    let o = open_project_copy(&file, &dir.join("work.ddc"), true, &mut |_, _| Ok(())).unwrap();
    assert_eq!(o.upgraded_from, Some(63));
    assert_eq!(o.model.schema_version().unwrap(), 67);
    assert_eq!(fs::read(&file).unwrap(), before, "opening writes nothing into the file");
    assert_eq!(on_disk(&o.backup.unwrap()), (63, false));
    assert_eq!(o.model.meshes(None).unwrap().len(), 6);
    assert_eq!(o.model.mesh_body_totals().unwrap(), (0, 0));
    assert!(min_reader(&o.model) < SHARED_MIN_READER);
    let _ = fs::remove_dir_all(&dir);
}

/// Every row of every table of `of`, read from `p` through the columns `of` has; `meta` holds
/// the format numbers, which the upgrade is meant to change.
fn rows(p: &Path, of: &Path) -> Vec<(String, Vec<String>)> {
    let ro = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let old = rusqlite::Connection::open_with_flags(of, ro).unwrap();
    let new = rusqlite::Connection::open_with_flags(p, ro).unwrap();
    let q = "SELECT name FROM sqlite_master WHERE type='table' AND name<>'meta' AND name NOT LIKE 'sqlite_%' ORDER BY name";
    let names: Vec<String> =
        old.prepare(q).unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let table = |t: &String| {
        let cols: Vec<String> = old
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .unwrap()
            .query_map([t], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|c| format!("\"{}\"", c.unwrap()))
            .collect();
        let mut st = new.prepare(&format!("SELECT {} FROM \"{t}\"", cols.join(","))).unwrap();
        let mut all: Vec<String> = st
            .query_map([], |r| {
                (0..cols.len()).map(|k| r.get::<_, rusqlite::types::Value>(k)).collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
            .map(|v| format!("{:?}", v.unwrap()))
            .collect();
        all.sort();
        (t.clone(), all)
    };
    names.iter().map(table).collect()
}

#[test]
fn a_2_1_0_project_opened_and_saved_keeps_every_row() {
    let (dir, file) = unpack("210rows", F210);
    let orig = dir.join("orig.ddc");
    fs::copy(&file, &orig).unwrap();
    let work = dir.join("work.ddc");
    let m = open_project_copy(&file, &work, true, &mut |_, _| Ok(())).unwrap().model;
    drop(m);
    save_project_file(&work, &file, &mut |_, _| Ok(())).unwrap();
    assert_eq!(verify_file(&file).unwrap(), Verified::Ok);
    assert_eq!(on_disk(&file), (67, true));
    let (before, after) = (rows(&orig, &orig), rows(&file, &orig));
    assert!(before.iter().any(|(t, r)| t == "mesh" && r.len() == 6), "the fixture holds six meshes");
    for ((t, b), (_, a)) in before.iter().zip(&after) {
        assert_eq!(a, b, "table {t}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shared_bodies_in_a_2_1_0_project_survive_undo_and_save_and_keep_2_1_0_out() {
    let (dir, file) = unpack("210share", F210);
    let work = dir.join("work.ddc");
    let mut m = open_project_copy(&file, &work, true, &mut |_, _| Ok(())).unwrap().model;
    let plain = worlds(&m);
    share(&m);
    assert_eq!(worlds(&m), plain);
    assert_eq!(m.mesh_body_totals().unwrap().0, 1, "six equal boxes are one body");
    // 2.1.0 reads up to format 63
    assert_eq!((m.schema_version().unwrap(), min_reader(&m)), (67, 67));
    let id = m.meshes(None).unwrap()[1];
    m.move_mesh(id, (5.0, 0.0, 0.0)).unwrap();
    let moved = worlds(&m);
    assert_ne!(moved, plain);
    m.undo().unwrap();
    assert_eq!(worlds(&m), plain);
    m.move_mesh(id, (5.0, 0.0, 0.0)).unwrap();
    assert_eq!(worlds(&m), moved);
    drop(m);
    save_project_file(&work, &file, &mut |_, _| Ok(())).unwrap();
    assert_eq!(verify_file(&file).unwrap(), Verified::Ok);
    let back = Model::open(file.to_str().unwrap()).unwrap();
    assert_eq!(worlds(&back), moved);
    assert_eq!(min_reader(&back), 67);
    drop(back);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_2_0_8_project_takes_shared_bodies() {
    let (dir, file) = unpack("208", F208);
    let mut m = Model::open(file.to_str().unwrap()).unwrap();
    assert_eq!(m.schema_version().unwrap(), 67);
    assert_eq!(on_disk(&dir.join("old.ddc.bak-v61")), (61, false));
    let mut g = ddc_geom::mesh::Mesh::default();
    g.positions = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].map(|p| ddc_geom::v3(p[0], p[1], 0.0)).to_vec();
    g.triangles = vec![[0, 1, 2]];
    g.face_of = vec![0];
    for name in ["a", "b"] {
        m.add_mesh(None, "Proxy", name, &g).unwrap();
    }
    let plain = worlds(&m);
    share(&m);
    assert_eq!(worlds(&m), plain);
    assert_eq!(min_reader(&m), 67);
    drop(m);
    assert_eq!(worlds(&Model::open(file.to_str().unwrap()).unwrap()), plain);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_upgrade_to_67_that_fails_leaves_the_old_project_as_it_was() {
    let (dir, file) = unpack("210half", F210);
    // the step's table cannot be made: the name is taken
    let raw = rusqlite::Connection::open(&file).unwrap();
    raw.execute_batch("CREATE INDEX mesh_body ON level(name)").unwrap();
    drop(raw);
    assert!(Model::open(file.to_str().unwrap()).is_err());
    assert_eq!(on_disk(&file), (63, false), "nothing of the upgrade stays");
    assert_eq!(on_disk(&dir.join("old.ddc.bak-v63")), (63, false));
    rusqlite::Connection::open(&file).unwrap().execute_batch("DROP INDEX mesh_body").unwrap();
    assert_eq!(Model::open(file.to_str().unwrap()).unwrap().meshes(None).unwrap().len(), 6);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_stopped_open_or_save_leaves_the_old_file_byte_for_byte() {
    let (dir, file) = unpack("210stop", F210);
    let before = fs::read(&file).unwrap();
    let stop = &mut |_: u64, _: u64| -> Result<(), crate::Error> { Err(crate::Error::Invalid("stopped".into())) };
    assert!(open_project_copy(&file, &dir.join("w1.ddc"), false, stop).is_err());
    assert_eq!(fs::read(&file).unwrap(), before);
    let work = dir.join("w2.ddc");
    let m = open_project_copy(&file, &work, false, &mut |_, _| Ok(())).unwrap().model;
    share(&m);
    drop(m);
    assert!(save_project_file(&work, &file, stop).is_err());
    assert_eq!(fs::read(&file).unwrap(), before);
    let left = fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".tmp-"));
    assert!(!left, "a temporary file stayed");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[allow(clippy::permissions_set_readonly_false)]
fn a_read_only_2_1_0_file_is_not_written() {
    let (dir, file) = unpack("210ro", F210);
    let before = fs::read(&file).unwrap();
    let mut p = fs::metadata(&file).unwrap().permissions();
    p.set_readonly(true);
    fs::set_permissions(&file, p.clone()).unwrap();
    let o = open_project_copy(&file, &dir.join("work.ddc"), true, &mut |_, _| Ok(())).unwrap();
    share(&o.model);
    drop(o);
    assert!(Model::open(file.to_str().unwrap()).is_err(), "an upgrade in place needs a writable file");
    assert_eq!(fs::read(&file).unwrap(), before);
    for e in fs::read_dir(&dir).unwrap().flatten() {
        let mut p = e.metadata().unwrap().permissions();
        p.set_readonly(false);
        let _ = fs::set_permissions(e.path(), p);
    }
    let _ = fs::remove_dir_all(&dir);
}
