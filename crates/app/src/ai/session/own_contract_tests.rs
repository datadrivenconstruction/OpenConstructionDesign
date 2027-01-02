// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Write calls of every kind: a right one is not flagged, a wrong one names what would pass.
use super::*;
use serde_json::json;

const LAMP: &str = "family Lamp\ncategory furniture\nhost wall\nparam H length type 200mm\n\
extrude Body rect(0, 0, 100mm, 100mm) z(0, H)\ntype \"Small\" H=200mm\n";

fn run(tag: &str) -> PureRun {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    ed.model.load_family(LAMP).unwrap();
    ed.model.add_mep_system("CW", ddc_geom::mep::SystemKind::ColdWater).unwrap();
    let layer = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.25 };
    ed.model.add_wall_type("Own Brick", &[layer]).unwrap();
    PureRun::of_editor(&ed, tag)
}

fn call(r: &mut PureRun, cat: &str, items: J) -> (bool, J) {
    let o = r.call("create_elements", &json!({"title": "t", "cat": cat, "items": items}));
    (o.is_error, serde_json::from_str(&o.text).unwrap())
}

/// A call that stands and holds what it asked.
fn made(r: &mut PureRun, cat: &str, items: J) -> J {
    let (err, v) = call(r, cat, items);
    assert!(!err, "{cat}: {v}");
    assert!(v.get("achieved").is_none(), "{cat}: {v}");
    v
}

/// A refused call whose suggested arguments pass when sent as they are.
fn mended(r: &mut PureRun, cat: &str, items: J, hint: &str) -> J {
    let (err, v) = call(r, cat, items);
    assert!(err, "{cat}: {v}");
    assert!(v["hint"].as_str().unwrap().contains(hint), "{hint} in {v}");
    let fixed = v["suggested_args"].clone();
    let o = r.call("create_elements", &fixed);
    assert!(!o.is_error, "{fixed}: {}", o.text);
    assert!(!o.text.contains("\"achieved\":false"), "{fixed}: {}", o.text);
    fixed
}

#[test]
fn right_calls_of_every_kind_are_not_flagged() {
    let mut r = run("achieved_kinds");
    let w = made(&mut r, "wall", json!([{"a": [0, 0], "b": [6, 0], "height": 3, "type": "Own Brick"}]));
    let wall = w["created"][0].as_str().unwrap().to_string();
    made(&mut r, "door", json!([{"wall": wall, "along": 1.0, "width": 0.9, "height": 2.1}]));
    made(&mut r, "window", json!([{"wall": wall, "along": 3.0, "width": 1.2, "height": 1.4, "sill": 0.9}]));
    made(&mut r, "floor", json!([{"outer": [[0, 0], [0, 4], [6, 4], [6, 0]], "offset": 0.0}]));
    made(&mut r, "ceiling", json!([{"outer": [[0, 0], [6, 0], [6, 4], [0, 4]], "height": 2.7}]));
    made(&mut r, "column", json!([{"at": [2, 2], "base_offset": 0.1}]));
    made(&mut r, "beam", json!([{"a": [0, 0, 3], "b": [6, 0, 3]}]));
    made(&mut r, "grid", json!([{"name": "Q", "a": [0, 0], "b": [0, 9]}]));
    made(&mut r, "mep", json!([{"system": "mep_system:1", "dn": 25, "material": "Steel", "points": [[0, 0, 1], [3, 0, 1]]}]));
    made(&mut r, "comp", json!([{"type": "Small", "host": wall, "at": [2.5, 0, 1.2]}]));
    made(&mut r, "wall_type", json!([{"name": "Two", "layers": [{"material": "Brick", "thickness": 0.12}, {"material": "Concrete", "thickness": 0.2}]}]));
    made(&mut r, "member_type", json!([{"name": "C40", "shape": "rect 0.4 0.4", "material": "concrete"}]));
}

