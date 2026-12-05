// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room separators and zones, parameter locks and the verified mark, railings and ramps along a
//! path, keynotes and phases through the assistant's tools: each call is a draft, its Apply is
//! one undo step, and the model ends where the hand command's own `Model` call leaves a twin.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_model::value_src::{SrcKind, ValueSrc};
use ddc_model::{Model, PVal, ParamSet, ParamSpec, ParamType, RailingHost, RailingSpec, RampSpec, RoomSpec, SepSpec, ZoneSpec};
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

fn room(m: &mut Model, level: i64, x: f64) -> i64 {
    m.add_room(&RoomSpec { level, name: "R".into(), number: "1".into(), point: (x, 1.0), height: 2.7 }).unwrap()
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

#[test]
fn a_zone_is_made_typed_changed_and_deleted_each_in_one_step() {
    let (mut ed, level) = fixture();
    let (a, b) = (room(&mut ed.model, level, 1.0), room(&mut ed.model, level, 3.0));
    let calls = vec![(
        "edit_zones",
        json!({"title": "Zone", "action": "create", "name": "Wing", "rooms": [format!("room:{a}"), format!("room:{b}")], "kind": "fire"}),
    )];
    let r = run_all(&mut ed, calls);
    assert!(!r[0].1, "{}", r[0].0);
    let reply = parsed(&r[0].0);
    assert_eq!(reply["zone"]["kind"], json!("fire"), "{reply}");
    let zones = ed.model.zones().unwrap();
    assert_eq!(zones.len(), 1);
    let id = zones[0].0;
    assert_eq!(zones[0].1, ZoneSpec { name: "Wing".into(), rooms: vec![a, b] });
    assert_eq!(ed.model.zone_kind(id).unwrap().as_deref(), Some("fire"));
    // the zone's type and name change, its parameter is the generic one of the element
    let upd = json!({"title": "Type", "action": "update", "zone": format!("zone:{id}"), "kind": "acoustic", "name": "Quiet"});
    let r = run_all(&mut ed, vec![("edit_zones", upd)]);
    assert!(!r[0].1, "{}", r[0].0);
    assert_eq!(ed.model.zone_kind(id).unwrap().as_deref(), Some("acoustic"));
    assert_eq!(ed.model.zone(id).unwrap().name, "Quiet");
    let del = json!({"title": "Drop", "action": "delete", "zone": "Quiet"});
    let r = run_all(&mut ed, vec![("edit_zones", del)]);
    assert!(!r[0].1, "{}", r[0].0);
    assert!(ed.model.zones().unwrap().is_empty());
    assert_eq!(ed.model.zone_kind(id).unwrap(), None);
    assert_eq!(ed.model.sql().query_row("SELECT count(*) FROM room", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
}

#[test]
fn a_bad_zone_kind_names_the_allowed_ones_and_a_room_has_one_zone() {
    let (mut ed, level) = fixture();
    let a = room(&mut ed.model, level, 1.0);
    let r = format!("room:{a}");
    let bad = json!({"title": "x", "action": "create", "rooms": [r.clone()], "kind": "noisy"});
    let ok = json!({"title": "x", "action": "create", "rooms": [r.clone()]});
    let (_s, p) = run(&mut ed, vec![tool("edit_zones", bad), tool("edit_zones", ok.clone()), tool("edit_zones", ok)]);
    let res = tool_results(&p);
    assert_eq!(code_of(&res[0].0), ErrorCode::InvalidArgs, "{}", res[0].0);
    assert!(res[0].0.contains("fire, climate, acoustic"), "{}", res[0].0);
    assert!(!res[1].1, "{}", res[1].0);
    assert_eq!(code_of(&res[2].0), ErrorCode::Conflict, "{}", res[2].0);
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
fn a_lock_is_set_read_back_refused_twice_and_undone() {
    let (mut ed, _) = fixture();
    with_param(&mut ed);
    let args = json!({"title": "Lock", "refs": ["wall:1"], "param": "Fire"});
    let (mut s, p) = run(&mut ed, vec![tool("lock_param", args.clone()), tool("lock_param", args)]);
    let res = tool_results(&p);
    assert!(!res[0].1, "{}", res[0].0);
    assert_eq!(parsed(&res[0].0)["cells"][0]["locked"], json!(true), "{}", res[0].0);
    assert_eq!(code_of(&res[1].0), ErrorCode::NoEffect, "{}", res[1].0);
    apply_and_check(&mut s, &mut ed);
    assert!(ed.model.param_locked("wall", 1, "Fire").unwrap());
    // an unknown parameter names the project's
    let (_s, p) = run(&mut ed, vec![tool("lock_param", json!({"title": "x", "refs": ["wall:1"], "param": "Nope"}))]);
    let res = tool_results(&p);
    assert_eq!(code_of(&res[0].0), ErrorCode::NotFound, "{}", res[0].0);
    assert!(res[0].0.contains("Fire"), "{}", res[0].0);
    // unlocking
    let un = json!({"title": "Free", "refs": ["wall:1"], "param": "Fire", "lock": false});
    let r = run_all(&mut ed, vec![("lock_param", un)]);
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
        m.add_ramp(&spec).unwrap();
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
fn keynotes_are_defined_assigned_tagged_and_an_unknown_code_names_the_table() {
    let (mut ed, level) = fixture();
    let calls = vec![
        ("edit_keynotes", json!({"title": "Bad", "action": "assign", "code": "09.21", "refs": ["wall:1"]})),
        ("edit_keynotes", json!({"title": "Def", "action": "define", "code": "09.21", "text": "Gypsum board"})),
        ("edit_keynotes", json!({"title": "Put", "action": "assign", "code": "09.21", "refs": ["wall:1"]})),
        ("edit_keynotes", json!({"title": "Tag", "action": "tag", "refs": ["wall:1"]})),
    ];
    let r = run_all(&mut ed, calls);
    assert_eq!(code_of(&r[0].0), ErrorCode::NotFound, "{}", r[0].0);
    assert!(!r[1].1 && !r[2].1 && !r[3].1, "{r:?}");
    assert_eq!(parsed(&r[2].0)["elements"][0]["keynote"], json!("09.21"), "{}", r[2].0);
    assert_eq!(ed.model.keynote_of("wall", 1).unwrap().as_deref(), Some("09.21"));
    assert_eq!(ed.model.keynotes().unwrap(), vec![("09.21".to_string(), "Gypsum board".to_string())]);
    let tags = ed.model.tags(level).unwrap();
    assert_eq!(tags.len(), 1);
    let clear = json!({"title": "Off", "action": "clear", "refs": ["wall:1"]});
    let r = run_all(&mut ed, vec![("edit_keynotes", clear)]);
    assert!(!r[0].1, "{}", r[0].0);
    assert_eq!(ed.model.keynote_of("wall", 1).unwrap(), None);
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
