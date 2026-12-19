// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Volumes of cut hosts against the analytic value of the hole.

use std::f64::consts::PI;

use ddc_geom::arc::ArcAxis;
use ddc_geom::component::gen::{window, WindowKind};
use ddc_geom::{poly, v2, Tol};

use crate::{CompHost, CompSpec, LayerSpec, Model, RoofKind, RoofSpec, SlabSpec, Swing, ViewPrim, WallSpec};

/// Cladding, insulation, masonry, plaster.
const LAYERS: [f64; 4] = [0.02, 0.1, 0.2, 0.015];
const T: f64 = 0.335;

fn layers(ts: &[f64]) -> Vec<LayerSpec> {
    ts.iter().enumerate().map(|(i, t)| LayerSpec { material: format!("M{i}"), thickness: *t }).collect()
}

fn model(bulge: f64) -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("Clad", &layers(&LAYERS)).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let w = m.add_walls_bound(&[w], &[bulge]).unwrap()[0];
    (m, lv, w)
}

fn family(m: &mut Model, json: &str) -> i64 {
    let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
    v.as_object_mut().unwrap().entry("types").or_insert(serde_json::json!([{"name": "Std", "values": {}}]));
    let p = crate::family_compose::prepare_text(&v.to_string());
    assert!(p.ok(), "{}", p.problems_text());
    let f = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
    m.comp_types(f).unwrap()[0].0
}

/// A 1000 x 1500 window on a sill of 900 whose void has the outline `outline` in (x, z), mm.
fn shaped_window(m: &mut Model, outline: &str, cuts: &str) -> i64 {
    family(
        m,
        &format!(
            r#"{{"name":"Shaped","category":"window","host":"wall","unit":"mm","params":[
            {{"name":"Width","type":"length","default":1000}},{{"name":"Height","type":"length","default":1500}},
            {{"name":"Sill","type":"length","default":900}}],"forms":[
            {{"name":"Opening","extrude":{outline},"z":[-100,100],"dir":"y","void":true{cuts}}},
            {{"name":"Frame","extrude":{{"rect":["-Width/2",-30,"Width/2",30]}},"z":[0,60],"material":"Wood"}}]}}"#
        ),
    )
}

const ROUND: &str = r#"{"circle":[0,700,450]}"#;
const ARCHED: &str = r#"{"poly":[[-500,0],[500,0],[500,1000],{"arc":[180,0,1000]}]}"#;
const SLANTED: &str = r#"{"poly":[[-500,0],[200,0],[500,1500],[-200,1500]]}"#;

/// Outline, its area (m2), its height at x (m).
fn shapes() -> [(&'static str, &'static str, f64, fn(f64) -> f64); 3] {
    [
        ("round", ROUND, PI * 0.45 * 0.45, |x| 2.0 * (0.45f64 * 0.45 - x * x).max(0.0).sqrt()),
        ("arched", ARCHED, 1.0 + PI * 0.125, |x| if x.abs() < 0.5 { 1.0 + (0.25 - x * x).sqrt() } else { 0.0 }),
        ("slanted", SLANTED, 1.05, |x| {
            let (lo, hi) = (((x - 0.2) * 5.0).max(0.0), ((x + 0.5) * 5.0).min(1.5));
            (hi - lo).max(0.0)
        }),
    ]
}

