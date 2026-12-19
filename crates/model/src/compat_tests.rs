// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Golden files of earlier releases (`tests/data/golden`, a house made by `ddc run --new` of
//! that release, zlib-packed), forward compatibility and saving for an earlier release.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::*;
use crate::schema::{MIN_READER, VERSION};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-compat-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The golden file of `release` unpacked to `d`.
fn golden(d: &Path, release: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/golden/house_{release}.ddc.z"));
    let packed = std::fs::read(&src).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib(&packed).expect("zlib");
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    let p = d.join(format!("house_{release}.ddc"));
    std::fs::write(&p, bytes).unwrap();
    p
}

fn raw(p: &Path) -> Connection {
    Connection::open(p).unwrap()
}

fn meta(db: &Connection, key: &str) -> Option<i64> {
    db.query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key=?1", [key], |r| r.get(0)).ok()
}

fn count(db: &Connection, t: &str) -> i64 {
    db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap()
}

/// Rows of `a` missing from `b`, per table of `a`, over the columns `a` has. Derived `*_qty`
/// tables are recomputed by every build: only their row counts must match. `meta` is compared
/// without the format keys.
fn missing_rows(a: &Path, b: &Path) -> Vec<String> {
    let db = raw(a);
    db.execute("ATTACH DATABASE ?1 AS other", [b.to_str().unwrap()]).unwrap();
    let sa = shape(&db).unwrap();
    let mut out = vec![];
    for (t, cols) in &sa.tables {
        let has: i64 = db
            .query_row("SELECT count(*) FROM other.sqlite_master WHERE type='table' AND name=?1", [t], |r| r.get(0))
            .unwrap();
        if has == 0 {
            if count(&db, &format!("main.\"{t}\"")) > 0 {
                out.push(format!("{t}: table gone"));
            }
            continue;
        }
        if t.ends_with("_qty") {
            let (x, y) = (count(&db, &format!("main.\"{t}\"")), count(&db, &format!("other.\"{t}\"")));
            if x != y {
                out.push(format!("{t}: {x} rows, then {y}"));
            }
            continue;
        }
        let list = cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
        let only = if t == "meta" {
            " WHERE key NOT IN ('schema_version','min_reader','min_reader_for')"
        } else {
            ""
        };
        let n: i64 = db
            .query_row(
                &format!("SELECT count(*) FROM (SELECT {list} FROM main.\"{t}\"{only} EXCEPT SELECT {list} FROM other.\"{t}\")"),
                [],
                |r| r.get(0),
            )
            .unwrap_or_else(|e| panic!("{t}: {e}"));
        if n > 0 {
            out.push(format!("{t}: {n} rows differ"));
        }
    }
    out
}

#[test]
fn files_of_earlier_releases_open_and_keep_every_row() {
    let d = dir("golden");
    for (rel, format) in [("1.6.0", 57), ("1.7.0", 58)] {
        let old = golden(&d, rel);
        let before = d.join(format!("before_{rel}.ddc"));
        std::fs::copy(&old, &before).unwrap();
        assert_eq!(meta(&raw(&old), "schema_version"), Some(format), "{rel}");
        let m = Model::open(old.to_str().unwrap()).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(m.schema_version().unwrap(), VERSION, "{rel}");
        for (t, n) in [("level", 2), ("wall", 4), ("opening", 3), ("room", 1), ("wall_type", 3)] {
            assert_eq!(count(&m.db, t), n, "{rel}: {t}");
        }
        drop(m);
        assert_eq!(missing_rows(&before, &old), Vec::<String>::new(), "{rel}: opening lost rows");
    }
}

#[test]
fn a_saved_and_reopened_file_keeps_every_row() {
    let d = dir("resave");
    let old = golden(&d, "1.7.0");
    let m = Model::open(old.to_str().unwrap()).unwrap();
    let a = d.join("a.ddc");
    let b = d.join("b.ddc");
    m.snapshot_to(&a).unwrap();
    drop(m);
    let m = Model::open(a.to_str().unwrap()).unwrap();
    m.snapshot_to(&b).unwrap();
    drop(m);
    assert_eq!(missing_rows(&a, &b), Vec::<String>::new());
    assert_eq!(missing_rows(&b, &a), Vec::<String>::new());
}

