// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a script for a real project needs from Lua: each test runs the script on a new project.

use ddc_model::Model;
use ddc_ops::{Cat, Ref};
use ddc_script::{GeoScript, RunOpts, Sandbox};
use serde_json::json;

fn build(src: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let r = Sandbox
        .run(src, &RunOpts::new(Ref::id(Cat::Level, l), json!({})))
        .unwrap_or_else(|e| panic!("{src}: {e}"));
    m.apply_envelope(&r.env).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    m
}

fn count(m: &Model, sql: &str) -> i64 {
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn a_roof_takes_its_slope_on_a_new_project() {
    for slope in ["deg(30)", "\"35 deg\"", "0.5", "0"] {
        let m = build(&format!(
            "roof{{outline = {{vec3(0,0,0), vec3(8,0,0), vec3(8,6,0), vec3(0,6,0)}}, slope = {slope}}}"
        ));
        assert_eq!(count(&m, "SELECT count(*) FROM roof"), 1, "{slope}");
    }
}

#[test]
fn a_built_in_family_is_placed_without_loading_it_first() {
    let m = build("place_family{family = 'Table', at = vec3(1, 2, 0), rotation = deg(90)}");
    assert_eq!(count(&m, "SELECT count(*) FROM comp"), 1);
    let turn: f64 = m.sql().query_row("SELECT rotation FROM comp", [], |r| r.get(0)).unwrap();
    assert!((turn - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{turn}");
}
