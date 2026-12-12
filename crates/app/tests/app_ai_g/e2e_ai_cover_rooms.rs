// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room separators, railings and ramps along a path through create_elements, and parameter locks
//! through set_value_source: each call is a draft, its Apply is one undo step, and the model ends
//! where the hand command's own `Model` call leaves a twin.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_model::{Model, ParamSpec, ParamType, RailingHost, SepSpec};
use e2e_ai_common::*;
use e2e_common::{assert_same, count, dump_except};
use serde_json::{json, Value as J};

fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    add_wall(&mut ed, level, (0.0, 0.0), (10.0, 0.0));
    (ed, level)
}

fn code_of(text: &str) -> ErrorCode {
    registry::error_of(&ToolOutcome::error(text)).expect("an error").code
}

/// One call applied as one undo step; the model equals a twin changed by `ui`.
fn same_as_ui(name: &str, args: J, ui: impl Fn(&mut Model, i64)) {
    let (mut ed, level) = fixture();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tl) = fixture();
    ui(&mut twin.model, tl);
    assert_eq!(level, tl);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
}

#[test]
fn a_room_separator_matches_the_hand_tool() {
    let args = json!({"title": "Sep", "cat": "room_sep", "items": [{"a": [2.0, 0.0], "b": [2.0, 5.0]}]});
    same_as_ui("create_elements", args, |m, l| {
        m.add_room_sep(&SepSpec { level: l, a: (2.0, 0.0), b: (2.0, 5.0) }).unwrap();
    });
}

#[test]
fn a_railing_follows_a_path_like_the_hand_tool() {
    let path = json!([[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 3.0, 0.0]]);
    let args = json!({"title": "Rail", "cat": "railing", "items": [{"path": path}]});
    same_as_ui("create_elements", args, |m, l| {
        let host = RailingHost::Path(vec![(0.0, 0.0, 0.0), (4.0, 0.0, 0.0), (4.0, 3.0, 0.0)]);
        let spec = m.country_railing(l, host);
        m.add_railing(&spec).unwrap();
    });
}

#[test]
fn a_ramp_climbs_to_the_next_level_in_one_step() {
    let (mut ed, _) = fixture();
    add_level(&mut ed, "Upper", 3.0);
    let before = live_hash(&ed.model);
    let args = json!({"title": "Ramp", "cat": "ramp", "items": [{"path": [[0.0, 2.0], [6.0, 2.0], [6.0, 3.5], [0.0, 3.5]]}]});
    let (mut s, p) = run(&mut ed, vec![tool("create_elements", args)]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(count(&ed.model, "ramp"), 1);
}

fn with_param(ed: &mut Editor) -> i64 {
    let spec = ParamSpec {
        name: "Fire".into(),
        ptype: ParamType::Text,
        per_type: false,
        unit: String::new(),
        group: String::new(),
        guid: None,
        categories: vec!["wall".into()],
    };
    ed.model.add_param(&spec).unwrap()
}

#[test]
fn a_lock_is_set_refused_twice_and_lifted() {
    let (mut ed, _) = fixture();
    with_param(&mut ed);
    let lock = |on: bool| json!({"title": "Lock", "ref": "wall:1", "name": "Fire", "lock": on});
    let (mut s, p) = run(&mut ed, vec![tool("set_value_source", lock(true))]);
    let res = tool_results(&p);
    assert!(!res[0].1, "{}", res[0].0);
    apply_and_check(&mut s, &mut ed);
    assert!(ed.model.param_locked("wall", 1, "Fire").unwrap());
    let (_s, p) = run(&mut ed, vec![tool("set_value_source", lock(true))]);
    let res = tool_results(&p);
    assert_eq!(code_of(&res[0].0), ErrorCode::NoEffect, "{}", res[0].0);
    let (mut s, p) = run(&mut ed, vec![tool("set_value_source", lock(false))]);
    let res = tool_results(&p);
    assert!(!res[0].1, "{}", res[0].0);
    apply_and_check(&mut s, &mut ed);
    assert!(!ed.model.param_locked("wall", 1, "Fire").unwrap());
}
