// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Golden files of earlier releases (`tests/data/golden`, a house made by `ddc run --new` of
//! that release, zlib-packed), forward compatibility and saving for an earlier release.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::*;
use crate::schema::{MIN_READER, VERSION};
use crate::{LayerSpec, WallSpec};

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
/// without the format keys and the name of the program that saved last.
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
            " WHERE key NOT IN ('schema_version','min_reader','min_reader_for','writer_stamp')"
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

/// Written by 2.1.4: two curtain walls whose last field is 1 cm wide, one of them edited in the grid
/// editor, and three beams at 60 degrees to their columns: level, sloping, set off to one side.
#[test]
fn a_2_1_4_project_keeps_what_was_set_in_a_field_without_room() {
    use crate::{LineSections, PanelKind, PanelSpec, PanelWithoutRoom};
    use ddc_geom::curtain::Section;
    use ddc_geom::curtain_edit::PanelType;
    let near = |what: &str, a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{what}: {a}, by hand {b}");
    let d = dir("edges214");
    let old = golden(&d, "2.1.4_edges");
    let before = d.join("before.ddc");
    std::fs::copy(&old, &before).unwrap();
    let hand = Section::Rect { w: 0.06, d: 0.2 };
    let check = |m: &Model| -> Vec<f64> {
        let walls = m.curtain_walls().unwrap();
        let [typed, edited] = walls[..] else { panic!("{walls:?}") };
        let l = m.curtain_layout(typed).unwrap();
        assert_eq!(l.spec.lines, LineSections { u: vec![(4, None, hand)], v: vec![] });
        let at = |i: usize, j: usize| {
            let k = l.layout.cells.iter().position(|c| (c.i, c.j) == (i, j)).unwrap();
            l.panels[k].clone()
        };
        let set = |kind: PanelKind, name: &str| PanelSpec { kind, name: name.into(), swing_side: true, swing_hinge: true };
        assert_eq!(at(3, 0), set(PanelKind::Door, "Next to it"));
        assert_eq!(at(4, 0), set(PanelKind::Door, "Last"));
        assert_eq!(at(4, 1), set(PanelKind::Solid, "Plate"));
        let e = m.curtain_edit(edited).unwrap().unwrap();
        assert_eq!(e.section((true, 4, 0)), hand);
        let doors = [((3, 0), PanelType::Door), ((4, 0), PanelType::Door)];
        assert_eq!(e.panel.into_iter().collect::<Vec<_>>(), doors);
        // the door without room is told, in both walls
        let told: Vec<(i64, PanelWithoutRoom)> =
            m.cut_warnings().unwrap().iter().filter_map(|w| Some((w.id, PanelWithoutRoom::parse(&w.message)?))).collect();
        let lost = |row: usize| PanelWithoutRoom { column: 5, row };
        assert_eq!(told, [(typed, lost(1)), (typed, lost(2)), (edited, lost(1))]);
        // By hand: four fields 5.76 wide in all between mullions of 5 cm, three rows 2.8 high in all, five
        // verticals of 3 m, four horizontals. In the edited wall the sill under the door (1.435) is gone.
        // 2.1.4 had 15 panels, 16.156 and 16.237625 m2, 41.08 and 39.645 m: this release changes them.
        for (id, sill) in [(typed, 0.0), (edited, 1.435)] {
            let q = m.curtain_quantities(id).unwrap();
            assert_eq!((q.doors, q.panels), (1, 12));
            near("panel area", q.panel_area, 5.76 * 2.8 + sill * 0.05);
            near("mullions", q.mullion_length, 5.0 * 3.0 + 4.0 * 5.76 - sill);
        }
        let mut st = m.db.prepare("SELECT id FROM beam ORDER BY id").unwrap();
        let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(ids.len(), 3);
        for id in &ids {
            // nothing of a beam in its column of 40 cm, whose face lies at y = 0.2
            let low = m.member_mesh("beam", *id).unwrap().positions.iter().map(|p| p.y).fold(f64::MAX, f64::min);
            assert!((low - 0.2).abs() < 1e-6, "beam {id}: {low}");
        }
        ids.iter().map(|id| m.beam_quantities(*id).unwrap().volume).collect()
    };
    let m = Model::open(old.to_str().unwrap()).unwrap();
    let first = check(&m);
    // stored figures of an earlier version stay as they are until they are recomputed
    for (v, was) in first.iter().zip([0.2261435935, 0.2331034807, 0.2261435935]) {
        near("beam as 2.1.4 had it", *v, was);
    }
    let saved = d.join("saved.ddc");
    m.snapshot_to(&saved).unwrap();
    drop(m);
    assert_eq!(missing_rows(&before, &saved), Vec::<String>::new());
    // the save signs the file as its own and keeps the name of the version its figures are from
    let named = |p: &Path, key: &str| -> Option<String> {
        raw(p).query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).ok()
    };
    assert_eq!(named(&before, "writer_stamp").as_deref(), Some("ddc 2.1.4"));
    assert_eq!(named(&saved, "writer_stamp"), Some(crate::finite::writer()));
    assert_eq!(named(&saved, "pref:figures_from").as_deref(), Some("ddc 2.1.4"));
    let mut m = Model::open(saved.to_str().unwrap()).unwrap();
    assert_eq!(check(&m), first);
    m.recalculate().unwrap();
    let now = check(&m);
    // By hand: section times the length of its middle line from the face at y = 0.2. The middle line lies
    // on the beam line; 15 cm under it, square to the slope of 1 in 4; 10 cm beside it.
    let sin60 = 60f64.to_radians().sin();
    let len = 17f64.sqrt();
    let (up, along) = (1.0 / len, 4.0 / len);
    near("level beam", now[0], 0.06 * (4.0 - 0.2 / sin60));
    near("sloping beam", now[1], 0.06 * (len - (0.2 - 0.15 * up * sin60) / (along * sin60)));
    near("beam set off", now[2], 0.06 * (4.0 - (0.2 - 0.1 * 0.5) / sin60));
    // what the warning promises: a wider field brings all of it back
    // the mullion set by hand is a whole line of 3 m in the first wall, in the second only its lowest row
    let walls = m.curtain_walls().unwrap();
    for (id, typed) in [(walls[0], true), (walls[1], false)] {
        let mut s = m.curtain_wall(id).unwrap();
        s.b.0 = 6.5;
        m.set_curtain_wall(id, &s).unwrap();
        let q = m.curtain_quantities(id).unwrap();
        assert_eq!((q.doors, q.panels), (2, 15));
        let l = m.curtain_layout(id).unwrap();
        let set: Vec<f64> =
            l.layout.bars.iter().filter(|b| b.vertical && b.line == 4 && b.section == hand).map(|b| b.length()).collect();
        assert_eq!(set.len(), 1);
        assert_eq!((set[0] - 3.0).abs() < 1e-9, typed, "{set:?}");
        let plates = l.panels.iter().filter(|p| p.kind == PanelKind::Solid && p.name == "Plate").count();
        assert_eq!(plates, usize::from(typed));
    }
    assert!(m.cut_warnings().unwrap().iter().all(|w| PanelWithoutRoom::parse(&w.message).is_none()));
    m.assert_integrity();
}

