// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The commit asks for each material and type name once, and what it writes does not depend on that.

use super::*;
use crate::ifc::import::commit::commit_with_ctl;
use crate::job::Progress;
use ddc_model::source::Policy;
use rusqlite::trace::TraceEvent;
use std::cell::RefCell;
use std::sync::Arc;

const MATERIALS: [&str; 2] = ["Oak", "Steel"];
const FOOTING_TYPES: [&str; 2] = ["F1", "F2"];

/// One wall, and `n` each of meshes with a material, typed openings and typed footings.
fn plan(n: usize) -> Plan {
    let mut b = B::new();
    let pr = b.rect([200.0, 0.0], 400.0, 0.3);
    let pos = b.axis3([0.0; 3], None, None);
    let x = b.extrude(pr, pos, 3.0);
    b.body("IFCWALL", "w", [0.0; 3], &[x], ",$,$");
    let mut pl = plan_of(&b.finish("IFC4"));
    assert_eq!((pl.walls.len(), pl.meshes.len()), (1, 0));
    let elem = |kind, index| PElem { kind, index, guid: format!("{kind}-{index}"), props: vec![], parts: vec![], mark: None };
    for k in 0..n {
        let dx = k as f64 * 3.0;
        pl.meshes.push(PMesh {
            level: 0,
            category: "furniture".into(),
            name: format!("m{k}"),
            positions: vec![[dx, 5.0, 0.0], [dx + 1.0, 5.0, 0.0], [dx, 6.0, 0.0]],
            indices: vec![0, 1, 2],
            material: Some(MATERIALS[k % 2].into()),
            spooled: None,
        });
        pl.elems.push(elem("mesh", k));
        let door = k % 2 == 0;
        pl.openings.push(POpening {
            wall: 0,
            along: 1.0 + dx,
            width: 1.0,
            sill: 0.0,
            height: 2.0,
            kind: if door { "door" } else { "window" }.into(),
            swing: (false, false),
            reveal: None,
        });
        pl.elems.push(elem("opening", k));
        pl.etypes.push(PElemType { kind: "opening_fill", index: k, name: if door { "D" } else { "W" }.into() });
        pl.footings.push(PFooting {
            level: 0,
            spec: ddc_model::FootingSpec {
                level: 0,
                column: None,
                at: (dx, 10.0),
                rotation: 0.0,
                round: false,
                steps: vec![ddc_model::FootingStep { w: 1.0, l: 1.0, h: 0.3 }],
                top_offset: 0.0,
                material: "concrete".into(),
            },
        });
        pl.elems.push(elem("iso_footing", k));
        pl.etypes.push(PElemType { kind: "iso_footing", index: k, name: FOOTING_TYPES[k % 2].into() });
    }
    pl
}

thread_local! {
    static SQL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Cancelled when the second mesh row is written.
    static STOP: RefCell<Option<Arc<Progress>>> = const { RefCell::new(None) };
}

fn on_stmt(e: TraceEvent<'_>) {
    let TraceEvent::Stmt(_, sql) = e else { return };
    SQL.with(|l| l.borrow_mut().push(sql.to_string()));
    if ran("INSERT INTO mesh(") == 2 {
        STOP.with(|c| {
            if let Some(c) = c.borrow().as_ref() {
                c.cancel();
            }
        });
    }
}

fn ran(start: &str) -> usize {
    SQL.with(|l| l.borrow().iter().filter(|s| s.starts_with(start)).count())
}

/// The commit of `pl` as one batch, its statements traced; false: it failed and was rolled back.
fn commit(m: &mut Model, pl: &Plan, ctl: Option<&Progress>) -> bool {
    SQL.with(|l| l.borrow_mut().clear());
    m.trace_sql(Some(on_stmt)).unwrap();
    let done = m
        .batch_walls_edit("wall_import_ifc", |db, snaps| commit_with_ctl(db, snaps, pl, Policy::default(), ctl).map(|_| ()))
        .is_ok();
    m.trace_sql(None).unwrap();
    done
}

