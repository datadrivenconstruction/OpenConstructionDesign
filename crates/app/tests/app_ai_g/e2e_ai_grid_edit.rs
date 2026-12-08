// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An existing grid edited by the assistant's `elem_set`: name, both ends, bulge, bubbles at either
//! end and the level range. The stored grid is the same as the element API writes; each field is
//! one undo step.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use ddc_app::elem::api;
use serde_json::json;

fn set(ed: &mut Editor, id: i64, name: &str, value: &str) {
    let call = tool("elem_set", json!({"title": "Grid", "ref": format!("grid:{id}"), "name": name, "value": value}));
    let (mut s, provider) = run(ed, vec![call]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "elem_set {name}: {}", r[0].0);
    apply_and_check(&mut s, ed);
}

#[test]
fn a_grid_is_renamed_moved_and_bubbled_by_the_assistant_and_undo_takes_each_back() {
    let mut ed = walls();
    ed.model.add_grid(&ddc_model::GridSpec::line("A", (0.0, -2.0), (0.0, 8.0))).unwrap();
    let id = ed.model.grids().unwrap()[0].id;
    let spec = |ed: &Editor| ed.model.grid(id).unwrap().spec;
    let first = spec(&ed);
    assert!(first.bubble_start && first.bubble_end);

    set(&mut ed, id, "name", "B");
    set(&mut ed, id, "a", "[1, -3]");
    set(&mut ed, id, "b", "[1, 9]");
    set(&mut ed, id, "bulge", "0.2");
    set(&mut ed, id, "bubble_end", "no");
    let s = spec(&ed);
    assert_eq!(s.name.as_deref(), Some("B"));
    assert_eq!((s.a, s.b), ((1.0, -3.0), (1.0, 9.0)));
    assert!((s.bulge - 0.2).abs() < 1e-9);
    assert!(s.bubble_start && !s.bubble_end);
    assert_eq!(api::own_value(&ed.model, "grid", id, "bubble_end").and_then(|v| v.value).as_deref(), Some("no"));

    // one undo step per field: five steps back to the grid as created
    for _ in 0..5 {
        ed.undo();
    }
    assert_eq!(spec(&ed), first);
}
