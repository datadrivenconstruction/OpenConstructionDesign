// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` with a library type, through the real tool and one Apply: walls and floors
//! take a library type the project adopted (by name and by id), doors and windows take the sizes
//! of a door or window type of the opening library. Held to: the type and its layers are on the
//! new row, the level is the asked one, Apply is one journal row and one undo, the read tools and
//! the IFC export name the type, the file keeps all of it. The negative cases pin what the tool
//! does with an unknown type, a type of the other family and a type beside an explicit size.

use crate::e2e_ai_common::*;
use crate::e2e_common::{count, temp_file};
use ddc_ai::fake::Script;
use ddc_app::editor::Editor;
use ddc_model::Model;
use serde_json::{json, Value as J};

struct Fx {
    ed: Editor,
    l0: i64,
    l1: i64,
    w0: i64,
    w1: i64,
}

/// A closed 10 x 6 m box of walls on the ground level and the same box on "Upper" at 3 m.
fn fx() -> Fx {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let l0 = ed.level;
    let l1 = add_level(&mut ed, "Upper", 3.0);
    let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let mut first = vec![];
    for l in [l0, l1] {
        for i in 0..4 {
            let w = add_wall(&mut ed, l, ring[i], ring[(i + 1) % 4]);
            if i == 0 {
                first.push(w);
            }
        }
    }
    Fx { ed, l0, l1, w0: first[0], w1: first[1] }
}

fn create(cat: &str, level: Option<i64>, items: J) -> Script {
    let mut a = json!({"title": format!("New {cat}"), "cat": cat, "items": items});
    if let Some(l) = level {
        a["level"] = json!(l);
    }
    tool("create_elements", a)
}

fn max_id(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT COALESCE(MAX(id),0) FROM \"{table}\""), [], |r| r.get(0)).unwrap()
}

