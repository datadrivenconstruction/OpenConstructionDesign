// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Profiles with openings, and no argument a script function does not know.

use ddc_model::Model;
use ddc_ops::{Cat, Ref};
use ddc_script::{GeoScript, RunOpts, Sandbox, ScriptError, ScriptRun};
use serde_json::json;

fn project() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    (m, l)
}

fn run(src: &str, level: i64) -> Result<ScriptRun, ScriptError> {
    Sandbox.run(src, &RunOpts::new(Ref::id(Cat::Level, level), json!({})))
}

/// Runs and applies `src`; the volumes of the solids it made, in order of creation.
fn volumes(src: &str) -> Vec<f64> {
    let (mut m, l) = project();
    let r = run(src, l).unwrap_or_else(|e| panic!("{src}: {e}"));
    m.apply_envelope(&r.env).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    let ids: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM solid ORDER BY id").unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    ids.into_iter().map(|id| m.solid_mesh(id).unwrap().volume().abs()).collect()
}

fn refusal(src: &str) -> String {
    run(src, 1).expect_err(src).message
}

const WALL: &str = "{{0, 0}, {6, 0}, {6, 3}, {0, 3}}";

#[test]
fn a_wall_with_two_windows_is_one_body() {
    let v = volumes(&format!(
        "local p = profile.polygon({WALL}, {{\
            {{{{1, 1}}, {{2, 1}}, {{2, 2}}, {{1, 2}}}},\
            {{{{3, 1}}, {{5, 1}}, {{5, 2}}, {{3, 2}}}}}})\n\
         part('wall', extrude(p, vec3(0, 0, 0), vec3(0, 0.3, 0)), 'brick')"
    ));
    assert_eq!(v.len(), 1);
    assert!((v[0] - (18.0 - 3.0) * 0.3).abs() < 1e-9, "volume {}", v[0]);
}

#[test]
fn an_opening_that_touches_crosses_or_leaves_is_refused() {
    let bad = [
        ("touches the outline", "{{{0, 1}, {2, 1}, {2, 2}}}", "hole 1 touches, crosses or lies outside"),
        ("crosses the outline", "{{{5, 1}, {7, 1}, {7, 2}}}", "hole 1 touches, crosses or lies outside"),
        ("lies outside", "{{{8, 1}, {9, 1}, {9, 2}}}", "hole 1 touches, crosses or lies outside"),
        ("two openings cross", "{{{1, 1}, {3, 1}, {3, 2}}, {{2, 1}, {4, 1}, {4, 2}}}", "holes 1 and 2"),
        ("crosses itself", "{{{1, 1}, {2, 2}, {2, 1}, {1, 2}}}", "hole 1"),
        ("one ring, not a list", "{{1, 1}, {2, 1}, {2, 2}}", "holes are a list of point lists"),
        ("two points", "{{{1, 1}, {2, 1}}}", "3 or more"),
        ("a named key", "{window = {{1, 1}, {2, 1}, {2, 2}}}", "holes are a list of point lists"),
    ];
    for (what, holes, want) in bad {
        let m = refusal(&format!("local p = profile.polygon({WALL}, {holes})"));
        assert!(m.contains(want), "{what}: {m}");
    }
}

#[test]
fn an_argument_a_function_does_not_take_is_an_error() {
    let calls = [
        ("profile.rect", "profile.rect(1, 1, 5)"),
        ("profile.polygon", "profile.polygon({{0, 0}, {1, 0}, {0, 1}}, nil, 3)"),
        ("vec3", "vec3(1, 2, 3, 4)"),
        ("translate", "translate(vec3(1, 0, 0), 2)"),
        ("extrude", "extrude(profile.rect(1, 1), vec3(0, 0, 0), vec3(0, 0, 1), 0, 'steel')"),
        ("revolve", "revolve(profile.rect(1, 1), vec3(0, 0, 0), 2, 1, 7)"),
        ("part", "part(extrude(profile.rect(1, 1), vec3(0, 0, 0), vec3(0, 0, 1)), 'steel', 'x')"),
        ("curve.line", "curve.line(vec3(0, 0, 0), vec3(1, 0, 0), 3)"),
        ("tower", "tower({}, 2)"),
    ];
    for (name, call) in calls {
        let m = refusal(call);
        assert!(m.contains(name) && m.contains("takes at most"), "{call}: {m}");
    }
    // nil at the end is no argument, and a named part takes its three
    let (_, l) = project();
    run("local v = vec3(1, 2, 3, nil) part('a', extrude(profile.rect(1, 1), v, vec3(1, 2, 5)), 'steel')", l)
        .unwrap_or_else(|e| panic!("{e}"));
    for (src, key) in [
        ("loft({{profile.rect(1, 1), vec3(0, 0, 0), twist = 1}, {profile.rect(1, 1), vec3(0, 0, 1)}})", "twist"),
        ("define_component('c', {{form = extrude(profile.rect(1, 1), vec3(0, 0, 0), vec3(0, 0, 1)), color = 'red'}})", "color"),
        ("param('n', 2, {min = 1, step = 2})", "step"),
    ] {
        let m = refusal(src);
        assert!(m.contains("unknown key") && m.contains(key), "{src}: {m}");
    }
}

#[test]
fn a_method_refuses_extra_arguments_too() {
    for call in [
        "vec3(1, 2, 3):length(1)",
        "vec3(1, 2, 3):dot(vec3(1, 0, 0), 2)",
        "extrude(profile.rect(1, 1), vec3(0, 0, 0), vec3(0, 0, 1)):moved(vec3(1, 0, 0), 2)",
        "extrude(profile.rect(1, 1), vec3(0, 0, 0), vec3(0, 0, 1)):rotated(1, vec3(0, 0, 0), 3)",
        "polyline({vec3(0, 0, 0), vec3(1, 0, 0)}):point(0.5, 1)",
    ] {
        let e = refusal(&format!("local x = {call}"));
        assert!(e.contains("takes at most"), "{call}: {e}");
    }
}
