// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quantities of the element rows: every kind of element reads the rows its writer made.
use ddc_model::{
    ColumnSpec, FootingSpec, FootingStep, LayerSpec, MemberShape, MepDomain, MepSection, MepShape, Model, OpeningSpec,
    RunSpec, Swing, SystemKind, WallSpec,
};

use super::*;

fn near(a: Option<f64>, b: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() < 1e-6)
}

fn base() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("EG", 0.0).unwrap();
    (m, lv)
}

fn with_wall() -> (Model, i64, i64) {
    let (mut m, lv) = base();
    let wt = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    (m, lv, w)
}

fn rows_of(m: &mut Model, class: &str) -> Vec<ElementRow> {
    collect(m, &GeoMap::new()).unwrap().rows.into_iter().filter(|r| r.ifc_class == class).collect()
}

#[test]
fn an_isolated_footing_has_its_quantities() {
    let (mut m, lv) = base();
    m.add_footing(&FootingSpec {
        level: lv,
        column: None,
        at: (2.0, 2.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.5, l: 1.5, h: 0.5 }],
        top_offset: 0.0,
        material: "Concrete".into(),
    })
    .unwrap();
    let r = rows_of(&mut m, "IfcFooting");
    assert_eq!(r.len(), 1);
    assert!(near(r[0].volume_m3, 1.125), "volume {:?}", r[0].volume_m3);
    assert!(r[0].area_m2.is_some_and(|a| a > 0.0), "area {:?}", r[0].area_m2);
    assert!(near(r[0].weight_kg, 2400.0 * 1.125), "weight {:?}", r[0].weight_kg);
}

#[test]
fn a_mep_run_has_the_length_of_its_axis() {
    let (mut m, lv) = base();
    let sys = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let sec = MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.4 });
    m.add_mep_run(&RunSpec::new(sys, lv, sec, vec![(0.0, 0.0, 3.0), (3.0, 4.0, 3.0), (3.0, 4.0, 5.0)])).unwrap();
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    let r: Vec<_> = c.rows.iter().filter(|r| r.element_type == "MepRun").collect();
    assert_eq!(r.len(), 1);
    assert!(near(r[0].length_m, 7.0), "length {:?}", r[0].length_m);
    assert!(!c.notes.iter().any(|n| n.field == "length_m"), "{:?}", c.notes);
}

#[test]
fn every_kind_of_run_has_its_ifc_class() {
    let (mut m, lv) = base();
    let sys = m.add_mep_system("PW", SystemKind::Power).unwrap();
    for (dom, shape) in [
        (MepDomain::CableTray, MepShape::Rect { w: 0.3, h: 0.1 }),
        (MepDomain::Conduit, MepShape::Round { d: 0.025 }),
    ] {
        m.add_mep_run(&RunSpec::new(sys, lv, MepSection::new(dom, shape), vec![(0.0, 0.0, 3.0), (4.0, 0.0, 3.0)])).unwrap();
    }
    assert_eq!(rows_of(&mut m, "IfcCableCarrierSegment").len(), 2);
    assert!(rows_of(&mut m, "IfcBuildingElementProxy").is_empty());
}

#[test]
fn a_door_with_a_component_is_one_element() {
    let (mut m, _lv, w) = with_wall();
    let o = OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    let (oid, comp) = m.add_opening_typed(w, &o, Swing::default(), None).unwrap();
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    assert_eq!(c.rows.len(), 2, "the wall and the door: {:?}", c.rows.iter().map(|r| &r.key).collect::<Vec<_>>());
    assert_eq!(m.opening_component(oid).unwrap(), Some(comp));
}