fn volumes(m: &Model, kind: &str, id: i64) -> Vec<f64> {
    let order = if kind == "roof" { "rowid" } else { "pos" };
    m.sql()
        .prepare(&format!("SELECT volume FROM {kind}_qty WHERE {kind}=?1 ORDER BY {order}"))
        .unwrap()
        .query_map([id], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn sum(m: &Model, kind: &str, id: i64) -> f64 {
    volumes(m, kind, id).iter().sum()
}

fn near(a: f64, b: f64, rel: f64, what: &str) {
    assert!((a - b).abs() <= rel * b.abs(), "{what}: {a} against {b}");
}

#[test]
fn a_shaped_window_is_the_only_hole_in_a_straight_wall() {
    for (name, outline, area, _) in shapes() {
        let (mut m, _, w) = model(0.0);
        let full = volumes(&m, "wall", w);
        let t = shaped_window(&mut m, outline, "");
        let (o, _) = m.add_opening_component(w, t, 4.0, Swing::default()).unwrap();
        assert!(m.shaped_openings().unwrap().contains(&o), "{name}");
        // every layer loses the shape and nothing of the 1.5 m2 rectangle around it
        for ((a, b), t) in full.iter().zip(volumes(&m, "wall", w)).zip(LAYERS) {
            near(a - b, area * t, 0.01, name);
        }
        let body: f64 = m.joined_parts("wall", w).unwrap().iter().map(|p| p.1.to_mesh().volume()).sum();
        near(full.iter().sum::<f64>() - body, area * T, 0.01, name);
        // the numbers of the schedule stay those of the rectangle
        let row: (f64, f64, f64) = m
            .sql()
            .query_row("SELECT width, height, sill FROM opening WHERE id=?1", [o], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert!((row.0 - 1.0).abs() + (row.1 - 1.5).abs() + (row.2 - 0.9).abs() < 1e-9, "{name}: {row:?}");
        m.undo().unwrap();
        assert!(m.shaped_openings().unwrap().is_empty() && m.host_cuts().unwrap().is_empty(), "{name}");
        near(sum(&m, "wall", w), full.iter().sum(), 1e-9, name);
    }
}

#[test]
fn a_shaped_window_goes_through_a_curved_wall() {
    for (name, outline, _, height) in shapes() {
        let (mut m, _, w) = model(0.2);
        let full = volumes(&m, "wall", w);
        let t = shaped_window(&mut m, outline, "");
        let len = ArcAxis::new(v2(0.0, 0.0), v2(8.0, 0.0), 0.2, Tol::default()).unwrap();
        let (o, _) = m.add_opening_component(w, t, len.length() / 2.0, Swing::default()).unwrap();
        assert!(m.shaped_openings().unwrap().contains(&o), "{name}");
        let (ro, ri) = (len.radius + T / 2.0, len.radius - T / 2.0);
        let n = 2000;
        let dx = 1.0 / n as f64;
        let want: f64 = (0..n)
            .map(|i| -0.5 + (i as f64 + 0.5) * dx)
            .map(|x| height(x) * ((ro * ro - x * x).sqrt() - (ri * ri - x * x).sqrt()) * dx)
            .sum();
        let now = volumes(&m, "wall", w);
        assert!(full.iter().zip(&now).all(|(a, b)| a - b > 1e-3), "{name}: every layer is cut");
        near(full.iter().sum::<f64>() - now.iter().sum::<f64>(), want, 0.02, name);
    }
}

/// Gap of the first layer in the plan section at `h`.
fn gap(m: &Model, lv: i64, w: i64, h: f64) -> f64 {
    let v = m.plan_view(&crate::PlanViewSpec { level: lv, cut_height: h, grids: vec![] }).unwrap();
    let cut: f64 = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Cut { wall, layer: 2, ring, .. } if *wall == w => {
                Some(poly::area(&ring.iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>()).abs())
            }
            _ => None,
        })
        .sum();
    8.0 - cut / LAYERS[2]
}

#[test]
fn the_plan_shows_the_hole_at_its_height() {
    let (mut m, lv, w) = model(0.0);
    let t = shaped_window(&mut m, ARCHED, "");
    m.add_opening_component(w, t, 4.0, Swing::default()).unwrap();
    near(gap(&m, lv, w, 1.4), 1.0, 0.01, "below the spring line");
    near(gap(&m, lv, w, 0.9 + 1.0 + 0.3), 0.8, 0.02, "in the arch");
    assert!(gap(&m, lv, w, 2.45).abs() < 1e-6, "above it");
}

#[test]
fn without_the_word_the_hole_is_the_rectangle() {
    let (mut m, _, w) = model(0.0);
    let full = sum(&m, "wall", w);
    let f = m.load_family(&window(WindowKind::Fixed)).unwrap();
    let t = m.comp_types(f).unwrap()[0].0;
    let (o, _) = m.add_opening_component(w, t, 4.0, Swing::default()).unwrap();
    assert!(m.shaped_openings().unwrap().is_empty() && m.host_cuts().unwrap().is_empty());
    let a: f64 = m.sql().query_row("SELECT width*height FROM opening WHERE id=?1", [o], |r| r.get(0)).unwrap();
    near(full - sum(&m, "wall", w), a * T, 1e-9, "rectangle");
}

fn at(lv: i64, t: i64, at: (f64, f64, f64), host: CompHost) -> CompSpec {
    CompSpec { level: lv, ctype: t, at, rotation: 0.0, mirror: false, tilt: None, host, values: vec![] }
}

fn cabinet(m: &mut Model, depth: i32, cuts: &str) -> i64 {
    family(
        m,
        &format!(
            r#"{{"name":"Cabinet","category":"equipment","host":"wall","unit":"mm","forms":[
            {{"name":"Niche","extrude":{{"rect":[-300,{depth},300,0]}},"z":[500,1300],"void":true{cuts}}},
            {{"name":"Door","extrude":{{"rect":[-300,0,300,20]}},"z":[500,1300],"material":"Steel"}}]}}"#
        ),
    )
}

