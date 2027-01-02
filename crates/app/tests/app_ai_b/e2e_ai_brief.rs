// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A written brief taken to sheets and lists, and the result checked against the brief.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_io::attach::facts::{from_extracted, FactKind};
use ddc_io::attach::{extract, Kind};
use ddc_model::{ViewKind, ViewRef};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn done(ed: &mut Editor, name: &str, args: J) {
    let (mut s, p) = run(ed, vec![tool(name, args.clone())]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{args}: {}", r[0].0);
    apply_and_check(&mut s, ed);
}

fn create(ed: &mut Editor, cat: &str, items: J) {
    done(ed, "create_elements", json!({"title": cat, "cat": cat, "items": items}));
}

/// The tables standing on the sheets.
fn lists(ed: &Editor) -> Vec<String> {
    let sheets = ed.model.sheets().unwrap();
    sheets.iter().flat_map(|s| ed.model.schedule_places(s.0).unwrap()).map(|p| p.1.schedule).collect()
}

fn on_sheets(ed: &Editor) -> Vec<ViewRef> {
    let sheets = ed.model.sheets().unwrap();
    sheets.iter().flat_map(|s| ed.model.viewports(s.0).unwrap()).map(|v| v.1.view).collect()
}

#[test]
fn a_written_brief_for_a_small_house_reaches_its_sheets_and_lists() {
    let brief = "Small house, 1 storey\nKitchen 28 m2\nBedroom 28 m2\n";
    let facts = from_extracted("brief.txt", Kind::Text, &extract(Kind::Text, brief.as_bytes()).unwrap());
    let asked: Vec<(String, f64)> = facts.iter().filter(|f| f.kind == FactKind::Room).map(|f| (f.label.clone(), f.area_m2.unwrap())).collect();
    assert_eq!(asked.len(), 2, "{facts:?}");
    let mut ed = Editor::new_in_memory().unwrap();
    create(&mut ed, "wall", json!([{"a": [0, 0], "b": [12, 0]}, {"a": [12, 0], "b": [12, 5]}, {"a": [12, 5], "b": [0, 5]}, {"a": [0, 5], "b": [0, 0]}, {"a": [6, 0], "b": [6, 5]}]));
    create(&mut ed, "door", json!([{"wall": "wall:5", "along": 2.5, "width": 0.9, "height": 2.1}, {"wall": "wall:1", "along": 3.0, "width": 1.0, "height": 2.1}]));
    create(&mut ed, "window", json!([{"wall": "wall:3", "along": 3.0, "width": 1.2, "height": 1.2, "sill": 0.9}, {"wall": "wall:3", "along": 9.0, "width": 1.2, "height": 1.2, "sill": 0.9}]));
    create(&mut ed, "room", json!([{"point": [3, 2.5], "name": asked[0].0}, {"point": [9, 2.5], "name": asked[1].0}]));
    create(&mut ed, "floor", json!([{"outer": [[0, 0], [12, 0], [12, 5], [0, 5]]}]));
    create(&mut ed, "roof", json!([{"ring": [[0, 0], [12, 0], [12, 5], [0, 5]], "slope": 0}]));
    for (name, want) in &asked {
        let sql = "SELECT q.area FROM room r JOIN room_qty q ON q.room=r.id WHERE r.name=?1";
        let got: f64 = ed.model.sql().query_row(sql, [name], |r| r.get(0)).unwrap();
        assert!(got > want * 0.85 && got < want * 1.1, "{name}: {got} m2 for {want}");
    }
    done(&mut ed, "create_drawing_set", json!({"title": "Drawings", "language": "en"}));
    done(&mut ed, "edit_sheets", json!({"title": "Section", "section_through": "wall:5", "sheet": "A-901"}));
    done(&mut ed, "edit_sheets", json!({"title": "Lists", "views": ["rooms", "doors", "windows"], "sheet": "A-902"}));
    let views = on_sheets(&ed);
    assert!(views.iter().any(|v| matches!(v, ViewRef::Plan { .. })), "{views:?}");
    let defs = ed.model.view_defs().unwrap();
    let section = |v: &ViewRef| matches!(v, ViewRef::View(id) if defs.iter().any(|d| d.0 == *id && d.1.kind == ViewKind::Section));
    assert!(views.iter().any(section), "{views:?}");
    let have = lists(&ed);
    for word in ["rooms", "doors", "windows"] {
        assert!(have.iter().any(|l| l.starts_with(word)), "{word}: {have:?}");
    }
}

#[test]
fn a_written_brief_for_a_small_plant_room_reaches_its_sheets_and_lists() {
    let mut ed = Editor::new_in_memory().unwrap();
    done(&mut ed, "design_plant", json!({"brief": "boiler house 250 kW with 2 boilers"}));
    let checked = ed.model.mep_check_all().unwrap();
    assert!(!checked.is_empty());
    for s in &checked {
        let open = s.issues.iter().any(|i| matches!(i, ddc_model::MepIssue::NotConnected { .. }));
        assert!(!open, "{}: {:?}", s.name, s.issues);
    }
    done(&mut ed, "create_drawing_set", json!({"title": "Drawings", "language": "en"}));
    done(&mut ed, "edit_sheets", json!({"title": "Lists", "views": ["mepruns~all", "components~all"], "sheet": "M-900"}));
    assert!(on_sheets(&ed).iter().any(|v| matches!(v, ViewRef::Plan { .. })));
    let have = lists(&ed);
    for word in ["mepruns", "components"] {
        assert!(have.iter().any(|l| l.starts_with(word)), "{word}: {have:?}");
    }
}
