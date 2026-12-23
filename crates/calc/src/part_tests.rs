// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The question in plain words, the material of the project, the answer with its limits.

use ddc_fem::solid::{Ctl, Limits};
use ddc_model::{material_defaults, Form, MassSpec, MatMech, Model};
use serde_json::json;

use crate::part_stress::*;

/// Bar of 60 x 12 x 6 mm along x with the material "Alloy" that has no values yet.
fn bar() -> (Model, String) {
    let mut m = Model::open(":memory:").expect("a model");
    let level = m.add_level("Ground", 0.0).expect("a level");
    let form = Form::Cuboid { lo: (0.0, 0.0, 0.0), hi: (0.06, 0.012, 0.006) };
    let spec = MassSpec { level, name: "Bar".into(), void: false, inplace: true, form };
    let id = m.add_mass(&spec).expect("a bar");
    m.add_material(&material_defaults("Alloy")).expect("a material");
    (m, format!("mass:{id}"))
}

fn ask(element: &str) -> Ask {
    Ask::from_json(&json!({
        "element": element, "material": "Alloy", "held": ["left"],
        "loads": [{ "on": "right", "force_n": [0, 0, -20] }], "size": 0.003,
    }))
    .expect("a question")
}

fn answer(m: &Model, a: &Ask) -> Result<Answer, String> {
    run(m, a, Limits::default(), &mut Ctl::default())
}

#[test]
fn values_come_from_the_project_and_missing_ones_are_asked_for() {
    let (mut m, part) = bar();
    let a = ask(&part);
    let e = answer(&m, &a).err().expect("no values yet");
    for word in ["Alloy", "stiffness E", "Poisson's ratio", "yield stress", "nothing is assumed"] {
        assert!(e.contains(word), "{word} is not in: {e}");
    }
    // a name that the program knows by class gets no silent values either
    let steel = Ask { material: "Steel".into(), ..a.clone() };
    assert!(answer(&m, &steel).err().expect("no values").contains("yield stress"));

    let e = 69e9;
    let mech = MatMech { e: Some(e), g: Some(e / 2.66), fy: Some(200e6), ..MatMech::default() };
    m.set_material_mech("Alloy", &mech).expect("set");
    let r = answer(&m, &a).expect("an answer");
    assert!((r.values.nu.expect("from E and G") - 0.33).abs() < 1e-9);
    // the bar of the solver checks, here in metres: 0.0966 mm by beam theory
    let mm = r.report.deflection.value * 1e3;
    assert!((mm / 0.0966 - 1.0).abs() < 0.015, "{mm} mm");
}

#[test]
fn every_output_carries_the_note_and_the_range() {
    let (mut m, part) = bar();
    let mech = MatMech { e: Some(69e9), nu: Some(0.33), fy: Some(200e6), ..MatMech::default() };
    m.set_material_mech("Alloy", &mech).expect("set");
    let r = answer(&m, &ask(&part)).expect("an answer");
    let text = r.text();
    let first = NOTE.split(". ").next().expect("a sentence");
    assert!(text.starts_with(NOTE) && text.contains("between") && text.contains("no result"));
    assert_eq!(r.to_json()["note"], NOTE);
    let svg = r.picture();
    for word in [first, "Equivalent stress", "MPa", "times larger", "engineer"] {
        assert!(svg.contains(word), "{word} is not in the picture");
    }
    assert!(svg.starts_with("<svg") && svg.ends_with("</svg>\n") && !svg.contains("NaN"));
}

#[test]
fn a_question_with_gaps_names_every_gap() {
    let e = Ask::from_json(&json!({ "held": [] })).expect_err("empty");
    for word in ["element", "material", "held", "loads"] {
        assert!(e.contains(word), "{word} is not in: {e}");
    }
    let with = |held: serde_json::Value, load: serde_json::Value| {
        let q =
            json!({ "element": "mass:1", "material": "Alloy", "held": [held], "loads": [load] });
        Ask::from_json(&q)
    };
    let own = json!({ "own_weight": true });
    assert!(with(json!("top"), own.clone()).is_ok());
    assert!(with(json!("upper"), own).expect_err("no such side").contains("bottom"));
    let no_side = with(json!("top"), json!({ "force_n": [0, 0, -1] }));
    assert!(no_side.expect_err("where").contains("side"));
    let nothing = with(json!("top"), json!({ "on": "bottom" }));
    assert!(nothing.expect_err("how much").contains("force_n"));
    let half = with(json!("top"), json!({ "on": "bottom", "force_n": [0, 0, 1], "at": [0, 0, 0] }));
    assert!(half.expect_err("moment").contains("moment_nm"));
    assert!(with(json!("top"), json!({ "on": "bottom", "force": 3 })).is_err());
}

#[test]
fn own_weight_needs_the_density_of_the_project() {
    let (mut m, part) = bar();
    let mech = MatMech { e: Some(69e9), nu: Some(0.33), fy: Some(200e6), ..MatMech::default() };
    m.set_material_mech("Alloy", &mech).expect("set");
    let mut a = ask(&part);
    a.loads = vec![Push::OwnWeight];
    a.size = None;
    let mut v = project_values(&m, "Alloy").expect("values");
    let body =
        || body_of(&m.joined_body("mass", a.id).expect("a solid").to_mesh()).expect("a body");
    v.density = None;
    let e = solve_body(&a, body(), v, Limits::default(), &mut Ctl::default()).err();
    assert!(e.expect("no density").contains("density"));
    v.density = Some(2700.0);
    let r = solve_body(&a, body(), v, Limits::default(), &mut Ctl::default()).expect("an answer");
    let weight = 2700.0 * crate::G * 0.06 * 0.012 * 0.006;
    assert!((r.report.balance.reaction[2] / weight - 1.0).abs() < 1e-6);
}

#[test]
fn sides_are_found_by_word_and_by_point() {
    let (m, part) = bar();
    let id = ask(&part).id;
    let b = body_of(&m.joined_body("mass", id).expect("a solid").to_mesh()).expect("a body");
    assert_eq!(b.faces, 6);
    for (w, p) in [
        ("left", [0.0, 0.006, 0.003]),
        ("right", [0.06, 0.006, 0.003]),
        ("front", [0.03, 0.0, 0.003]),
        ("back", [0.03, 0.012, 0.003]),
        ("bottom", [0.03, 0.006, 0.0]),
        ("top", [0.03, 0.006, 0.006]),
    ] {
        assert_eq!(face_of(&b, &Side::Word(w.into())), face_of(&b, &Side::At(p)), "{w}");
    }
    assert!(face_of(&b, &Side::At([1.0, 0.0, 0.0])).is_err());
}
