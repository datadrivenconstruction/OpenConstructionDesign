// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The roof form tools (gable, hip, shed, mansard, gambrel) and the assistant's `elem_set` of a
//! roof's `form` store the same roof, each as one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::roof_edge_tools::apply_preset;
use ddc_geom::roof_shape::Preset;
use ddc_model::{LayerSpec, RoofKind, RoofSpec, TypeScope};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

/// An editor with a 10x6 roof whose four edges slope 45 degrees (no form preset makes that).
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let st = ed
        .model
        .add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }])
        .unwrap();
    let roof = ed
        .model
        .add_roof(&RoofSpec {
            level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.5,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                slopes: vec![Some(45.0); 4],
                mansard: None,
            },
        })
        .unwrap();
    ed.reload().unwrap();
    (ed, roof)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0.starts_with("roof")).map(|t| (t.0, t.1)).collect()
}

fn form(ed: &Editor, roof: i64) -> String {
    api::own_value(&ed.model, "roof", roof, "form").and_then(|r| r.value).expect("roof.form")
}

/// The tool on copy A (one undo step, undone exactly), the assistant on copy B (one item, one
/// Apply); the stored roof is the same and both read back the form.
fn same(p: Preset) {
    let name = p.name();
    let (mut a, roof) = fixture();
    let start = stored(&a);
    assert_eq!(form(&a, roof), "custom", "{name}: the fixture is no preset");
    let (n, ops) = (a.undo_len(), journal_len(&a.model));
    assert!(apply_preset(&mut a, p), "{name}: the tool refused");
    assert_eq!(a.undo_len(), n + 1, "{name}: one undo step");
    assert_eq!(journal_len(&a.model), ops + 1);
    let done = stored(&a);
    assert_ne!(done, start, "{name}: the tool changed nothing");
    assert_eq!(form(&a, roof), name);
    a.undo();
    assert_eq!(stored(&a), start, "{name}: undo takes the form back");

    let (mut b, roof) = fixture();
    let (mut s, provider) = run(
        &mut b,
        vec![tool("elem_set", json!({"title": "Form", "ref": format!("roof:{roof}"), "name": "form", "value": name}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{name}: {}", results[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(stored(&b), done, "{name}: the assistant stores what the tool stores");
    assert_eq!(form(&b, roof), name);
}

#[test]
fn a_gable_by_the_tool_and_by_the_assistant_is_the_same() {
    same(Preset::Gable);
}

#[test]
fn a_hip_by_the_tool_and_by_the_assistant_is_the_same() {
    same(Preset::Hip);
}

#[test]
fn a_shed_by_the_tool_and_by_the_assistant_is_the_same() {
    same(Preset::Shed);
}

#[test]
fn a_mansard_by_the_tool_and_by_the_assistant_is_the_same() {
    same(Preset::Mansard);
}

#[test]
fn a_gambrel_by_the_tool_and_by_the_assistant_is_the_same() {
    same(Preset::Gambrel);
}

#[test]
fn a_changed_angle_reads_custom_and_a_wrong_form_is_refused() {
    let (mut ed, roof) = fixture();
    let set = |ed: &mut Editor, name: &str, v: &str| api::set(&mut ed.model, "roof", roof, name, v, &TypeScope::Auto);
    set(&mut ed, "form", "gable").unwrap();
    assert_eq!(form(&ed, roof), "gable");
    set(&mut ed, "slope", "40").unwrap();
    assert_eq!(form(&ed, roof), "custom", "the angles are no longer the preset's");
    let ops = journal_len(&ed.model);
    set(&mut ed, "form", "custom").unwrap();
    assert_eq!(journal_len(&ed.model), ops, "custom keeps the slopes and writes nothing");
    let e = set(&mut ed, "form", "dome").unwrap_err().to_string();
    assert!(e.contains("gable") && e.contains("gambrel"), "the refusal names the choices: {e}");
    assert_eq!(journal_len(&ed.model), ops);
}

#[test]
fn a_form_the_roof_has_already_is_refused_by_the_tool_without_a_step() {
    let (mut ed, _roof) = fixture();
    assert!(apply_preset(&mut ed, Preset::Hip));
    let (n, ops) = (ed.undo_len(), journal_len(&ed.model));
    assert!(!apply_preset(&mut ed, Preset::Hip), "the tool does nothing for the same form");
    assert_eq!((ed.undo_len(), journal_len(&ed.model)), (n, ops), "no empty undo step");
}

/// The slopes of the roof, in edge order.
fn slopes(ed: &Editor, roof: i64) -> (Vec<Option<f64>>, Option<(f64, Option<f64>)>) {
    match ed.model.roof(roof).unwrap().kind {
        RoofKind::Footprint { slopes, mansard, .. } => (slopes, mansard),
        _ => panic!("footprint roof"),
    }
}

#[test]
fn the_assistant_picks_a_form_with_its_numbers_or_flat_in_one_step_each() {
    let (mut ed, roof) = fixture();
    let (mut s, provider) = run(
        &mut ed,
        vec![tool("elem_set", json!({"title": "Hip 35", "ref": format!("roof:{roof}"), "name": "form", "value": "hip 35"}))],
    );
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    let n = ed.undo_len();
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.undo_len(), n + 1, "one undo step");
    assert_eq!(slopes(&ed, roof), (vec![Some(35.0); 4], None), "every edge at the asked slope");

    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "roof", roof, "form", v, &TypeScope::Auto);
    set(&mut ed, "mansard 65, 20, 1.2").unwrap();
    assert_eq!(slopes(&ed, roof).1, Some((1.2, Some(20.0))), "break and upper slope as asked");
    set(&mut ed, "flat").unwrap();
    assert!(slopes(&ed, roof).0.iter().all(Option::is_none) && slopes(&ed, roof).1.is_none());
    assert_eq!(form(&ed, roof), "flat");
    let ops = journal_len(&ed.model);
    set(&mut ed, "flat").unwrap();
    assert_eq!(journal_len(&ed.model), ops, "flat again writes nothing");
    for wrong in ["hip 0", "hip 35 20", "gable x", "mansard 60 25 0"] {
        assert!(set(&mut ed, wrong).is_err(), "{wrong} refused");
    }
    assert_eq!(journal_len(&ed.model), ops, "refusals write nothing");
}
