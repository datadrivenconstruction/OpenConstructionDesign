// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::member::Shape;
use serde_json::{json, Value};

use crate::{CalcRun, ColumnSpec, MatKey, MatMech, MatSet, Model, RunValues};

fn frame() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    let t = m.add_member_type("S", &Shape::Rect { b: 0.2, h: 0.2 }, "Steel").unwrap();
    m.add_column(&ColumnSpec {
        level: l0,
        top_level: Some(l1),
        member_type: t,
        structural: true,
        at: (0.0, 0.0),
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    m
}

fn store(m: &Model, stats: Value, input: Option<Value>) -> CalcRun {
    let run = CalcRun {
        id: 0,
        created: 0,
        input_hash: "h".into(),
        fem_version: "fem".into(),
        status: "ok".into(),
        stats,
        pinned: false,
        src: "manual".into(),
        note: String::new(),
    };
    let bytes = input.map(|j| j.to_string().into_bytes());
    let parts: Vec<(&str, &[u8])> = bytes.iter().map(|b| ("input", &b[..])).collect();
    let id = m.add_calc_run(&run, &parts).unwrap();
    m.calc_run(id).unwrap().unwrap()
}

fn give(m: &mut Model, key: MatKey, si: f64) {
    m.set_material_values("Steel", &[MatSet { key, si: Some(si), source: "certificate".into() }]).unwrap();
}

#[test]
fn a_run_is_outdated_only_while_the_material_has_other_values() {
    let mut m = frame();
    let now = m.frame_materials().unwrap();
    assert_eq!(now.keys().collect::<Vec<_>>(), ["Steel"]);
    let named = store(&m, json!({ "materials": now }), None);
    let list: Vec<_> = now.values().collect();
    let old = store(&m, json!({}), Some(json!({ "materials": list })));
    let bare = store(&m, json!({}), None);
    let marks = |m: &Model| [&named, &old, &bare].map(|r| m.calc_run_values(r).unwrap());
    let current = [RunValues::Same, RunValues::Same, RunValues::Unknown];
    assert_eq!(marks(&m), current);

    // confirming the value the frame already works with and storing a yield strength change nothing
    give(&mut m, MatKey::Density, now["Steel"][2]);
    give(&mut m, MatKey::Yield, 235e6);
    assert_eq!(m.frame_materials().unwrap(), now);
    assert_eq!(marks(&m), current);

    give(&mut m, MatKey::E, 190e9);
    assert_eq!(marks(&m), [RunValues::Other, RunValues::Other, RunValues::Unknown]);
    assert_eq!(m.calc_run(named.id).unwrap().unwrap(), named, "the stored result stays as it is");
    assert!(m.calc_runs().unwrap().len() == 3, "no run is added or dropped");
    m.undo().unwrap();
    assert_eq!(marks(&m), current);
}

#[test]
fn the_review_of_the_newest_run_says_it_is_outdated() {
    let mut m = frame();
    store(&m, json!({ "materials": m.frame_materials().unwrap() }), None);
    assert_eq!(m.review_items().unwrap()[0].values, RunValues::Same);
    give(&mut m, MatKey::Poisson, 0.2);
    assert_eq!(m.review_items().unwrap()[0].values, RunValues::Other);
    assert_eq!(m.review_json().unwrap()[0]["material_values"], "other");
    store(&m, json!({}), None);
    assert_eq!(m.review_items().unwrap()[0].values, RunValues::Unknown);
}

#[test]
fn a_ratio_given_alone_sets_the_shear_modulus() {
    let mut m = frame();
    let [e, g, _] = m.frame_material("Steel").unwrap().unwrap();
    give(&mut m, MatKey::Poisson, 0.2);
    let [e2, g2, _] = m.frame_material("Steel").unwrap().unwrap();
    assert_eq!(e, e2);
    assert!((g2 - e / 2.4).abs() < 1.0 && (g2 - g).abs() > 1e6, "{g} {g2}");
}

#[test]
fn timber_keeps_its_ratio_of_shear_to_stiffness() {
    let mut m = Model::open(":memory:").unwrap();
    m.add_material(&crate::material_defaults("Timber C24")).unwrap();
    let class = m.frame_material("Timber C24").unwrap().unwrap();
    let mut give = |key, si| {
        m.set_material_values("Timber C24", &[MatSet { key, si: Some(si), source: String::new() }]).unwrap();
        m.frame_material("Timber C24").unwrap().unwrap()
    };
    assert_eq!(give(MatKey::E, class[0]), class, "the typical value confirmed changes nothing");
    let v = give(MatKey::E, 2.0 * class[0]);
    assert!((v[1] / class[1] - 2.0).abs() < 1e-9, "{v:?}");
    assert_eq!(give(MatKey::Poisson, 0.4)[1], v[1], "no isotropic formula for timber");
}

#[test]
fn typical_values_are_told_from_own_ones() {
    let mut m = frame();
    m.add_material(&crate::material_defaults("Timber C24")).unwrap();
    let typical = |m: &Model, name: &str| m.frame_material_typical(name).unwrap();
    assert_eq!(typical(&m, "Steel"), [true; 3]);
    give(&mut m, MatKey::E, 200e9);
    assert_eq!(typical(&m, "Steel"), [false, true, true], "G still takes the typical ratio");
    give(&mut m, MatKey::Poisson, 0.28);
    let density = m.material("Steel").unwrap().spec.density.unwrap();
    give(&mut m, MatKey::Density, density);
    assert_eq!(typical(&m, "Steel"), [false; 3]);
    let set = [(MatKey::E, 12e9), (MatKey::Poisson, 0.3)].map(|(key, si)| MatSet {
        key,
        si: Some(si),
        source: String::new(),
    });
    m.set_material_values("Timber C24", &set).unwrap();
    assert_eq!(typical(&m, "Timber C24"), [false, true, true], "timber takes its shear from the class");
}

#[test]
fn a_stored_shear_modulus_goes_with_the_stiffness_it_belonged_to() {
    let mut m = frame();
    m.set_material_mech("Steel", &MatMech { e: Some(200e9), g: Some(70e9), ..MatMech::default() }).unwrap();
    give(&mut m, MatKey::Yield, 235e6);
    give(&mut m, MatKey::E, 200e9);
    assert_eq!(m.frame_material("Steel").unwrap().unwrap()[1], 70e9, "the same stiffness keeps it");
    give(&mut m, MatKey::E, 100e9);
    assert!((m.frame_material("Steel").unwrap().unwrap()[1] - 100e9 / 2.6).abs() < 1.0);
    m.undo().unwrap();
    assert_eq!(m.material_mech("Steel").unwrap().g, Some(70e9));
}

#[test]
fn a_run_without_a_density_says_that_own_weight_is_missing() {
    let m = frame();
    let full = store(&m, json!({ "materials": { "Steel": [1.0, 1.0, 7850.0] } }), None);
    let named = store(&m, json!({ "materials": { "Steel": [1.0, 1.0, 0.0] } }), None);
    let old = store(&m, json!({}), Some(json!({ "materials": [[1.0, 1.0, 0.0]] })));
    let slab = store(&m, json!({ "materials": {}, "warnings": [{ "code": "no_density" }] }), None);
    assert!(!m.calc_run_lacks_weight(&full).unwrap());
    for r in [&named, &old, &slab] {
        assert!(m.calc_run_lacks_weight(r).unwrap(), "{r:?}");
        assert!(m.calc_run_warnings(r).unwrap().contains(&"materials.run_no_density"));
    }
    assert_eq!(m.review_json().unwrap()[0]["own_weight_missing"], true);
    // a modal run that names them says it once, in its notes
    let modal = json!({ "materials": {}, "no_density": ["Zz9"], "modal": { "mass": {} } });
    let modal = store(&m, modal, None);
    assert!(m.calc_run_lacks_weight(&modal).unwrap());
    assert!(!m.calc_run_warnings(&modal).unwrap().contains(&"materials.run_no_density"));
    assert_eq!(modal.notes()[0].key, "calc.no_density");
}

#[test]
fn a_run_says_which_material_values_are_the_agents_or_have_no_source() {
    let mut m = frame();
    let run = store(&m, json!({ "materials": m.frame_materials().unwrap() }), None);
    let said = |m: &Model| m.calc_run_origin_warnings(&run).unwrap();
    give(&mut m, MatKey::Yield, 235e6);
    assert!(said(&m).is_empty(), "{:?}", said(&m));
    let set = |source: &str| [MatSet { key: MatKey::Yield, si: Some(355e6), source: source.into() }];
    m.set_material_values("Steel", &set("")).unwrap();
    assert_eq!(said(&m), ["materials.run_values_unsourced"]);
    m.set_material_values_by_agent("Steel", &set("sheet 2")).unwrap();
    assert_eq!(said(&m), ["materials.run_values_agent"]);
    assert!(m.calc_run_warnings(&run).unwrap().contains(&"materials.run_values_agent"));
}
