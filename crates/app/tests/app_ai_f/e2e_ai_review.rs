// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The building tools answer with the critic and the plan checks; in an existing project the
//! critic lists only what the call changed and counts what was there before.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::json;

/// A project with a wall whose two doors overlap: a finding that was there before the chat.
fn old_overlap() -> (Editor, [i64; 2]) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let wall = add_wall(&mut ed, level, (0.0, 20.0), (6.0, 20.0));
    let doors = [add_door(&mut ed, wall, 1.0), add_door(&mut ed, wall, 1.3)];
    (ed, doors)
}

/// The reply names none of these openings as a finding.
fn names_none(text: &str, ids: &[i64]) -> bool {
    ids.iter().all(|d| !text.contains(&format!("opening#{d},")) && !text.contains(&format!("opening#{d})")))
}

/// The single tool result of a one-call turn.
fn only_result(ed: &mut Editor, name: &str, args: serde_json::Value) -> String {
    let (_s, provider) = run(ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    results[0].0.clone()
}

#[test]
fn create_elements_answers_with_its_own_findings_and_counts_the_older_ones() {
    let (mut ed, old) = old_overlap();
    let level = ed.level;
    let wall = add_wall(&mut ed, level, (0.0, 0.0), (6.0, 0.0));
    let text = only_result(
        &mut ed,
        "create_elements",
        json!({"title": "Two doors", "cat": "door", "items": [
            {"wall": format!("wall:{wall}"), "along": 1.0},
            {"wall": format!("wall:{wall}"), "along": 1.3}
        ]}),
    );
    assert!(text.contains("critic cycle 1/"), "{text}");
    assert!(text.contains("[opening_overlap]"), "{text}");
    assert!(text.contains("1 older findings"), "{text}");
    assert!(names_none(&text, &old), "{text}");
}

#[test]
fn author_scene_in_an_existing_project_reports_only_older_findings_as_a_count() {
    let (mut ed, old) = old_overlap();
    let name = ed.levels().into_iter().find(|l| l.0 == ed.level).map(|l| l.1).unwrap();
    let text = only_result(
        &mut ed,
        "author_scene",
        json!({"title": "Room", "levels": [{"name": name}], "rooms": [
            {"name": "Store", "polygon": [[0, 0], [4, 0], [4, 4], [0, 4]], "doors": [{"edge": 0}]}
        ]}),
    );
    assert!(text.contains("\"critic\""), "{text}");
    assert!(text.contains("1 older findings"), "{text}");
    assert!(names_none(&text, &old), "{text}");
}
