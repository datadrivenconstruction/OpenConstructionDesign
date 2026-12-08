// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Calls of a live run that were refused, replayed: each is taken now, or refused with the way on.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use e2e_common::ids;
use serde_json::{json, Value as J};

fn beam_and_column() -> Vec<ddc_ai::fake::Script> {
    vec![
        tool("create_elements", json!({"title": "Types", "cat": "member_type", "items": [{"name": "HEA 200", "fields": {"material": "Steel"}}]})),
        tool("create_elements", json!({"title": "Column", "cat": "column", "items": [{"at": [0, 0], "type": "HEA 200", "top_offset": 3.0}]})),
        tool("create_elements", json!({"title": "Beam", "cat": "beam", "items": [{"a": [0, 0, 3.0], "b": [5, 0, 3.0], "type": "HEA 200"}]})),
    ]
}

fn one(args: (&str, J)) -> (String, bool) {
    let mut ed = walls();
    let (_s, p) = run(&mut ed, vec![tool(args.0, args.1)]);
    tool_results(&p)[0].clone()
}

#[test]
fn rejected_bathroom_is_a_room_kind() {
    let mut ed = walls();
    let (_s, p) = run(&mut ed, vec![tool("create_elements", json!({"title": "Room", "cat": "room", "items": [{"name": "Bath", "point": [2, 2], "kind": "bathroom"}]}))]);
    let r = tool_results(&p);
    assert!(!r[0].0.contains("unknown room kind"), "{r:?}");
    let bad = one(("create_elements", json!({"title": "Room", "cat": "room", "items": [{"name": "X", "point": [2, 2], "kind": "zzqx"}]})));
    assert!(bad.1 && bad.0.contains("unknown room kind"), "{bad:?}");
}

#[test]
fn rejected_category_words_name_the_tool_that_makes_them() {
    let r = one(("create_elements", json!({"title": "Level", "cat": "level", "items": [{"name": "L2", "elevation": 3}]})));
    assert!(r.1 && r.0.contains("create_level"), "{r:?}");
    let r = one(("create_elements", json!({"title": "Body", "cat": "solid", "items": [{"at": [0, 0]}]})));
    assert!(r.1 && r.0.contains("create_geometry"), "{r:?}");
    let r = one(("create_elements", json!({"title": "Walls", "cat": "wall", "items": []})));
    assert!(r.1 && r.0.contains("describe_category"), "{r:?}");
    for t in ["create_level", "create_geometry", "describe_category"] {
        assert!(ddc_ai::catalog::find(t).is_some(), "{t} is no tool");
    }
}

#[test]
fn rejected_fixture_names_say_what_there_is() {
    let r = one(("place_fixtures", json!({"title": "Heads", "items": [{"family": "Sprinkler", "type": "Standard", "at": [3, 3]}]})));
    assert!(r.1 && r.0.contains("Sprinkler Head"), "{r:?}");
    let r = one(("place_fixtures", json!({"title": "Sink", "items": [{"family": "Sink", "at": [3, 3]}]})));
    assert!(r.1 && r.0.contains("600x450"), "{r:?}");
}

#[test]
fn rejected_opening_moves_along_its_wall() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let wall = add_wall(&mut ed, level, (0.0, 0.0), (5.0, 0.0));
    let door = add_door(&mut ed, wall, 1.0);
    let (mut s, p) = run(&mut ed, vec![tool("update_elements", json!({"title": "Move", "target": {"refs": [format!("door:{door}")]}, "set": {"along": 2.5}}))]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{r:?}");
    apply_and_check(&mut s, &mut ed);
    let along: f64 = ed.model.sql().query_row("SELECT along FROM opening", [], |r| r.get(0)).unwrap();
    assert!((along - 2.5).abs() < 1e-6, "{along}");
}

