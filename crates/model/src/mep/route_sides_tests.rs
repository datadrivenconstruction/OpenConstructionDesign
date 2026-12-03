// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sides of connectors: which targets a route takes when none are named.
use super::*;
use crate::CompSpec;
use ddc_geom::component::PortSide;

fn model() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_level("L2", 4.0).unwrap();
    (m, l)
}

fn put(m: &mut Model, l: i64, family: &str, ty: &str, x: f64) -> i64 {
    let f = m.load_library_family(family).unwrap();
    let t = m.comp_type_id(f, ty).unwrap().unwrap();
    m.add_component(&CompSpec::at(l, t, x, 0.0)).unwrap()
}

/// A radiator text as a project of its own may hold it, the sides as given.
fn radiator(m: &mut Model, l: i64, x: f64, sides: [&str; 2]) -> i64 {
    let name = format!("Own Radiator{}", sides[0]);
    let id = match m.family_id(&name).unwrap() {
        Some(id) => id,
        None => m
            .load_family(&format!(
                "family {name}\ncategory equipment\nhost floor\n\
                 param L length type 1000mm\ntype \"A\" L=1000mm\n\
                 extrude Body rect(0, 0, L, 100mm) z(0, 500mm)\n\
                 connector A pipe heating {} at(0, 0, 30mm) dir(-1, 0, 0) size(15mm)\n\
                 connector B pipe heating {} at(L, 0, 30mm) dir(1, 0, 0) size(15mm)\n",
                sides[0], sides[1]
            ))
            .unwrap(),
    };
    let t = m.comp_type_id(id, "A").unwrap().unwrap();
    m.add_component(&CompSpec::at(l, t, x, 0.0)).unwrap()
}

fn port(comp: i64, connector: &str) -> RouteFrom {
    RouteFrom::Port { comp, connector: connector.into() }
}

const RISER: RouteFrom = RouteFrom::Riser { x: 0.0, y: 5.0 };

fn to(list: &[(i64, &str)]) -> Vec<(i64, String)> {
    list.iter().map(|(c, n)| (*c, n.to_string())).collect()
}

#[test]
fn air_kinds_take_their_own_side() {
    let (mut m, l) = model();
    let d = put(&mut m, l, "Supply Diffuser", "300x300", 1.0);
    let g = put(&mut m, l, "Exhaust Grille", "200x200", 3.0);
    let of = |k| m.mep_route_targets(l, k, None, &RISER, "X").unwrap();
    assert_eq!(of(SystemKind::SupplyAir), to(&[(d, "Air")]));
    assert_eq!(of(SystemKind::ReturnAir), to(&[(g, "Air")]));
    assert_eq!(of(SystemKind::ExhaustAir), to(&[(g, "Air")]));
    // what a caller that names no source asks is as before
    assert_eq!(m.mep_targets(l, SystemKind::SupplyAir, None).unwrap().len(), 2);
}

#[test]
fn two_pipe_water_follows_the_connector_it_starts_at() {
    let (mut m, l) = model();
    let unit = put(&mut m, l, "Chiller", "Chiller 500 kW", 0.0);
    let a = put(&mut m, l, "CRAH Unit", "CRAH 100 kW", 10.0);
    let k = SystemKind::ChilledWater;
    let of = |from: &RouteFrom| m.mep_route_targets(l, k, None, from, "X");
    assert_eq!(of(&port(unit, "CHWS")).unwrap(), to(&[(a, "CHWS")]));
    assert_eq!(of(&port(unit, "CHWR")).unwrap(), to(&[(a, "CHWR")]));
    let e = of(&RISER).unwrap_err().to_string();
    assert!(e.contains("CHWS") && e.contains("CHWR"), "{e}");
    assert_eq!(m.mep_route_side(k, &port(unit, "CHWS"), "X").unwrap(), Some(PortSide::Inlet));
}

#[test]
fn a_riser_joins_the_side_its_system_already_serves() {
    let (mut m, l) = model();
    let k = SystemKind::ChilledWater;
    let a = put(&mut m, l, "CRAH Unit", "CRAH 100 kW", 0.0);
    let b = put(&mut m, l, "CRAH Unit", "CRAH 100 kW", 10.0);
    let s = m.add_mep_system("CHWR", k).unwrap();
    m.mep_attach(a, "CHWR", Some(s)).unwrap();
    let t = m.mep_route_targets(l, k, None, &RISER, "CHWR").unwrap();
    assert!(t.contains(&(b, "CHWR".into())) && t.iter().all(|x| x.1 == "CHWR"), "{t:?}");
}

#[test]
fn a_family_that_does_not_say_is_asked_about_not_guessed() {
    let (mut m, l) = model();
    let boiler = radiator(&mut m, l, 0.0, ["outlet", "inlet"]);
    let r = radiator(&mut m, l, 5.0, ["", ""]);
    let e = m
        .mep_route_targets(l, SystemKind::Heating, None, &port(boiler, "A"), "X")
        .unwrap_err()
        .to_string();
    assert!(e.contains(&format!("comp:{r}/A")) && e.contains(&format!("comp:{r}/B")), "{e}");
    // a library family from before sides existed is read by its library text
    let (mut m, l) = model();
    let src = crate::components::library_source("Exhaust Grille").unwrap();
    m.load_family(&src.replace(" duct outlet at", " duct at")).unwrap();
    put(&mut m, l, "Exhaust Grille", "200x200", 3.0);
    let t = m.mep_route_targets(l, SystemKind::SupplyAir, None, &RISER, "X").unwrap();
    assert!(t.is_empty(), "{t:?}");
}

