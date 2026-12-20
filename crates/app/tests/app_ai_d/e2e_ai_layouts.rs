// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layout variants through the chat: a scripted model generates a project, asks for layouts,
//! reads their metrics and applies the second one as a draft in one undo step. The stored brief
//! then carries that layout's strategy rules and builds a plan that differs from the first.

use crate::e2e_ai_common;

use ddc_ai::fake::Script;
use ddc_app::ai::project_plan;
use ddc_app::editor::Editor;
use ddc_gen::project::layout_variants::{layout_variants, plan_iou};
use ddc_gen::project::{build_project, parse_spec};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

fn stored_input(ed: &Editor) -> J {
    let s = project_plan::stored(&ed.model).unwrap();
    s.last().expect("a stored project").1["input"].clone()
}

#[test]
fn a_layout_variant_is_compared_and_applied_as_one_draft() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let calls: Vec<Script> = vec![
        tool("generate_project", json!({"spec": {"typology": "office", "floors": 2}})),
        tool("generate_variants", json!({"n": 3, "max_overlap": 80})),
        tool("apply_variant", json!({"variant": 2, "n": 3, "max_overlap": 80})),
    ];
    let (mut s, provider) = run(&mut ed, calls);
    let r = tool_results(&provider);
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    let cmp = parsed(&r[1].0)["compare"].clone();
    let rows = cmp["variants"].as_array().expect("variants").clone();
    assert!(rows.len() >= 2, "{cmp}");
    for row in &rows {
        for k in ["gfa", "net_gross", "facade", "daylight_mean", "circulation", "grid_regularity", "mep_route", "issues"] {
            assert!(row["metrics"][k].is_number(), "{k}: {row}");
        }
    }
    for pair in cmp["plan_iou"].as_array().unwrap() {
        assert!(pair["iou"].as_f64().unwrap() < 0.8, "{pair}");
    }
    let drafted = parsed(&r[2].0);
    assert!(drafted["why"].is_string(), "{drafted}");
    apply_and_check(&mut s, &mut ed);
    let input = stored_input(&ed);
    for (id, v) in rows[1]["rules"].as_object().unwrap() {
        assert_eq!(&input["rules"][id], v, "{id}: {input}");
    }
    // the applied brief builds the second layout, which differs from the first
    let applied = build_project(&parse_spec(&input).unwrap()).unwrap();
    let mut first = input.clone();
    for id in rows[1]["rules"].as_object().unwrap().keys() {
        first["rules"].as_object_mut().unwrap().remove(id);
    }
    let again = layout_variants(&first, 3, 0.8, &[]).unwrap();
    assert!(plan_iou(&applied, &again.chosen[0].project) < 0.8);
    assert_eq!(plan_iou(&applied, &again.chosen[1].project), 1.0);
}
