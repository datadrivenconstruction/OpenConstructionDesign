// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::phases::ViewKey;
use crate::views::tests::room_6x4;
use crate::{Model, SectionSpec, ViewKind, ViewPrim};

fn section(m: &mut Model) -> i64 {
    m.add_view_def(&SectionSpec {
        kind: ViewKind::Section,
        name: "1-1".into(),
        a: (3.0, -1.0),
        b: (3.0, 5.0),
        depth: 10.0,
        far_clip: false,
        steps: vec![],
    })
    .unwrap()
}

fn levels(m: &Model, sec: i64) -> Vec<(String, (f64, f64))> {
    let v = m.draw_view_def(sec, &[]).unwrap();
    v.prims
        .iter()
        .flat_map(view_handles)
        .filter(|(k, _)| k.starts_with("level:"))
        .collect()
}

#[test]
fn a_level_mark_moved_by_hand_stays_through_a_redraw_undo_and_reopen() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    let before = levels(&m, sec);
    assert!(!before.is_empty(), "the section makes level marks");
    let (key, at) = before[0].clone();
    let v = ViewKey::Section(sec);
    assert_eq!(m.set_view_hands(v, &[(key.clone(), Some((0.5, 0.25)))]).unwrap(), 1);
    let after = levels(&m, sec);
    let moved = after.iter().find(|(k, _)| *k == key).unwrap().1;
    assert!((moved.0 - at.0 - 0.5).abs() < 1e-9 && (moved.1 - at.1 - 0.25).abs() < 1e-9);
    // drawn again from the model: the same place
    assert_eq!(levels(&m, sec), after);
    // the same value again is no edit
    let steps = |m: &Model| m.sql().query_row("SELECT count(*) FROM op", [], |r| r.get::<_, i64>(0)).unwrap();
    let n = steps(&m);
    assert_eq!(m.set_view_hands(v, &[(key.clone(), Some((0.5, 0.25)))]).unwrap(), 0);
    assert_eq!(steps(&m), n, "a journal record without a change");
    // reopened
    let back = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(levels(&back, sec), after);
    // one undo step gives the mark back
    m.undo().unwrap();
    assert_eq!(levels(&m, sec), before);
}

#[test]
fn a_mark_given_back_to_the_program_returns_to_its_place() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    let before = levels(&m, sec);
    let key = before[0].0.clone();
    let v = ViewKey::Section(sec);
    m.set_view_hands(v, &[(key.clone(), Some((1.0, 0.0)))]).unwrap();
    assert_eq!(m.set_view_hands(v, &[(key, None)]).unwrap(), 1);
    assert_eq!(levels(&m, sec), before);
    assert!(m.view_hands(v).unwrap().is_empty());
}

#[test]
fn the_marks_of_one_view_do_not_move_those_of_another() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let (a, b) = (section(&mut m), section(&mut m));
    let before = levels(&m, b);
    let key = levels(&m, a)[0].0.clone();
    m.set_view_hands(ViewKey::Section(a), &[(key, Some((2.0, 2.0)))]).unwrap();
    assert_eq!(levels(&m, b), before);
}

/// The marks go with their view, come back with its undo, and a new view under the same id
/// starts where the program puts them.
#[test]
fn deleting_a_view_or_a_level_takes_its_hand_marks_along() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    let v = ViewKey::Section(sec);
    let key = levels(&m, sec)[0].0.clone();
    m.set_view_hands(v, &[(key.clone(), Some((0.5, 0.25)))]).unwrap();
    m.delete_view_def(sec).unwrap();
    assert!(m.view_hands(v).unwrap().is_empty(), "the marks outlived their view");
    m.undo().unwrap();
    assert_eq!(m.view_hands(v).unwrap().get(&key), Some(&(0.5, 0.25)));
    m.delete_view_def(sec).unwrap();
    assert_eq!(section(&mut m), sec, "the id is used again");
    assert!(m.view_hands(v).unwrap().is_empty());

    let lv = m.add_level("L9", 30.0).unwrap();
    let p = ViewKey::Plan(lv);
    m.set_view_hands(p, &[("room:1".into(), Some((1.0, 0.0)))]).unwrap();
    m.delete_level(lv).unwrap();
    assert!(m.view_hands(p).unwrap().is_empty(), "the marks outlived their level");
    m.undo().unwrap();
    assert_eq!(m.view_hands(p).unwrap().len(), 1);
}

