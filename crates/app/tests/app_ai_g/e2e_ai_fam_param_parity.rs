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
    model_of(DEF)
}

fn model_of(def: &str) -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let fid = ed.model.load_family(def).unwrap();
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

#[test]
fn an_own_field_stays_reachable_when_a_family_parameter_has_its_name() {
    let def = DEF.replace("param Count number instance 1", "param Mirror text instance \"no\"");
    // the own mirror field by its name, as the panel's own row sets it
    let (mut a, fid, id) = model_of(&def);
    ddc_app::elem::api::set(&mut a.model, "comp", id, "mirror", "1", &ddc_model::TypeScope::Auto).unwrap();
    let (mut b, _, _) = model_of(&def);
    assert_eq!(by_ai(&mut b, id, "mirror", json!(true)), None);
    assert_eq!(stored(&b), stored(&a), "mirror is the own field, the family's Mirror is untouched");

    // the family's Mirror by family.<Name>, as the panel's family row sets it
    let (mut a, _, _) = model_of(&def);
    commit_param(&mut a.model, id, fid, "Mirror", "yes").unwrap();
    let (mut b, _, _) = model_of(&def);
    assert_eq!(by_ai(&mut b, id, "family.Mirror", json!("yes")), None);
    assert_eq!(stored(&b), stored(&a), "family.Mirror is the family parameter");

    // Tag aliases the mark field: the family's Tag still takes it by its own name
    let (mut a, _, _) = model_of(&def);
    commit_param(&mut a.model, id, fid, "Tag", "B").unwrap();
    let (mut b, _, _) = model_of(&def);
    assert_eq!(by_ai(&mut b, id, "Tag", json!("B")), None);
    assert_eq!(stored(&b), stored(&a));
}
