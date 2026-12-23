// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own exports damaged the way foreign files are (repeated GlobalId, no storey, cut short) and
//! a model far from the origin: nothing vanishes without a message.

use ddc_io::ifc::{export_ifc_with, import_ifc, import_plan, plan_bytes, IfcOptions, IfcSchema};
use ddc_model::source::Policy;
use ddc_model::{LayerSpec, Model, OpeningSpec, WallSpec};

const SCHEMAS: [IfcSchema; 3] = [IfcSchema::Ifc4, IfcSchema::Ifc2x3, IfcSchema::Ifc4x3];

/// Two parallel walls from `o`, a door in the first.
fn source(o: (f64, f64)) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let layers = [LayerSpec {
        material: "brick".into(),
        thickness: 0.2,
    }];
    let wall_type = m.add_wall_type("W200", &layers).unwrap();
    for (k, len) in [5.0, 7.0].into_iter().enumerate() {
        let y = o.1 + 3.0 * k as f64;
        let w = m
            .add_wall(&WallSpec {
                a: (o.0, y),
                b: (o.0 + len, y),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type,
                offset0: None,
            })
            .unwrap();
        if k == 0 {
            m.add_opening(
                w,
                &OpeningSpec {
                    along: 1.0,
                    width: 0.9,
                    sill: 0.0,
                    height: 2.1,
                    kind: "door".into(),
                },
            )
            .unwrap();
        }
    }
    m
}

fn export(m: &Model, schema: IfcSchema) -> String {
    let o = IfcOptions {
        schema,
        timestamp: Some("2026-01-01T00:00:00".into()),
        ..Default::default()
    };
    export_ifc_with(m, &o).unwrap().0
}

fn rows(m: &Model, sql: &str) -> Vec<Vec<f64>> {
    let mut st = m.sql().prepare(sql).unwrap();
    let n = st.column_count();
    let it = st
        .query_map([], |r| (0..n).map(|i| r.get::<_, f64>(i)).collect())
        .unwrap();
    it.map(Result::unwrap).collect()
}

fn count(m: &Model, sql: &str) -> i64 {
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

const WALLS: &str = r#"SELECT ax, ay, bx, "by", height FROM wall ORDER BY ay, ax"#;
const DOORS: &str = "SELECT along, width, sill, height FROM opening ORDER BY along";

fn assert_near(a: &[Vec<f64>], b: &[Vec<f64>], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}: {a:?} vs {b:?}");
    for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
        assert!((x - y).abs() < 1e-6, "{what}: {a:?} vs {b:?}");
    }
}

/// The GlobalIds of the walls in a STEP text.
fn wall_ids(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| l.contains("=IFCWALL(") || l.contains("=IFCWALLSTANDARDCASE("))
        .map(|l| l.split('\'').nth(1).unwrap().to_string())
        .collect()
}

/// The export of `source` with the second wall under the first one's GlobalId, and that id.
fn twins() -> (String, String) {
    let text = export(&source((0.0, 0.0)), IfcSchema::Ifc4);
    let ids = wall_ids(&text);
    assert_eq!(ids.len(), 2);
    let bad = text.replace(&format!("('{}'", ids[1]), &format!("('{}'", ids[0]));
    assert_eq!(wall_ids(&bad), [ids[0].clone(), ids[0].clone()]);
    (bad, ids[0].clone())
}

/// The line numbers of the two walls.
fn wall_lines(lines: &[&str]) -> Vec<usize> {
    (0..lines.len())
        .filter(|&i| !wall_ids(lines[i]).is_empty())
        .collect()
}

const ROWS: &str = "SELECT id, ay FROM wall ORDER BY id";

#[test]
fn a_repeated_global_id_is_reported_and_both_elements_stay_linked() {
    let (bad, id) = twins();
    let mut m = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut m, bad.as_bytes()).unwrap();
    assert!(
        rep.warnings.iter().any(|w| w.starts_with("duplicate GlobalId: 1 ")),
        "{:?}",
        rep.warnings
    );
    assert_eq!(count(&m, "SELECT count(*) FROM wall"), 2);
    assert_eq!(
        count(&m, "SELECT count(DISTINCT ref) FROM ext_ref WHERE kind='wall'"),
        2
    );
    let out = wall_ids(&export(&m, IfcSchema::Ifc4));
    assert_eq!(out.len(), 2);
    assert!(out.contains(&id) && out[0] != out[1], "{out:?}");
}

