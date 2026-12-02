// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The batch build tools end to end: a two-storey 12 x 10 house in five calls, each one plan
//! item that names what it made, the whole draft applied as one undo step.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn count(ed: &Editor, sql: &str) -> i64 {
    ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn a_two_storey_house_is_built_in_five_calls() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = format!("level:{}", ed.level);
    let calls = vec![
        tool("walls_along_outline", json!({"title": "Walls", "level": ground,
            "points": [[0, 0], [12, 0], [12, 10], [0, 10]], "height": 3.0})),
        tool("slab_from_walls", json!({"title": "Floor", "level": ground})),
        tool("openings_along", json!({"title": "Door", "walls": ["wall:n1"], "kind": "door", "count": 1})),
        tool("openings_along", json!({"title": "Windows", "kind": "window", "spacing": 3.0,
            "walls": ["wall:n1", "wall:n2", "wall:n3", "wall:n4"]})),
        tool("copy_storey", json!({"title": "Upper", "from_level": ground, "count": 1,
            "elevation_step": 3.0})),
    ];
    assert!(calls.len() <= 8);
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, calls);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 5, "{results:?}");
    for (text, is_error) in &results {
        assert!(!is_error, "{text}");
    }
    let r: Vec<J> = results.iter().map(|x| parsed(&x.0)).collect();
    assert_eq!(r[0]["created"], json!(["wall:n1..n4"]), "{}", r[0]);
    assert_eq!(r[1]["created"], json!(["floor:n5"]), "{}", r[1]);
    assert_eq!(r[2]["created"], json!(["door:n6"]), "{}", r[2]);
    // 12 m walls take four windows at 3 m, 10 m walls three; none meets the door
    assert_eq!(r[3]["changes"]["created"], json!(14), "{}", r[3]);
    assert!(r[3]["skipped"].is_null(), "{}", r[3]);
    let made: Vec<&str> = r[4]["created"].as_array().unwrap().iter().filter_map(J::as_str).collect();
    assert!(made.iter().any(|x| x.starts_with("level:")), "{}", r[4]);
    assert_eq!(made.iter().filter(|x| x.starts_with("wall:")).count(), 4, "{}", r[4]);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(count(&ed, "SELECT count(*) FROM level"), 2);
    assert_eq!(count(&ed, "SELECT count(*) FROM wall"), 8);
    assert_eq!(count(&ed, "SELECT count(*) FROM slab"), 2);
    assert_eq!(count(&ed, "SELECT count(*) FROM opening WHERE kind='door'"), 2);
    assert_eq!(count(&ed, "SELECT count(*) FROM opening WHERE kind='window'"), 28);
    let top: f64 = ed
        .model
        .sql()
        .query_row("SELECT max(elevation) FROM level", [], |r| r.get(0))
        .unwrap();
    assert!((top - 3.0).abs() < 1e-9, "{top}");
}

#[test]
fn walls_that_do_not_close_a_loop_are_refused_by_argument() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = format!("level:{}", ed.level);
    let calls = vec![
        tool("walls_along_outline", json!({"title": "Walls", "level": ground, "closed": false,
            "points": [[0, 0], [12, 0], [12, 10]]})),
        tool("slab_from_walls", json!({"title": "Floor", "walls": ["wall:n1", "wall:n2"]})),
        tool("openings_along", json!({"title": "Wide", "walls": ["wall:n1"], "kind": "door",
            "count": 1, "width": 20.0})),
    ];
    let (_s, provider) = run(&mut ed, calls);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    assert_eq!(parsed(&results[0].0)["created"], json!(["wall:n1", "wall:n2"]));
    assert!(results[1].1 && results[1].0.contains("args.walls"), "{}", results[1].0);
    assert!(results[1].0.contains("invalid_args"), "{}", results[1].0);
    assert!(results[2].1 && results[2].0.contains("no_effect"), "{}", results[2].0);
}
