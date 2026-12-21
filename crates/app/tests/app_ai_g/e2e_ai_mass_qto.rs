// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A form is measured by `quantities` like a column or a beam: volume and surface from its body,
//! its painted material or the group `mass`, and no form is reported as not measured.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use ddc_model::{Form, MassSpec};
use serde_json::{json, Value as J};

fn results(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<(J, bool, String)> {
    let (_s, p) = run(ed, calls.into_iter().map(|(n, a)| tool(n, a)).collect());
    tool_results(&p).into_iter().map(|(t, e)| (parsed(&t), e, t)).collect()
}

fn add(ed: &mut Editor, name: &str, hi: (f64, f64, f64)) -> i64 {
    let spec = MassSpec { level: ed.level, name: name.into(), void: false, inplace: false, form: Form::Cuboid { lo: (0.0, 0.0, 0.0), hi } };
    ed.model.add_mass(&spec).unwrap()
}

static NONE: J = J::Null;

fn group<'a>(o: &'a J, key: &str) -> &'a J {
    o["groups"].as_array().and_then(|g| g.iter().find(|x| x["key"] == key)).unwrap_or(&NONE)
}

#[test]
fn a_mass_is_measured_from_its_body() {
    let mut ed = Editor::new_in_memory().unwrap();
    add(&mut ed, "Box", (6.0, 4.0, 3.0));
    add(&mut ed, "Slab", (2.0, 2.0, 1.0));
    ed.reload().unwrap();
    let r = results(&mut ed, vec![("quantities", json!({"target": "mass"}))]);
    assert!(!r[0].1, "{}", r[0].2);
    let o = &r[0].0;
    assert_eq!(o["not_measured"], 0, "{}", r[0].2);
    let g = group(o, "mass");
    assert_eq!(g["count"], 2, "{}", r[0].2);
    assert!((g["volume"].as_f64().unwrap() - 76.0).abs() < 1e-6, "{}", r[0].2);
    // 2 * (6*4 + 6*3 + 4*3) + 2 * (4 + 2 + 2)
    assert!((g["area"].as_f64().unwrap() - 124.0).abs() < 1e-6, "{}", r[0].2);
}

#[test]
fn a_painted_mass_is_grouped_by_its_material_and_an_unpainted_one_by_mass() {
    let mut ed = Editor::new_in_memory().unwrap();
    let a = add(&mut ed, "Box", (2.0, 2.0, 2.0));
    add(&mut ed, "Plain", (1.0, 1.0, 1.0));
    let tags: Vec<u32> = ed.model.mass_faces(a).unwrap().iter().map(|f| f.tag).collect();
    for t in tags {
        ed.model.paint_face(a, t, Some("concrete")).unwrap();
    }
    ed.reload().unwrap();
    let r = results(&mut ed, vec![("quantities", json!({"target": "mass", "group_by": "material"}))]);
    assert!(!r[0].1, "{}", r[0].2);
    let o = &r[0].0;
    assert_eq!(o["not_measured"], 0, "{}", r[0].2);
    assert!((group(o, "concrete")["volume"].as_f64().unwrap() - 8.0).abs() < 1e-6, "{}", r[0].2);
    assert!((group(o, "mass")["volume"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{}", r[0].2);
}