#[test]
fn a_network_over_both_sides_is_refused_and_a_kind_without_sides_is_not() {
    let (mut m, l) = model();
    let a = put(&mut m, l, "CRAH Unit", "CRAH 100 kW", 10.0);
    let mut q = NetReq::new("X", SystemKind::ChilledWater, l, RISER);
    q.to = to(&[(a, "CHWS"), (a, "CHWR")]);
    let e = m.mep_plan_net(&q).unwrap_err().to_string();
    assert!(e.contains("inlets and outlets"), "{e}");
    q.kind = SystemKind::ColdWater;
    assert!(!m.mep_plan_net(&q).is_err_and(|e| e.to_string().contains("inlets")));
}

#[test]
fn an_empty_model_has_no_targets() {
    let (m, l) = model();
    for k in SystemKind::ALL {
        assert!(m.mep_route_targets(l, k, None, &RISER, "X").unwrap().is_empty(), "{k:?}");
    }
}

fn refusal(m: &Model, q: &NetReq) -> String {
    m.mep_plan_net(q).err().map_or(String::new(), |e| e.to_string())
}

#[test]
fn the_unit_that_feeds_a_network_may_be_one_of_its_targets() {
    let (mut m, l) = model();
    let ahu = put(&mut m, l, "Air Handling Unit", "2000x1000", 0.0);
    let fcu = put(&mut m, l, "Fan Coil Unit", "FC-04", 6.0);
    let d = put(&mut m, l, "Supply Diffuser", "300x300", 9.0);
    let g = put(&mut m, l, "Exhaust Grille", "200x200", 12.0);
    let mut q = NetReq::new("SA", SystemKind::SupplyAir, l, RISER);
    for unit in [ahu, fcu] {
        q.to = to(&[(unit, "Supply"), (d, "Air")]);
        let e = refusal(&m, &q);
        assert!(!e.contains("inlets and outlets"), "{e}");
    }
    q.to = to(&[(ahu, "Supply"), (g, "Air")]);
    let e = refusal(&m, &q);
    assert!(e.contains("inlets and outlets"), "{e}");
    let chiller = put(&mut m, l, "Chiller", "Chiller 500 kW", 20.0);
    let c = put(&mut m, l, "CRAH Unit", "CRAH 100 kW", 30.0);
    let mut q = NetReq::new("CHW", SystemKind::ChilledWater, l, RISER);
    q.to = to(&[(chiller, "CHWS"), (c, "CHWS")]);
    let e = refusal(&m, &q);
    assert!(!e.contains("inlets and outlets"), "{e}");
    q.to = to(&[(chiller, "CHWR"), (c, "CHWS"), (c, "CHWR")]);
    let e = refusal(&m, &q);
    assert!(e.contains("inlets and outlets"), "{e}");
}

#[test]
fn a_system_takes_no_second_side_after_the_first() {
    let (mut m, l) = model();
    let k = SystemKind::ChilledWater;
    let a = put(&mut m, l, "CRAH Unit", "CRAH 100 kW", 0.0);
    let b = put(&mut m, l, "CRAH Unit", "CRAH 100 kW", 10.0);
    let s = m.add_mep_system("CHW", k).unwrap();
    m.mep_attach(a, "CHWS", Some(s)).unwrap();
    let mut q = NetReq::new("CHW", k, l, RISER);
    q.to = to(&[(b, "CHWR")]);
    let e = refusal(&m, &q);
    assert!(e.contains("\"CHW\"") && e.contains(&format!("comp:{a}/CHWS")), "{e}");
    q.to = to(&[(b, "CHWS")]);
    let e = refusal(&m, &q);
    assert!(!e.contains("other side"), "{e}");
    // two requests of one plan count together
    let mut r = q.clone();
    r.name = "New".into();
    q.name = "New".into();
    r.to = to(&[(a, "CHWR")]);
    let e = m.mep_plan_all(&[q, r]).err().map_or(String::new(), |e| e.to_string());
    assert!(e.contains("\"New\""), "{e}");
}

#[test]
fn the_library_is_not_parsed_again_for_every_device() {
    use super::route_sides::PARSED;
    let (mut m, l) = model();
    let src = crate::components::library_source("Exhaust Grille").unwrap();
    m.load_family(&src.replace(" duct outlet at", " duct at")).unwrap();
    for i in 0..10 {
        put(&mut m, l, "Exhaust Grille", "200x200", f64::from(i));
    }
    let ask = || m.mep_route_targets(l, SystemKind::SupplyAir, None, &RISER, "X").unwrap();
    assert!(ask().is_empty());
    PARSED.with(|c| c.set(0));
    for _ in 0..3 {
        ask();
    }
    assert_eq!(PARSED.with(|c| c.get()), 0);
}
