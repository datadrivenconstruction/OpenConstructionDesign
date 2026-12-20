// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Holes that placed families cut in their hosts are IFC openings of those hosts.

use ddc_io::ifc::export_ifc;
use ddc_model::{CompHost, CompSpec, LayerSpec, Model, Swing, WallSpec};

fn count(t: &str, ent: &str) -> usize {
    t.matches(&format!("={ent}(")).count()
}

#[test]
fn a_shaped_window_and_a_niche_are_one_opening_each() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 3.0).unwrap();
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    let family = |m: &mut Model, json: &str| {
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        v.as_object_mut().unwrap().entry("types").or_insert(serde_json::json!([{"name": "Std", "values": {}}]));
        let p = ddc_model::family_compose::prepare_text(&v.to_string());
        assert!(p.ok(), "{}", p.problems_text());
        let f = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
        m.comp_types(f).unwrap()[0].0
    };
    let window = family(
        &mut m,
        r#"{"name":"Porthole","category":"window","host":"wall","unit":"mm","params":[
        {"name":"Width","type":"length","default":1000},{"name":"Height","type":"length","default":1000},
        {"name":"Sill","type":"length","default":900}],"forms":[
        {"name":"Opening","extrude":{"circle":[0,500,500]},"z":[-200,200],"dir":"y","void":true},
        {"name":"Frame","extrude":{"ring":[0,500,500,440]},"z":[-40,40],"dir":"y","material":"Steel"}]}"#,
    );
    m.add_opening_component(w, window, 2.0, Swing::default()).unwrap();
    let cabinet = family(
        &mut m,
        r#"{"name":"Cabinet","category":"equipment","host":"wall","unit":"mm","forms":[
        {"name":"Niche","extrude":{"rect":[-300,-120,300,0]},"z":[500,1300],"void":true,"cuts":["host"]},
        {"name":"Door","extrude":{"rect":[-300,0,300,20]},"z":[500,1300],"material":"Steel"}]}"#,
    );
    m.add_component(&CompSpec {
        level: lv,
        ctype: cabinet,
        at: (5.0, 0.1, 0.0),
        rotation: 0.0,
        mirror: false,
        tilt: None,
        host: CompHost::Wall(w),
        values: vec![],
    })
    .unwrap();
    let t = export_ifc(&m).unwrap();
    assert_eq!((count(&t, "IFCOPENINGELEMENT"), count(&t, "IFCRELVOIDSELEMENT"), count(&t, "IFCWINDOW")), (2, 2, 1));
    let net = t.lines().find(|l| l.contains("'NetSideArea'")).unwrap();
    let area: f64 = net.rsplit(',').nth(1).unwrap().parse().unwrap();
    assert!((area - (24.0 - std::f64::consts::PI * 0.25)).abs() < 0.02, "{net}");
    // the round hole is a body of its own, not the swept rectangle
    assert!(t.matches("'Tessellation'").count() >= 2);
    // written twice, the file is the same
    assert_eq!(t, export_ifc(&m).unwrap());
}