#[test]
fn release_names_pick_the_format_of_the_line() {
    assert_eq!(release("1.6").map(|r| r.schema), Some(57));
    assert_eq!(release("1.6.2").map(|r| r.schema), Some(57));
    assert_eq!(release("v1.7.0").map(|r| r.schema), Some(58));
    for bad in ["1.5", "2.0", "1", "", "1.6.x", "latest"] {
        assert_eq!(release(bad), None, "{bad}");
    }
    let last = RELEASES.last().unwrap();
    assert!(last.schema <= VERSION, "a release format above this build");
}

#[test]
fn the_release_schemas_are_the_ones_their_builds_wrote() {
    let d = dir("shapes");
    for (rel, name) in [("1.6.0", "1.6"), ("1.7.0", "1.7")] {
        let file = shape(&raw(&golden(&d, rel))).unwrap();
        let want = shape(&release(name).unwrap().empty_db().unwrap()).unwrap();
        assert_eq!(file, want, "{rel}");
    }
}

#[test]
fn saved_for_1_6_has_its_schema_and_names_what_was_left_out() {
    let d = dir("down16");
    let m = Model::open(golden(&d, "1.7.0").to_str().unwrap()).unwrap();
    let out = d.join("for16.ddc");
    let rep = m.save_for_release(&out, "1.6").unwrap();
    assert_eq!((rep.release.as_str(), rep.schema), ("1.6", 57));
    let db = raw(&out);
    assert_eq!(meta(&db, "schema_version"), Some(57));
    assert_eq!(meta(&db, "min_reader"), None);
    let want = shape(&release("1.6").unwrap().empty_db().unwrap()).unwrap();
    assert_eq!(shape(&db).unwrap(), want, "the copy has exactly the tables of 1.6");
    let lost: Vec<(&str, i64)> = rep.lost().map(|x| (x.table.as_str(), x.rows)).collect();
    assert_eq!(lost, vec![("wall_layer_flag", 6)], "{:?}", rep.lines());
    assert!(rep.dropped.iter().any(|x| x.table == "scope_intent" && x.rows == 0));
    assert!(rep.lines()[0].starts_with("wall_layer_flag: 6 rows not kept"), "{:?}", rep.lines());
    // the project itself is untouched
    assert_eq!(m.schema_version().unwrap(), VERSION);
    assert_eq!(count(&m.db, "wall_layer_flag"), 6);
    for (t, n) in [("wall", 4), ("opening", 3), ("room", 1)] {
        assert_eq!(count(&db, t), n, "{t}");
    }
}

#[test]
fn a_1_6_file_goes_up_and_back_down_without_loss() {
    let d = dir("updown");
    let old = golden(&d, "1.6.0");
    let before = d.join("before.ddc");
    std::fs::copy(&old, &before).unwrap();
    let m = Model::open(old.to_str().unwrap()).unwrap();
    let out = d.join("back16.ddc");
    let rep = m.save_for_release(&out, "1.6.0").unwrap();
    drop(m);
    assert_eq!(meta(&raw(&out), "schema_version"), Some(57));
    assert_eq!(missing_rows(&before, &out), Vec::<String>::new(), "{:?}", rep.lines());
    // settings a later build adds to `meta` (keys 1.6 ignores) may stay; no other row is new
    let extra: Vec<String> = missing_rows(&out, &before).into_iter().filter(|l| !l.starts_with("meta:")).collect();
    assert_eq!(extra, Vec::<String>::new(), "{:?}", rep.lines());
    // the copy opens again in this build and comes back up
    let again = Model::open(out.to_str().unwrap()).unwrap();
    assert_eq!(again.schema_version().unwrap(), VERSION);
}

