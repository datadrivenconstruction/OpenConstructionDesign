// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The wall editor: the bar over a selected wall and the assistant's `elem_set` write the same
//! values (top, profile, layers, end joins, openings, sweeps) and land on the same wall; each
//! change through the bar is one undo step, and one undo takes it back.

use crate::e2e_ai_common::*;
use ddc_app::click_edit as ce;
use ddc_app::editor::{Editor, Sel};
use ddc_app::elem::api;
use serde_json::json;

const NAMES: [&str; 7] = ["top", "top_offset", "profile", "layers", "join_a", "join_b", "sweeps"];

fn own(ed: &Editor, id: i64, name: &str) -> Option<String> {
    api::own_value(&ed.model, "wall", id, name).and_then(|r| r.value)
}

/// What a wall holds, the openings without their ids.
fn state(ed: &Editor, id: i64) -> Vec<Option<String>> {
    let mut v: Vec<_> = NAMES.iter().map(|n| own(ed, id, n)).collect();
    let rows: Vec<serde_json::Value> = serde_json::from_str(&own(ed, id, "openings").unwrap()).unwrap();
    v.push(Some(rows.iter().map(|r| r.as_array().unwrap()[1..].to_vec()).map(serde_json::Value::Array).map(|r| r.to_string()).collect()));
    v
}

/// The edits of the wall editor, in the words of the element API.
const EDITS: [(&str, &str); 7] = [
    ("top", "level Level 2"),
    ("top_offset", "-0.2"),
    ("join_b", "miter"),
    ("layers", r#"[["Brick",0.25],["Insulation",0.1]]"#),
    ("openings", r#"[["window",2,1.2,0.9,1.2]]"#),
    ("sweeps", r#"[["sweep","base_100x20","left",0]]"#),
    ("profile", "gable 1.2"),
];

#[test]
fn the_bar_and_the_assistant_edit_a_wall_alike_and_one_undo_takes_each_back() {
    // two like walls side by side: what one is given the other must end up with
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let a = add_wall(&mut ed, level, (0.0, 0.0), (8.0, 0.0));
    let b = add_wall(&mut ed, level, (0.0, 4.0), (8.0, 4.0));
    add_level(&mut ed, "Level 2", 3.2);
    let start_a = state(&ed, a);

    // the bar over wall a: each value one undo step, undone exactly, then written again
    ed.selection = vec![Sel::Wall(a)];
    let items = ce::items(&ed.selection);
    for (name, value) in EDITS {
        let before = state(&ed, a);
        let n = ed.undo_len();
        let steps = ce::set_steps(&ed.model, &items, name, value);
        ce::run(&mut ed, steps).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(ed.undo_len(), n + 1, "{name}: one undo step");
        let after = state(&ed, a);
        assert_ne!(after, before, "{name}: the bar changed nothing");
        ed.undo();
        assert_eq!(state(&ed, a), before, "{name}: one undo takes it back");
        ed.redo();
        assert_eq!(state(&ed, a), after, "{name}: redo brings it back");
    }
    // the bar's lists read what it wrote
    let picks = ce::picks(&ed.model, &items);
    let at = |name: &str| picks.iter().find(|p| p.name == name).and_then(|p| p.current.map(|i| p.options[i].0.clone()));
    assert_eq!(at("join_b").as_deref(), Some("miter"));
    assert_eq!(at("top"), None, "the profile draws the top: no option holds it");

    // the assistant writes the same values on wall b, in one Apply
    let calls = EDITS
        .iter()
        .map(|(name, value)| tool("elem_set", json!({"title": "Wall", "ref": format!("wall:{b}"), "name": name, "value": value})))
        .collect();
    let (mut s, provider) = run(&mut ed, calls);
    for (i, (text, err)) in tool_results(&provider).iter().enumerate() {
        assert!(!err, "{}: {text}", EDITS[i].0);
    }
    apply_and_check(&mut s, &mut ed);
    assert_eq!(state(&ed, b), state(&ed, a), "the assistant's wall is the bar's wall");
    assert_ne!(state(&ed, a), start_a);
}

#[test]
fn auto_takes_the_level_above_and_a_level_not_there_is_refused() {
    let mut ed = walls();
    add_level(&mut ed, "Level 2", 3.2);
    let a = ed.walls[0].id;
    // what ctx.wall.attach and detach write: auto takes the level above here
    let steps = ce::set_steps(&ed.model, &[("wall", a)], "top", "auto");
    ce::run(&mut ed, steps).unwrap();
    assert_eq!(own(&ed, a, "top").as_deref(), Some("level Level 2"));
    let steps = ce::set_steps(&ed.model, &[("wall", a)], "top", "none");
    ce::run(&mut ed, steps).unwrap();
    assert_eq!(own(&ed, a, "top").as_deref(), Some("none"));
    // a value the wall cannot take is refused with its reason and writes nothing
    let n = ed.undo_len();
    let steps = ce::set_steps(&ed.model, &[("wall", a)], "top", "level Nowhere");
    assert!(ce::run(&mut ed, steps).is_err());
    assert_eq!(ed.undo_len(), n);
}
