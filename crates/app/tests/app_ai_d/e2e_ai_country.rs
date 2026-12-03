// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The rules of the project's country in the norm tools: listed with their source, checked where
//! the model can tell, and absent without a country.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_model::country_profile::Val;
use ddc_model::{RailingHost, RailingSpec};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn results(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<J> {
    let (_s, p) = run(ed, calls.into_iter().map(|(n, a)| tool(n, a)).collect());
    let all: Vec<(J, bool)> = tool_results(&p).into_iter().map(|(t, e)| (parsed(&t), e)).collect();
    assert!(all.iter().all(|r| !r.1), "{all:?}");
    all.into_iter().map(|r| r.0).collect()
}

/// A low guard; returns its ref.
fn model() -> (Editor, String) {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut rail = RailingSpec::new(ed.level, RailingHost::Path(vec![(0.0, 2.0, 0.0), (3.0, 2.0, 0.0)]));
    rail.height = 0.8;
    let id = ed.model.add_railing(&rail).unwrap();
    ed.reload().unwrap();
    (ed, format!("railing:{id}"))
}

fn calls() -> Vec<(&'static str, J)> {
    vec![
        ("norms_lookup", json!({"topic": "dims", "query": "guard"})),
        ("norms_lookup", json!({"topic": "drawing"})),
        ("norms_lookup", json!({"query": "country.no.guard"})),
        ("norms_check", json!({})),
    ]
}

#[test]
fn the_rules_of_the_country_are_listed_and_checked() {
    let (mut ed, rail) = model();
    ed.model.set_project_country("no").unwrap();
    ed.reload().unwrap();
    let before = live_hash(&ed.model);
    let r = results(&mut ed, calls());
    for x in &r {
        assert_eq!(x["country"], "no", "{x}");
    }
    let values = r[0]["country_values"].as_array().unwrap();
    let guard = values.iter().find(|v| v["key"] == "guard.height_min" && v["checked"] == true).unwrap();
    assert_eq!((&guard["value"], &guard["unit"], &guard["from"]), (&json!(0.9), &json!("m"), &json!("no")));
    assert!(guard["document"].is_string() && guard["clause"].is_string() && guard["read_on"].is_string(), "{guard}");
    assert!(values.iter().any(|v| v["checked"] == false && v["applies"].is_string()), "{values:?}");
    assert!(r[0]["country_note"].as_str().unwrap().contains("a licensed engineer checks"));
    assert!(r[1]["country_values"].is_array(), "{}", r[1]);
    assert_eq!(r[2]["rules"][0]["id"], "country.no.guard.height_min");
    let f = r[3]["findings"].as_array().unwrap();
    let f = f.iter().find(|f| f["rule"] == "country.no.guard.height_min").expect("the low guard");
    assert_eq!((&f["refs"], &f["hard"]), (&json!([rail]), &json!(true)));
    assert_eq!((&f["measured"], &f["required"]), (&json!(0.8), &json!(0.9)));
    assert_eq!(live_hash(&ed.model), before, "read only");
}

#[test]
fn without_a_country_or_with_a_named_pack_nothing_is_added() {
    let (mut ed, _) = model();
    for named in [false, true] {
        if named {
            ed.model.set_project_country("no").unwrap();
            ed.reload().unwrap();
        }
        let mut c = calls();
        // its answer may repeat the searched words
        c.remove(2);
        if named {
            c.iter_mut().for_each(|c| c.1["pack"] = json!("generic"));
        }
        for x in results(&mut ed, c) {
            let t = x.to_string();
            assert!(!t.contains("\"country"), "{named} {t}");
        }
    }
}

#[test]
fn the_projects_own_value_is_the_one_listed_first_and_checked() {
    let (mut ed, _) = model();
    ed.model.set_project_country("no").unwrap();
    ed.model.set_country_value("guard.height_min", Some(Val::Num(0.7))).unwrap();
    ed.reload().unwrap();
    let r = results(&mut ed, calls());
    let v = &r[0]["country_values"][0];
    assert_eq!((&v["value"], &v["from"], &v["checked"]), (&json!(0.7), &json!("project"), &json!(true)));
    let f = r[3]["findings"].as_array().unwrap();
    assert!(f.iter().all(|f| !f["rule"].as_str().unwrap().starts_with("country.")), "{f:?}");
}