#[test]
fn saved_for_1_7_by_this_build_leaves_nothing_out() {
    let d = dir("down17");
    let m = Model::open(golden(&d, "1.7.0").to_str().unwrap()).unwrap();
    let out = d.join("for17.ddc");
    let rep = m.save_for_release(&out, "1.7").unwrap();
    assert_eq!(rep.lost().count(), 0, "{:?}", rep.lines());
    assert_eq!(rep.undo_steps_cleared, 0);
    assert_eq!(rep.lines(), vec!["saved for release 1.7: nothing left out".to_string()]);
    let want = shape(&release("1.7").unwrap().empty_db().unwrap()).unwrap();
    assert_eq!(shape(&raw(&out)).unwrap(), want);
}

#[test]
fn an_unknown_release_is_refused_and_writes_nothing() {
    let d = dir("unknown");
    let m = Model::open(":memory:").unwrap();
    let out = d.join("x.ddc");
    let e = m.save_for_release(&out, "1.5").unwrap_err();
    assert!(e.to_string().contains("expected 1.6 or 1.7"), "{e}");
    assert!(!out.exists());
}

/// A file of format VERSION + 1 written by a build that allows this one to read it.
fn newer_file(d: &Path, min_reader: i64, made_for: i64) -> PathBuf {
    let p = d.join(format!("newer_{min_reader}_{made_for}.ddc"));
    let mut m = Model::open(p.to_str().unwrap()).unwrap();
    m.add_level("Ground", 0.0).unwrap();
    drop(m);
    let db = raw(&p);
    db.execute_batch(&format!(
        "UPDATE meta SET value={} WHERE key='schema_version';
         INSERT OR REPLACE INTO meta(key, value) VALUES ('min_reader', {min_reader}), ('min_reader_for', {made_for});
         CREATE TABLE later_feature(id INTEGER PRIMARY KEY, note TEXT NOT NULL);
         INSERT INTO later_feature VALUES (1, 'kept');
         ALTER TABLE level ADD COLUMN later_note TEXT;
         UPDATE level SET later_note='kept too';",
        VERSION + 1
    ))
    .unwrap();
    p
}