#[test]
fn repeats_of_a_global_id_keep_their_rows_when_the_file_is_reordered() {
    let (bad, _) = twins();
    let mut lines: Vec<&str> = bad.lines().collect();
    let at = wall_lines(&lines);
    lines.swap(at[0], at[1]);
    let swapped = lines.join("\n") + "\n";

    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, bad.as_bytes()).unwrap();
    let before = rows(&m, ROWS);
    let rep = import_ifc(&mut m, swapped.as_bytes()).unwrap();
    assert_eq!(rep.removed, 0);
    assert_near(&rows(&m, ROWS), &before, "swapped");
}

#[test]
fn removing_one_repeat_of_a_global_id_leaves_the_other_on_its_own_row() {
    let (bad, _) = twins();
    let mut lines: Vec<&str> = bad.lines().collect();
    let first = wall_lines(&lines)[0];
    lines.remove(first);
    let one = lines.join("\n") + "\n";

    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, bad.as_bytes()).unwrap();
    let before = rows(&m, ROWS);
    import_ifc(&mut m, one.as_bytes()).unwrap();
    // the wall that left the file must not take the place of the one that stayed
    assert_near(&rows(&m, ROWS), &before, "first removed");
}

#[test]
fn a_file_without_a_storey_is_reported_and_keeps_its_walls() {
    let src = source((0.0, 0.0));
    // the storey record stays, under a class that is no storey
    let text = export(&src, IfcSchema::Ifc4).replace("=IFCBUILDINGSTOREY(", "=IFCSPATIALZONE(");
    let mut m = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut m, text.as_bytes()).unwrap();
    assert!(
        rep.warnings.iter().any(|w| w.starts_with("storeys:")),
        "{:?}",
        rep.warnings
    );
    assert_eq!(count(&m, "SELECT count(*) FROM level"), 1);
    assert_near(&rows(&m, WALLS), &rows(&src, WALLS), "walls");
    assert_near(&rows(&m, DOORS), &rows(&src, DOORS), "doors");
}

#[test]
fn a_file_cut_short_or_empty_is_an_error_and_adds_nothing() {
    let text = export(&source((0.0, 0.0)), IfcSchema::Ifc4);
    let end = text.find("END-ISO-10303-21;").unwrap();
    let mut m = Model::open(":memory:").unwrap();
    // 0, then 39 points spread over the file, then just before the closing word
    let cuts = (0..40).map(|k| end * k / 40).chain([end]);
    for n in cuts {
        let e = import_ifc(&mut m, &text.as_bytes()[..n]);
        let e = e.expect_err(&format!("cut at {n} of {}", text.len()));
        assert!(e.to_string().starts_with("IFC "), "cut at {n}: {e}");
    }
    assert_eq!(count(&m, "SELECT count(*) FROM wall"), 0);
    assert_eq!(count(&m, "SELECT count(*) FROM level"), 0);
}

#[test]
fn a_broken_reference_is_named_and_the_other_wall_still_arrives() {
    let text = export(&source((0.0, 0.0)), IfcSchema::Ifc4);
    let lines: Vec<&str> = text.lines().collect();
    let first = lines[wall_lines(&lines)[0]];
    // the placement of the first wall: the first reference after its name
    let place = first.split("',").last().unwrap();
    let place = place.split(',').find(|a| a.starts_with('#')).unwrap();
    let cut: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !l.starts_with(&format!("{place}=")))
        .collect();
    assert_eq!(cut.len(), lines.len() - 1, "{first}");

    let mut m = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut m, (cut.join("\n") + "\n").as_bytes()).unwrap();
    let missing = format!("refers to missing {place}");
    assert!(
        rep.warnings.iter().any(|w| w.contains(&missing)),
        "{:?}",
        rep.warnings
    );
    let walls = count(&m, "SELECT count(*) FROM wall");
    assert!(walls >= 1, "the sound wall is lost: {:?}", rep.skipped);
    assert!(
        walls == 2 || !rep.skipped.is_empty(),
        "one wall vanished without a line: {:?}",
        rep.warnings
    );
}

/// Gives the second wall of `text` the GlobalId, name and tag of the first.
fn make_alike(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let at = wall_lines(&lines);
    let first: Vec<&str> = lines[at[0]].split(',').collect();
    let second: Vec<&str> = lines[at[1]].split(',').collect();
    let mut new = second.clone();
    new[0] = lines[at[1]].split('(').next().unwrap();
    let head = format!("{}({}", new[0], first[0].split_once('(').unwrap().1);
    new[0] = &head;
    new[2] = first[2];
    new[7] = first[7];
    let new = new.join(",");
    let mut out = lines.clone();
    out[at[1]] = &new;
    out.join("\n") + "\n"
}