/// Opening the 2.1.4 project offers the recompute, which names every small change and the sums.
#[test]
fn a_2_1_4_project_is_offered_the_recompute_and_told_its_changes() {
    use crate::QtyMeasure::{Area, Count, Doors, Length, Volume};
    let d = dir("offered214");
    let file = golden(&d, "2.1.4_edges");
    // by itself from the next version on; 2.1.4 takes its own mark for right
    let m = Model::open(file.to_str().unwrap()).unwrap();
    assert_eq!(m.old_figures(), env!("CARGO_PKG_VERSION") != "2.1.4");
    drop(m);
    let file = golden(&d, "2.1.4_edges");
    raw(&file).execute_batch("PRAGMA user_version=0").unwrap();
    // curtain walls alone: no table holds their figures
    let alone = d.join("alone.ddc");
    std::fs::copy(&file, &alone).unwrap();
    raw(&alone).execute_batch("DELETE FROM member_qty; DELETE FROM beam; DELETE FROM col").unwrap();
    let not_current = |m: &Model| !m.worker_copy().unwrap().derived_current(&mut || true, &mut |_| {}).unwrap();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;

    let mut m = Model::open(file.to_str().unwrap()).unwrap();
    assert!(m.old_figures() && m.curtains_refigured() && not_current(&m));
    m.recalculate().unwrap();
    assert!(!m.old_figures() && !m.curtains_refigured());
    let said = m.take_refigured().unwrap();
    // the level beam stays, the sloping one and the one set off grow by 1 and 1.5 %
    let volumes: Vec<(f64, f64)> =
        said.changes.iter().filter(|c| c.kind == "beam" && c.measure == Volume).map(|c| (c.old, c.new)).collect();
    assert_eq!(volumes.len(), 2, "{volumes:?}");
    assert!(volumes.iter().any(|v| near(v.0, 0.2331034807) && near(v.1, 0.2353534807)), "{volumes:?}");
    assert!(volumes.iter().any(|v| near(v.0, 0.2261435935) && near(v.1, 0.2296076952)), "{volumes:?}");
    let walls = m.curtain_walls().unwrap();
    for (id, area, length) in [(walls[0], [16.156, 16.128], [41.08, 38.04]), (walls[1], [16.237625, 16.19975], [39.645, 36.605])] {
        for (q, [old, new]) in [(Area, area), (Length, length), (Count, [15.0, 12.0]), (Doors, [2.0, 1.0])] {
            let c = said.changes.iter().find(|c| c.kind == "curtain_wall" && c.id == id && c.measure == q);
            let c = c.unwrap_or_else(|| panic!("{id} {q:?}: {said:?}"));
            assert!(near(c.old, old) && near(c.new, new), "{c:?}");
        }
    }
    let total = |kind: &str, q| said.totals.iter().find(|t| t.kind == kind && t.measure == q).map(|t| (t.old, t.new));
    let beams = total("beam", Volume).unwrap();
    assert!(near(beams.0, 0.6853906678) && near(beams.1, 0.6911047695), "{beams:?}");
    assert_eq!(total("curtain_wall", Doors), Some((4.0, 2.0)));
    let mullions = total("curtain_wall", Length).unwrap();
    assert!(near(mullions.0, 80.725) && near(mullions.1, 74.645), "{mullions:?}");
    m.undo().unwrap();
    assert!(m.old_figures() && m.curtains_refigured());

    let mut m = Model::open(alone.to_str().unwrap()).unwrap();
    assert!(m.old_figures() && m.curtains_refigured() && not_current(&m));
    m.recalculate().unwrap();
    let said = m.take_refigured().unwrap();
    assert!(!said.changes.is_empty() && said.changes.iter().all(|c| c.kind == "curtain_wall"), "{said:?}");
}

