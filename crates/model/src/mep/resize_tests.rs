// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{CompSpec, LayerSpec, MepRunFlow, SlabSpec};
use crate::mep::{DeviceSpec, NetReq, RouteFrom, Section};

/// An air handling unit and four ceiling diffusers, routed as one round supply network.
fn office() -> (Model, i64, Vec<i64>) {
    office_for(200.0, 0.0)
}

/// The same, routed for `flow` m3/h at each diffuser, `more` m higher over the ceiling: wide
/// ducts need the height to turn up from a diffuser.
fn office_for(flow: f64, more: f64) -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.6 + more).unwrap();
    let layer = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let st = m.add_slab_type("S200", &[layer]).unwrap();
    m.add_slab(&SlabSpec {
        level: l2,
        slab_type: st,
        offset: 0.0,
        outer: vec![(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)],
        holes: vec![],
    })
    .unwrap();
    let put = |m: &mut Model, family: &str, ty: &str, at: (f64, f64, f64)| {
        let mut place = CompSpec::at(l1, 0, at.0, at.1);
        place.at.2 = at.2;
        let spec = DeviceSpec { family: family.into(), ty: ty.into(), place, system: None, flow: None };
        m.mep_place(&spec).unwrap().comp
    };
    let ahu = put(&mut m, "Air Handling Unit", "2000x1000", (1.5, 4.0, 0.0));
    let mut d = vec![];
    for (x, y) in [(5.0, 2.0), (5.0, 6.0), (9.0, 2.0), (9.0, 6.0)] {
        let c = put(&mut m, "Supply Diffuser", "300x300", (x, y, 2.7));
        m.mep_set_port_flow(c, "Air", Some(flow)).unwrap();
        d.push(c);
    }
    let from = RouteFrom::Port { comp: ahu, connector: "Supply".into() };
    let mut r = NetReq::new("SA", SystemKind::SupplyAir, l1, from);
    r.to = d.iter().map(|c| (*c, "Air".to_string())).collect();
    r.friction = Some(1.0);
    r.plenum = Some((2.7, 3.4 + more));
    let p = m.mep_plan_net(&r).unwrap();
    assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
    m.mep_build(&p.build).unwrap();
    let sa = m.mep_systems().unwrap()[0].id;
    (m, sa, d)
}

fn runs(m: &Model, sys: i64) -> Vec<MepRunFlow> {
    m.mep_check(sys).unwrap().runs
}