#[test]
fn a_shift_that_is_not_a_number_is_refused() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    let key = levels(&m, sec)[0].0.clone();
    assert!(m.set_view_hands(ViewKey::Section(sec), &[(key, Some((f64::NAN, 0.0)))]).is_err());
    assert!(m.view_hands(ViewKey::Section(sec)).unwrap().is_empty());
}

#[test]
fn an_old_file_gets_the_table_and_opens_unchanged() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    m.sql().execute_batch("DROP TABLE view_hand;").unwrap();
    let back = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert!(back.view_hands(ViewKey::Section(sec)).unwrap().is_empty());
    assert!(back.draw_view_def(sec, &[]).unwrap().prims.iter().any(|p| matches!(p, ViewPrim::Level { .. })));
}

/// A file the last release wrote: no hand columns of `dim`, no `view_hand`, but dimensions, a tag
/// and a section.
#[test]
fn a_file_of_the_last_release_opens_saves_and_reopens_with_its_annotations() {
    use crate::{DimGeom, GridSpec, TagHost};
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    m.add_grid(&GridSpec::line("A", (2.0, -3.0), (2.0, 6.0))).unwrap();
    m.auto_dimension(lv).unwrap();
    let door: i64 = m.sql().query_row("SELECT id FROM opening WHERE kind='door' ORDER BY id", [], |r| r.get(0)).unwrap();
    let tag = m.tag_element(lv, TagHost::Opening(door), false).unwrap();
    let sec = section(&mut m);
    let dims: Vec<_> = m.dims(lv).unwrap().into_iter().map(|d| (d.id, d.spec, d.geom)).collect();
    let tags: Vec<_> = m.tags(lv).unwrap().into_iter().map(|t| (t.id, t.spec, t.head)).collect();
    assert!(!dims.is_empty() && !tags.is_empty());
    m.sql()
        .execute_batch(
            "DROP TRIGGER dim_hand_new; DROP TRIGGER dim_hand_set; ALTER TABLE dim DROP COLUMN annot_hand; ALTER TABLE dim DROP COLUMN annot_ex; ALTER TABLE dim DROP COLUMN annot_ey;
             ALTER TABLE dim DROP COLUMN annot_rot; ALTER TABLE dim DROP COLUMN annot_src; DROP TABLE view_hand;",
        )
        .unwrap();
    let bytes = m.to_bytes().unwrap();
    // opens: the columns and the table are there, nothing else changed
    let mut old = Model::from_bytes(&bytes).unwrap();
    let same = |m: &Model| {
        let d: Vec<_> = m.dims(lv).unwrap().into_iter().map(|d| (d.id, d.spec, d.geom)).collect();
        let t: Vec<_> = m.tags(lv).unwrap().into_iter().map(|t| (t.id, t.spec, t.head)).collect();
        d == dims && t == tags
    };
    assert!(same(&old));
    assert!(old.dims(lv).unwrap().iter().all(|d| !d.hand));
    assert!(old.view_hands(ViewKey::Section(sec)).unwrap().is_empty());
    // saves and reopens
    let again = Model::from_bytes(&old.to_bytes().unwrap()).unwrap();
    assert!(same(&again));
    // the new edits work on it, save and come back
    old.drag_tags(&[(tag, (3.0, 3.0))]).unwrap();
    let key = levels(&old, sec)[0].0.clone();
    old.set_view_hands(ViewKey::Section(sec), &[(key.clone(), Some((1.0, 1.0)))]).unwrap();
    old.set_tag_orient(&[tag], crate::TagOrient::Vertical).unwrap();
    let back = Model::from_bytes(&old.to_bytes().unwrap()).unwrap();
    let t = back.tags(lv).unwrap().into_iter().find(|t| t.id == tag).unwrap();
    assert!(t.hand && t.orient == crate::TagOrient::Vertical);
    assert!(back.view_hands(ViewKey::Section(sec)).unwrap().contains_key(&key));
    assert!(back.dims(lv).unwrap().iter().any(|d| matches!(d.geom, DimGeom::Linear(_))));
}

/// The file a published 2.0.8 program saved (`crates/model/tests/data/golden/house_2.0.8_annot.ddc.z`:
/// four walls, two doors, three tags, eleven dimensions, a section view), zlib-packed.
fn saved_by_2_0_8(dir: &std::path::Path) -> std::path::PathBuf {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/golden/house_2.0.8_annot.ddc.z");
    let packed = std::fs::read(&src).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib(&packed).expect("zlib");
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    let p = dir.join("house_2.0.8_annot.ddc");
    std::fs::write(&p, bytes).unwrap();
    p
}