#[test]
fn rejected_level_beside_items_is_their_level() {
    let mut ed = Editor::new_in_memory().unwrap();
    let upper = add_level(&mut ed, "Upper", 3.0);
    let (mut s, p) = run(&mut ed, vec![tool("create_elements", json!({"title": "Walls", "cat": "wall", "level": "Upper", "items": [{"a": [0, 0], "b": [5, 0]}]}))]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{r:?}");
    apply_and_check(&mut s, &mut ed);
    let got: i64 = ed.model.sql().query_row("SELECT level FROM wall", [], |r| r.get(0)).unwrap();
    assert_eq!((ids(&ed.model, "wall").len(), got), (1, upper));
}

#[test]
fn rejected_column_height_says_which_field() {
    for item in [json!({"at": [0, 0], "top_offset": -2.2}), json!({"at": [0, 0], "top_offset": 0.0})] {
        let r = one(("create_elements", json!({"title": "Column", "cat": "column", "items": [item]})));
        assert!(r.1 && r.0.contains("top_offset as the height"), "{r:?}");
    }
}

#[test]
fn rejected_planned_members_are_read() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut calls = beam_and_column();
    calls.push(tool("suggest_connections", json!({"members": ["column:n2", "beam:n3"]})));
    calls.push(tool("suggest_connections", json!({"members": ["column:n9"]})));
    let (_s, p) = run(&mut ed, calls);
    let r = tool_results(&p);
    assert!(r[..4].iter().all(|x| !x.1), "{r:?}");
    assert!(r[4].1 && r[4].0.contains("not in this plan"), "{r:?}");
}

#[test]
fn rejected_connection_without_a_node_points_to_the_reasons() {
    let r = one(("connect_members", json!({"title": "Joints", "type": "auto"})));
    assert!(r.1 && r.0.contains("suggest_connections"), "{r:?}");
}

#[test]
fn rejected_snapshot_names_the_tools_that_go_on() {
    let mut ed = walls();
    let p = ddc_ai::fake::ScriptedProvider::new(script(vec![tool("view_snapshot", json!({}))]));
    let mut c = cfg(p.clone());
    c.profile.images = true;
    c.allow_snapshots = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut s = start(&mut ed, c);
    turn(&mut s, &mut ed, "look", ddc_ai::Mode::Propose);
    let r = tool_results(&p);
    assert!(r[0].1 && r[0].0.contains("render_plan"), "{r:?}");
}

#[test]
fn rejected_opening_outside_its_wall_says_how_long_the_wall_is() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let wall = add_wall(&mut ed, level, (0.0, 0.0), (5.0, 0.0));
    let (_s, p) = run(&mut ed, vec![tool("create_elements", json!({"title": "Window", "cat": "window", "items": [{"wall": format!("wall:{wall}"), "along": 4.5, "width": 1.2, "height": 1.4, "sill": 0.9}]}))]);
    let r = tool_results(&p);
    assert!(r[0].1 && r[0].0.contains("4.500 to 5.700 m along") && r[0].0.contains("5.000 m long"), "{r:?}");
}

#[test]
fn rejected_level_column_of_a_schedule_names_quantities() {
    let r = one(("create_schedule", json!({"title": "Walls", "cat": "wall", "columns": ["type", "level", "len"]})));
    assert!(r.1 && r.0.contains("quantities and group_by level"), "{r:?}");
}

#[test]
fn rejected_member_type_category_and_sections_are_taken() {
    let mut ed = walls();
    let ty = |name: &str, section: &str| tool("create_type", json!({"title": "Type", "cat": "member_type", "name": name, "fields": {"section": section}}));
    let (_s, p) = run(&mut ed, vec![
        tool("list_types", json!({"cat": "member_type"})),
        ty("A", "HEA 360"),
        ty("B", "H"),
        ty("C", "rect"),
    ]);
    let r = tool_results(&p);
    assert!(!r[0].1 && !r[0].0.contains("unknown category"), "{r:?}");
    assert!(!r[1].0.contains("unknown category") && !r[1].0.contains("bad shape"), "{r:?}");
    // no size is given: nothing is guessed, the forms are listed
    for x in &r[2..4] {
        assert!(x.1 && x.0.contains("HEA"), "{r:?}");
    }
}
