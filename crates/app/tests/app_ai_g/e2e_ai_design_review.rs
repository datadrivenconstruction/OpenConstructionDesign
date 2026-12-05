// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `review_design` on a built model: a known-bad flat yields ranked findings with element ids and
//! exact calls, and sending those calls through the editor removes the findings.

use crate::e2e_ai_common::*;
use ddc_ai::fake::Script;
use ddc_app::editor::Editor;
use ddc_model::{OpeningSpec, RoomSpec};
use serde_json::{json, Value as J};

struct Flat {
    ed: Editor,
    /// The 0.7 m door between the rooms, and the small bedroom.
    inner: i64,
    bedroom: i64,
    living: i64,
}

fn room(ed: &mut Editor, name: &str, at: (f64, f64)) -> i64 {
    let spec = RoomSpec { level: ed.level, name: name.into(), number: String::new(), point: at, height: 2.6 };
    let id = ed.model.add_room(&spec).unwrap();
    ed.reload().unwrap();
    id
}

/// A 6 x 3.5 m shell, a partition at x = 2: a bedroom under 2 m wide with a 0.7 m door and no
/// window, a living room with the entrance and no window.
fn bad_flat() -> Flat {
    let mut ed = Editor::new_in_memory().unwrap();
    let l = ed.level;
    for (a, b) in [
        ((0.0, 0.0), (2.0, 0.0)),
        ((2.0, 0.0), (6.0, 0.0)),
        ((6.0, 0.0), (6.0, 3.5)),
        ((6.0, 3.5), (2.0, 3.5)),
        ((2.0, 3.5), (0.0, 3.5)),
        ((0.0, 3.5), (0.0, 0.0)),
    ] {
        add_wall(&mut ed, l, a, b);
    }
    let mid = add_wall(&mut ed, l, (2.0, 0.0), (2.0, 3.5));
    let south: i64 = ed.model.sql().query_row("SELECT id FROM wall WHERE ax=2 AND ay=0 AND bx=6", [], |r| r.get(0)).unwrap();
    add_door(&mut ed, south, 1.5);
    let spec = OpeningSpec { along: 1.4, width: 0.7, sill: 0.0, height: 2.1, kind: "door".into() };
    let inner = ed.model.add_opening(mid, &spec).unwrap();
    ed.reload().unwrap();
    let bedroom = room(&mut ed, "Bedroom", (1.0, 1.7));
    let living = room(&mut ed, "Living room", (4.0, 1.7));
    Flat { ed, inner, bedroom, living }
}

fn review(ed: &mut Editor, args: J) -> J {
    let (_s, provider) = run(ed, vec![tool("review_design", args)]);
    let (text, err) = tool_results(&provider).remove(0);
    assert!(!err, "{text}");
    parsed(&text)
}

fn list(r: &J) -> Vec<J> {
    r["findings"].as_array().cloned().unwrap_or_default()
}

fn of_rule(r: &J, rule: &str) -> Vec<J> {
    list(r).into_iter().filter(|f| f["rule"] == rule).collect()
}

#[test]
fn a_bad_flat_yields_ranked_findings_with_ids_and_exact_calls() {
    let mut f = bad_flat();
    let r = review(&mut f.ed, json!({}));
    assert!(r["total"].as_u64().unwrap() >= 4, "{r}");
    let order = ["blocker", "major", "minor", "advice"];
    let rank: Vec<usize> = list(&r).iter().map(|x| order.iter().position(|o| *o == x["severity"].as_str().unwrap()).unwrap()).collect();
    assert!(rank.windows(2).all(|w| w[0] <= w[1]), "not ranked: {rank:?}");
    for (i, x) in list(&r).iter().enumerate() {
        assert_eq!(x["rank"], json!(i + 1));
        assert!(x["refs"].as_array().is_some_and(|a| !a.is_empty()), "{x}");
    }
    let door = of_rule(&r, "door_size");
    assert_eq!(door.len(), 1, "{r}");
    assert_eq!(door[0]["refs"], json!([format!("door:{}", f.inner)]));
    let call = &door[0]["fix"]["calls"][0];
    assert_eq!(call["tool"], "update_elements");
    assert_eq!(call["args"]["target"]["refs"], json!([format!("door:{}", f.inner)]));
    let day: Vec<J> = of_rule(&r, "daylight").iter().map(|x| x["refs"][0].clone()).collect();
    assert!(day.contains(&json!(format!("room:{}", f.bedroom))) && day.contains(&json!(format!("room:{}", f.living))), "{day:?}");
    assert!(of_rule(&r, "daylight")[0]["fix"]["calls"][0]["tool"] == "create_elements");
    let narrow = of_rule(&r, "room_width");
    assert_eq!(narrow.len(), 1, "{r}");
    assert_eq!(narrow[0]["refs"], json!([format!("room:{}", f.bedroom)]));
    assert_eq!(narrow[0]["basis"], "generic practice");
}

#[test]
fn sending_the_suggested_calls_through_the_editor_clears_the_findings() {
    let mut f = bad_flat();
    let first = review(&mut f.ed, json!({}));
    let start = first["total"].as_u64().unwrap();
    for round in 0..10 {
        let r = review(&mut f.ed, json!({}));
        let Some(x) = list(&r).into_iter().find(|x| x["fix"].is_object()) else { break };
        let calls: Vec<Script> = x["fix"]["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| tool(c["tool"].as_str().unwrap(), c["args"].clone()))
            .collect();
        let (mut s, provider) = run(&mut f.ed, calls);
        let bad: Vec<_> = tool_results(&provider).into_iter().filter(|t| t.1).collect();
        assert!(bad.is_empty(), "round {round}: {} {:?}", x["rule"], bad);
        apply_and_check(&mut s, &mut f.ed);
    }
    let end = review(&mut f.ed, json!({}));
    assert!(end["total"].as_u64().unwrap() < start, "{start} -> {end}");
    for rule in ["door_size", "daylight", "room_area", "room_width"] {
        assert!(of_rule(&end, rule).is_empty(), "{rule} left: {end}");
    }
    assert!(list(&end).iter().all(|x| x["severity"] != "blocker" && x["severity"] != "major"), "{end}");
}

#[test]
fn the_review_reads_only_and_checks_its_arguments() {
    let mut f = bad_flat();
    let before = live_hash(&f.ed.model);
    let r = review(&mut f.ed, json!({"limit": 2}));
    assert_eq!(list(&r).len(), 2, "{r}");
    assert!(r["findings_more"].as_u64().unwrap() >= 1, "{r}");
    assert_eq!(live_hash(&f.ed.model), before);
    for args in [json!({"level": 9999}), json!({"limit": 0}), json!({"limit": 51})] {
        let (_s, provider) = run(&mut f.ed, vec![tool("review_design", args.clone())]);
        let (text, err) = tool_results(&provider).remove(0);
        assert!(err, "{args}: {text}");
    }
}

#[test]
fn an_empty_model_has_nothing_to_review() {
    let mut ed = Editor::new_in_memory().unwrap();
    let r = review(&mut ed, json!({}));
    assert_eq!(r["total"], json!(0), "{r}");
    assert!(r["note"].as_str().unwrap().contains("not code compliance"));
}
