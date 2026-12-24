// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The question in plain words, the material of the project, the answer with its limits.

use ddc_fem::solid::{Ctl, Limits};
use ddc_model::{material_defaults, material_values_from_json, Form, MassSpec, MatMech, Model};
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
    assert!(text.contains(&range_note()) && range_note().contains("not a guarantee"));
    assert!(range_note().contains(&ddc_fem::solid::WIDEN.to_string()));
    assert_eq!(r.to_json()["range_note"], range_note());
    let svg = r.picture();
    // the clamp of the bar has no finite stress: no range, no ratio, in any output
    assert!(r.report.endless_peak && r.endless_at().is_some());
    assert!(text.contains("stress: NO FINITE VALUE") && text.contains("not stated"));
    assert!(text.contains("Highest stress farther than") && text.contains(OUTSIDE));
    assert_eq!(text.matches("(between").count(), 2, "movement and stress outside: {text}");
    let j = r.to_json();
    assert_eq!(j["stress_pa"]["finite"], false);
    assert!(j["stress_pa"].get("low").is_none() && j["yield_over_stress"].is_null());
    assert_eq!(j["stress_pa"]["distance_m"], r.report.blind);
    assert_eq!(j["stress_pa"]["distance_note"], OUTSIDE);
    assert!(j["stress_pa"]["highest_outside_distance"]["high"].is_number());
    assert!(svg.contains("Largest stress: no finite value") && svg.contains("mm from there"));
    assert!(svg.contains("no proof against yield"));
    for word in [first, "Equivalent stress", "MPa", "times larger", "no guarantee", "engineer"] {
        assert!(svg.contains(word), "{word} is not in the picture");
    }
    assert!(svg.starts_with("<svg") && svg.ends_with("</svg>\n") && !svg.contains("NaN"));
}

#[test]
fn a_largest_stress_with_a_finite_value_has_its_range() {
    let (mut m, part) = bar();
    let mech = MatMech { e: Some(69e9), nu: Some(0.33), fy: Some(200e6), ..MatMech::default() };
    m.set_material_mech("Alloy", &mech).expect("set");
    let mut r = answer(&m, &ask(&part)).expect("an answer");
    r.report.endless_peak = false;
    let (text, j) = (r.text(), r.to_json());
    assert_eq!(text.matches("(between").count(), 3, "{text}");
    assert!(!text.contains("NO FINITE VALUE"));
    assert!(j["stress_pa"]["low"].is_number() && j["yield_over_stress"]["high"].is_number());
    assert!(!r.picture().contains("no finite value"));
    assert!(!text.contains(EDGE_PEAK) && !r.picture().contains(EDGE_PEAK));
    assert!(j["peak_on_sharp_edge"] == false && j["peak_note"].is_null());
    // a weak peak at an edge keeps the range and gets a word of caution
    r.report.edge_peak = true;
    let (text, j) = (r.text(), r.to_json());
    assert_eq!(text.matches("(between").count(), 3, "{text}");
    assert!(text.contains(EDGE_PEAK) && r.picture().contains(EDGE_PEAK));
    let note = j["peak_note"].as_str().expect("a note");
    assert!(j["peak_on_sharp_edge"] == true && note.starts_with(EDGE_PEAK));
    assert!(note.contains("MPa there") && text.contains(note));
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
    let e = solve_body(&a, body(), v.clone(), Limits::default(), &mut Ctl::default()).err();
    assert!(e.expect("no density").contains("density"));
    v.density = Some(2700.0);
    let r = solve_body(&a, body(), v, Limits::default(), &mut Ctl::default()).expect("an answer");
    let weight = 2700.0 * crate::G * 0.06 * 0.012 * 0.006;
    assert!((r.report.balance.reaction[2] / weight - 1.0).abs() < 1e-6);
}

