// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stair, railing and curtain wall types through `create_type` and `replace_type`: the
//! assistant's type change is the properties panel's own (`elem::api::set_type`).

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_ai::fake::ScriptedProvider;
use ddc_app::editor::Editor;
use ddc_model::StairSpec;
use serde_json::{json, Value as J};

/// Two stairs between two levels and the stair types "Egress" and "Feature".
fn stairs() -> (Editor, Vec<i64>, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let top = ed.model.add_level("L2", 3.0).unwrap();
    let a = ed.model.add_stair(&StairSpec::straight(ed.level, top, (0.0, 0.0), 0.0)).unwrap();
    let b = ed.model.add_stair(&StairSpec::straight(ed.level, top, (6.0, 0.0), 0.0)).unwrap();
    let egress = ed.model.elem_type_add("stair", "Egress").unwrap();
    let feature = ed.model.elem_type_add("stair", "Feature").unwrap();
    ed.reload().unwrap();
    (ed, vec![a, b], egress, feature)
}

/// The calls as one chat turn; (reply, refused) per call.
fn turn_of(ed: &mut Editor, calls: Vec<(&str, J)>) -> (ddc_app::ai::UiSession, Vec<(String, bool)>) {
    let n = calls.len();
    let provider = ScriptedProvider::new(script(calls.into_iter().map(|(t, a)| tool(t, a)).collect()));
    let mut s = start(ed, cfg(provider.clone()));
    turn(&mut s, ed, "go", ddc_ai::Mode::Propose);
    let res = tool_results(&provider);
    assert_eq!(res.len(), n, "{res:?}");
    (s, res)
}

fn ok(ed: &mut Editor, calls: Vec<(&str, J)>) {
    let (mut s, res) = turn_of(ed, calls);
    for (t, e) in &res {
        assert!(!e, "{t}");
    }
    apply_and_check(&mut s, ed);
}

fn type_name(ed: &Editor, kind: &str, id: i64) -> Option<String> {
    ed.model.elem_type_of(kind, id).unwrap().map(|t| t.name)
}

#[test]
fn replacing_the_type_of_stairs_is_the_properties_panel_change() {
    let (mut hand, ids, egress, _) = stairs();
    for &id in &ids {
        ddc_app::elem::api::set_type(&mut hand.model, "stair", id, egress).unwrap();
    }
    let (mut ai, ids, egress, _) = stairs();
    let refs: Vec<String> = ids.iter().map(|i| format!("stair:{i}")).collect();
    ok(&mut ai, vec![("replace_type", json!({"title": "Egress", "target": {"refs": refs}, "to": format!("stair_type:{egress}")}))]);
    for &id in &ids {
        assert_eq!(type_name(&ai, "stair", id).as_deref(), Some("Egress"));
    }
    let skip: Vec<&str> = NOT_MODEL.iter().copied().chain(["op"]).collect();
    assert_same(&dump_except(&ai.model, &skip), &dump_except(&hand.model, &skip), "assistant differs from the panel");
}

#[test]
fn a_new_stair_type_is_created_and_given_in_one_turn() {
    let (mut ed, ids, ..) = stairs();
    ok(
        &mut ed,
        vec![
            ("create_type", json!({"title": "Type", "cat": "stair", "name": "Fire escape"})),
            ("replace_type", json!({"title": "Use", "target": {"refs": [format!("stair:{}", ids[0])]}, "to": "elem_type:n1"})),
        ],
    );
    assert_eq!(type_name(&ed, "stair", ids[0]).as_deref(), Some("Fire escape"));
    assert_eq!(type_name(&ed, "stair", ids[1]), None, "the other stair keeps no type");
    let kinds: Vec<String> = ed.model.elem_types("stair").unwrap().into_iter().map(|t| t.name).collect();
    assert!(kinds.contains(&"Fire escape".to_string()), "{kinds:?}");
}

#[test]
fn a_railing_type_on_a_stair_is_refused() {
    let (mut ed, ids, ..) = stairs();
    let rail = ed.model.elem_type_add("railing", "Glass").unwrap();
    ed.reload().unwrap();
    let before = dump_except(&ed.model, NOT_MODEL);
    let (_, res) = turn_of(
        &mut ed,
        vec![("replace_type", json!({"title": "Bad", "target": {"refs": [format!("stair:{}", ids[0])]}, "to": format!("elem_type:{rail}")}))],
    );
    assert!(res[0].1, "a railing type on a stair was taken: {}", res[0].0);
    assert!(res[0].0.contains("railing type"), "{}", res[0].0);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &before, "a refused change touched the model");
}