fn rows(m: &Model, sql: &str) -> Vec<String> {
    let mut st = m.sql().prepare(sql).unwrap();
    let n = st.column_count();
    st.query_map([], |r| {
        let v: Result<Vec<rusqlite::types::Value>, _> = (0..n).map(|i| r.get(i)).collect();
        v.map(|v| format!("{v:?}"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

/// Ids, names and links of everything the plan writes.
fn written(m: &Model) -> Vec<Vec<String>> {
    [
        "SELECT id, name, color, hatch FROM material ORDER BY id",
        "SELECT id, scope, key, material FROM mesh_material ORDER BY id",
        "SELECT id, kind, name, material, mark FROM elem_type ORDER BY id",
        "SELECT id, level, name FROM mesh ORDER BY id",
        "SELECT id, wall, along, kind, etype FROM opening ORDER BY id",
        "SELECT id, level, x, etype FROM iso_footing ORDER BY id",
        "SELECT id, level FROM wall ORDER BY id",
    ]
    .iter()
    .map(|q| rows(m, q))
    .collect()
}

/// (id, text) rows of a two-column query.
fn pairs(m: &Model, sql: &str) -> Vec<(i64, String)> {
    let mut st = m.sql().prepare(sql).unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

/// Mesh materials and type links of an import of `n`, types numbered as `types` (D, W, F1, F2).
fn check(m: &Model, n: usize, types: [i64; 4]) {
    let meshes: Vec<(i64, String)> =
        (0..n).map(|k| (k as i64 + 1, format!("{} {}", k + 1, MATERIALS[k % 2]))).collect();
    assert_eq!(pairs(m, "SELECT id, key || ' ' || material FROM mesh_material ORDER BY id"), meshes);
    let openings: Vec<(i64, String)> = (0..n).map(|k| (k as i64 + 1, types[k % 2].to_string())).collect();
    assert_eq!(pairs(m, "SELECT id, CAST(etype AS TEXT) FROM opening ORDER BY id"), openings);
    let footings: Vec<(i64, String)> = (0..n).map(|k| (k as i64 + 1, types[2 + k % 2].to_string())).collect();
    assert_eq!(pairs(m, "SELECT id, CAST(etype AS TEXT) FROM iso_footing ORDER BY id"), footings);
    for (t, rows) in [("wall", 1), ("mesh", n), ("opening", n), ("iso_footing", n), ("elem_type", 4)] {
        assert_eq!(count(m, t), rows as i64, "{t}");
    }
}

fn names(m: &Model, table: &str) -> Vec<(i64, String)> {
    pairs(m, &format!("SELECT id, name FROM {table} WHERE name IN ('Oak','Steel','D','W','F1','F2') ORDER BY id"))
}

#[test]
fn imported_materials_and_types_keep_their_ids_also_when_imported_again() {
    let pl = plan(5);
    let mut m = Model::open(":memory:").unwrap();
    let base: i64 = m.sql().query_row("SELECT COALESCE(MAX(id),0) FROM material", [], |r| r.get(0)).unwrap();
    assert!(commit(&mut m, &pl, None));
    assert_eq!(names(&m, "material"), [(base + 1, "Oak".to_string()), (base + 2, "Steel".to_string())]);
    let types = [(1, "D"), (2, "W"), (3, "F1"), (4, "F2")].map(|(i, n)| (i, n.to_string()));
    assert_eq!(names(&m, "elem_type"), types);
    check(&m, 5, [1, 2, 3, 4]);
    let first = written(&m);
    assert!(commit(&mut m, &pl, None));
    assert_eq!(written(&m), first);
}

#[test]
fn an_import_takes_the_materials_and_types_the_project_has() {
    let mut m = Model::open(":memory:").unwrap();
    m.sql().execute("INSERT INTO material(name,color,hatch,note) VALUES ('Steel',123,'none','')", []).unwrap();
    let steel = m.sql().last_insert_rowid();
    assert_eq!(m.elem_type_add("iso_footing", "F2").unwrap(), 1);
    assert!(commit(&mut m, &plan(4), None));
    assert_eq!(names(&m, "material"), [(steel, "Steel".to_string()), (steel + 1, "Oak".to_string())]);
    let types = [(1, "F2"), (2, "D"), (3, "W"), (4, "F1")].map(|(i, n)| (i, n.to_string()));
    assert_eq!(names(&m, "elem_type"), types);
    check(&m, 4, [2, 3, 4, 1]);
    assert_eq!(pairs(&m, "SELECT color, hatch FROM material WHERE name='Steel'"), [(123, "none".to_string())]);
}

#[test]
fn one_type_name_gives_one_row_per_kind_also_with_a_trailing_space() {
    let mut pl = plan(4);
    for t in &mut pl.etypes {
        match (t.kind, t.index) {
            ("opening_fill", 2) => t.name = "D ".into(),
            ("opening_fill", _) => t.name = "D".into(),
            ("iso_footing", 2) => t.name = "F1 ".into(),
            _ => {}
        }
    }
    let mut m = Model::open(":memory:").unwrap();
    assert!(commit(&mut m, &pl, None));
    let types = [(1, "door D"), (2, "window D"), (3, "iso_footing F1"), (4, "iso_footing F2")];
    assert_eq!(pairs(&m, "SELECT id, kind || ' ' || name FROM elem_type ORDER BY id"), types.map(|(i, n)| (i, n.to_string())));
    check(&m, 4, [1, 2, 3, 4]);
}

#[test]
fn a_cancelled_import_leaves_no_rows_and_no_known_names() {
    let pl = plan(5);
    let mut m = Model::open(":memory:").unwrap();
    let before = written(&m);
    let ctl = Progress::new();
    STOP.with(|c| *c.borrow_mut() = Some(ctl.clone()));
    let done = commit(&mut m, &pl, Some(&ctl));
    STOP.with(|c| *c.borrow_mut() = None);
    assert!(!done && ctl.is_cancelled());
    assert_eq!(ran("INSERT INTO mesh("), 2, "stopped among the meshes");
    assert_eq!(written(&m), before);
    assert!(commit(&mut m, &pl, None));
    check(&m, 5, [1, 2, 3, 4]);
}

#[test]
fn properties_are_looked_up_only_in_a_project_with_parameters() {
    let mut pl = plan(6);
    for e in pl.elems.iter_mut().filter(|e| e.kind == "opening") {
        e.props = vec![PProp { key: "Pset_F.Mark".into(), value: PVal::Text(e.guid.clone()), unit: String::new(), was: None }];
    }
    let import = |params: bool| {
        let mut m = Model::open(":memory:").unwrap();
        if params {
            m.add_param(&ddc_model::ParamSpec {
                name: "Mark".into(),
                ptype: ddc_model::ParamType::Text,
                per_type: false,
                unit: String::new(),
                group: "Pset_F".into(),
                guid: None,
                categories: vec!["door".into(), "window".into()],
            })
            .unwrap();
        }
        assert!(commit(&mut m, &pl, None));
        let kept = pairs(&m, "SELECT count(*), 'x' FROM prop WHERE key='Pset_F.Mark'")[0].0;
        (ran("SELECT id, name, ptype") > 0, count(&m, "pparam_val"), kept)
    };
    assert_eq!(import(false), (false, 0, 6));
    assert_eq!(import(true), (true, 6, 0));
}

#[test]
fn name_lookups_of_an_import_do_not_grow_with_the_element_count() {
    let lookups = |n: usize| {
        let pl = plan(n);
        let mut m = Model::open(":memory:").unwrap();
        assert!(commit(&mut m, &pl, None));
        let first = [
            ran("SELECT count(*) FROM material WHERE name"),
            ran("INSERT OR IGNORE INTO elem_type"),
            ran("SELECT id FROM elem_type WHERE kind"),
        ];
        assert!(commit(&mut m, &pl, None));
        (first, ran("SELECT count(*) FROM material WHERE name"))
    };
    assert_eq!(lookups(6), ([2, 4, 4], 2));
    assert_eq!(lookups(60), ([2, 4, 4], 2));
}

/// Time of the app's commit of `DDC_QUERIES_N` meshes, each with a material and a property.
#[test]
#[ignore = "measurement: run by name, release build"]
fn measure_commit_of_meshes_with_materials() {
    use std::io::Write as _;
    let n: usize = std::env::var("DDC_QUERIES_N").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    let mut pl = plan(0);
    for k in 0..n {
        let at = [(k % 300) as f64 * 6.0, 5.0 + (k / 300) as f64 * 2.0, 0.0];
        pl.meshes.push(PMesh {
            level: 0,
            category: "furniture".into(),
            name: format!("m{k}"),
            positions: vec![at, [at[0] + 1.0, at[1], 0.0], [at[0], at[1] + 1.0, 0.0]],
            indices: vec![0, 1, 2],
            material: Some(MATERIALS[k % 2].into()),
            spooled: None,
        });
        pl.elems.push(PElem {
            kind: "mesh",
            index: k,
            guid: format!("mesh-{k}"),
            props: vec![PProp { key: "Pset_F.Mark".into(), value: PVal::Text(format!("m{k}")), unit: String::new(), was: None }],
            parts: vec![],
            mark: None,
        });
    }
    let mut m = Model::open(":memory:").unwrap();
    for pass in ["first", "again"] {
        let t = web_time::Instant::now();
        crate::ifc::commit_plan_ctl(&mut m, &pl, &Progress::new()).unwrap();
        let _ = writeln!(std::io::stderr(), "IMPORT-QUERIES {n} {pass} {:.2} s", t.elapsed().as_secs_f64());
    }
    assert_eq!(count(&m, "mesh"), n as i64);
}