#[test]
fn a_density_like_the_typical_one_is_to_be_confirmed_until_it_is_given() {
    let (mut m, part) = bar();
    let mut spec = material_defaults("Cast Iron");
    m.add_material(&spec).expect("a material");
    let mech = MatMech { e: Some(110e9), nu: Some(0.26), fy: Some(200e6), ..MatMech::default() };
    m.set_material_mech("Cast Iron", &mech).expect("set");
    let mut a = ask(&part);
    a.loads = vec![Push::OwnWeight];
    let wanted = "Density 7200 kg/m3 equals the program's typical value for iron, please confirm";
    for name in ["Cast Iron", "Part A"] {
        // the second round has the same row under a name that says nothing about its class
        spec.name = name.into();
        m.set_material("Cast Iron", &spec).expect("a name");
        a.material = name.into();
        let r = answer(&m, &a).expect("the calculation goes on");
        assert!(r.text().lines().any(|l| l == wanted), "{}", r.text());
        assert_eq!(r.to_json()["please_confirm"], wanted);
        assert!(r.picture().contains("please confirm"));
    }
    // the same number in the question, then in the project, is the user's own
    let set = |source: &str| {
        let v = json!({ "density_kg_m3": 7200, "source": source });
        material_values_from_json(&v).expect("values")
    };
    let quiet = |r: &Answer| {
        assert!(!r.text().contains("lease confirm"));
        assert_eq!(r.to_json()["please_confirm"], json!(null));
        assert!(!r.picture().contains("please confirm"));
    };
    let asked = Ask { values: set("scale, 23 March"), ..a.clone() };
    let r = answer(&m, &asked).expect("an answer");
    quiet(&r);
    assert!(r.text().contains("given in the question, source: scale, 23 March"));
    m.set_material_values("Part A", &set("")).expect("confirmed");
    let r = answer(&m, &a).expect("an answer");
    quiet(&r);
    assert!(r.text().contains("density 7200 kg/m3, given in the project, no source named"));
}

#[test]
fn values_of_the_question_go_first_and_are_checked() {
    let (mut m, part) = bar();
    let with = |values: serde_json::Value| {
        Ask::from_json(&json!({
            "element": part, "material": "Alloy", "values": values, "held": ["left"],
            "loads": [{ "on": "right", "force_n": [0, 0, -20] }], "size": 0.003,
        }))
    };
    let all = with(json!({ "e_gpa": 69, "poisson": 0.33, "yield_mpa": 200 })).expect("a question");
    let one = answer(&m, &all).expect("nothing in the project is needed").report.deflection.value;
    let mech = MatMech { e: Some(138e9), nu: Some(0.33), fy: Some(200e6), ..MatMech::default() };
    m.set_material_mech("Alloy", &mech).expect("set");
    let half = answer(&m, &ask(&part)).expect("an answer").report.deflection.value;
    assert!((one / half - 2.0).abs() < 1e-6, "twice the stiffness, half the movement");
    assert_eq!(answer(&m, &all).expect("an answer").report.deflection.value, one);
    // a gap is still asked for, a wrong unit or an unknown name is refused
    let gap = with(json!({ "e_gpa": null })).expect("a question");
    assert!(answer(&m, &gap).is_ok(), "an empty value leaves the one of the project");
    let e = answer(&m, &with(json!({ "yield_mpa": 200e6 })).expect("a question")).err();
    assert!(e.expect("refused").contains("not plausible"));
    assert!(with(json!({ "yield": 200 })).expect_err("unknown").contains("yield_mpa"));
}

#[test]
fn bodies_that_only_look_joined_are_answered_with_the_command_that_unites_them() {
    let (m, part) = bar();
    let given = json!({ "e_gpa": 69, "poisson": 0.33, "yield_mpa": 200 });
    let a = Ask::from_json(&json!({
        "element": part, "material": "Alloy", "values": given, "held": ["left"],
        "loads": [{ "on": "right", "force_n": [0, 0, -20] }], "size": 0.003,
    }))
    .expect("a question");
    let solid = m.joined_body("mass", a.id).expect("a solid").to_mesh();
    // the second bar overlaps the first one by half, then it shares one side with it
    for shift in [0.03, 0.06] {
        let mut both = solid.clone();
        let n = both.positions.len() as u32;
        both.positions.extend(solid.positions.iter().map(|&p| {
            let mut p = p;
            p.x += shift;
            p
        }));
        both.triangles.extend(solid.triangles.iter().map(|t| t.map(|v| v + n)));
        let e = body_of(&both).map_err(told).and_then(|b| {
            let v = project_values(&m, &a.material).expect("a material");
            let v = v.with(&a.values).expect("values");
            solve_body(&a, b, v, Limits::default(), &mut Ctl::default())
        });
        let e = e.err().expect("two bodies");
        for word in ["not merged into one", "Union", "mass.union"] {
            assert!(e.contains(word), "{word} is not in: {e}");
        }
        assert!(!e.contains("separate") && !e.contains("not closed"), "{e}");
    }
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