fn ops(m: &Model) -> i64 {
    m.sql().query_row("SELECT count(*) FROM op", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_network_keeps_the_speed_and_one_undo_brings_every_size_back() {
    // routed for 500 m3/h, sized down for 200, then the flow comes back: the straights hold the
    // sizes it was routed with
    let (mut m, sa, d) = office_for(500.0, 1.0);
    let flow = |m: &mut Model, v: f64| {
        for c in &d {
            m.mep_set_port_flow(*c, "Air", Some(v)).unwrap();
        }
    };
    flow(&mut m, 200.0);
    let down = m.mep_plan_sizes(sa, MepLimit::Speed(4.5)).unwrap();
    m.mep_apply_sizes(sa, &down).unwrap();
    flow(&mut m, 500.0);
    let before = runs(&m, sa);
    assert!(before.iter().any(|r| r.speed.unwrap() > 4.5), "{before:?}");
    let plan = m.mep_plan_sizes(sa, MepLimit::Speed(4.5)).unwrap();
    assert!(!plan.is_empty());
    let n = ops(&m);
    m.mep_apply_sizes(sa, &plan).unwrap();
    assert_eq!(ops(&m), n + 1, "one undo step");
    let after = runs(&m, sa);
    assert!(after.iter().all(|r| r.speed.unwrap() <= 4.5 + 1e-9), "{after:?}");
    // the flow is the same, only sizes moved, and a second pass finds nothing to do
    assert!(before.iter().zip(&after).all(|(a, b)| (a.run, a.flow) == (b.run, b.flow)));
    assert_eq!(m.mep_plan_sizes(sa, MepLimit::Speed(4.5)).unwrap(), vec![]);
    assert_eq!(m.mep_check(sa).unwrap().errors(), 0);
    m.undo().unwrap();
    assert_eq!(runs(&m, sa), before);
}

#[test]
fn a_size_its_bends_cannot_hold_is_refused_with_the_run_and_changes_nothing() {
    let (mut m, sa, d) = office();
    for c in &d {
        m.mep_set_port_flow(*c, "Air", Some(500.0)).unwrap();
    }
    let before = runs(&m, sa);
    let plan = m.mep_plan_sizes(sa, MepLimit::Speed(4.0)).unwrap();
    let n = ops(&m);
    let e = m.mep_apply_sizes(sa, &plan).unwrap_err().to_string();
    assert!(plan.iter().any(|z| e.contains(&format!("run {} cannot go from {} to {}", z.run, z.from, z.to))), "{e}");
    assert!(e.contains("too short") && e.contains("nothing was changed"), "{e}");
    assert_eq!((runs(&m, sa), ops(&m)), (before, n));
}

#[test]
fn one_higher_flow_grows_its_own_path_only() {
    let (mut m, sa, d) = office();
    let base = m.mep_plan_sizes(sa, MepLimit::Friction(1.0)).unwrap();
    m.mep_apply_sizes(sa, &base).unwrap();
    let before = runs(&m, sa);
    m.mep_set_port_flow(d[0], "Air", Some(600.0)).unwrap();
    let now = runs(&m, sa);
    let plan = m.mep_plan_sizes(sa, MepLimit::Friction(1.0)).unwrap();
    assert!(!plan.is_empty());
    for z in &plan {
        let flow = |l: &[MepRunFlow]| l.iter().find(|r| r.run == z.run).unwrap().flow;
        assert!(flow(&now) > flow(&before), "run {} has the flow it had", z.run);
    }
}

#[test]
fn no_size_falls_below_the_connector() {
    let (mut m, sa, d) = office();
    for c in &d {
        m.mep_set_port_flow(*c, "Air", Some(20.0)).unwrap();
    }
    let plan = m.mep_plan_sizes(sa, MepLimit::Speed(8.0)).unwrap();
    m.mep_apply_sizes(sa, &plan).unwrap();
    let c = m.mep_check(sa).unwrap();
    let low: Vec<_> = c.issues.iter().filter(|i| matches!(i, MepIssue::PortSize { .. })).collect();
    assert!(low.is_empty(), "{low:?}");
}

#[test]
fn unknown_flows_and_wrong_limits_are_refused() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let no = |m: &Model, s: i64, x: MepLimit| m.mep_plan_sizes(s, x).unwrap_err().to_string();
    assert!(no(&m, 5, MepLimit::Speed(4.0)).contains("no such system"));
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    // a system without runs has nothing to size
    assert_eq!(m.mep_plan_sizes(sa, MepLimit::Speed(4.0)).unwrap(), vec![]);
    let duct = Section::new(Domain::Duct, Shape::Round { d: 0.2 });
    let run = |m: &mut Model, y: f64| {
        let pts = vec![(0.0, y, 2.5), (4.0, y, 2.5)];
        m.add_mep_run(&RunSpec::new(sa, l, duct, pts)).unwrap()
    };
    run(&mut m, 0.0);
    assert!(no(&m, sa, MepLimit::Speed(4.0)).contains("no flow"));
    run(&mut m, 5.0);
    assert!(no(&m, sa, MepLimit::Speed(4.0)).contains("2 unconnected parts"));
    for bad in [0.0, -1.0, 1e9, f64::NAN, f64::INFINITY] {
        assert!(no(&m, sa, MepLimit::Speed(bad)).contains("must be from"), "{bad}");
        assert!(no(&m, sa, MepLimit::Friction(bad)).contains("must be from"), "{bad}");
    }
    let drain = m.add_mep_system("Waste", SystemKind::Sanitary).unwrap();
    assert!(no(&m, drain, MepLimit::Speed(1.0)).contains("is not sized"));
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    assert!(no(&m, cw, MepLimit::Friction(1.0)).contains("air ducts only"));
}

#[test]
fn a_refused_size_leaves_every_run_as_it_was() {
    let (mut m, sa, d) = office();
    for c in &d {
        m.mep_set_port_flow(*c, "Air", Some(500.0)).unwrap();
    }
    let before = runs(&m, sa);
    let mut plan = m.mep_plan_sizes(sa, MepLimit::Speed(4.0)).unwrap();
    plan.last_mut().unwrap().run = 9999;
    let n = ops(&m);
    assert!(m.mep_apply_sizes(sa, &plan).is_err());
    assert_eq!((runs(&m, sa), ops(&m)), (before, n));
}

#[test]
fn rectangular_ducts_keep_their_height_and_a_flow_too_big_is_refused() {
    let h = 0.2;
    let s = RunSpec::new(
        1,
        1,
        Section::new(Domain::Duct, Shape::Rect { w: 0.2, h }),
        vec![(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)],
    );
    let all = candidates(&s);
    assert!(all.iter().all(|x| x.section.shape.wh().1 == h));
    assert!(all.windows(2).all(|w| w[0].section.shape.area() < w[1].section.shape.area()));
    assert_eq!(all.last().unwrap().size_label(), "800x200");
    // 2000 m3/h at 5 m/s needs 0.111 m2: 600x200
    let pick = all.iter().find(|x| keeps(x, 2000.0, MepLimit::Speed(5.0))).unwrap();
    assert_eq!(pick.size_label(), "600x200");
    assert!(!all.iter().any(|x| keeps(x, 20000.0, MepLimit::Speed(5.0))));
}

#[test]
fn a_pipe_takes_the_smallest_dn_of_its_own_material() {
    let pts = vec![(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)];
    let s = RunSpec::pipe(1, 1, PipeMaterial::Copper, 15, pts).unwrap();
    // 1 l/s at 1.2 m/s needs a bore of 32.58 mm: copper 35x1.2 has 32.6
    let x = candidates(&s).into_iter().find(|x| keeps(x, 1.0, MepLimit::Speed(1.2))).unwrap();
    assert_eq!((x.dn, x.material), (Some(32), Some(PipeMaterial::Copper)));
    assert!((x.section.inner().wh().0 - 0.0326).abs() < 1e-9);
    assert!(!takes_port(&x, 0.05) && takes_port(&x, 0.032));
}
