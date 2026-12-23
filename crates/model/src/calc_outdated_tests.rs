// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::member::Shape;
use serde_json::{json, Value};

use crate::{CalcRun, ColumnSpec, MatKey, MatSet, Model};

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
    let marks = |m: &Model| [&named, &old, &bare].map(|r| m.calc_run_outdated(r).unwrap());
    assert_eq!(marks(&m), [false; 3]);

    // confirming the value the frame already works with and storing a yield strength change nothing
    give(&mut m, MatKey::Density, now["Steel"][2]);
    give(&mut m, MatKey::Yield, 235e6);
    assert_eq!(m.frame_materials().unwrap(), now);
    assert_eq!(marks(&m), [false; 3]);

    give(&mut m, MatKey::E, 190e9);
    assert_eq!(marks(&m), [true, true, false], "a run without any material values is not judged");
    assert_eq!(m.calc_run(named.id).unwrap().unwrap(), named, "the stored result stays as it is");
    assert!(m.calc_runs().unwrap().len() == 3, "no run is added or dropped");
    m.undo().unwrap();
    assert_eq!(marks(&m), [false; 3]);
}

#[test]
fn the_review_of_the_newest_run_says_it_is_outdated() {
    let mut m = frame();
    store(&m, json!({ "materials": m.frame_materials().unwrap() }), None);
    assert!(!m.review_items().unwrap()[0].outdated);
    give(&mut m, MatKey::Poisson, 0.2);
    assert!(m.review_items().unwrap()[0].outdated);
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
