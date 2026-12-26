// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room separators, parameter locks and the verified mark, railings and ramps along a path and
//! phases through the assistant's own tools: each call is a draft, its Apply is one undo step,
//! and the model ends where the hand command's own `Model` call leaves a twin.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_model::value_src::{SrcKind, ValueSrc};
use ddc_model::{Model, PVal, ParamSet, ParamSpec, ParamType, RailingHost, RailingSpec, RampSpec, SepSpec};
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except};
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
fn same_as_ui(name: &str, args: J, ui: impl Fn(&mut Model, i64)) -> J {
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
    parsed(&results[0].0)
}

/// Calls in one draft; the replies, then the draft applied.
fn run_all(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<(String, bool)> {
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(ed, calls.into_iter().map(|c| tool(c.0, c.1)).collect());
    let results = tool_results(&provider);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, ed);
    results
}

#[test]
fn a_room_separator_matches_the_hand_tool_and_a_zero_length_one_is_refused() {
    let args = json!({"title": "Sep", "from": [2.0, 0.0], "to": [2.0, 5.0]});
    let reply = same_as_ui("add_room_separator", args, |m, l| {
        m.add_room_sep(&SepSpec { level: l, a: (2.0, 0.0), b: (2.0, 5.0) }).unwrap();
    });
    assert_eq!(reply["separators"].as_array().map(Vec::len), Some(1), "{reply}");
    assert_eq!(reply["separators"][0]["length_m"], json!(5.0), "{reply}");
    let (mut ed, _) = fixture();
    let (_s, p) = run(&mut ed, vec![tool("add_room_separator", json!({"title": "x", "from": [1.0, 1.0], "to": [1.0, 1.0]}))]);
    let r = tool_results(&p);
    assert_eq!(code_of(&r[0].0), ErrorCode::InvalidArgs, "{}", r[0].0);
    assert!(r[0].0.contains("to"), "{}", r[0].0);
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
fn a_lock_on_many_elements_is_set_read_back_refused_twice_and_undone() {
    let (mut ed, _) = fixture();
    with_param(&mut ed);
    let args = json!({"title": "Lock", "refs": ["wall:1"], "name": "Fire", "lock": true});
    let (mut s, p) = run(&mut ed, vec![tool("set_value_source", args.clone()), tool("set_value_source", args)]);
    let res = tool_results(&p);
    assert!(!res[0].1, "{}", res[0].0);
    assert_eq!(parsed(&res[0].0)["cells"][0]["locked"], json!(true), "{}", res[0].0);
    assert_eq!(code_of(&res[1].0), ErrorCode::NoEffect, "{}", res[1].0);
    apply_and_check(&mut s, &mut ed);
    assert!(ed.model.param_locked("wall", 1, "Fire").unwrap());
    // an unknown parameter names the project's
    let (_s, p) = run(&mut ed, vec![tool("set_value_source", json!({"title": "x", "refs": ["wall:1"], "name": "Nope", "lock": true})), tool("set_value_source", json!({"title": "x", "refs": ["wall:1"], "name": "Fire"}))]);
    let res = tool_results(&p);
    assert_eq!(code_of(&res[0].0), ErrorCode::NotFound, "{}", res[0].0);
    assert!(res[0].0.contains("Fire"), "{}", res[0].0);
    // refs are for a lock only
    assert_eq!(code_of(&res[1].0), ErrorCode::InvalidArgs, "{}", res[1].0);
    // unlocking
    let un = json!({"title": "Free", "refs": ["wall:1"], "name": "Fire", "lock": false});
    let r = run_all(&mut ed, vec![("set_value_source", un)]);
    assert!(!r[0].1, "{}", r[0].0);
    assert!(!ed.model.param_locked("wall", 1, "Fire").unwrap());
}

#[test]
fn verify_marks_the_assistant_values_and_has_no_effect_when_none_is_left() {
    let (mut ed, _) = fixture();
    let fire = with_param(&mut ed);
    // a record counts only beside a value: the assistant's Apply writes both
    let value = Some(PVal::Text("EI 60".into()));
    ed.model.set_param_values(&[ParamSet { param: fire, kind: "wall".into(), id: 1, value }]).unwrap();
    let src = ValueSrc::ai(SrcKind::Ai, 100, "s1", "s1#1", "set the fire rating");
    ed.model.record_value_src(&[("wall", 1, "Fire")], &src).unwrap();
    assert_eq!(ed.model.unverified_ai().unwrap().len(), 1);
    let args = json!({"title": "Check", "refs": ["wall:1"]});
    let (mut s, p) = run(&mut ed, vec![tool("verify_values", args.clone()), tool("verify_values", args)]);
    let res = tool_results(&p);
    assert!(!res[0].1, "{}", res[0].0);
    assert_eq!(parsed(&res[0].0)["verified"], json!(1), "{}", res[0].0);
    assert_eq!(code_of(&res[1].0), ErrorCode::NoEffect, "{}", res[1].0);
    apply_and_check(&mut s, &mut ed);
    assert!(ed.model.unverified_ai().unwrap().is_empty());
}

#[test]
fn a_railing_follows_a_path_like_the_hand_tool_and_takes_one_host() {
    let args = json!({"title": "Rail", "path": [[0.0, 0.0], [4.0, 0.0], [4.0, 3.0]], "height_m": 1.1});
    same_as_ui("add_railing", args, |m, l| {
        let mut spec = RailingSpec::new(l, RailingHost::Path(vec![(0.0, 0.0, 0.0), (4.0, 0.0, 0.0), (4.0, 3.0, 0.0)]));
        spec.height = 1.1;
        m.add_railing(&spec).unwrap();
    });
    let (mut ed, _) = fixture();
    let both = json!({"title": "x", "path": [[0.0, 0.0], [1.0, 0.0]], "stair": "stair:1"});
    let none = json!({"title": "x"});
    let (_s, p) = run(&mut ed, vec![tool("add_railing", both), tool("add_railing", none)]);
    for r in tool_results(&p) {
        assert_eq!(code_of(&r.0), ErrorCode::InvalidArgs, "{}", r.0);
    }
}

#[test]
fn a_ramp_takes_its_slope_in_percent() {
    let args = json!({"title": "Ramp", "path": [[0.0, 2.0], [6.0, 2.0]], "rise_m": 0.5, "slope_pct": 10.0, "width_m": 1.5});
    let reply = same_as_ui("add_ramp", args, |m, l| {
        let mut spec = RampSpec::new(l, None, vec![(0.0, 2.0), (6.0, 2.0)]);
        spec.top_offset = 0.5;
        spec.slope = 0.1;
        spec.width = 1.5;
        let id = m.add_ramp(&spec).unwrap();
        m.cut_ramp_well(id, ddc_model::WELL_MARGIN).unwrap();
    });
    assert_eq!(reply["ramp"]["slope_pct"], json!(10.0), "{reply}");
    let (mut ed, _) = fixture();
    let steep = json!({"title": "x", "path": [[0.0, 0.0], [6.0, 0.0]], "rise_m": 0.5, "slope_pct": 250.0});
    let (_s, p) = run(&mut ed, vec![tool("add_ramp", steep)]);
    let r = tool_results(&p);
    assert_eq!(code_of(&r[0].0), ErrorCode::InvalidArgs, "{}", r[0].0);
    assert!(r[0].0.contains("percent"), "{}", r[0].0);
}

#[test]
fn phases_are_added_and_set_and_an_unknown_one_names_the_phases() {
    let (mut ed, _) = fixture();
    let calls = vec![
        ("edit_phases", json!({"title": "New", "action": "add", "name": "Phase X"})),
        ("edit_phases", json!({"title": "Dem", "action": "set", "refs": ["wall:1"], "demolished": "Phase X"})),
        ("edit_phases", json!({"title": "Bad", "action": "set", "refs": ["wall:1"], "created": "Nowhere"})),
    ];
    let r = run_all(&mut ed, calls);
    assert!(!r[0].1 && !r[1].1, "{r:?}");
    assert_eq!(code_of(&r[2].0), ErrorCode::NotFound, "{}", r[2].0);
    assert!(r[2].0.contains("Phase X"), "{}", r[2].0);
    let ix = ed.model.phase_index().unwrap();
    let e = ed.model.element_phase("wall", 1).unwrap();
    assert_eq!(e.demolished.map(|p| ix.name(p).to_string()).as_deref(), Some("Phase X"));
}

#[test]
fn every_element_is_moved_to_a_phase_at_once_and_quantities_split_by_phase() {
    let (mut ed, level) = fixture();
    add_wall(&mut ed, level, (0.0, 5.0), (10.0, 5.0));
    let calls = vec![
        ("edit_phases", json!({"title": "Stock", "action": "set", "refs": ["all"], "created": "Existing"})),
        ("edit_phases", json!({"title": "Dem", "action": "set", "refs": ["wall:1"], "demolished": "Demolition"})),
    ];
    let r = run_all(&mut ed, calls);
    assert!(!r[0].1 && !r[1].1, "{r:?}");
    let existing = ed.model.phases().unwrap()[0].id;
    for (table, id) in ed.model.phased_elements().unwrap() {
        assert_eq!(ed.model.element_phase(table, id).unwrap().created, existing, "{table} {id}");
    }
    let (_s, p) = run(&mut ed, vec![tool("quantities", json!({"target": "wall", "group_by": "phase"}))]);
    let reply = parsed(&tool_results(&p)[0].0);
    let mut groups: Vec<(&str, i64)> = reply["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g["key"].as_str().unwrap(), g["count"].as_i64().unwrap()))
        .collect();
    groups.sort_unstable();
    assert_eq!(groups, [("demolished", 1), ("existing", 1)], "{reply}");
}