/// The same house as a format 63 program left it, in a directory of its own.
fn format_63(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("ddc-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = saved_by_2_0_8(&dir);
    rusqlite::Connection::open(&file).unwrap().execute("UPDATE meta SET value=63 WHERE key='schema_version'", []).unwrap();
    (dir, file)
}

/// (stored format, whether `dim` has the hand column), read without opening the file as a model.
fn shape_on_disk(p: &std::path::Path) -> (i64, bool) {
    let c = rusqlite::Connection::open(p).unwrap();
    let v = c.query_row("SELECT value FROM meta WHERE key='schema_version'", [], |r| r.get(0)).unwrap();
    let n: i64 = c.query_row("SELECT count(*) FROM pragma_table_info('dim') WHERE name='annot_hand'", [], |r| r.get(0)).unwrap();
    (v, n == 1)
}

fn min_reader(m: &Model) -> i64 {
    m.sql().query_row("SELECT value FROM meta WHERE key='min_reader'", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_format_63_project_is_backed_up_before_the_hand_columns_are_added() {
    let (dir, file) = format_63("annot63");
    let m = Model::open(file.to_str().unwrap()).unwrap();
    assert_eq!(m.schema_version().unwrap(), crate::schema::VERSION);
    assert!(crate::schema::STEPS.contains(&64));
    drop(m);
    assert_eq!(shape_on_disk(&dir.join("house_2.0.8_annot.ddc.bak-v63")), (63, false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_upgrade_stopped_half_way_leaves_the_old_project_usable() {
    let (dir, file) = format_63("annot63half");
    // the dim columns are added first; this name then makes the next statement fail
    rusqlite::Connection::open(&file).unwrap().execute_batch("CREATE INDEX view_hand ON level(name)").unwrap();
    assert!(Model::open(file.to_str().unwrap()).is_err());
    assert_eq!(shape_on_disk(&file), (63, false), "nothing of the upgrade stays");
    assert_eq!(shape_on_disk(&dir.join("house_2.0.8_annot.ddc.bak-v63")), (63, false));
    rusqlite::Connection::open(&file).unwrap().execute_batch("DROP INDEX view_hand").unwrap();
    let m = Model::open(file.to_str().unwrap()).unwrap();
    let n: i64 = m.sql().query_row("SELECT count(*) FROM dim", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 14);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 2.1.0 reads up to format 63 and its auto-dimensioning removes every dimension it made,
/// edited or not: only a file that holds an edited dimension asks for a newer reader.
#[test]
fn a_dimension_edited_by_hand_keeps_older_builds_out() {
    let (dir, file) = format_63("annot63reader");
    let path = file.to_str().unwrap();
    let mut m = Model::open(path).unwrap();
    let id = |m: &Model, sql: &str| -> i64 { m.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
    let tag = id(&m, "SELECT id FROM dim WHERE kind='tag' ORDER BY id");
    let dim = id(&m, "SELECT id FROM dim WHERE kind='linear' AND auto=1 ORDER BY id");
    m.drag_tags(&[(tag, (2.5, 2.0))]).unwrap();
    assert_eq!(min_reader(&m), crate::schema::MIN_READER, "a moved tag survives an older build");
    m.set_dim_text(dim, Some((0.3, 0.2))).unwrap();
    assert_eq!(min_reader(&m), 64);
    drop(m);
    assert_eq!(min_reader(&Model::open(path).unwrap()), 64);
    // a later upgrade writes the claim again and must not lower it
    rusqlite::Connection::open(&file).unwrap().execute("UPDATE meta SET value=63 WHERE key='schema_version'", []).unwrap();
    assert_eq!(min_reader(&Model::open(path).unwrap()), 64);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_saved_by_the_published_2_0_8_opens_takes_the_drags_saves_and_reopens() {
    use crate::{DimGeom, TagOrient};
    let dir = std::env::temp_dir().join(format!("ddc-annot208-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = saved_by_2_0_8(&dir);
    // what 2.0.8 wrote: no hand columns, no view_hand
    let raw = rusqlite::Connection::open(&file).unwrap();
    let cols: Vec<String> = raw.prepare("SELECT name FROM pragma_table_info('dim')").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    assert!(!cols.iter().any(|c| c.starts_with("annot_")), "{cols:?}");
    drop(raw);
    let mut m = Model::open(file.to_str().unwrap()).unwrap();
    let lv: i64 = m.sql().query_row("SELECT id FROM level ORDER BY id", [], |r| r.get(0)).unwrap();
    let sec: i64 = m.sql().query_row("SELECT id FROM view_def ORDER BY id", [], |r| r.get(0)).unwrap();
    let dims = |m: &Model| m.dims(lv).unwrap().into_iter().map(|d| (d.id, d.spec, d.geom)).collect::<Vec<_>>();
    let tags = |m: &Model| m.tags(lv).unwrap().into_iter().map(|t| (t.id, t.spec, t.head)).collect::<Vec<_>>();
    let (d0, t0) = (dims(&m), tags(&m));
    assert_eq!((d0.len(), t0.len()), (11, 3));
    assert!(m.dims(lv).unwrap().iter().all(|d| !d.hand) && m.tags(lv).unwrap().iter().all(|t| !t.hand && t.orient == TagOrient::Horizontal));
    let count = |m: &Model, t: &str| -> i64 { m.sql().query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap() };
    let rows0: Vec<i64> = ["wall", "opening", "level", "view_def"].iter().map(|t| count(&m, t)).collect();
    // the edits
    let tag = t0[0].0;
    m.drag_tags(&[(tag, (2.5, 2.0))]).unwrap();
    m.set_tag_orient(&[t0[1].0], TagOrient::Vertical).unwrap();
    let key = levels(&m, sec)[0].0.clone();
    m.set_view_hands(ViewKey::Section(sec), &[(key.clone(), Some((0.5, 0.25)))]).unwrap();
    let text_dim = d0.iter().find(|d| matches!(d.2, DimGeom::Linear(_))).unwrap().0;
    m.set_dim_text(text_dim, Some((0.3, 0.2))).unwrap();
    // saved and reopened
    let out = dir.join("saved.ddc");
    m.snapshot_to(&out).unwrap();
    drop(m);
    let back = Model::open(out.to_str().unwrap()).unwrap();
    let t1 = tags(&back);
    assert_eq!(t1.len(), 3);
    let moved = back.tags(lv).unwrap().into_iter().find(|t| t.id == tag).unwrap();
    assert!(moved.hand && moved.spec.leader, "a tag taken off its host is by hand and has a leader");
    assert!((moved.spec.offset.0 - 2.5).abs() < 1e-9 && (moved.spec.offset.1 - 2.0).abs() < 1e-9);
    assert!((moved.head.0 - moved.anchor.0 - 2.5).abs() < 1e-9 && (moved.head.1 - moved.anchor.1 - 2.0).abs() < 1e-9);
    let turned = back.tags(lv).unwrap().into_iter().find(|t| t.id == t0[1].0).unwrap();
    assert_eq!(turned.orient, TagOrient::Vertical);
    // nothing else changed: the third tag as it was, every dimension but the one edited as it was
    assert_eq!(t1.iter().find(|t| t.0 == t0[2].0), t0.iter().find(|t| t.0 == t0[2].0));
    let d1 = dims(&back);
    for (a, b) in d0.iter().zip(&d1) {
        if a.0 != text_dim {
            assert_eq!(a, b, "dimension {} changed", a.0);
        }
    }
    let shifted = back.dims(lv).unwrap().into_iter().find(|d| d.id == text_dim).unwrap();
    assert!(shifted.hand && matches!(shifted.geom, DimGeom::Linear(l) if (l.text.x - 0.3).abs() < 1e-9 && (l.text.y - 0.2).abs() < 1e-9));
    assert_eq!(back.view_hands(ViewKey::Section(sec)).unwrap().get(&key), Some(&(0.5, 0.25)));
    let rows1: Vec<i64> = ["wall", "opening", "level", "view_def"].iter().map(|t| count(&back, t)).collect();
    assert_eq!(rows0, rows1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tag_moved_by_hand_goes_with_its_room_and_not_to_the_next() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let spec = crate::RoomSpec { level: lv, name: "A".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 };
    let room = m.add_room(&spec).unwrap();
    let v = ViewKey::Plan(lv);
    let key = format!("room:{room}");
    m.set_view_hands(v, &[(key.clone(), Some((0.5, 0.0)))]).unwrap();
    m.delete_room(room).unwrap();
    assert_eq!(m.add_room(&spec).unwrap(), room, "the number is given out again");
    assert!(m.view_hands(v).unwrap().is_empty());
    m.undo().unwrap();
    m.undo().unwrap();
    assert!(m.view_hands(v).unwrap().contains_key(&key));
}