#[test]
fn a_layer_role_is_optional_and_a_wrong_one_is_refused() {
    let mut r = run("layer_role");
    let layers = |f: &str| json!([{"material": "Brick", "thickness": 0.2}, {"material": "Wool", "thickness": 0.1, "function": f}]);
    let args = |n: &str, f: &str| json!({"title": "t", "cat": "wall", "name": n, "layers": layers(f)});
    let o = r.call("create_type", &args("Good", "insulation"));
    assert!(!o.is_error, "{}", o.text);
    let mut both = args("Both", "insulation");
    both["fields"] = json!({"layers": layers("insulation")});
    assert!(r.call("create_type", &both).is_error, "layers and fields.layers");
    let o = r.call("create_type", &args("Bad", "nope"));
    assert!(o.is_error, "{}", o.text);
    let roles: Vec<_> = r
        .core_mut()
        .plan
        .items
        .iter()
        .filter_map(|i| match &i.op {
            crate::ai::plan::PlanOp::NewTypeRoles(t, v) => Some((t.name.clone(), v.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(roles, [("Good".to_string(), vec![None, Some(ddc_model::LayerFn::Insulation)])]);
}

#[test]
fn a_wall_hosted_family_without_its_wall_gets_the_wall() {
    let mut r = run("advice_host");
    made(&mut r, "wall", json!([{"a": [0, 0], "b": [6, 0]}]));
    let fixed = mended(&mut r, "comp", json!([{"type": "Small", "at": [2.0, 0.1, 1.2]}]), "host wall:ID");
    assert_eq!(fixed["items"][0]["at"], json!([2.0, 0.1, 1.2]), "{fixed}");
    assert!(fixed["items"][0]["host"].as_str().unwrap().starts_with("wall:"));
}

#[test]
fn wrong_words_list_the_valid_ones() {
    let mut r = run("advice_words");
    made(&mut r, "wall", json!([{"a": [0, 0], "b": [6, 0]}]));
    mended(&mut r, "comp", json!([{"type": "Lamp", "host": "wall:1", "at": [2.0, 0, 1.2]}]), "Lamp / Small");
    mended(&mut r, "wall", json!([{"a": [0, 2], "b": [6, 2], "type": "Own Brik"}]), "Own Brick");
    mended(&mut r, "mep", json!([{"system": "CW", "dn": 25, "points": [[0, 0, 1], [3, 0, 1]]}]), "mep_system:1 CW");
    mended(&mut r, "mep", json!([{"system": "mep_system:1", "domain": "pipes", "dn": 25, "points": [[0, 5, 1], [3, 5, 1]]}]), "cable_tray");
    let (err, v) = call(&mut r, "steel_conn", json!([{"type": "weld", "members": ["column:1"]}]));
    assert!(err && v["hint"].as_str().unwrap().contains("foot_plate"), "{v}");
    let (err, v) = call(&mut r, "windw", json!([{"along": 1}]));
    assert!(err && v["suggested_args"]["cat"] == "window", "{v}");
}

#[test]
fn a_family_text_names_the_words_it_takes() {
    let mut r = run("advice_family");
    let mut at = |line: &str| {
        let def = format!("{}{line}\n", LAMP.replace("family Lamp", "family Other"));
        let o = r.call("load_family", &json!({"title": "t", "def": def}));
        assert!(o.is_error, "{}", o.text);
        o.text
    };
    assert!(at("void Cut rect(0, 0, 1m, 1m) z(0, 1m)").contains("extrude Cut void"));
    assert!(at("box Cut").contains("extrude"));
    let t = at("connector A water at(0,0,0) dir(0,0,1) size(15mm)");
    assert!(t.contains("cold_water") && t.contains("pipe"), "{t}");
}

#[test]
fn an_edit_that_did_not_take_is_flagged() {
    let mut r = run("achieved_edit");
    let v = made(&mut r, "wall", json!([{"a": [0, 0], "b": [6, 0], "height": 3}]));
    let wall = v["created"][0].as_str().unwrap().to_string();
    let o = r.call("update_elements", &json!({"title": "t", "target": {"refs": [wall]}, "set": {"height": 2.5}}));
    assert!(!o.is_error && !o.text.contains("achieved"), "{}", o.text);
    let id = *r.core.plan.slots.values().next().unwrap();
    let set = json!({"height": 2.6}).as_object().unwrap().clone();
    let ask = crate::ai::achieved::Ask { units: crate::units::Units::Metric, slots: None };
    let bad = crate::ai::achieved::check_set(&r.core.ed.model, &[("wall".into(), id)], &set, ask).expect("flagged");
    assert_eq!(bad.arg_of("path"), Some("args.set.height"));
}

#[test]
fn a_curtain_wall_takes_a_frame_material() {
    let mut r = run("curtain_frame");
    let v = made(&mut r, "curtain", json!([{"a": [0, 0], "b": [6, 0], "height": 3}]));
    let cw = v["created"][0].as_str().unwrap().to_string();
    let o = r.call("update_elements", &json!({"title": "t", "target": {"refs": [cw]}, "set": {"material": "White Paint"}}));
    assert!(!o.is_error, "{}", o.text);
    let id = *r.core.plan.slots.values().next().unwrap();
    assert_eq!(r.core.ed.model.curtain_frame_material(id).unwrap().as_deref(), Some("White Paint"));
}

#[test]
fn a_tool_call_out_of_time_is_whole_in_the_draft_or_not_there() {
    use ddc_geom::cancel;
    let (mut kept, mut back) = (0, 0);
    for n in 1..100_000 {
        let mut r = run("time_out");
        cancel::expire_at(Some(cancel::checks() + n));
        let o = r.call("create_elements", &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 0], "b": [6, 0]}]}));
        let done = !cancel::trip_pending();
        cancel::trip_at(None);
        let items = r.core_mut().plan.items.len();
        if o.is_error {
            assert!(items == 0 && o.text.contains("was stopped after"), "check {n}: {items} {}", o.text);
            back += 1;
        } else {
            assert_eq!(items, 1, "check {n}: {}", o.text);
            if !done {
                break;
            }
            kept += 1;
        }
    }
    assert!(kept > 0 && back > 0, "kept {kept}, taken back {back}");
}