#[test]
fn a_niche_and_a_hole_follow_the_instance_and_undo() {
    for (depth, deep) in [(-150, 0.15), (-400, T)] {
        let (mut m, lv, w) = model(0.0);
        let full = sum(&m, "wall", w);
        let t = cabinet(&mut m, depth, r#","cuts":["host"]"#);
        let c = m.add_component(&at(lv, t, (2.0, T / 2.0, 0.0), CompHost::Wall(w))).unwrap();
        assert_eq!(m.host_cuts().unwrap(), vec![(c, "wall".to_string(), w)]);
        let hole = 0.6 * 0.8 * deep;
        near(full - sum(&m, "wall", w), hole, 1e-6, "placed");
        let middle = |m: &Model| {
            let mesh = m.cut_mesh("wall", w).unwrap().unwrap();
            let xs: Vec<f64> = mesh.positions.iter().map(|p| p.x).filter(|x| *x > 0.5 && *x < 7.5).collect();
            (xs.iter().copied().fold(f64::MAX, f64::min) + xs.iter().copied().fold(f64::MIN, f64::max)) / 2.0
        };
        near(middle(&m), 2.0, 1e-6, "where it stands");
        m.update_component(c, &at(lv, t, (5.0, T / 2.0, 0.0), CompHost::Wall(w))).unwrap();
        near(middle(&m), 5.0, 1e-6, "moved");
        near(full - sum(&m, "wall", w), hole, 1e-6, "moved");
        m.undo().unwrap();
        near(middle(&m), 2.0, 1e-6, "undone");
        m.delete_component(c).unwrap();
        near(sum(&m, "wall", w), full, 1e-9, "deleted");
        m.undo().unwrap();
        near(full - sum(&m, "wall", w), hole, 1e-6, "back");
    }
}

#[test]
fn a_family_without_the_word_leaves_its_host_alone() {
    let (mut m, lv, w) = model(0.0);
    let full = sum(&m, "wall", w);
    let t = cabinet(&mut m, -150, "");
    m.add_component(&at(lv, t, (2.0, T / 2.0, 0.0), CompHost::Wall(w))).unwrap();
    assert!(m.host_cuts().unwrap().is_empty());
    near(sum(&m, "wall", w), full, 1e-12, "untouched");
}

#[test]
fn floors_and_roofs_are_cut_too() {
    let (mut m, lv, _) = model(0.0);
    let st = m.add_slab_type("Floor", &layers(&[0.05, 0.2])).unwrap();
    let ring = vec![(0.0, 2.0), (6.0, 2.0), (6.0, 8.0), (0.0, 8.0)];
    let s = m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    let full = sum(&m, "slab", s);
    let t = family(
        &mut m,
        r#"{"name":"Drain","category":"plumbing","host":"floor","unit":"mm","forms":[
        {"name":"Hole","extrude":{"rect":[-200,-100,200,100]},"z":[-1000,9000],"void":true,"cuts":["host"]},
        {"name":"Grate","extrude":{"rect":[-200,-100,200,100]},"z":[0,10],"material":"Steel"}]}"#,
    );
    m.add_component(&at(lv, t, (3.0, 5.0, 0.0), CompHost::Floor(s))).unwrap();
    near(full - sum(&m, "slab", s), 0.08 * 0.25, 1e-6, "floor");
    // an instance without a host cuts the roof it stands in
    let l2 = m.add_level("L2", 3.0).unwrap();
    let r = m
        .add_roof(&RoofSpec {
            level: l2,
            slab_type: st,
            offset: 0.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Extrusion { a: (0.0, 2.0), b: (6.0, 2.0), profile: vec![(0.0, 0.0), (6.0, 2.0)], depth: 6.0 },
        })
        .unwrap();
    let (before, qty) = (m.roof_mesh_open(r).unwrap().volume().abs(), sum(&m, "roof", r));
    let c = m.add_component(&at(l2, t, (3.0, 5.0, 0.0), CompHost::None)).unwrap();
    assert_eq!(m.host_cuts().unwrap().iter().filter(|h| h.0 == c).count(), 1);
    let after = m.roof_mesh_open(r).unwrap().volume().abs();
    assert!(before - after > 0.08 * 0.2 && before - after < 0.08 * 0.35, "{before} {after}");
    near(sum(&m, "roof", r) / qty, after / before, 1e-3, "roof quantity");
}

