// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family the AI defines and places in one turn: types by name, `family` + `type` on a
//! component item, instance values per item, and a type asked for twice.

use crate::ai::headless::{self, drive_turn, plain_view, Request};
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Provider;
use serde_json::{json, Value as J};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use web_time::Duration;

const WAIT: Duration = Duration::from_secs(120);

fn family() -> J {
    json!({"name": "Lever Panel", "category": "furniture",
      "params": [
        {"name": "Width", "type": "length", "unit": "mm", "default": 400},
        {"name": "Depth", "type": "length", "unit": "mm", "default": 50},
        {"name": "Handle", "type": "length", "unit": "mm", "default": 150, "min": 50, "max": 400, "scope": "instance"},
        {"name": "Open", "type": "angle", "unit": "deg", "default": 0, "min": 0, "max": 90, "scope": "instance"},
        {"name": "Wood", "type": "material", "default": "Oak"}],
      "forms": [
        {"name": "Slab", "extrude": {"rect": [0, 0, "Width", "Depth"]}, "z": [0, "Handle"], "mat": "Wood"}],
      "types": [{"name": "Std", "values": {"Width": 400}}]})
}

fn tool(name: &str, args: J) -> Vec<Script> {
    vec![Script::Tool { name: name.into(), args }]
}

fn define() -> Vec<Script> {
    tool("define_family", json!({"title": "Panel", "why": "asked for", "family": family()}))
}

fn place(items: J) -> Vec<Script> {
    tool("create_elements", json!({"title": "Panels", "why": "asked for", "cat": "comp", "items": items}))
}

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

fn at(x: f64) -> J {
    json!([x, 1.0, 0.0])
}

#[test]
fn three_instances_of_a_family_made_in_the_same_turn_keep_their_own_values() {
    let mut ed = editor();
    let type_again = tool("create_elements", json!({"title": "Type", "why": "asked for", "cat": "comp_type",
        "items": [{"name": "Std", "family": "Lever Panel"}]}));
    let items = json!([
        {"family": "Lever Panel", "type": "Std", "at": at(1.0), "values": {"Handle": 0.1, "Open": 0.0}},
        {"family": "lever panel", "type": "std", "at": at(3.0), "values": {"Handle": 0.2}},
        {"type": "Lever Panel/Std", "at": at(5.0), "values": {"Handle": 0.3, "Open": 1.0}}]);
    let p = ScriptedProvider::new(vec![define(), type_again, place(items), vec![Script::Text("done".into())]]);
    let req = Request {
        prompt: "define a panel family and place three".into(),
        provider: p,
        profile: ddc_ai::fake::profile(),
        budget: None,
        apply: true,
        allow_large: false,
        turn_timeout: WAIT,
        max_tokens: None,
        max_time_s: None,
        unlimited: false,
        auto_continue: 0,
        apply_partial: false,
    };
    let r = headless::run(&mut ed, &req);
    assert!(r.failed.is_none() && r.applied.is_some(), "{r:?}");
    let fam = ed.model.family_id("Lever Panel").unwrap().expect("the family");
    assert_eq!(ed.model.comp_types(fam).unwrap().len(), 1, "the same type asked for again adds none");
    let mut handles: Vec<f64> = ed
        .model
        .components(None)
        .unwrap()
        .into_iter()
        .map(|id| {
            let v = ed.model.component(id).unwrap().values;
            match v.iter().find(|x| x.0 == "Handle").map(|x| x.1.clone()) {
                Some(ddc_geom::component::Value::Num(x)) => x,
                other => panic!("no Handle on {id}: {other:?}"),
            }
        })
        .collect();
    handles.sort_by(f64::total_cmp);
    assert_eq!(handles, vec![0.1, 0.2, 0.3]);
}

fn session(ed: &mut Editor, p: Arc<ScriptedProvider>) -> UiSession {
    let provider: Arc<dyn Provider> = p;
    let cfg = SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "fam-inst-test".into(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: true,
    };
    let mut s = UiSession::start(ed, cfg, plain_view(ed)).unwrap();
    assert!(s.wait_idle(ed, WAIT));
    s
}

/// Every tool result of a turn: (text, is_error).
fn results(calls: Vec<Vec<Script>>) -> Vec<(String, bool)> {
    let mut v = calls;
    v.push(vec![Script::Text("done".into())]);
    let p = ScriptedProvider::new(v);
    let mut ed = editor();
    let mut s = session(&mut ed, p.clone());
    let view = plain_view(&ed);
    drive_turn(&mut s, &mut ed, "go".into(), view, WAIT, &mut |_| true).unwrap();
    let last = p.requests().pop().expect("a request after the calls");
    last.messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|x| match x {
            ddc_ai::Part::ToolResult { content, is_error, .. } => Some((content.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

#[test]
fn instance_values_are_checked_against_the_instance_parameters() {
    let bad = |v: J| {
        let r = results(vec![define(), place(json!([{"family": "Lever Panel", "type": "Std", "at": at(1.0), "values": v}]))]);
        assert!(!r[0].1, "{}", r[0].0);
        assert!(r[1].1, "accepted {v}: {}", r[1].0);
        r[1].0.clone()
    };
    let said = bad(json!({"Width": 0.5}));
    assert!(said.contains("Width") && said.contains("instance parameters: Handle, Open"), "{said}");
    let said = bad(json!({"Nope": 1.0}));
    assert!(said.contains("Nope") && said.contains("Handle"), "{said}");
    let said = bad(json!({"Handle": 5.0}));
    assert!(said.contains("Handle"), "{said}");
    let said = bad(json!({"Handle": "long"}));
    assert!(said.contains("Handle"), "{said}");
    let r = results(vec![define(), place(json!([{"family": "Lever Panel", "type": "Missing", "at": at(1.0)}]))]);
    assert!(r[1].1 && r[1].0.contains("Std"), "{}", r[1].0);
    let r = results(vec![place(json!([{"family": "Ghost", "type": "Std", "at": at(1.0)}]))]);
    assert!(r[0].1 && r[0].0.contains("no family named"), "{}", r[0].0);
}

#[test]
fn a_type_asked_for_again_with_other_values_is_still_refused() {
    let make = |w: f64| {
        tool("create_elements", json!({"title": "Type", "why": "asked for", "cat": "comp_type",
            "items": [{"name": "Wide", "family": "Lever Panel", "values": {"Width": w}}]}))
    };
    let r = results(vec![define(), make(0.6), make(0.6), make(0.5)]);
    assert!(!r[1].1 && !r[2].1, "{r:?}");
    assert!(r[3].1 && r[3].0.contains("Wide") && r[3].0.contains("other values"), "{}", r[3].0);
}