/// One create call, accepted and applied as one journal row with an exact undo; the new row ids.
fn make(ed: &mut Editor, cat: &str, level: Option<i64>, items: J, table: &str) -> Vec<i64> {
    let before = max_id(&ed.model, table);
    let (mut s, p) = run(ed, vec![create(cat, level, items)]);
    for (text, err) in tool_results(&p) {
        assert!(!err, "{cat}: the call was refused: {text}");
    }
    apply_and_check(&mut s, ed);
    let mut st = ed.model.sql().prepare(&format!("SELECT id FROM \"{table}\" WHERE id>?1 ORDER BY id")).unwrap();
    st.query_map([before], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

/// A create call the tool refuses: the text it answers with; the table is left as it was.
fn refused(ed: &mut Editor, cat: &str, items: J, table: &str) -> String {
    let rows = count(&ed.model, table);
    let (s, p) = run(ed, vec![create(cat, None, items)]);
    let results = tool_results(&p);
    assert!(results.iter().any(|r| r.1) || s.plan().is_none(), "{cat}: the call was not refused: {results:?}");
    assert_eq!(count(&ed.model, table), rows, "{cat}: a refused call changed {table}");
    results.into_iter().map(|r| r.0).collect::<Vec<_>>().join(" | ")
}

/// A library type of the kind in the project's country made a project type: name, row id, layers.
fn adopt(ed: &mut Editor, kind: &str) -> (String, i64, Vec<(String, f64)>) {
    ed.model.set_project_country("de").unwrap();
    // the IFC line carries the name as is only when it needs no escape
    let t = ed
        .model
        .country_types(kind)
        .unwrap()
        .into_iter()
        .find(|t| t.name.is_ascii() && !t.name.contains('\'') && !t.layers.is_empty())
        .unwrap_or_else(|| panic!("the library has no plain {kind} type with layers"));
    let id = ed.model.adopt_country_type(&t.id).unwrap();
    ed.reload().unwrap();
    (t.name, id, t.layers)
}

fn layers_of(m: &Model, table: &str, col: &str, id: i64) -> Vec<(String, f64)> {
    let mut st = m
        .sql()
        .prepare(&format!("SELECT material, thickness FROM {table} WHERE {col}=?1 ORDER BY pos"))
        .unwrap();
    st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

fn same_layers(got: &[(String, f64)], want: &[(String, f64)], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: layer count {got:?} against the library {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert_eq!(g.0, w.0, "{what}: material");
        assert!((g.1 - w.1).abs() < 1e-9, "{what}: thickness {} against the library {}", g.1, w.1);
    }
}

fn one_int(m: &Model, sql: &str, id: i64) -> i64 {
    m.sql().query_row(sql, [id], |r| r.get(0)).unwrap_or_else(|e| panic!("{sql}: {e}"))
}

fn one_num(m: &Model, sql: &str, id: i64) -> f64 {
    m.sql().query_row(sql, [id], |r| r.get(0)).unwrap_or_else(|e| panic!("{sql}: {e}"))
}

fn text_of(m: &Model, sql: &str, id: i64) -> String {
    m.sql().query_row(sql, [id], |r| r.get(0)).unwrap_or_else(|e| panic!("{sql}: {e}"))
}

/// IFC lines of `class` that carry the type name as their Name.
fn ifc_types(ifc: &str, class: &str, name: &str) -> usize {
    ifc.lines().filter(|l| l.contains(&format!("={class}(")) && l.contains(&format!("'{name}'"))).count()
}

/// The text `model_summary` answers with, read after Apply.
fn summary(ed: &mut Editor) -> String {
    let (_s, p) = run(ed, vec![tool("model_summary", json!({}))]);
    let r = tool_results(&p);
    assert!(r.iter().all(|r| !r.1), "model_summary: {r:?}");
    r.into_iter().map(|r| r.0).collect::<Vec<_>>().join(" ")
}

/// The file and the model read back from it.
fn reopened(ed: &Editor, name: &str) -> Model {
    let path = temp_file(name);
    ed.model.snapshot_to(&path).unwrap();
    Model::open(path.to_str().unwrap()).unwrap()
}

#[test]
fn e2e_ai_create_library_wall_by_name_and_by_id() {
    let mut f = fx();
    let (name, tid, lib) = adopt(&mut f.ed, "wall");
    let (l0, l1) = (f.l0, f.l1);
    let by_name = make(&mut f.ed, "wall", Some(l1), json!([{"a": [20, 0], "b": [26, 0], "type": name}]), "wall");
    let by_id = make(&mut f.ed, "wall", Some(l0), json!([{"a": [20, 4], "b": [26, 4], "type": format!("wall_type:{tid}")}]), "wall");
    assert_eq!((by_name.len(), by_id.len()), (1, 1));
    for (w, level, how) in [(by_name[0], l1, "by name"), (by_id[0], l0, "by id")] {
        assert_eq!(one_int(&f.ed.model, "SELECT wtype FROM wall WHERE id=?1", w), tid, "{how}: the wall carries the library type");
        assert_eq!(one_int(&f.ed.model, "SELECT level FROM wall WHERE id=?1", w), level, "{how}: level");
    }
    same_layers(&layers_of(&f.ed.model, "wall_type_layer", "wtype", tid), &lib, "wall type layers");
    assert_eq!(
        one_int(&f.ed.model, &format!("SELECT count(*) FROM wall_type WHERE name='{name}' AND ?1=?1"), tid),
        1,
        "the type is reused, not copied"
    );

    assert!(summary(&mut f.ed).contains(&name), "model_summary does not show the type {name}");
    let ifc = ddc_io::ifc::export_ifc(&f.ed.model).unwrap();
    assert_eq!(ifc_types(&ifc, "IFCWALLTYPE", &name), 1, "one IfcWallType named {name}");

    let back = reopened(&f.ed, "lib_wall.db");
    for w in [by_name[0], by_id[0]] {
        assert_eq!(text_of(&back, "SELECT t.name FROM wall w JOIN wall_type t ON t.id=w.wtype WHERE w.id=?1", w), name);
    }
    same_layers(&layers_of(&back, "wall_type_layer", "wtype", tid), &lib, "reopened layers");
    let ifc = ddc_io::ifc::export_ifc(&back).unwrap();
    assert_eq!(ifc_types(&ifc, "IFCWALLTYPE", &name), 1, "reopened: one IfcWallType named {name}");
}

#[test]
fn e2e_ai_create_library_floor_by_name_and_by_id() {
    let mut f = fx();
    let (name, tid, lib) = adopt(&mut f.ed, "slab");
    let l1 = f.l1;
    let ring = |x: f64| json!([[x, 20.0], [x + 4.0, 20.0], [x + 4.0, 24.0], [x, 24.0]]);
    let by_name = make(&mut f.ed, "floor", Some(l1), json!([{"outer": ring(0.0), "type": name}]), "slab");
    let by_id = make(&mut f.ed, "floor", Some(l1), json!([{"outer": ring(10.0), "type": format!("slab_type:{tid}")}]), "slab");
    for (s, how) in [(by_name[0], "by name"), (by_id[0], "by id")] {
        assert_eq!(one_int(&f.ed.model, "SELECT stype FROM slab WHERE id=?1", s), tid, "{how}: the floor carries the library type");
        assert_eq!(one_int(&f.ed.model, "SELECT level FROM slab WHERE id=?1", s), l1, "{how}: level");
    }
    same_layers(&layers_of(&f.ed.model, "slab_type_layer", "stype", tid), &lib, "slab type layers");
    assert!(summary(&mut f.ed).contains(&name), "model_summary does not show the type {name}");
    let ifc = ddc_io::ifc::export_ifc(&f.ed.model).unwrap();
    assert_eq!(ifc_types(&ifc, "IFCSLABTYPE", &name), 1, "one IfcSlabType named {name}");
    let back = reopened(&f.ed, "lib_floor.db");
    assert_eq!(text_of(&back, "SELECT t.name FROM slab s JOIN slab_type t ON t.id=s.stype WHERE s.id=?1", by_id[0]), name);
    let ifc = ddc_io::ifc::export_ifc(&back).unwrap();
    assert_eq!(ifc_types(&ifc, "IFCSLABTYPE", &name), 1, "reopened: one IfcSlabType named {name}");
}

#[test]
fn e2e_ai_create_library_wall_negative_cases() {
    let mut f = fx();
    let (_name, _tid, _) = adopt(&mut f.ed, "wall");
    let (slab_name, _, _) = adopt(&mut f.ed, "slab");
    let said = refused(&mut f.ed, "wall", json!([{"a": [20, 0], "b": [26, 0], "type": "no such library type"}]), "wall");
    assert!(said.contains("no wall_type named"), "an unknown wall type is named: {said}");
    let said = refused(&mut f.ed, "wall", json!([{"a": [20, 0], "b": [26, 0], "type": slab_name}]), "wall");
    assert!(said.contains("no wall_type named"), "a slab type is not a wall type: {said}");
}

#[test]
fn e2e_ai_create_library_door_and_window_take_the_type_sizes() {
    let mut f = fx();
    let (w0, w1, l1) = (format!("wall:{}", f.w0), format!("wall:{}", f.w1), f.l1);
    let door = make(&mut f.ed, "door", None, json!([{"wall": w0, "along": 2.0, "type": "Interior"}]), "opening");
    let win = make(&mut f.ed, "window", None, json!([{"wall": w0, "along": 6.0, "type": "double casement"}]), "opening");
    let upper = make(&mut f.ed, "window", None, json!([{"wall": w1, "along": 5.0, "type": "panoramic"}]), "opening");
    let dims = |m: &Model, id: i64| {
        (
            one_num(m, "SELECT width FROM opening WHERE id=?1", id),
            one_num(m, "SELECT height FROM opening WHERE id=?1", id),
            one_num(m, "SELECT sill FROM opening WHERE id=?1", id),
        )
    };
    assert_eq!(dims(&f.ed.model, door[0]), (0.8, 2.0, 0.0), "interior door");
    assert_eq!(dims(&f.ed.model, win[0]), (1.2, 1.4, 0.9), "double casement window");
    assert_eq!(dims(&f.ed.model, upper[0]), (2.4, 2.4, 0.1), "panoramic window");
    // the host wall holds the opening, and the upper one stands on the upper level
    assert_eq!(one_int(&f.ed.model, "SELECT wall FROM opening WHERE id=?1", door[0]), f.w0);
    assert_eq!(one_int(&f.ed.model, "SELECT kind='door' FROM opening WHERE id=?1", door[0]), 1);
    assert_eq!(one_int(&f.ed.model, "SELECT w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1", upper[0]), l1);
    // "bathroom" is a door type and a window type: each family takes its own sizes
    let b_door = make(&mut f.ed, "door", None, json!([{"wall": w0, "along": 4.0, "type": "bathroom"}]), "opening");
    let b_win = make(&mut f.ed, "window", None, json!([{"wall": w0, "along": 8.0, "type": "bathroom"}]), "opening");
    assert_eq!(dims(&f.ed.model, b_door[0]), (0.7, 2.0, 0.0), "bathroom door");
    assert_eq!(dims(&f.ed.model, b_win[0]), (0.6, 0.6, 1.5), "bathroom window");

    let ifc = ddc_io::ifc::export_ifc(&f.ed.model).unwrap();
    let n = |c: &str| ifc.lines().filter(|l| l.contains(&format!("={c}("))).count();
    assert_eq!((n("IFCDOOR"), n("IFCWINDOW")), (2, 3), "the export carries every made opening");
    let back = reopened(&f.ed, "lib_open.db");
    for (id, want) in [(door[0], (0.8, 2.0, 0.0)), (win[0], (1.2, 1.4, 0.9)), (b_win[0], (0.6, 0.6, 1.5))] {
        assert_eq!(dims(&back, id), want, "reopened opening {id}");
    }
}

#[test]
fn e2e_ai_create_library_opening_negative_cases() {
    let mut f = fx();
    let w0 = format!("wall:{}", f.w0);
    let rows = count(&f.ed.model, "opening");
    let said = refused(&mut f.ed, "door", json!([{"wall": w0, "along": 2.0, "type": "no such door"}]), "opening");
    assert!(said.contains("no such door") && said.contains("entrance"), "an unknown type names the library: {said}");
    // "french" is a window type only
    let said = refused(&mut f.ed, "door", json!([{"wall": w0, "along": 2.0, "type": "french"}]), "opening");
    assert!(said.contains("french") && said.contains("entrance") && !said.contains("panoramic"), "a window type for a door: {said}");
    let said = refused(&mut f.ed, "window", json!([{"wall": w0, "along": 2.0, "type": "entrance"}]), "opening");
    assert!(said.contains("entrance") && said.contains("single casement"), "a door type for a window: {said}");
    // a type by row id is not a library name: refused, the library is listed
    let said = refused(&mut f.ed, "door", json!([{"wall": w0, "along": 2.0, "type": "door_type:1"}]), "opening");
    assert!(said.contains("entrance"), "a row reference as the type: {said}");
    assert_eq!(count(&f.ed.model, "opening"), rows);

    // an explicit size beside a type: the explicit one wins, the others come from the type
    let ids = make(&mut f.ed, "door", None, json!([{"wall": w0, "along": 3.0, "type": "interior", "width": 1.1}]), "opening");
    let m = &f.ed.model;
    assert_eq!(one_num(m, "SELECT width FROM opening WHERE id=?1", ids[0]), 1.1, "the explicit width wins");
    assert_eq!(one_num(m, "SELECT height FROM opening WHERE id=?1", ids[0]), 2.0, "the height still comes from the type");
}