#[test]
fn a_tool_call_out_of_time_then_cancelled_on_the_card_leaves_the_draft() {
    use ddc_geom::cancel;
    use std::{cell::Cell, rc::Rc};
    let mut back = 0;
    for n in 1..100_000 {
        let mut r = run("time_cancel");
        let slot = r.core_mut().tools_now.clone();
        let c0 = cancel::commit_checks();
        let at_trip = Rc::new(Cell::new(None));
        let seen = at_trip.clone();
        cancel::expire_at(Some(cancel::checks() + n));
        cancel::after_expiry(Some(Box::new(move || {
            if let Some(p) = crate::ai::tool_progress::current(&slot) {
                seen.set(Some(cancel::commit_checks()));
                p.cancel();
            }
        })));
        let o = r.call("create_elements", &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 0], "b": [6, 0]}]}));
        let done = !cancel::trip_pending();
        cancel::trip_at(None);
        cancel::after_expiry(None);
        let items = r.core_mut().plan.items.len();
        if o.is_error {
            assert_eq!(items, 0, "check {n}: {}", o.text);
            back += 1;
        } else {
            assert_eq!(items, 1, "check {n}: {}", o.text);
            // kept only when the change was committed before the person asked
            assert!(at_trip.get().is_none_or(|c| c > c0), "check {n}: committed after Cancel");
            if !done {
                break;
            }
        }
    }
    assert!(back > 0, "never taken back");
}

#[test]
fn a_cancel_after_the_work_takes_the_step_back_and_the_clock_there_does_not() {
    use crate::ai::tool_progress::before_end;
    let wall = json!({"title": "t", "cat": "wall", "items": [{"a": [0, 0], "b": [6, 0]}]});
    let mut r = run("late_cancel");
    before_end(Box::new(|_, p| p.cancel()));
    let o = r.call("create_elements", &wall);
    assert!(o.is_error && r.core_mut().plan.items.is_empty(), "{}", o.text);

    let mut r = run("late_clock");
    before_end(Box::new(|t, _| t.expire()));
    let o = r.call("create_elements", &wall);
    assert!(!o.is_error && r.core_mut().plan.items.len() == 1, "{}", o.text);
}

/// A number that is no element, a level by a wrong name and a length with its unit: each refusal
/// says how to send it right.
#[test]
fn a_refusal_of_any_tool_says_how_to_correct_it() {
    let mut r = run("elsewhere");
    let w = made(&mut r, "wall", json!([{"a": [0, 0], "b": [6, 0]}]));
    let o = r.call("delete_elements", &json!({"title": "t", "target": {"refs": ["wall:987"]}}));
    assert!(o.is_error, "{}", o.text);
    let v: J = serde_json::from_str(&o.text).unwrap();
    let hint = v["hint"].as_str().unwrap_or_default();
    assert!(hint.contains("wall:987 is not in the project (1 of wall are") && hint.contains("query_elements"), "{v}");
    // doors and windows share a table: the refusal counts the kind that was named
    made(&mut r, "door", json!([{"wall": w["created"][0], "along": 1.0, "width": 0.9, "height": 2.1}]));
    let o = r.call("delete_elements", &json!({"title": "t", "target": {"refs": ["window:987"]}}));
    assert!(o.is_error && o.text.contains("(0 of window are"), "{}", o.text);
    let (err, v) = call(&mut r, "wall", json!([{"a": [0, 5], "b": [6, 5], "height": "2750 mm"}]));
    assert!(err && v["hint"].as_str().unwrap_or_default().contains("send 2.75"), "{v}");
    let (err, v) = call(&mut r, "wall", json!([{"a": [0, 5], "b": [6, 5], "height": 2.75}]));
    assert!(!err, "the hint is a call that passes: {v}");
    let c = r.core_mut();
    let name = c.ed.levels()[0].1.clone();
    let args = json!({"level": format!("{name}x"), "depth": 3000});
    let said = crate::ai::advice::elsewhere(c, "some_tool", &args, "no level", false).unwrap();
    assert!(said.hint.contains(&name) && !said.hint.contains("millimetres"), "{said:?}");
    assert_eq!(said.args.unwrap()["level"], json!(name));
}
