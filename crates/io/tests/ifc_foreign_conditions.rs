// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own exports damaged the way foreign files are (repeated GlobalId, no storey, cut short) and
//! a model far from the origin: nothing vanishes without a message.

use ddc_io::ifc::{export_ifc_with, import_ifc, IfcOptions, IfcSchema};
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
