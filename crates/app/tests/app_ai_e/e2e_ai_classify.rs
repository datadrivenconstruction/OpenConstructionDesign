// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `set_classification` through the assistant: the code a new element got by itself is overridden
//! in one undo step, the same call the classification window makes; a no-op is refused.

use crate::e2e_ai_common::*;
use serde_json::json;

fn code(m: &ddc_model::Model, id: i64) -> Option<String> {
    let d = m.param_by_name("Classification.DIN276").unwrap()?;
    m.param_value_of(&d, "wall", id).unwrap().map(|v| v.text())
}

#[test]
fn the_tool_overrides_an_automatic_code_in_one_undo_step() {
    let mut ed = walls();
    ed.model.set_auto_classify(true).unwrap();
    let w = ed.model.sql().query_row("SELECT min(id) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap();
    let auto = code(&ed.model, w).expect("an automatic code");
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "set_classification",
            json!({"title": "Load-bearing interior", "target": {"refs": [format!("wall:{w}")]}, "system": "DIN276", "code": "399"}),
        )],
    );
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    assert_eq!(code(&ed.model, w).as_deref(), Some(auto.as_str()), "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(code(&ed.model, w).as_deref(), Some("399"));
    ed.undo();
    assert_eq!(code(&ed.model, w).as_deref(), Some(auto.as_str()), "one undo step");
}

#[test]
fn clearing_and_repeating_a_code_are_handled_and_both_arguments_are_checked() {
    let mut ed = walls();
    let w = ed.model.sql().query_row("SELECT min(id) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap();
    let t = json!({"refs": [format!("wall:{w}")]});
    let (_, provider) = run(
        &mut ed,
        vec![
            tool("set_classification", json!({"title": "none yet", "target": t, "system": "DIN276", "clear": true})),
            tool("set_classification", json!({"title": "both", "target": t, "system": "DIN276", "code": "331", "clear": true})),
            tool("set_classification", json!({"title": "neither", "target": t, "system": "DIN276"})),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(results.iter().all(|r| r.1), "{results:?}");
    assert!(ed.model.param_by_name("Classification.DIN276").unwrap().is_none());
}
