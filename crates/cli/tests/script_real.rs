// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a script for a real project needs from Lua: each test runs the script on a new project.

use ddc_model::Model;
use ddc_ops::{Cat, Field, NewEl, Op, Ref, Unit, Value};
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
        let sloped = count(&m, "SELECT count(*) FROM roof_vertex WHERE slope > 0");
        assert_eq!(sloped, if slope == "0" { 0 } else { 4 }, "{slope}");
    }
}

#[test]
fn a_flat_roof_has_its_volume_and_refuses_eaves_and_gables() {
    const OUTLINE: &str = "outline = {vec3(0,0,0), vec3(8,0,0), vec3(8,6,0), vec3(0,6,0)}";
    let m = build(&format!("roof{{{OUTLINE}, slope = 0}}"));
    let id = count(&m, "SELECT id FROM roof");
    let volume: f64 = m.roof_quantities(id).unwrap().layers.iter().map(|l| l.3).sum();
    assert!((volume - 8.0 * 6.0 * 0.2).abs() < 1e-6, "{volume}");
    // `fascia` is an op field that roof{} has no option for
    for (extra, word) in [("overhang = 0.5", "overhang"), ("", "fascia"), ("gables = {1}", "gables")] {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let src = format!("roof{{{OUTLINE}, slope = 0, {extra}}}");
        let mut r = Sandbox.run(&src, &RunOpts::new(Ref::id(Cat::Level, l), json!({}))).unwrap();
        for op in r.env.groups.iter_mut().flat_map(|g| &mut g.ops).filter(|_| word == "fascia") {
            if let Op::Create { el: NewEl::Roof { fields, .. }, .. } = op {
                fields.push(Field::new("fascia", Value::num(0.2, Unit::M)));
            }
        }
        let e = format!("{:?}", m.apply_envelope(&r.env).unwrap_err());
        assert!(e.contains("flat roof") && e.contains(word), "{extra}: {e}");
        assert_eq!(count(&m, "SELECT count(*) FROM roof"), 0, "{extra}");
    }
}

#[test]
fn a_built_in_family_is_placed_without_loading_it_first() {
    let m = build("place_family{family = 'Table', at = vec3(1, 2, 0), rotation = deg(90)}");
    assert_eq!(count(&m, "SELECT count(*) FROM comp"), 1);
    let turn: f64 = m.sql().query_row("SELECT rotation FROM comp", [], |r| r.get(0)).unwrap();
    assert!((turn - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{turn}");
}

#[test]
fn a_wall_takes_its_own_layers() {
    const BUILD_UP: &str = "{{material = 'plaster', thickness = 0.02}, {material = 'masonry', thickness = '250 mm'}}";
    let m = build(&format!(
        "wall{{a = vec3(0,0,0), b = vec3(6,0,0), height = 3, type = 'Outer', layers = {BUILD_UP}}}\n\
         wall{{a = vec3(0,4,0), b = vec3(6,4,0), height = 3, layers = {BUILD_UP}}}\n\
         wall{{a = vec3(0,8,0), b = vec3(6,8,0), height = 3, type = 'Outer'}}"
    ));
    assert_eq!(count(&m, "SELECT count(*) FROM wall_type_layer l JOIN wall_type t ON t.id=l.wtype WHERE t.name='Outer'"), 2);
    assert_eq!(count(&m, "SELECT count(*) FROM wall_type WHERE name='Wall 20 plaster + 250 masonry'"), 1);
    assert_eq!(count(&m, "SELECT count(*) FROM wall w JOIN wall_type t ON t.id=w.wtype WHERE t.name='Outer'"), 2);
}

#[test]
fn a_fine_closed_path_and_a_long_decimal_twist_sweep() {
    for (r, n) in [(0.002, 256), (0.005, 128)] {
        let m = build(&format!(
            "local pts = {{}}\n\
             for i = 0, {n} - 1 do local a = 2 * math.pi * i / {n}\n\
             pts[#pts + 1] = vec3({r} * math.cos(a), {r} * math.sin(a) * math.cos(0.5), {r} * math.sin(a) * math.sin(0.5)) end\n\
             part('w', sweep(polyline(pts, true), profile.circle(0.0005)), 'steel')"
        ));
        assert_eq!(count(&m, "SELECT count(*) FROM solid"), 1, "r {r}, {n} points");
    }
    let m = build("part('t', sweep(polyline({vec3(0,0,0), vec3(0.5,0,0)}), profile.rect(0.02, 0.01), {twist = math.pi / 7}), 'steel')");
    assert_eq!(count(&m, "SELECT count(*) FROM solid"), 1);
}