#[test]
fn a_newer_file_that_allows_this_build_opens_and_keeps_what_it_does_not_know() {
    let d = dir("fwd");
    let p = newer_file(&d, VERSION, VERSION + 1);
    let mut m = Model::open(p.to_str().unwrap()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.schema_version().unwrap(), VERSION + 1, "the version is never lowered");
    m.add_level("First", 3.0).unwrap();
    let out = d.join("edited.ddc");
    m.snapshot_to(&out).unwrap();
    drop(m);
    let db = raw(&out);
    assert_eq!(meta(&db, "schema_version"), Some(VERSION + 1));
    assert_eq!(meta(&db, "min_reader"), Some(VERSION));
    let kept: String = db.query_row("SELECT note FROM later_feature", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, "kept");
    let n: i64 = db
        .query_row("SELECT count(*) FROM level WHERE later_note='kept too'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
    assert_eq!(count(&db, "level"), 2);
    // a copy for an earlier release is refused: this build cannot judge the newer tables
    let m = Model::open(out.to_str().unwrap()).unwrap();
    assert!(matches!(m.save_for_release(d.join("no.ddc"), "1.7"), Err(Error::NewerVersion { .. })));
}

#[test]
fn a_newer_file_this_build_may_not_read_is_refused_untouched() {
    let d = dir("fwdno");
    // the writer needs a newer reader; a claim made for another version does not count
    for (min, made_for) in [(VERSION + 1, VERSION + 1), (VERSION, VERSION)] {
        let p = newer_file(&d, min, made_for);
        let bytes = std::fs::read(&p).unwrap();
        let e = Model::open(p.to_str().unwrap()).err().expect("refused");
        assert!(
            matches!(e, Error::NewerVersion { found, supported } if found == VERSION + 1 && supported == VERSION),
            "{e}"
        );
        assert_eq!(std::fs::read(&p).unwrap(), bytes, "the refused file is not changed");
    }
}

#[test]
fn a_new_file_names_its_oldest_reader() {
    let d = dir("claim");
    let p = d.join("new.ddc");
    drop(Model::open(p.to_str().unwrap()).unwrap());
    let db = raw(&p);
    assert_eq!(meta(&db, "min_reader"), Some(MIN_READER));
    assert_eq!(meta(&db, "min_reader_for"), Some(VERSION));
    assert!(MIN_READER <= VERSION);
}

/// The rule behind `min_reader`: a column added after the oldest allowed reader must take a
/// value that reader does not write (nullable or with a default), otherwise its inserts fail.
/// A step that breaks this must raise `schema::MIN_READER` and add that release here.
#[test]
fn columns_added_after_the_oldest_reader_take_a_default() {
    let base = RELEASES
        .iter()
        .find(|r| r.schema == MIN_READER)
        .expect("RELEASES has the schema of MIN_READER");
    let old = base.empty_db().unwrap();
    let fresh = Model::open(":memory:").unwrap();
    let shape_old = shape(&old).unwrap();
    let mut bad = vec![];
    for (t, cols) in &shape(&fresh.db).unwrap().tables {
        let Some(known) = shape_old.tables.get(t) else { continue };
        for c in cols.difference(known) {
            let (notnull, dflt): (bool, Option<String>) = fresh
                .db
                .query_row("SELECT \"notnull\", dflt_value FROM pragma_table_info(?1) WHERE name=?2", [t, c], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            if notnull && dflt.is_none() {
                bad.push(format!("{t}.{c}"));
            }
        }
    }
    assert!(bad.is_empty(), "NOT NULL without a default since format {MIN_READER}: {bad:?}");
}

/// A duct drawn before the turn of a section was stored keeps every point of its body, through an
/// edit too; a turn given by hand lays it as a new one.
#[test]
fn a_duct_of_an_older_file_keeps_the_place_it_had() {
    use ddc_geom::{mep, v3};
    let d = dir("roll");
    let p = golden(&d, "1.7.0");
    let db = raw(&p);
    db.execute_batch(
        "INSERT INTO mep_system(id,name,kind,color) VALUES(1,'Supply','supply_air',255);
         INSERT INTO mep_run(id,system,level,domain,shape,w,h,wall,insulation,lining,slope,points,cap0,cap1)
         VALUES(1,1,1,'duct','rect',0.6,0.25,0.001,0,0,0,'0 0 0;0 0 2;4 0 2;4 4 2',0,0);",
    )
    .unwrap();
    drop(db);
    let mut m = Model::open(p.to_str().unwrap()).unwrap();
    let s = m.mep_run(1).unwrap();
    assert_eq!(s.roll, None);
    let pts = [v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 2.0), v3(4.0, 0.0, 2.0), v3(4.0, 4.0, 2.0)];
    let was = mep::route(&pts, &|u| s.radius(u), (0.0, 0.0)).unwrap();
    let now = |m: &Model| m.mep_network(None).unwrap().pieces.into_iter().map(|x| x.1).collect::<Vec<_>>();
    assert_eq!(now(&m), was);
    // along x after the rise it stood on its edge, 0.6 m high and its walls
    let high = |m: &Model| {
        let z: Vec<f64> = m.mep_section((1.0, 0.0, 0.0), 2.0).unwrap()[0].1.iter().map(|q| q.2).collect();
        z.iter().copied().fold(f64::MIN, f64::max) - z.iter().copied().fold(f64::MAX, f64::min)
    };
    assert!((high(&m) - 0.602).abs() < 1e-9, "{}", high(&m));
    let mut edited = s.clone();
    edited.section.insulation = 0.03;
    m.mep_edit_run(1, &edited).unwrap();
    assert_eq!((m.mep_run(1).unwrap().roll, now(&m)), (None, was));
    edited.roll = Some(0.0);
    edited.section.insulation = 0.0;
    m.mep_edit_run(1, &edited).unwrap();
    assert!((high(&m) - 0.252).abs() < 1e-9, "{}", high(&m));
}