fn swap_walls(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    let at = wall_lines(&lines);
    lines.swap(at[0], at[1]);
    lines.join("\n") + "\n"
}

/// Twins with the same local point: only the storey, or only the geometry, tells them apart.
#[test]
fn twins_with_the_same_local_point_keep_their_rows() {
    for (storey, len) in [(true, 5.0), (false, 7.0)] {
        let mut src = source((0.0, 0.0));
        let upper = src.add_level("L2", 3.0).unwrap();
        let second = count(&src, "SELECT max(id) FROM wall");
        src.sql()
            .execute(
                &format!(r#"UPDATE wall SET ay=0, "by"=0, bx={len}, level=CASE WHEN ?1 THEN ?2 ELSE level END WHERE id=?3"#),
                rusqlite::params![storey, upper, second],
            )
            .unwrap();
        let text = make_alike(&export(&src, IfcSchema::Ifc4));
        let mut m = Model::open(":memory:").unwrap();
        import_ifc(&mut m, text.as_bytes()).unwrap();
        let sql = "SELECT id, level, bx FROM wall ORDER BY id";
        let before = rows(&m, sql);
        assert_eq!(before.len(), 2);
        import_ifc(&mut m, swap_walls(&text).as_bytes()).unwrap();
        assert_near(&rows(&m, sql), &before, "swapped");
    }
}

/// A project saved before twins had keys of their own holds one link: the last twin's.
#[test]
fn an_older_link_of_a_repeated_id_is_left_alone() {
    let (bad, id) = twins();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, bad.as_bytes()).unwrap();
    let last = count(&m, "SELECT id FROM wall ORDER BY ay DESC LIMIT 1");
    for table in ["ext_ref", "src_base"] {
        let other = format!(
            "DELETE FROM {table} WHERE guid LIKE '{id}~%' AND guid <> \
             (SELECT guid FROM ext_ref WHERE kind='wall' AND ref={last})"
        );
        // the older form has no suffix
        m.sql().execute(&other, []).unwrap();
    }
    let key: String = m
        .sql()
        .query_row("SELECT guid FROM ext_ref WHERE kind='wall' AND ref=?1", [last], |r| r.get(0))
        .unwrap();
    for table in ["ext_ref", "src_base"] {
        let q = format!("UPDATE {table} SET guid=?1 WHERE guid=?2");
        m.sql().execute(&q, [&id, &key]).unwrap();
    }
    let sql = format!("SELECT ay FROM wall WHERE id={last}");
    let before = rows(&m, &sql);
    let rep = import_ifc(&mut m, bad.as_bytes()).unwrap();
    assert_near(&rows(&m, &sql), &before, "the linked row");
    assert_eq!(count(&m, "SELECT count(*) FROM wall"), 4);
    assert!(rep.warnings.iter().any(|w| w.starts_with("repeated GlobalId:")), "{:?}", rep.warnings);
}

#[test]
fn a_new_element_does_not_take_the_row_of_a_removed_twin() {
    let src = source((0.0, 0.0));
    let alike = |src: &Model, id: &str| {
        let text = export(src, IfcSchema::Ifc4);
        let ids = wall_ids(&text);
        let text = make_alike(&text);
        assert_eq!(wall_ids(&text), [id.to_string(), id.to_string()], "{ids:?}");
        text
    };
    let id = wall_ids(&export(&src, IfcSchema::Ifc4))[0].clone();
    let old = alike(&src, &id);
    src.sql().execute(r#"UPDATE wall SET ay=9, "by"=9 WHERE ay=3"#, []).unwrap();
    let new = alike(&src, &id);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, old.as_bytes()).unwrap();
    // as the window does by default: rows the file no longer has are removed
    let policy = Policy {
        delete_removed: true,
        ..Default::default()
    };
    let rep = import_plan(&mut m, plan_bytes(new.as_bytes()).unwrap(), policy).unwrap();
    let ys = rows(&m, "SELECT ay FROM wall ORDER BY ay");
    assert_near(&ys, &[vec![0.0], vec![3.0], vec![9.0]], "kept and added");
    let note = rep.warnings.iter().find(|w| w.contains("could not be matched")).expect("reported");
    let added = count(&m, "SELECT id FROM wall WHERE ay=9");
    assert!(note.contains(&format!("wall:{added} (GlobalId {id})")), "{note}");
}