#[test]
fn weight_is_volume_times_density_and_null_when_either_is_unknown() {
    let (mut m, lv) = base();
    let t = |m: &mut Model, n: &str, mat: &str| m.add_member_type(n, &MemberShape::Rect { b: 0.5, h: 0.5 }, mat).unwrap();
    let (known, unknown) = (t(&mut m, "S", "Steel"), t(&mut m, "X", "Zauberstoff"));
    for (i, mt) in [known, unknown].into_iter().enumerate() {
        m.add_column(&ColumnSpec {
            level: lv,
            top_level: None,
            member_type: mt,
            structural: true,
            at: (i as f64 * 3.0, 0.0),
            base_offset: 0.0,
            top_offset: 4.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    }
    let r = rows_of(&mut m, "IfcColumn");
    assert_eq!(r.len(), 2);
    let steel = r.iter().find(|r| r.material.as_deref() == Some("Steel")).unwrap();
    assert!(near(steel.weight_kg, 7850.0 * steel.volume_m3.unwrap()), "{:?}", steel.weight_kg);
    assert!(r.iter().find(|r| r.material.as_deref() == Some("Zauberstoff")).unwrap().weight_kg.is_none());
    // a layered wall weighs its layers when each density is known, and stays null when one is not
    let (mut m, _, _) = with_wall();
    let w = rows_of(&mut m, "IfcWall")[0].weight_kg.expect("brick wall weighs");
    assert!((w - 24.0 * 0.2 * 1800.0).abs() < 0.01, "{w}"); // 8 x 3 m, 0.2 m of brick at 1800
    let (mut m, lv) = base();
    let wt = m.add_wall_type("X200", &[LayerSpec { material: "Zauberstoff".into(), thickness: 0.2 }]).unwrap();
    m.add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap();
    assert!(rows_of(&mut m, "IfcWall")[0].weight_kg.is_none());
}

fn reason_of(r: &ElementRow, column: &str) -> Option<String> {
    let p: serde_json::Map<String, serde_json::Value> = serde_json::from_str(r.props.as_deref()?).ok()?;
    p.get(&format!("{QTY_REASON_PREFIX}{column}"))?.as_str().map(str::to_string)
}

#[test]
fn every_empty_quantity_has_a_reason_and_a_filled_one_has_none() {
    use ddc_model::{RoomSpec, SlabSpec, StairSpec};
    let (mut m, lv, w) = with_wall();
    let wall_type = m.add_wall_type("W200b", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    for (a, b) in [((8.0, 0.0), (8.0, 6.0)), ((8.0, 6.0), (0.0, 6.0)), ((0.0, 6.0), (0.0, 0.0))] {
        m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    }
    let l1 = m.add_level("1.OG", 3.0).unwrap();
    let st = m.add_slab_type("c200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 0.0, outer: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)], holes: vec![] }).unwrap();
    m.add_room(&RoomSpec { level: lv, name: "R".into(), number: "1".into(), point: (4.0, 3.0), height: 2.7 }).unwrap();
    m.add_stair(&StairSpec::straight(lv, l1, (1.0, 1.0), std::f64::consts::FRAC_PI_2)).unwrap();
    m.add_opening(w, &OpeningSpec { along: 1.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() }).unwrap();
    m.add_footing(&FootingSpec {
        level: lv,
        column: None,
        at: (2.0, 2.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.0, l: 1.0, h: 0.4 }],
        top_offset: 0.0,
        material: "Concrete".into(),
    })
    .unwrap();
    let sys = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    m.add_mep_run(&RunSpec::new(sys, lv, MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.4 }), vec![(0.0, 0.0, 3.0), (3.0, 4.0, 3.0)])).unwrap();
    let rows = collect(&mut m, &GeoMap::new()).unwrap().rows;
    let mut kinds: Vec<&str> = rows.iter().map(|r| r.element_type.as_str()).collect();
    kinds.sort();
    kinds.dedup();
    println!("{:<10} {:>3}  length          area            volume          weight", "type", "n");
    for k in kinds {
        let rs: Vec<_> = rows.iter().filter(|r| r.element_type == k).collect();
        let cell = |col: &str, get: &dyn Fn(&ElementRow) -> Option<f64>| {
            let n = rs.iter().filter(|r| get(r).is_some()).count();
            match rs.iter().find(|r| get(r).is_none()).and_then(|r| reason_of(r, col)) {
                Some(why) => format!("{n}/{} {why}", rs.len()),
                None => format!("{n}/{}", rs.len()),
            }
        };
        println!(
            "{:<10} {:>3}  {:<15} {:<15} {:<15} {}",
            k,
            rs.len(),
            cell("length_m", &|r| r.length_m),
            cell("area_m2", &|r| r.area_m2),
            cell("volume_m3", &|r| r.volume_m3),
            cell("weight_kg", &|r| r.weight_kg)
        );
    }
    for r in &rows {
        for (col, v) in [("length_m", r.length_m), ("area_m2", r.area_m2), ("volume_m3", r.volume_m3), ("weight_kg", r.weight_kg)] {
            match v {
                Some(_) => assert!(reason_of(r, col).is_none(), "{} {col}: filled with a reason", r.key),
                None => assert!(reason_of(r, col).is_some(), "{} {col}: empty without a reason", r.key),
            }
        }
    }
    let of = |t: &str| rows.iter().find(|r| r.element_type == t).unwrap_or_else(|| panic!("no {t}"));
    assert!(of("Footing").volume_m3.is_some() && of("Footing").weight_kg.is_some());
    assert!(of("MepRun").length_m.is_some());
    assert!(of("Slab").volume_m3.is_some() && of("Wall").volume_m3.is_some());
    assert!(of("Room").area_m2.is_some() && of("Stair").volume_m3.is_some());
}

#[test]
fn a_layered_wall_weighs_its_layers_or_says_no_density() {
    let spec = |n: &str, d: Option<f64>| ddc_model::MaterialSpec {
        name: n.into(),
        color: None,
        hatch: "none".into(),
        density: d,
        conductivity: None,
        specific_heat: None,
        note: String::new(),
    };
    let wall = |m: &mut Model, lv: i64, name: &str, mats: [&str; 2]| {
        let layers = mats.map(|n| LayerSpec { material: n.into(), thickness: 0.1 });
        let wt = m.add_wall_type(name, &layers).unwrap();
        m.add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap()
    };
    let (mut m, lv) = base();
    m.add_material(&spec("Dicht", Some(2000.0))).unwrap();
    m.add_material(&spec("Leicht", Some(500.0))).unwrap();
    m.add_material(&spec("Unbekannt", None)).unwrap();
    wall(&mut m, lv, "known", ["Dicht", "Leicht"]);
    let r = &rows_of(&mut m, "IfcWall")[0];
    // 0.1 m of each: 8 x 3 x 0.1 = 2.4 m3 per layer
    assert!(near(r.weight_kg, 2.4 * 2000.0 + 2.4 * 500.0), "{:?}", r.weight_kg);
    assert!(reason_of(r, "weight_kg").is_none());

    let (mut m, lv) = base();
    m.add_material(&spec("Dicht", Some(2000.0))).unwrap();
    m.add_material(&spec("Unbekannt", None)).unwrap();
    wall(&mut m, lv, "partly", ["Dicht", "Unbekannt"]);
    let r = &rows_of(&mut m, "IfcWall")[0];
    assert!(r.weight_kg.is_none());
    assert_eq!(reason_of(r, "weight_kg").as_deref(), Some("no_density"));
    // the layer is named, and the known layer alone is never given as the weight
    let p: serde_json::Map<String, serde_json::Value> = serde_json::from_str(r.props.as_deref().unwrap()).unwrap();
    assert_eq!(p[&format!("{LAYER_WHY_PREFIX}weight_kg")], "layer 2 Unbekannt: no density");

    // an opening takes its area out of every layer: (8 x 3 - 0.9 x 2.1) x 0.1 x (2000 + 500)
    let (mut m, lv) = base();
    m.add_material(&spec("Dicht", Some(2000.0))).unwrap();
    m.add_material(&spec("Leicht", Some(500.0))).unwrap();
    let w = wall(&mut m, lv, "known", ["Dicht", "Leicht"]);
    m.add_opening_typed(w, &OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }, Swing::default(), None).unwrap();
    let r = &rows_of(&mut m, "IfcWall")[0];
    assert!(near(r.weight_kg, (24.0 - 0.9 * 2.1) * 0.1 * 2500.0), "{:?}", r.weight_kg);

    // one layer: volume x its density
    let (mut m, lv) = base();
    m.add_material(&spec("Dicht", Some(2000.0))).unwrap();
    let wt = m.add_wall_type("one", &[LayerSpec { material: "Dicht".into(), thickness: 0.25 }]).unwrap();
    m.add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap();
    let r = &rows_of(&mut m, "IfcWall")[0];
    assert!(near(r.weight_kg, 24.0 * 0.25 * 2000.0), "{:?}", r.weight_kg);
}

