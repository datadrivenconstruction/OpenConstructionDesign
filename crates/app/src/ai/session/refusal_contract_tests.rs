// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A bad call answers with the refusal contract the model can act on; a write step whose model
//! differs from what it asked for is flagged.
use super::*;
use serde_json::json;

fn run(tag: &str) -> PureRun {
    let ed = crate::editor::Editor::new_in_memory().unwrap();
    PureRun::of_editor(&ed, tag)
}

#[test]
fn a_bad_call_gets_a_structured_refusal_with_a_hint() {
    let mut run = run("contract_bad");
    let o = run.call(
        "create_elements",
        &json!({"title": "Rooms", "cat": "room", "itmes": [{"point": [1.0, 1.0]}]}),
    );
    assert!(o.is_error);
    let v: J = serde_json::from_str(&o.text).unwrap();
    assert_eq!(v["code"], "invalid_args", "{v}");
    assert_eq!(v["field"], "args", "{v}");
    assert!(
        v["reason"]
            .as_str()
            .unwrap()
            .contains("unknown field itmes"),
        "{v}"
    );
    assert_eq!(v["hint"], "rename field itmes to items", "{v}");
    let fixed = v["suggested_args"].clone();
    assert_eq!(fixed["items"], json!([{"point": [1.0, 1.0]}]), "{v}");
    assert_eq!(v["refused"]["code"], "invalid_args");
    // the model's retry with the suggested arguments goes through
    let again = run.call("create_elements", &fixed);
    assert!(!again.is_error, "{}", again.text);
}

#[test]
fn a_step_whose_model_differs_from_the_intent_is_flagged() {
    let mut run = run("contract_achieved");
    let args = json!({"title": "Rooms", "cat": "room", "items": [
        {"point": [1.0, 1.0], "name": "Lobby", "height": 3.0},
        {"point": [5.0, 1.0], "name": "Office", "height": 2.8},
    ]});
    let o = run.call("create_elements", &args);
    assert!(!o.is_error, "{}", o.text);
    let v: J = serde_json::from_str(&o.text).unwrap();
    assert!(
        v.get("achieved").is_none(),
        "a step that holds what was asked is not flagged: {v}"
    );
    let slots: Vec<u32> = {
        let mut s: Vec<u32> = run.core.plan.slots.keys().copied().collect();
        s.sort_unstable();
        s
    };
    let ids: Vec<Option<i64>> = slots
        .iter()
        .map(|s| run.core.plan.slots.get(s).copied())
        .collect();
    assert_eq!(ids.len(), 2);
    let m = &run.core.ed.model;
    assert_eq!(crate::ai::achieved::check_create(m, &args, &ids), None);
    // the model now holds another height and lacks the second room
    m.sql()
        .execute("UPDATE room SET height=2.5 WHERE id=?1", [ids[0].unwrap()])
        .unwrap();
    let r = crate::ai::achieved::check_create(m, &args, &[ids[0], None]).expect("flagged");
    let d = r.detail.clone().unwrap();
    assert!(
        d.contains("args.items[0].height: asked 3, the model holds 2.5"),
        "{d}"
    );
    assert!(d.contains("args.items[1]: not in the model"), "{d}");
}