/// The id was one wall's at the first import; a copy that took it arrives after the original.
#[test]
fn a_copy_added_later_does_not_take_the_original_row() {
    let src = source((0.0, 0.0));
    let first = export(&src, IfcSchema::Ifc4);
    let ids = wall_ids(&first);
    let copy = first.replace(&format!("('{}'", ids[1]), &format!("('{}'", ids[0]));
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let original = count(&m, "SELECT id FROM wall WHERE ay=0");
    let sql = format!("SELECT ay FROM wall WHERE id={original}");
    let rep = import_ifc(&mut m, copy.as_bytes()).unwrap();
    assert_near(&rows(&m, &sql), &[vec![0.0]], "the original row");
    assert!(rep.warnings.iter().any(|w| w.contains("could not be matched")), "{:?}", rep.warnings);
}

#[test]
fn readers_see_the_global_id_without_the_link_suffix() {
    let (bad, id) = twins();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, bad.as_bytes()).unwrap();
    for wall in rows(&m, "SELECT id FROM wall") {
        let wall = wall[0] as i64;
        assert_eq!(m.ext_guid("wall", wall).unwrap().unwrap().1, id);
    }
    let keys = m.element_keys().unwrap();
    let walls: std::collections::HashSet<_> = keys.iter().filter(|(k, _)| k.0 == "wall").map(|(_, v)| v).collect();
    assert_eq!(walls.len(), 2, "{keys:?}");
}

/// National grid coordinates, in metres.
#[test]
fn walls_and_doors_far_from_the_origin_keep_their_place() {
    let src = source((500_000.25, 5_800_000.5));
    for schema in SCHEMAS {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc(&mut m, export(&src, schema).as_bytes()).unwrap();
        let what = format!("{schema:?}");
        assert_near(&rows(&m, WALLS), &rows(&src, WALLS), &what);
        assert_near(&rows(&m, DOORS), &rows(&src, DOORS), &what);
    }
}

/// A project of the version that linked a repeated GlobalId to one row, imported three times:
/// the second import removes the unedited old row and keeps the edited one, and then nothing
/// moves.
#[test]
fn an_older_project_settles_at_the_second_import() {
    let mut src = source((0.0, 0.0));
    let (level, wall_type) = (count(&src, "SELECT id FROM level"), count(&src, "SELECT wtype FROM wall LIMIT 1"));
    for y in [6.0, 9.0] {
        let (a, b) = ((0.0, y), (6.0, y));
        src.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    }
    let mut text = export(&src, IfcSchema::Ifc4);
    let ids = wall_ids(&text);
    for (from, to) in [(1, 0), (3, 2)] {
        text = text.replace(&format!("('{}'", ids[from]), &format!("('{}'", ids[to]));
    }
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    // the older form: one link per repeated id, without a suffix
    let old: Vec<i64> = [&ids[0], &ids[2]]
        .into_iter()
        .map(|id| {
            let like = format!("{id}~%");
            let (key, row): (String, i64) = m
                .sql()
                .query_row("SELECT guid, ref FROM ext_ref WHERE guid LIKE ?1 ORDER BY ref LIMIT 1", [&like], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap();
            for table in ["ext_ref", "src_base"] {
                m.sql().execute(&format!("DELETE FROM {table} WHERE guid LIKE ?1 AND guid <> ?2"), [&like, &key]).unwrap();
                m.sql().execute(&format!("UPDATE {table} SET guid=?1 WHERE guid=?2"), [id, &key]).unwrap();
            }
            row
        })
        .collect();
    let (edited, unedited) = (old[0], old[1]);
    m.sql().execute("UPDATE wall SET height=4.25 WHERE id=?1", [edited]).unwrap();
    let policy = Policy { delete_removed: true, ..Default::default() };
    let mut walls = vec![];
    let mut first_note = String::new();
    for k in 0..3 {
        let rep = import_plan(&mut m, plan_bytes(text.as_bytes()).unwrap(), policy).unwrap();
        if k == 0 {
            first_note = rep.warnings.iter().find(|w| w.contains("added again")).cloned().unwrap_or_default();
        }
        walls.push(count(&m, "SELECT count(*) FROM wall"));
        let height = rows(&m, &format!("SELECT height FROM wall WHERE id={edited}"));
        assert_near(&height, &[vec![4.25]], "the edit");
    }
    assert!(first_note.contains("kept this time only"), "{first_note}");
    assert_eq!((walls[1], walls[2]), (walls[0] - 1, walls[0] - 1), "{walls:?}");
    assert_eq!(count(&m, &format!("SELECT count(*) FROM wall WHERE id={unedited}")), 0);
}
