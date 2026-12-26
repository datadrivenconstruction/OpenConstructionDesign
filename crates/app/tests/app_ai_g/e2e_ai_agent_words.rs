// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an agent says and reads back: references, field names, units and door sides.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::{json, Value as J};

/// A closed 8 x 6 m house with one door in the south wall, 2 m along it.
fn house() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let south = add_wall(&mut ed, level, (0.0, 0.0), (8.0, 0.0));
    add_wall(&mut ed, level, (8.0, 0.0), (8.0, 6.0));
    add_wall(&mut ed, level, (8.0, 6.0), (0.0, 6.0));
    add_wall(&mut ed, level, (0.0, 6.0), (0.0, 0.0));
    let door = add_door(&mut ed, south, 2.0);
    (ed, south, door)
}

fn one(ed: &mut Editor, name: &str, args: J) -> (String, bool) {
    let (_s, p) = run(ed, vec![tool(name, args)]);
    tool_results(&p)[0].clone()
}

#[test]
fn a_bare_number_that_two_categories_share_is_called_ambiguous() {
    let (mut ed, south, door) = house();
    assert_eq!(south, door, "the fixture shares the number");
    let r = one(&mut ed, "query_elements", json!({"filter": format!("#{south}")}));
    assert!(!r.1 && r.0.contains("is ambiguous") && r.0.contains(&format!("door:{door}")), "{}", r.0);
    let r = one(&mut ed, "query_elements", json!({"filter": format!("door:{door}")}));
    assert!(!r.1 && parsed(&r.0)["total"] == 1 && !r.0.contains("ambiguous"), "{}", r.0);
    let r = one(&mut ed, "delete_elements", json!({"title": "x", "target": {"filter": format!("#{south}")}}));
    assert!(r.1 && r.0.contains("is ambiguous"), "a write must not take both: {}", r.0);
}

#[test]
fn an_unknown_field_is_named_with_the_nearest_one() {
    let (mut ed, _, _) = house();
    let r = one(&mut ed, "query_elements", json!({"filter": "cat=wall", "fields": ["ref", "heigth"]}));
    assert!(!r.1 && r.0.contains("heigth (did you mean height?)"), "{}", r.0);
}

#[test]
fn a_length_in_millimetres_is_questioned() {
    let (mut ed, south, _) = house();
    let r = one(&mut ed, "update_elements", json!({"title": "x", "target": {"refs": [format!("wall:{south}")]}, "set": {"height": 3000}}));
    assert!(!r.1 && r.0.contains("units_warning"), "{}", r.0);
}

#[test]
fn a_refused_thickness_names_the_tool_that_changes_it() {
    let (mut ed, south, _) = house();
    let r = one(&mut ed, "update_elements", json!({"title": "x", "target": {"refs": [format!("wall:{south}")]}, "set": {"thickness": 0.3}}));
    assert!(r.1 && r.0.contains("edit_wall_type"), "{}", r.0);
}

#[test]
fn a_door_goes_left_as_seen_from_outside() {
    let (mut ed, _, door) = house();
    let along = |ed: &Editor| -> f64 { ed.model.sql().query_row("SELECT along FROM opening WHERE id=?1", [door], |r| r.get(0)).unwrap() };
    let (mut s, p) = run(&mut ed, vec![tool("move_elements", json!({"title": "x", "target": {"refs": [format!("door:{door}")]}, "left": 0.5}))]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    // the south wall runs west to east: left of a viewer facing north is west
    assert!((along(&ed) - 1.5).abs() < 1e-6, "along {}", along(&ed));
}
