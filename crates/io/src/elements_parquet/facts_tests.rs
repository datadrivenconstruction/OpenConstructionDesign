// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::scope::{IntentSpec, Subject};
use ddc_model::{LayerSpec, Model, OpeningSpec, WallSpec};
use serde_json::Value as J;

use super::facts::FACTS_PROP;
use super::*;

fn facts(m: &mut Model, kind: &str) -> Option<J> {
    let c = collect(m, &GeoMap::new()).unwrap();
    let r = c.rows.iter().find(|r| r.element_type == kind).unwrap();
    let p: J = serde_json::from_str(r.props.as_deref()?).unwrap();
    Some(serde_json::from_str(p.get(FACTS_PROP)?.as_str().unwrap()).unwrap())
}

#[test]
fn facts_go_out_once_work_is_wanted_and_say_the_type_and_the_openings() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("EG", 0.0).unwrap();
    let wall_type = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    m.add_opening(w, &OpeningSpec { along: 1.0, width: 1.0, sill: 0.5, height: 2.0, kind: "window".into() }).unwrap();
    assert!(facts(&mut m, "Wall").is_none(), "nothing wanted, nothing added");
    let spec = IntentSpec { text: "clean it".into(), author: "Ann".into(), at: 1, on: vec![Subject::new("wall", w)], ..Default::default() };
    m.add_intent(&spec).unwrap();
    let uid = m.ensure_type_uid("wall_type", wall_type).unwrap();
    let j = facts(&mut m, "Wall").unwrap();
    assert_eq!(j["schema"], "ddc-facts/1");
    assert_eq!(j["type_uid"], uid.as_str());
    assert_eq!(j["build_hash"].as_str().unwrap().len(), 64);
    let o = &j["openings"][0];
    assert!((o["area_m2"].as_f64().unwrap() - 2.0).abs() < 1e-9, "{j}");
    assert!((j["openings_perimeter_m"].as_f64().unwrap() - 6.0).abs() < 1e-9, "{j}");
    assert_eq!(j, facts(&mut m, "Wall").unwrap());
    assert!(facts(&mut m, "Window").unwrap()["host"].is_string());
}
