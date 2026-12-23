// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use ddc_geom::v2;
use ddc_model::links::Transform;
use serde_json::{json, Value as J};

use crate::ai::session::pure_exec::PureRun;
use crate::editor::Editor;
use crate::modify_tools::tests::walls;

fn crossing() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (10.0, 0.0)), ((5.0, -3.0), (5.0, 3.0))]);
    ed
}

fn ask(ed: &Editor, extra: J) -> (bool, String) {
    let mut args = json!({"a": {"cats": ["wall"]}, "b": {"cats": ["wall"]}, "tolerance": 0.0});
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    let o = PureRun::of_editor(ed, "clash-coord").call("clash", &args);
    (o.is_error, o.text)
}

fn total(text: &str) -> u64 {
    serde_json::from_str::<J>(text).unwrap()["total"].as_u64().unwrap()
}

#[test]
fn grouping_or_a_clearance_never_narrows_the_search() {
    let ed = crossing();
    let (err, plain) = ask(&ed, json!({}));
    assert!(!err && total(&plain) > 0, "{plain}");
    for extra in [json!({"group_by": "element"}), json!({"clearance": 0.05}), json!({"clearance": 0})] {
        let (err, text) = ask(&ed, extra.clone());
        assert!(!err, "{text}");
        assert!(total(&text) >= total(&plain), "{extra}: {text}");
    }
}

#[test]
fn a_link_that_cannot_be_read_is_named_before_anything_else() {
    let mut ed = crossing();
    ed.model.add_link("/nowhere/gone.ifc", "gone", Transform::default()).unwrap();
    let (err, text) = ask(&ed, json!({"group_by": "element"}));
    assert!(!err && text.contains("not_checked") && text.contains("gone"), "{text}");
    let (err, text) = ask(&ed, json!({"a": {"sources": ["gone"], "cats": ["slabz"]}}));
    assert!(err && text.contains("not checked: gone"), "{text}");
}
