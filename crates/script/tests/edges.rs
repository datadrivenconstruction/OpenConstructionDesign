// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Chamfered and rounded edges from scripts.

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

const STONE: &str = "local s = extrude(profile.rect(1, 0.6), vec3(0, 0, 0), vec3(0, 0, 0.4))\n";

#[test]
fn chamfered_stones_have_the_exact_volume() {
    let (w, h, t, c) = (1.0f64, 0.6, 0.4, 0.02);
    let box_ = w * h * t;
    let v = volumes(&format!(
        "{STONE}part('a', chamfer(s, mm(20), 'top'), 'stone')\npart('b', chamfer(s, '20 mm', 'along z'), 'stone')\n\
         part('c', chamfer(s, 0.02, 'sides'):moved(vec3(3, 0, 0)), 'stone')"
    ));
    let top = box_ - ((w + h) * c * c - 4.0 / 3.0 * c * c * c);
    let sides = t * (w * h - 2.0 * c * c);
    assert!((v[0] - top).abs() < 1e-9, "{v:?}");
    assert!((v[1] - sides).abs() < 1e-9 && (v[2] - sides).abs() < 1e-9, "{v:?}");
}

#[test]
fn a_rounded_body_lies_between_the_box_and_the_chamfered_one() {
    let v = volumes(&format!("{STONE}part('a', fillet(s, mm(50)), 'stone')\npart('b', chamfer(s, mm(50)), 'stone')"));
    assert!(v[1] < v[0] && v[0] < 0.24, "{v:?}");
}

#[test]
fn what_cannot_be_done_is_refused_with_the_reason() {
    for (call, want) in [
        ("chamfer(s, mm(400), 'sides')", "the largest is 299"),
        ("chamfer(s, mm(20), 'upper')", "unknown edges"),
        ("chamfer(chamfer(s, mm(20)), mm(20))", "already"),
        ("chamfer(s, mm(20), 'top', 1)", "argument"),
        ("fillet(s, -0.02)", "size"),
    ] {
        let e = refusal(&format!("{STONE}part('a', {call}, 'stone')"));
        assert!(e.contains(want), "{call}: {e}");
    }
}

#[test]
fn a_terrain_with_too_many_points_or_lists_is_refused() {
    let base = "local p = {{0, 0, 0}, {10, 0, 0}, {10, 10, 1}}\n";
    let line = "local l = {}\nfor i = 1, 1000 do l[i] = {i / 100, 1, 0} end\n";
    let many = "local b = {}\nfor i = 1, 200 do b[i] = l end\nterrain{points = p, breaklines = b}";
    let e = refusal(&format!("{base}{line}{many}"));
    assert!(e.contains("at most 100000 points"), "{e}");
    for k in ["breaklines", "regions", "pads"] {
        let src = format!("{base}local b = {{}}\nfor i = 1, 1001 do b[i] = {{}} end\nterrain{{points = p, {k} = b}}");
        let e = refusal(&src);
        assert!(e.contains(&format!("at most 1000 {k}")), "{e}");
    }
}
