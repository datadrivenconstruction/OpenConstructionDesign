// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family parameter of a component set by the Properties panel's setter and by update_elements
//! on a twin: the stored model is the same, one undo step each; a value of the wrong type is
//! refused by both and changes nothing.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::fam_params_ui::{commit_param, family_of};
use ddc_model::CompSpec;
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

const DEF: &str = "family Board\ncategory furniture\nparam Width length type 800mm\n\
    param Tag text instance \"A\"\nparam Count number instance 1\n\
    extrude Plate rect(0, 0, Width, 20mm) z(0, 20mm)\ntype \"T1\" Width=800mm\n";

fn model() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let fid = ed.model.load_family(DEF).unwrap();
    let t = ed.model.comp_type_id(fid, "T1").unwrap().unwrap();
    let id = ed.model.add_component(&CompSpec::at(level, t, 1.0, 2.0)).unwrap();
    ed.reload().unwrap();
    (ed, fid, id)
}

fn stored(ed: &Editor) -> Vec<e2e_common::TableRows> {
    dump_except(&ed.model, NOT_MODEL)
}

fn by_ai(ed: &mut Editor, id: i64, name: &str, v: serde_json::Value) -> Option<String> {
    let (mut s, provider) = run(
        ed,
        vec![tool(
            "update_elements",
            json!({"title": "Family parameter", "target": {"refs": [format!("comp:{id}")]}, "set": {name: v}}),
        )],
    );
    let r = tool_results(&provider);
    assert_eq!(r.len(), 1, "{r:?}");
    if r[0].1 {
        return Some(r[0].0.clone());
    }
    apply_and_check(&mut s, ed);
    None
}

#[test]
fn a_family_parameter_set_by_the_panel_and_by_the_ai_is_the_same() {
    for (name, panel, ai) in [
        ("Tag", "B", json!("B")),
        ("Count", "3", json!(3)),
        ("Width", "900mm", json!("900mm")),
    ] {
        let (mut a, fid, id) = model();
        assert_eq!(family_of(&a.model, id), Some(fid));
        let ops = journal_len(&a.model);
        commit_param(&mut a.model, id, fid, name, panel).unwrap();
        assert_eq!(journal_len(&a.model), ops + 1, "{name}: one undo step in the panel");

        let (mut b, _, twin) = model();
        assert_eq!(id, twin);
        let ops = journal_len(&b.model);
        assert_eq!(by_ai(&mut b, id, name, ai), None, "{name}");
        assert_eq!(journal_len(&b.model), ops + 1, "{name}: one undo step by the AI");
        assert_eq!(stored(&b), stored(&a), "{name}: the AI stores what the panel stores");
    }
}

#[test]
fn a_wrong_typed_family_value_is_refused_by_the_panel_and_the_ai() {
    for (name, bad) in [("Count", "many"), ("Width", "wide")] {
        let (mut a, fid, id) = model();
        let before = stored(&a);
        assert!(commit_param(&mut a.model, id, fid, name, bad).is_err(), "{name}: the panel refuses");
        assert_eq!(stored(&a), before);

        let (mut b, _, _) = model();
        let why = by_ai(&mut b, id, name, json!(bad));
        assert!(why.as_deref().is_some_and(|e| e.contains(name)), "{name}: the AI refuses naming it: {why:?}");
        assert_eq!(stored(&b), before, "{name}: nothing changed");
    }
}

#[test]
fn a_bare_length_from_the_ai_is_in_the_tool_unit_not_the_display_unit() {
    let (mut a, fid, id) = model();
    commit_param(&mut a.model, id, fid, "Width", "900mm").unwrap();
    // the screen shows feet; the assistant's bare 0.9 is still 0.9 m, as for every other length
    ddc_app::units::set_active_units(ddc_app::units::Units::Imperial);
    let (mut b, _, _) = model();
    let r = by_ai(&mut b, id, "Width", json!(0.9));
    ddc_app::units::set_active_units(ddc_app::units::Units::Metric);
    assert_eq!(r, None);
    assert_eq!(stored(&b), stored(&a), "0.9 from the AI is 900 mm whatever the display unit");
}

/// A family length whose name no own field has: its bare number is metres all the same, and
/// the answer says so with the unit.
#[test]
fn a_bare_number_for_any_family_length_is_metres() {
    const SHELF: &str = "family Shelf\ncategory furniture\nparam T length type 18mm\n\
        extrude Plate rect(0, 0, 600mm, 200mm) z(0, T)\ntype \"T1\" T=18mm\n";
    let make = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.level;
        let fid = ed.model.load_family(SHELF).unwrap();
        let t = ed.model.comp_type_id(fid, "T1").unwrap().unwrap();
        let id = ed.model.add_component(&CompSpec::at(level, t, 1.0, 2.0)).unwrap();
        ed.reload().unwrap();
        (ed, fid, id)
    };
    let (mut a, fid, id) = make();
    commit_param(&mut a.model, id, fid, "T", "40mm").unwrap();
    let (mut b, _, _) = make();
    let (mut s, provider) = run(
        &mut b,
        vec![tool("update_elements", json!({"title": "Thickness", "target": {"refs": [format!("comp:{id}")]}, "set": {"T": 0.04}}))],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1, "{r:?}");
    assert!(r[0].0.contains("0.04 m"), "the answer names the unit: {}", r[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b), stored(&a), "0.04 is 40 mm");
}

/// A family's own rule refuses a value that would break it, at definition and on a component.
#[test]
fn a_value_that_breaks_a_family_rule_is_refused_with_the_rule() {
    const BUSH: &str = "family Bush\ncategory generic\nparam S length type 100mm\nparam D length type 50mm\n\
        extrude Plate rect(0, 0, S, D) z(0, 20mm)\nrule D < S\ntype \"T1\" S=100mm, D=50mm\n";
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let fid = ed.model.load_family(BUSH).unwrap();
    let t = ed.model.comp_type_id(fid, "T1").unwrap().unwrap();
    let id = ed.model.add_component(&CompSpec::at(level, t, 1.0, 2.0)).unwrap();
    ed.reload().unwrap();
    let before = stored(&ed);
    let r = by_ai(&mut ed, id, "D", json!("150mm")).expect("refused");
    assert!(r.contains("D < S") && r.contains("D=150mm") && !r.contains("internal"), "{r}");
    assert_eq!(stored(&ed), before);
    assert_eq!(by_ai(&mut ed, id, "D", json!("60mm")), None);
}

/// A schedule of components reads their family parameters.
#[test]
fn a_schedule_column_of_a_family_parameter_holds_its_value() {
    let (mut ed, _, _) = model();
    let (_, provider) = run(&mut ed, vec![tool("schedule", json!({"cat": "comp", "columns": ["Width", "Tag"]}))]);
    let r = tool_results(&provider);
    assert!(!r[0].1 && r[0].0.contains("0.8") && r[0].0.contains("\"A\""), "{r:?}");
}