#[test]
fn diag_host_cut_straight_against_curved() {
    let bb = |ps: &mut dyn Iterator<Item = ddc_geom::V3>| {
        ps.fold([f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN], |b, p| {
            [b[0].min(p.x), b[1].min(p.y), b[2].min(p.z), b[3].max(p.x), b[4].max(p.y), b[5].max(p.z)]
        })
    };
    let mut out = String::new();
    for bulge in [0.0, 0.2] {
        let (mut m, _, w) = model(bulge);
        let full = volumes(&m, "wall", w);
        let t = shaped_window(&mut m, ROUND, "");
        let (o, _) = m.add_opening_component(w, t, 4.0, Swing::default()).unwrap();
        let c: i64 = m.sql().query_row("SELECT comp FROM opening_comp WHERE opening=?1", [o], |r| r.get(0)).unwrap();
        let row: (f64, f64, Option<f64>) = m
            .sql()
            .query_row("SELECT c.x, c.y, w.offset0 FROM comp c, wall w WHERE c.id=?1 AND w.id=?2", [c, w], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        out += &format!("\n== bulge {bulge}: comp {c} x,y,offset0 {row:?}\n host_cuts {:?} shaped {:?}\n", m.host_cuts().unwrap(), m.shaped_openings().unwrap());
        for v in m.host_void_meshes(c).unwrap() {
            out += &format!(" void bbox {:?} vol {}\n", bb(&mut v.positions.iter().copied()), v.volume());
        }
        out += &format!(" cutters {}\n", m.cutter_bodies("wall", w).unwrap().len());
        for (k, b) in m.joined_parts("wall", w).unwrap() {
            let me = b.to_mesh();
            out += &format!(" joined layer {k} bbox {:?} vol {}\n", bb(&mut me.positions.iter().copied()), me.volume());
        }
        out += &format!(" qty full {full:?}\n qty now {:?}\n cut_mesh {}\n", volumes(&m, "wall", w), m.cut_mesh("wall", w).unwrap().is_some());
        let jc: Vec<(String, i64, String)> = m
            .sql()
            .prepare("SELECT kind, ref, ratios FROM join_cache WHERE kind<>'levels'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        out += &format!(" join_cache {jc:?}\n");
    }
    panic!("DIAG{out}");
}