#[test]
fn curtain_walls_stay_named_until_the_recompute_also_over_a_save() {
    let d = dir("curtains_saved");
    let file = golden(&d, "2.1.4_edges");
    // another version than this build, whichever that is; only curtain walls have old figures
    raw(&file)
        .execute_batch(
            "PRAGMA user_version=0; UPDATE meta SET value='ddc 2.1.3' WHERE key='writer_stamp';
             DELETE FROM member_qty; DELETE FROM beam; DELETE FROM col",
        )
        .unwrap();
    let open = |p: &std::path::Path| Model::open_working(p.to_str().unwrap()).unwrap();
    let save = |m: &Model, p: &std::path::Path| m.save_project_to(p, &mut |_, _| Ok(())).unwrap();
    let named = |m: &Model| m.old_figures() && m.curtains_refigured();
    let origin = |p: &std::path::Path| -> i64 {
        let sql = "SELECT count(*) FROM meta WHERE key='pref:figures_from' AND value='ddc 2.1.3'";
        raw(p).query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let (once, twice, done) = (d.join("once.ddc"), d.join("twice.ddc"), d.join("done.ddc"));
    let m = open(&file);
    assert!(named(&m), "the working copy is stamped by this version at once");
    save(&m, &once);
    drop(m);
    assert_eq!(origin(&once), 1);
    let m = open(&once);
    assert!(named(&m));
    save(&m, &twice);
    drop(m);
    let mut m = open(&twice);
    assert!(named(&m));
    m.recalculate().unwrap();
    let said = m.take_refigured().unwrap();
    assert!(said.totals.iter().any(|t| t.kind == "curtain_wall" && t.old > t.new), "{said:?}");
    save(&m, &done);
    drop(m);
    assert_eq!(origin(&done), 0);
    let m = open(&done);
    assert!(!m.old_figures() && !m.curtains_refigured());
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

/// `r` is the refusal of a file of format VERSION + 1, and `file` is as it was.
fn refused<T>(r: Result<T, Error>, file: &Path, before: &[u8]) {
    match r.err() {
        Some(Error::NewerVersion { found, supported }) => assert_eq!((found, supported), (VERSION + 1, VERSION)),
        e => panic!("not refused: {e:?}"),
    }
    assert_eq!(std::fs::read(file).unwrap(), before, "the refused file is not changed");
}

fn plain_file(d: &Path) -> PathBuf {
    let p = d.join("plain.ddc");
    Model::open(p.to_str().unwrap()).unwrap().add_level("Ground", 0.0).unwrap();
    p
}

#[test]
fn a_newer_file_is_not_compared() {
    let d = dir("cmpnew");
    let (new, old) = (newer_file(&d, VERSION, VERSION + 1), plain_file(&d));
    let bytes = std::fs::read(&new).unwrap();
    refused(crate::prepare_compare(&new, &d.join("a")), &new, &bytes);
    assert!(!d.join("a").join("other.ddc").exists(), "nothing was copied");
    refused(crate::compare_versions(&new, &old, &d.join("b")), &new, &bytes);
    refused(crate::compare_versions(&old, &new, &d.join("c")), &new, &bytes);
    refused(crate::versions::qty::compare_quantities(&new, &old, &d.join("d")), &new, &bytes);
    refused(crate::versions::qty::compare_quantities(&old, &new, &d.join("e")), &new, &bytes);
}

#[test]
fn a_newer_file_is_not_merged() {
    let d = dir("mrgnew");
    let new = newer_file(&d, VERSION, VERSION + 1);
    let bytes = std::fs::read(&new).unwrap();
    let line = Model::open(":memory:").unwrap().merge_lineage().unwrap();
    let e = crate::merge::prepare_merge(&line, &new, &d.join("w")).err().expect("refused");
    assert!(
        matches!(e, crate::merge::MergeError::Newer { found, supported } if (found, supported) == (VERSION + 1, VERSION)),
        "{e}"
    );
    assert!(!d.join("w").join("their.ddc").exists(), "nothing was copied");
    assert_eq!(std::fs::read(&new).unwrap(), bytes);
}

#[test]
fn a_newer_recovery_copy_is_neither_compared_nor_restored() {
    let d = dir("recnew");
    let new = newer_file(&d, VERSION, VERSION + 1);
    let bytes = std::fs::read(&new).unwrap();
    let m = Model::open(":memory:").unwrap();
    refused(m.compare_snapshot(&new), &new, &bytes);
    refused(Model::open_snapshot(&new, &d.join("w.ddc")), &new, &bytes);
    assert!(!d.join("w.ddc").exists());
}

#[test]
fn types_are_not_copied_from_a_newer_file() {
    let d = dir("typnew");
    let new = newer_file(&d, VERSION, VERSION + 1);
    let bytes = std::fs::read(&new).unwrap();
    refused(crate::read_type_pack(&new), &new, &bytes);
}

#[test]
fn a_newer_version_is_neither_restored_nor_branched() {
    use crate::versions::{branch, list, record, restore, Keep};
    let d = dir("vernew");
    let p = plain_file(&d);
    let v = record(&p, 1_800_000_000_000, &Keep::default()).unwrap().added.unwrap().path;
    raw(&v)
        .execute_batch(&format!(
            "INSERT OR REPLACE INTO meta(key, value) VALUES
             ('schema_version', {0}), ('min_reader', {VERSION}), ('min_reader_for', {0})",
            VERSION + 1
        ))
        .unwrap();
    let (bytes, own) = (std::fs::read(&v).unwrap(), std::fs::read(&p).unwrap());
    refused(restore(&p, &v, 1_800_000_060_000, &Keep::default()), &v, &bytes);
    assert_eq!(std::fs::read(&p).unwrap(), own, "the project is as it was");
    assert_eq!(list(&p).unwrap().len(), 1, "a refusal keeps no version");
    let target = d.join("branch.ddc");
    refused(branch(&p, &v, &target), &v, &bytes);
    assert!(!target.exists());
}

#[test]
fn a_newer_clipboard_text_names_the_format_it_needs() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Ground", 0.0).unwrap();
    let t = m.add_wall_type("W", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (5.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap();
    let mut clip = m.clip_copy(&[("wall", w)]).unwrap();
    assert!(crate::Clip::parse(&clip.to_text()).is_ok());
    clip.schema = VERSION + 1;
    let e = crate::Clip::parse(&clip.to_text()).unwrap_err();
    assert!(
        matches!(e, Error::NewerVersion { found, supported } if (found, supported) == (VERSION + 1, VERSION)),
        "{e}"
    );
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

#[path = "compat_values_tests.rs"]
mod values;