#[test]
fn a_stair_counts_its_landing_and_stringers_once() {
    let (mut m, lv) = base();
    let up = m.add_level("OG", 3.0).unwrap();
    let mut u = ddc_model::StairSpec::straight(lv, up, (0.0, 0.0), 0.0);
    u.shape = ddc_model::StairShape::U { left: true, first: None, gap: 0.1 };
    u.stringer = Some((0.05, 0.3));
    let id = m.add_stair(&u).unwrap();
    let q = m.stair_quantities(id).unwrap();
    assert!(q.landing_volume > 0.1 && q.stringer_volume > 0.01, "{q:?}");
    let r = rows_of(&mut m, "IfcStair");
    assert!(near(r[0].volume_m3, q.volume), "{:?}, want {}", r[0].volume_m3, q.volume);
}

#[test]
fn the_weight_follows_the_density_of_the_material() {
    let (mut m, level) = base();
    let member_type = m.add_member_type("S", &MemberShape::Rect { b: 0.1, h: 0.1 }, "Steel").unwrap();
    m.add_column(&ColumnSpec {
        level,
        top_level: None,
        member_type,
        structural: true,
        at: (0.0, 0.0),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    let steel = |density| ddc_model::MaterialSpec { density, ..ddc_model::material_defaults("Steel") };
    m.set_material("Steel", &steel(Some(8000.0))).unwrap();
    let r = &rows_of(&mut m, "IfcColumn")[0];
    assert!(near(r.weight_kg, 8000.0 * r.volume_m3.unwrap()), "{:?}", r.weight_kg);
    let marked = |r: &ElementRow| r.props.as_deref().is_some_and(|p| p.contains(r#""DDC_QtyBy.weight_kg":"density_guessed""#));
    assert!(!marked(r));
    m.set_material("Steel", &steel(None)).unwrap();
    let r = &rows_of(&mut m, "IfcColumn")[0];
    assert!(near(r.weight_kg, 7850.0 * r.volume_m3.unwrap()), "{:?}", r.weight_kg);
    assert!(marked(r), "a guess is marked: {:?}", r.props);
}
