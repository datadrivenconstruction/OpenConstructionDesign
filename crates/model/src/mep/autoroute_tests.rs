// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::f64::consts::PI;
use std::time::Instant;

use super::autoroute::within;
use super::*;
use crate::{CompSpec, LayerSpec, OpeningSpec, SlabSpec, WallSpec};

pub(super) fn layer(t: f64) -> Vec<LayerSpec> {
    vec![LayerSpec {
        material: "Concrete".into(),
        thickness: t,
    }]
}

pub(super) fn place(m: &mut Model, family: &str, ty: &str, l: i64, at: (f64, f64, f64), rot: f64) -> i64 {
    let f = m.load_library_family(family).unwrap();
    let ct = m.comp_type_id(f, ty).unwrap().unwrap();
    let mut s = CompSpec::at(l, ct, at.0, at.1);
    s.at.2 = at.2;
    s.rotation = rot;
    match m.add_component(&s) {
        Ok(id) => return id,
        Err(e) if e.to_string().contains("wall-hosted") => {}
        Err(e) => panic!("{e}"),
    }
    // wall-hosted: stand on the nearest wall of the level, facing the room (left of the axis)
    let walls: Vec<(i64, f64, f64, f64, f64)> = {
        let mut st = m
            .sql()
            .prepare("SELECT id,ax,ay,bx,by FROM wall WHERE level=?1")
            .unwrap();
        let rows = st
            .query_map([l], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    let along = |w: &(i64, f64, f64, f64, f64)| {
        let (dx, dy) = (w.3 - w.1, w.4 - w.2);
        let len = dx.hypot(dy);
        let t = (((at.0 - w.1) * dx + (at.1 - w.2) * dy) / len).clamp(0.0, len);
        let (px, py) = (w.1 + dx / len * t, w.2 + dy / len * t);
        (t, (at.0 - px).hypot(at.1 - py))
    };
    let w = walls
        .iter()
        .min_by(|a, b| along(a).1.total_cmp(&along(b).1))
        .expect("a wall to host on");
    s.host = crate::CompHost::Wall(w.0);
    let (dx, dy) = (w.3 - w.1, w.4 - w.2);
    let left = (dx * (at.1 - w.2) - dy * (at.0 - w.1)) / dx.hypot(dy);
    s.at = (along(w).0, left, at.2);
    s.rotation = 0.0;
    m.add_component(&s).unwrap()
}

/// Two storeys of 24 x 12 m; on the upper one a corridor (y 5..7) between two rows of six
/// bathrooms 4 m wide, each with a WC and a washbasin on its outer wall.
fn bathrooms() -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.2).unwrap();
    let l3 = m.add_level("L3", 6.4).unwrap();
    let st = m.add_slab_type("S200", &layer(0.2)).unwrap();
    for l in [l2, l3] {
        m.add_slab(&SlabSpec {
            level: l,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (24.0, 0.0), (24.0, 12.0), (0.0, 12.0)],
            holes: vec![],
        })
        .unwrap();
    }
    let wt = m.add_wall_type("W200", &layer(0.2)).unwrap();
    let wall = |m: &mut Model, a, b| {
        m.add_wall(&WallSpec {
            a,
            b,
            level: l2,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap()
    };
    for (a, b) in [
        ((0.0, 0.0), (24.0, 0.0)),
        ((24.0, 0.0), (24.0, 12.0)),
        ((24.0, 12.0), (0.0, 12.0)),
        ((0.0, 12.0), (0.0, 0.0)),
    ] {
        wall(&mut m, a, b);
    }
    for y in [5.0, 7.0] {
        let w = wall(&mut m, (0.0, y), (24.0, y));
        for k in 0..6 {
            m.add_opening(
                w,
                &OpeningSpec {
                    along: 4.0 * k as f64 + 2.6,
                    width: 0.8,
                    sill: 0.0,
                    height: 2.1,
                    kind: "door".into(),
                },
            )
            .unwrap();
        }
    }
    for k in 1..6 {
        let x = 4.0 * k as f64;
        wall(&mut m, (x, 0.0), (x, 5.0));
        wall(&mut m, (x, 7.0), (x, 12.0));
    }
    let mut fixtures = vec![];
    for k in 0..6 {
        let x = 4.0 * k as f64;
        // south rooms: back wall face y = 0.1; north rooms: y = 11.9, turned
        fixtures.push(place(&mut m, "WC", "Floor 650", l2, (x + 0.8, 0.1, 0.0), 0.0));
        fixtures.push(place(&mut m, "Washbasin", "500", l2, (x + 2.0, 0.1, 0.0), 0.0));
        fixtures.push(place(&mut m, "WC", "Floor 650", l2, (x + 3.2, 11.9, 0.0), PI));
        fixtures.push(place(&mut m, "Washbasin", "500", l2, (x + 2.0, 11.9, 0.0), PI));
    }
    let _ = l1;
    (m, l2, fixtures)
}

fn ports_of(m: &Model, comps: &[i64], kind: SystemKind) -> Vec<(i64, String)> {
    m.component_ports(None)
        .unwrap()
        .into_iter()
        .filter(|p| comps.contains(&p.comp) && p.system == Some(kind))
        .map(|p| (p.comp, p.name))
        .collect()
}

#[test]
fn gate_twelve_bathrooms_water_and_drains_in_one_step() {
    let (mut m, l, fx) = bathrooms();
    let t = Instant::now();
    let mut reqs = vec![];
    for (name, kind, x) in [
        ("Cold", SystemKind::ColdWater, 12.0),
        ("Hot", SystemKind::HotWater, 12.3),
        ("Waste", SystemKind::Sanitary, 11.5),
    ] {
        let mut r = NetReq::new(name, kind, l, RouteFrom::Riser { x, y: 6.0 });
        r.to = ports_of(&m, &fx, kind);
        reqs.push(r);
    }
    assert_eq!(reqs[0].to.len(), 24);
    assert_eq!(reqs[1].to.len(), 12);
    assert_eq!(reqs[2].to.len(), 24);
    let plan = m.mep_plan_all(&reqs).unwrap();
    assert!(plan.metrics.failed.is_empty(), "{:?}", plan.metrics.failed);
    assert_eq!(plan.metrics.clashes, 0);
    let ops = m.journal_len().unwrap();
    let built = m.mep_build(&plan.build).unwrap();
    let secs = t.elapsed().as_secs_f64();
    assert!(secs <= 30.0, "{secs} s");
    assert_eq!(m.journal_len().unwrap(), ops + 1, "one undo step");
    assert_eq!(built.systems.len(), 3);
    // nothing crosses the structure: walls have sleeves, slabs holes
    let clashes = m.mep_clashes(None, 1e-6).unwrap();
    assert!(clashes.is_empty(), "{clashes:?}");
    assert!(plan.metrics.sleeves > 0 && plan.metrics.holes >= 3);
    // drains fall at least 2 % towards the riser, nowhere backwards
    let waste = built.systems[2];
    let check = m.mep_check(waste).unwrap();
    for i in &check.issues {
        assert!(
            !matches!(i, MepIssue::SlopeLow { .. } | MepIssue::SlopeReverse { .. }),
            "{i:?}"
        );
    }
    assert!(plan.metrics.min_slope.is_some_and(|s| s >= 2.0 - 1e-6));
    for s in &built.systems {
        let net = m.mep_network(Some(*s)).unwrap();
        assert_eq!(net.parts(), 1, "system {s} is one network");
    }
    m.undo().unwrap();
    assert!(m.mep_runs(None).unwrap().is_empty());
}

#[test]
fn variants_differ_and_report_metrics() {
    let (m, l, fx) = bathrooms();
    let mut r = NetReq::new("Cold", SystemKind::ColdWater, l, RouteFrom::Riser { x: 12.0, y: 6.0 });
    r.to = ports_of(&m, &fx[..4], SystemKind::ColdWater);
    let v = m.mep_plan_variants(&r).unwrap();
    assert_eq!(v.len(), VARIANTS);
    for p in &v {
        assert!(p.metrics.failed.is_empty());
        assert!(p.metrics.length > 0.0 && p.metrics.tees >= 1);
        assert!(p.metrics.z_max < 6.2, "under the slab above");
    }
    assert!(v[1].metrics.elbows <= v[0].metrics.elbows);
}

/// One room 20 x 10 m: a panel and 20 sockets on its walls.
pub(super) fn office() -> (Model, i64, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_level("L2", 3.2).unwrap();
    let wt = m.add_wall_type("W200", &layer(0.2)).unwrap();
    for (a, b) in [
        ((0.0, 0.0), (20.0, 0.0)),
        ((20.0, 0.0), (20.0, 10.0)),
        ((20.0, 10.0), (0.0, 10.0)),
        ((0.0, 10.0), (0.0, 0.0)),
    ] {
        m.add_wall(&WallSpec {
            a,
            b,
            level: l,
            base_offset: 0.0,
            height: 3.2,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    }
    let panel = place(&mut m, "Distribution Board", "400x600", l, (10.0, 0.1, 1.2), 0.0);
    let mut sockets = vec![];
    for k in 0..10 {
        let x = 1.0 + 2.0 * k as f64;
        sockets.push(place(&mut m, "Socket Outlet", "Single", l, (x, 9.9, 0.3), PI));
    }
    for k in 0..5 {
        let y = 1.5 + 1.8 * k as f64;
        sockets.push(place(&mut m, "Socket Outlet", "Single", l, (0.1, y, 0.3), -PI / 2.0));
        sockets.push(place(&mut m, "Socket Outlet", "Single", l, (19.9, y, 0.3), PI / 2.0));
    }
    (m, l, panel, sockets)
}

#[test]
fn gate_panel_three_circuits_twenty_sockets() {
    let (mut m, l, panel, sockets) = office();
    let devs: Vec<(i64, String)> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    assert!(plan.metrics.failed.is_empty(), "{:?}", plan.metrics.failed);
    assert_eq!(plan.build.circuits.len(), 3);
    let built = m.mep_build(&plan.build).unwrap();
    assert_eq!(built.circuits.len(), 3);
    let s = m.panel_schedule(panel).unwrap();
    assert_eq!(s.rows.len(), 3);
    assert_eq!(s.rows.iter().map(|r| r.devices).sum::<usize>(), 20);
    assert!((s.load - 20.0 * 200.0).abs() < 1e-6, "{}", s.load);
    for r in &s.rows {
        assert_eq!(r.kind, CircuitKind::Power);
        assert!(r.length > 0.0 && r.drop > 0.0, "{r:?}");
        assert!(r.issues.is_empty(), "{:?}", r.issues);
        assert!(r.current <= r.breaker);
    }
    assert!(m.mep_clashes(None, 1e-6).unwrap().is_empty());
    // a deleted socket leaves its circuit, undo brings it back
    m.delete_component(sockets[0]).unwrap();
    let n: usize = m.circuits(Some(panel)).unwrap().iter().map(|c| c.spec.devices.len()).sum();
    assert_eq!(n, 19);
    m.undo().unwrap();
    let n: usize = m.circuits(Some(panel)).unwrap().iter().map(|c| c.spec.devices.len()).sum();
    assert_eq!(n, 20);
}

/// A circuit written over keeps its id and way; a device it takes leaves the other circuit; one
/// undo gives every row back.
#[test]
fn a_standing_circuit_is_written_over_in_place_and_undone() {
    let (mut m, l, panel, sockets) = office();
    let of = |ids: &[i64]| ids.iter().map(|s| CircuitDevice { comp: *s, connector: "Power".into(), load: None }).collect::<Vec<_>>();
    let cable = |x: f64| vec![CableTrace { level: l, points: vec![(0.0, 0.0, 2.5), (x, 0.0, 2.5)] }];
    let spec = |number: u32, ids: &[i64], x: f64| {
        let mut c = CircuitSpec::new(panel, CircuitKind::Power, of(ids));
        (c.number, c.name, c.trace) = (number, format!("Sockets {number}"), cable(x));
        c
    };
    let a = m.add_circuit(&spec(1, &sockets[..3], 5.0)).unwrap();
    let b = m.add_circuit(&spec(2, &sockets[3..6], 7.0)).unwrap();
    let rows = |m: &Model| -> Vec<String> {
        ["elec_circuit", "elec_circuit_dev", "elec_cable"]
            .iter()
            .map(|t| {
                let mut st = m.sql().prepare(&format!("SELECT * FROM {t} ORDER BY id")).unwrap();
                let n = st.column_count();
                let all = st.query_map([], |r| Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join(";")));
                all.unwrap().map(|x| x.unwrap()).collect::<Vec<_>>().join("\n")
            })
            .collect()
    };
    let before = rows(&m);
    let mut wide = spec(1, &sockets[1..5], 9.0);
    wide.breaker = 20.0;
    let new = spec(3, &sockets[6..8], 3.0);
    let build = MepBuild {
        circuits: vec![(None, new), (None, wide.clone()), (None, spec(2, &sockets[5..6], 8.0))],
        standing_circuits: [(1, a), (2, b)].into(),
        ..MepBuild::default()
    };
    let built = m.mep_build(&build).unwrap();
    assert_eq!(built.circuits.len(), 1, "only the new one was made");
    let now = m.circuits(Some(panel)).unwrap();
    assert_eq!(now.iter().map(|c| c.id).collect::<Vec<_>>(), [a, b, built.circuits[0]]);
    assert_eq!(now[0].spec, wide);
    assert_eq!(now[1].spec.devices, of(&sockets[5..6]));
    m.undo().unwrap();
    assert_eq!(rows(&m), before);
    // another way is another circuit
    let other = MepBuild { circuits: vec![(None, spec(9, &[], 1.0))], standing_circuits: [(0, a)].into(), ..MepBuild::default() };
    assert!(m.mep_build(&other).is_err());
    assert_eq!(rows(&m), before);
}

#[test]
fn circuit_overload_and_drop_are_reported() {
    let (mut m, _l, panel, sockets) = office();
    let mut c = CircuitSpec::new(
        panel,
        CircuitKind::Power,
        sockets
            .iter()
            .map(|s| CircuitDevice {
                comp: *s,
                connector: "Power".into(),
                load: Some(300.0),
            })
            .collect(),
    );
    c.breaker = 10.0;
    let id = m.add_circuit(&c).unwrap();
    let cs = m.circuits(Some(panel)).unwrap();
    assert_eq!(cs[0].id, id);
    assert_eq!(cs[0].spec.number, 1);
    let r = m.circuit_report(&cs[0]).unwrap();
    assert!((r.load - 6000.0).abs() < 1e-9);
    assert!(r.issues.iter().any(|i| matches!(i, CircuitIssue::Overload { .. })));
    // not routed: no system
    assert!(r.issues.iter().any(|i| matches!(i, CircuitIssue::NotRouted { .. })));
    // way taken
    let mut d = CircuitSpec::new(panel, CircuitKind::Lighting, vec![]);
    d.number = 1;
    assert!(m.add_circuit(&d).is_err());
    m.undo().unwrap();
    assert!(m.circuits(None).unwrap().is_empty());
}

#[test]
fn drop_follows_the_formula_on_a_straight_feed() {
    let (mut m, l, panel, sockets) = office();
    let devs = vec![(sockets[0], "Power".to_string())];
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let s = m.panel_schedule(panel).unwrap();
    let r = &s.rows[0];
    // 200 W at 230 V, cos 0.85 (SP 256 office): I = 200 / (230 * 0.85) = 1.02302 A on 2.5 mm2
    // copper (hot): drop V = 2 * I * L * (0.0225/2.5 * 0.85 + 0.0001 * sin), sin = sqrt(1 - 0.7225)
    assert_eq!(r.cos_phi, 0.85);
    let i = 200.0 / (230.0 * 0.85);
    let want = 2.0 * i * r.length * (0.0225 / 2.5 * 0.85 + 0.0001 * (1.0f64 - 0.7225).sqrt()) / 230.0 * 100.0;
    assert!((r.drop - want).abs() < 1e-9, "{} {}", r.drop, want);
}

#[test]
fn cable_log_has_a_row_per_consumer_with_laying_length() {
    let (mut m, l, panel, sockets) = office();
    let devs: Vec<_> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let rows = m.cable_log(panel, "tray").unwrap();
    assert_eq!(rows.len(), sockets.len());
    let rules = crate::mep::CableRules::builtin();
    for r in &rows {
        assert!(r.route > 0.0);
        assert!((r.length - rules.cable_length("tray", r.route).unwrap()).abs() < 1e-9);
    }
    assert!(m.cable_log(panel, "none").unwrap().is_empty());
}

#[test]
fn panel_schedule_carries_table_rules_and_single_line() {
    let (mut m, l, panel, sockets) = office();
    let devs: Vec<_> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let s = m.panel_schedule(panel).unwrap();
    let ids: Vec<_> = s.rows[0].rules.iter().map(|f| f.rule).collect();
    assert_eq!(ids, ["EL-BRK-01", "EL-BRK-02", "EL-BRK-03", "EL-CAB-01", "EL-DRP-01"]);
    let drop = s.rows[0].rules.iter().find(|f| f.rule == "EL-DRP-01").unwrap();
    assert!((drop.value - s.rows[0].drop).abs() < 1e-9);
    let d = m.single_line(panel).unwrap();
    assert_eq!(d.feeders.len(), s.rows.len());
    assert_eq!(d.connections().len(), s.rows.len());
    assert!(d.to_svg().contains("QF1"));
}

#[test]
fn cable_length_follows_the_built_route_not_the_straight_line() {
    let (mut m, l, panel, sockets) = office();
    let devs: Vec<_> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let at = |comp: i64, port: &str| {
        let p = m.component_ports(Some(comp)).unwrap();
        p.iter().find(|w| w.name == port).map(|w| w.at).unwrap_or(p[0].at)
    };
    let pp = at(panel, "Power");
    let rows = m.cable_log(panel, "conduit_wall").unwrap();
    assert_eq!(rows.len(), sockets.len());
    let mut longer = 0;
    for r in &rows {
        let q = at(r.to, "Power");
        let d = ((pp.0 - q.0).powi(2) + (pp.1 - q.1).powi(2) + (pp.2 - q.2).powi(2)).sqrt();
        assert!(r.route + 1e-6 >= d, "route {} shorter than straight {d}", r.route);
        if r.route > d + 0.5 {
            longer += 1;
        }
    }
    // runs go round the room along the walls: most routes are clearly longer than the chord
    assert!(longer > rows.len() / 2, "{longer} of {}", rows.len());
    // the circuit report measures its farthest device on the same route
    for c in m.circuits(Some(panel)).unwrap() {
        let far = rows
            .iter()
            .filter(|r| r.circuit == c.spec.number)
            .map(|r| r.route)
            .fold(0.0, f64::max);
        let rep = m.circuit_report(&c).unwrap();
        assert!((rep.length - far).abs() < 1e-9, "{} {far}", rep.length);
    }
}

#[test]
fn automatic_circuits_pass_their_own_rules() {
    let (mut m, l, panel, sockets) = office();
    let devs: Vec<_> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let s = m.panel_schedule(panel).unwrap();
    for r in &s.rows {
        assert!(r.rules.iter().all(|f| f.ok), "{} {:?}", r.number, r.rules);
        assert!(r.drop <= 5.0);
    }
    // three single-pole circuits spread over three phases
    assert!(s.phases.iter().all(|p| *p > 0.0));
    let sum: f64 = s.rows.iter().map(|r| r.current).sum();
    assert!(s.current < sum);
}

#[test]
fn three_poles_need_line_voltage() {
    let (mut m, _l, panel, sockets) = office();
    let dev = |s: i64| CircuitDevice { comp: s, connector: "Power".into(), load: Some(100.0) };
    let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![dev(sockets[0])]);
    c.poles = 3;
    assert!(m.add_circuit(&c).is_err(), "3 poles at 230 V");
    c.voltage = 400.0;
    assert!(m.add_circuit(&c).is_ok());
    let mut bad = CircuitSpec::new(panel, CircuitKind::Power, vec![dev(sockets[1])]);
    bad.devices[0].load = Some(f64::NAN);
    assert!(m.add_circuit(&bad).is_err());
    bad.devices[0].load = Some(-5.0);
    assert!(m.add_circuit(&bad).is_err());
}

#[test]
fn ambient_and_group_are_stored_and_derate_the_cable() {
    let (mut m, _l, panel, sockets) = office();
    let dev = |s: i64| CircuitDevice { comp: s, connector: "Power".into(), load: Some(100.0) };
    let mk = |m: &mut Model, s: i64, amb: f64, grp: u32| {
        let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![dev(s)]);
        c.laying = "tray".into();
        c.ambient_c = amb;
        c.grouped = grp;
        m.add_circuit(&c).unwrap();
    };
    // PUE 1.3.6, 2.5 mm2 copper in air = 27 A passes a 16 A breaker; at 40 C among 6 circuits
    // it does not: 27 * sqrt(25 / 40) = 21.3 A, then the thermal model or an example factor 0.5
    mk(&mut m, sockets[0], 30.0, 1);
    mk(&mut m, sockets[1], 40.0, 6);
    let cs = m.circuits(Some(panel)).unwrap();
    assert_eq!((cs[1].spec.ambient_c, cs[1].spec.grouped), (40.0, 6));
    let brk2 = |m: &Model, c: &Circuit| {
        let r = m.circuit_report(c).unwrap();
        r.rules.iter().find(|f| f.rule == "EL-BRK-02").unwrap().clone()
    };
    assert!(brk2(&m, &cs[0]).ok);
    let model = brk2(&m, &cs[1]);
    assert!(!model.ok && model.note.is_none() && model.limit > 0.0 && model.limit < 16.0, "{model:?}");
    let own: std::collections::BTreeMap<String, serde_json::Value> = [
        ("cable.temp.air".to_string(), serde_json::json!(["40=0.8"])),
        ("cable.group.air".to_string(), serde_json::json!(["6=0.5"])),
    ]
    .into();
    assert_eq!(m.set_country_values(&own).unwrap(), 2);
    let bad = brk2(&m, &cs[1]);
    assert!(!bad.ok && bad.note.is_none() && bad.limit == 10.0, "{bad:?}");
    m.undo().unwrap();
    assert_eq!(brk2(&m, &cs[1]), model, "one undo step takes both back");
    let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![]);
    c.grouped = 0;
    assert!(m.add_circuit(&c).is_err());
    c.grouped = 1;
    c.ambient_c = f64::NAN;
    assert!(m.add_circuit(&c).is_err());
}

/// Wet rooms stacked over each other: the storey above asks its risers at the same plan points.
/// Its cold and hot risers started 0.15 m below where the ones under them ended and were refused
/// as blocked by them; now each stands on the one below and the column is one network.
#[test]
fn risers_of_the_storey_above_continue_the_ones_below() {
    let (mut m, l2, fx) = bathrooms();
    let l3 = m.level_list().unwrap().into_iter().find(|l| l.1 == "L3").unwrap().0;
    let points = [
        ("Cold", SystemKind::ColdWater, 12.0),
        ("Hot", SystemKind::HotWater, 12.3),
        ("Waste", SystemKind::Sanitary, 11.5),
    ];
    let reqs_of = |m: &Model, l: i64, fx: &[i64]| {
        points
            .iter()
            .map(|&(name, kind, x)| {
                let mut r = NetReq::new(name, kind, l, RouteFrom::Riser { x, y: 6.0 });
                r.to = ports_of(m, fx, kind);
                r
            })
            .collect::<Vec<_>>()
    };
    let plan = m.mep_plan_all(&reqs_of(&m, l2, &fx[..4])).unwrap();
    m.mep_build(&plan.build).unwrap();
    let wt = m.add_wall_type("W200 upper", &layer(0.2)).unwrap();
    m.add_wall(&WallSpec {
        a: (0.0, 0.0),
        b: (24.0, 0.0),
        level: l3,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    })
    .unwrap();
    let up = vec![
        place(&mut m, "WC", "Floor 650", l3, (12.8, 0.1, 0.0), 0.0),
        place(&mut m, "Washbasin", "500", l3, (14.0, 0.1, 0.0), 0.0),
    ];
    let plan = m.mep_plan_all(&reqs_of(&m, l3, &up)).expect("the storey above is not blocked");
    assert!(plan.metrics.failed.is_empty(), "{:?}", plan.metrics.failed);
    assert_eq!(plan.metrics.clashes, 0);
    m.mep_build(&plan.build).unwrap();
    for (name, _, x) in &points[..2] {
        let sys = m.mep_systems().unwrap().into_iter().find(|s| s.name == *name).unwrap().id;
        assert_eq!(m.mep_network(Some(sys)).unwrap().parts(), 1, "{name} is one network");
        // the risers at the point meet end to end: no length of the column is doubled
        let mut spans = vec![];
        for id in m.mep_runs(Some(sys)).unwrap() {
            let p = read_run(m.sql(), id).unwrap().pts();
            for w in p.windows(2) {
                let on = |q: ddc_geom::math::V3| (q.x - x).abs() < 1e-6 && (q.y - 6.0).abs() < 1e-6;
                if on(w[0]) && on(w[1]) {
                    spans.push((w[0].z.min(w[1].z), w[0].z.max(w[1].z)));
                }
            }
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(spans.len() >= 2, "{name}: {spans:?}");
        for w in spans.windows(2) {
            assert!(w[1].0 >= w[0].1 - 1e-6, "{name} overlaps: {spans:?}");
        }
        assert!(spans.windows(2).any(|w| (w[1].0 - w[0].1).abs() < 1e-6), "{name}: {spans:?}");
    }
}

#[test]
fn route_table_has_one_cost_row_per_variant() {
    let t = include_str!("../../data/route_rules.json");
    let v: serde_json::Value = serde_json::from_str(t).unwrap();
    assert_eq!(v["variants"].as_array().unwrap().len(), VARIANTS);
}

/// Every pipe size of every material: the straight into a tee holds the fitting's junction
/// leg and the branch elbow's tangent, so no run built from a plan comes out short at a tee.
#[test]
fn a_tee_leg_holds_the_junction_leg_and_the_elbow_for_every_size() {
    use ddc_geom::mep::{junction_leg, PipeMaterial};
    for m in PipeMaterial::ALL {
        for x in m.sizes() {
            let mut sec = Section::new(Domain::Pipe, Shape::Round { d: x.od });
            sec.wall = x.wall;
            let need = junction_leg(&sec) + m.bend_radius(&x);
            let got = super::autoroute::tee_leg(0, (sec, Some(m), Some(x.dn)));
            assert!(got + 1e-9 >= need, "{m:?} DN{}: {got} < {need}", x.dn);
        }
    }
    for d in [0.1, 0.16, 0.315, 0.63] {
        let sec = Section::new(Domain::Duct, Shape::Round { d });
        let got = super::autoroute::tee_leg(0, (sec, None, None));
        assert!(got + 1e-9 >= d + 1.5 * d, "D{d}: {got}");
    }
}

/// Hot water and waste of the bathrooms planned for a country (empty: the base).
fn planned_for(country: &str) -> (Planned, Planned) {
    let (mut m, l, fx) = bathrooms();
    m.set_mep_country(country).unwrap();
    let plan = |m: &Model, name: &str, kind, x| {
        let mut r = NetReq::new(name, kind, l, RouteFrom::Riser { x, y: 6.0 });
        r.to = ports_of(m, &fx, kind);
        m.mep_plan_net(&r).unwrap()
    };
    let hot = plan(&m, "Hot", SystemKind::HotWater, 12.3);
    let waste = plan(&m, "Waste", SystemKind::Sanitary, 11.5);
    (hot, waste)
}

#[test]
fn planned_hot_water_is_insulated_where_the_country_asks_for_it() {
    for (c, want) in [("", false), ("us", false), ("de", true), ("ch", true)] {
        let (hot, _) = planned_for(c);
        assert!(hot.metrics.failed.is_empty(), "{c}: {:?}", hot.metrics.failed);
        assert!(!hot.build.runs.is_empty());
        for (_, r) in &hot.build.runs {
            assert_eq!(r.section.insulation >= 0.02 - 1e-9, want, "{c} {}", r.size_label());
        }
    }
}

#[test]
fn planned_drains_keep_the_least_fall_of_the_country() {
    let fall = |c: &str| {
        let (_, w) = planned_for(c);
        assert!(w.metrics.failed.is_empty(), "{c}: {:?}", w.metrics.failed);
        w.metrics.min_slope.unwrap()
    };
    let base = fall("");
    assert!((2.0 - 1e-6..2.0833 - 1e-3).contains(&base), "{base}");
    let us = fall("us");
    assert!(us >= 2.0833 - 1e-3, "{us}");
}

#[test]
fn a_german_drain_turns_level_corners_in_two_steps_and_the_base_does_not() {
    let square = |c: &str| {
        let (_, w) = planned_for(c);
        let mut n = 0;
        for (_, r) in &w.build.runs {
            for p in r.pts().windows(3) {
                let (a, b) = (p[1] - p[0], p[2] - p[1]);
                let flat = |d: V3| d.z.abs() < 0.2 * d.x.hypot(d.y);
                if flat(a) && flat(b) && a.normalized().dot(b.normalized()).abs() < 0.1 {
                    n += 1;
                }
            }
        }
        n
    };
    let (base, de) = (square(""), square("de"));
    assert!(de <= base, "{de} of {base}");

    // one WC far off the riser: its corners have room, so none of them may stay square
    let corners = |c: &str| {
        let (mut m, l, fx) = bathrooms();
        m.set_mep_country(c).unwrap();
        let mut r = NetReq::new("Waste", SystemKind::Sanitary, l, RouteFrom::Riser { x: 11.5, y: 6.0 });
        r.to = ports_of(&m, &fx[..1], SystemKind::Sanitary);
        let w = m.mep_plan_net(&r).unwrap();
        assert!(w.metrics.failed.is_empty(), "{c}: {:?}", w.metrics.failed);
        assert_eq!(w.metrics.clashes, 0, "{c}");
        let (mut sharp, mut eased) = (0, 0);
        for (_, r) in &w.build.runs {
            for p in r.pts().windows(3) {
                let (a, b) = (p[1] - p[0], p[2] - p[1]);
                let flat = |d: V3| d.z.abs() < 0.2 * d.x.hypot(d.y);
                let cos = a.normalized().dot(b.normalized());
                if flat(a) && flat(b) && cos < 0.1 {
                    sharp += 1;
                } else if flat(a) && flat(b) && (cos - 0.5f64.sqrt()).abs() < 0.02 {
                    eased += 1;
                }
            }
        }
        (sharp, eased)
    };
    let (base, de) = (corners(""), corners("de"));
    assert!(base.0 > 0 && base.1 == 0, "the base keeps square corners: {base:?}");
    assert_eq!(de, (0, 2 * base.0), "each square corner becomes two of 45 degrees");
}

#[test]
fn a_square_corner_is_eased_only_where_it_fits() {
    use super::autoroute::ease_turns;
    let corner = || vec![v3(0.0, 0.0, 1.0), v3(2.0, 0.0, 0.96), v3(2.0, 2.0, 0.92)];
    let mut p = corner();
    ease_turns(&mut p, 0.1, 0.2, &[], &|_, _| true);
    assert_eq!(p.len(), 4);
    for w in p.windows(3) {
        let (a, b) = ((w[1] - w[0]).normalized(), (w[2] - w[1]).normalized());
        assert!((a.dot(b) - 0.5f64.sqrt()).abs() < 0.01, "45 degrees");
    }
    assert!(p.windows(2).all(|w| w[1].z < w[0].z), "it still falls");
    // no room, a branch joining at the corner, something in the way, a vertical leg
    let keeps = |mut q: Vec<V3>, joins: &[V3], free: bool| {
        let before = q.clone();
        ease_turns(&mut q, 0.1, 0.2, joins, &|_, _| free);
        assert_eq!(q, before);
    };
    keeps(vec![v3(0.0, 0.0, 1.0), v3(0.3, 0.0, 1.0), v3(0.3, 2.0, 1.0)], &[], true);
    keeps(corner(), &[v3(2.0, 0.1, 0.958)], true);
    keeps(corner(), &[], false);
    keeps(vec![v3(0.0, 0.0, 1.0), v3(2.0, 0.0, 1.0), v3(2.0, 0.0, 3.0)], &[], true);
}

/// Height of the highest level leg longer than 1 m.
fn top_leg(p: &Planned) -> f64 {
    p.build
        .runs
        .iter()
        .flat_map(|(_, r)| r.pts().windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>())
        .filter(|(a, b)| (a.z - b.z).abs() < 1e-6 && (*b - *a).len() > 1.0)
        .map(|(a, _)| a.z)
        .fold(f64::NEG_INFINITY, f64::max)
}

#[test]
fn pipes_of_a_corridor_lie_in_their_order() {
    let (m, l, fx) = bathrooms();
    let req = |name: &str, kind, x: f64, at: &[i64], port| {
        let mut r = NetReq::new(name, kind, l, RouteFrom::Riser { x, y: 6.0 });
        r.to = ports_of(&m, at, port);
        assert!(!r.to.is_empty());
        r
    };
    // the same point served by each kind on its own: only the layer differs
    let order = [
        SystemKind::Sprinkler,
        SystemKind::Heating,
        SystemKind::HotWater,
        SystemKind::ColdWater,
        SystemKind::ChilledWater,
    ];
    let z: Vec<f64> = order
        .iter()
        .map(|k| {
            let p = m.mep_plan_net(&req("S", *k, 12.0, &fx[..1], SystemKind::ColdWater)).unwrap();
            assert!(p.metrics.failed.is_empty(), "{k:?}: {:?}", p.metrics.failed);
            top_leg(&p)
        })
        .collect();
    assert!(z.windows(2).all(|w| w[0] > w[1] + 0.03), "{order:?}: {z:?}");
    // hot over cold when one corridor carries both, and they do not meet
    let hot = req("Hot", SystemKind::HotWater, 12.3, &fx, SystemKind::HotWater);
    let cold = req("Cold", SystemKind::ColdWater, 12.0, &fx, SystemKind::ColdWater);
    let both = m.mep_plan_all(&[cold.clone(), hot.clone()]).unwrap();
    assert!(both.metrics.failed.is_empty(), "{:?}", both.metrics.failed);
    assert_eq!(both.metrics.clashes, 0);
    let side = |kind: SystemKind| {
        let i = both.build.systems.iter().position(|s| s.1 == kind).unwrap();
        let mut one = both.clone();
        one.build.runs.retain(|(s, _)| *s == SysRef::New(i));
        top_leg(&one)
    };
    assert!(side(SystemKind::HotWater) > side(SystemKind::ColdWater) + 0.03);
}

#[test]
fn a_planned_pipe_goes_round_a_stair_in_its_way() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.2).unwrap();
    let wt = m.add_wall_type("W200", &layer(0.2)).unwrap();
    for (a, b) in [
        ((0.0, 0.0), (24.0, 0.0)),
        ((24.0, 0.0), (24.0, 12.0)),
        ((24.0, 12.0), (0.0, 12.0)),
        ((0.0, 12.0), (0.0, 0.0)),
    ] {
        let w = WallSpec { a, b, level: l1, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        m.add_wall(&w).unwrap();
    }
    let basin = place(&mut m, "Washbasin", "500", l1, (23.9, 6.0, 0.0), PI / 2.0);
    let mut r = NetReq::new("Cold", SystemKind::ColdWater, l1, RouteFrom::Riser { x: 3.0, y: 6.0 });
    r.to = ports_of(&m, &[basin], SystemKind::ColdWater);
    let before = m.mep_plan_net(&r).unwrap();
    assert!(before.metrics.failed.is_empty(), "{:?}", before.metrics.failed);
    let legs = |p: &Planned| -> Vec<(V3, V3)> {
        p.build
            .runs
            .iter()
            .flat_map(|(_, r)| r.pts().windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>())
            .collect()
    };
    let (a, b) = legs(&before)
        .into_iter()
        .filter(|(a, b)| (a.z - b.z).abs() < 1e-6)
        .max_by(|x, y| (x.1 - x.0).len().total_cmp(&(y.1 - y.0).len()))
        .unwrap();
    let mid = (a + b) * 0.5;
    // the flight climbs across the pipe's way, with room left on both sides
    let s = crate::StairSpec::straight(l1, l2, (mid.x, mid.y - 2.3), PI / 2.0);
    m.add_stair(&s).unwrap();
    let bodies = m.route_bodies().unwrap();
    let stair = &bodies.iter().find(|x| x.0.is_none()).expect("the stair is an obstacle").1;
    assert!(stair.hit(a, b, 0.01), "the old way runs into the stair: {a:?} {b:?}");
    let round = m.mep_plan_net(&r).unwrap();
    assert!(round.metrics.failed.is_empty(), "{:?}", round.metrics.failed);
    assert_eq!(round.metrics.clashes, 0);
    for (a, b) in legs(&round) {
        assert!(!stair.hit(a, b, 0.01), "{a:?} {b:?}");
    }
}

/// Three storeys with no slabs, on each a wall with two washbasins.
fn bare_storeys() -> (Model, Vec<(i64, Vec<i64>)>) {
    let mut m = Model::open(":memory:").unwrap();
    let levels: Vec<i64> = (0..4)
        .map(|i| m.add_level(&format!("L{}", i + 1), 3.0 * f64::from(i)).unwrap())
        .collect();
    let wt = m.add_wall_type("W200", &layer(0.2)).unwrap();
    let mut out = vec![];
    for l in &levels[..3] {
        m.add_wall(&WallSpec {
            a: (2.0, 3.9),
            b: (10.0, 3.9),
            level: *l,
            base_offset: 0.0,
            height: 2.8,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
        let fx = [4.0, 8.0].map(|x| place(&mut m, "Washbasin", "500", *l, (x, 4.0, 0.0), 0.0));
        out.push((*l, fx.to_vec()));
    }
    (m, out)
}

#[test]
fn risers_of_three_storeys_without_slabs_are_one_network_in_any_order() {
    for order in [[0, 1, 2], [2, 1, 0], [0, 2, 1]] {
        let (mut m, storeys) = bare_storeys();
        for kind in [SystemKind::ColdWater, SystemKind::HotWater] {
            for i in order {
                let (l, fx) = &storeys[i];
                let x = if kind == SystemKind::ColdWater { 1.0 } else { 2.0 };
                let mut r = NetReq::new(kind.name(), kind, *l, RouteFrom::Riser { x, y: 1.0 });
                r.to = ports_of(&m, fx, kind);
                let p = m.mep_plan_net(&r).unwrap();
                assert!(p.metrics.failed.is_empty(), "{order:?} {:?}", p.metrics.failed);
                m.mep_build(&p.build).unwrap();
            }
            let all = m.mep_systems().unwrap();
            let s = all.iter().find(|s| s.kind == kind).unwrap().id;
            assert_eq!(m.mep_network(Some(s)).unwrap().parts(), 1, "{order:?} {kind:?}");
        }
        assert!(m.mep_check_all().unwrap().iter().all(|c| c.errors() == 0), "{order:?}");
    }
}

/// The riser of the lowest storey of a layout ends under its ceiling and crosses no level; the
/// storeys above stand on it all the same, planned together or one after the other.
#[test]
fn the_storeys_of_a_layout_hang_on_one_riser() {
    for together in [true, false] {
        let (mut m, storeys) = bare_storeys();
        let mut reqs = vec![];
        for (i, (l, fx)) in storeys.iter().enumerate() {
            let z = 3.0 * i as f64;
            let mut r = NetReq::new("Cold water", SystemKind::ColdWater, *l, RouteFrom::Riser { x: 1.0, y: 1.0 });
            r.to = ports_of(&m, fx, SystemKind::ColdWater);
            r.part = Some(LayoutPart {
                layer: z + 2.3,
                ceiling: z + 2.8,
                soffit: z + 2.8,
                riser: (0.42, 0.07, 6),
                lowest: i == 0,
                ..LayoutPart::default()
            });
            reqs.push(r);
        }
        let groups: Vec<&[NetReq]> = if together { vec![&reqs[..]] } else { reqs.chunks(1).collect() };
        for g in groups {
            ddc_geom::layered::set_threads(1);
            let alone = m.mep_plan_layout(g, &[]).unwrap().0;
            ddc_geom::layered::set_threads(4);
            let (build, parts) = m.mep_plan_layout(g, &[]).unwrap();
            ddc_geom::layered::set_threads(0);
            assert_eq!(alone, build, "one thread plans what four do");
            for p in parts {
                assert_eq!(p.unwrap().failed, vec![]);
            }
            m.mep_build(&build).unwrap();
        }
        let s = m.mep_systems().unwrap()[0].id;
        assert_eq!(m.mep_network(Some(s)).unwrap().parts(), 1, "together {together}");
    }
}

fn house(m: &mut Model, l: i64, walls: &[((f64, f64), (f64, f64))]) {
    let wall_type = m.add_wall_type("W200", &layer(0.2)).unwrap();
    for &(a, b) in walls {
        let spec = WallSpec { a, b, level: l, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        m.add_wall(&spec).unwrap();
    }
}

#[test]
fn no_level_duct_runs_below_the_ceiling() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    house(&mut m, l, &[
        ((0.0, 0.0), (25.0, 0.0)), ((25.0, 0.0), (25.0, 20.0)),
        ((25.0, 20.0), (0.0, 20.0)), ((0.0, 20.0), (0.0, 0.0)),
        ((16.0, 0.0), (16.0, 20.0)), ((16.0, 8.0), (25.0, 8.0)), ((16.0, 14.0), (25.0, 14.0)),
    ]);
    let st = m.add_slab_type("Ceiling", &layer(0.02)).unwrap();
    for (x0, y0, x1, y1) in [(0.0, 0.0, 16.0, 20.0), (16.0, 0.0, 25.0, 8.0), (16.0, 8.0, 25.0, 14.0)] {
        m.add_ceiling(&crate::CeilingSpec {
            level: l,
            slab_type: st,
            height: 2.6,
            outer: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
            holes: vec![],
        })
        .unwrap();
    }
    let ahu = place(&mut m, "Air Handling Unit", "3000x1400", l, (20.0, 17.0, 0.0), 0.0);
    let mut to = vec![];
    for x in [4.0, 12.0] {
        for y in [4.0, 10.0, 16.0] {
            let c = place(&mut m, "Supply Diffuser", "600x600", l, (x, y, 2.6), 0.0);
            m.mep_set_port_flow(c, "Air", Some(500.0)).unwrap();
            to.push((c, "Air".to_string()));
        }
    }
    let from = RouteFrom::Port { comp: ahu, connector: "Supply".into() };
    let mut r = NetReq::new("Supply air", SystemKind::SupplyAir, l, from);
    r.to = to;
    r.rect = true;
    r.friction = Some(1.0);
    let mut low = vec![];
    for p in m.mep_plan_variants(&r).unwrap() {
        assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
        for (_, s) in &p.build.runs {
            for w in s.pts().windows(2) {
                let level = (w[0].z - w[1].z).abs() < 1e-6;
                if level && w[0].z < 2.6 - 1e-6 {
                    low.push((p.metrics.variant, w[0], w[1]));
                }
            }
        }
    }
    assert!(low.is_empty(), "{low:?}");
}

#[test]
fn pipes_to_radiators_on_outside_walls_stay_in_the_house() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_level("L2", 3.0).unwrap();
    house(&mut m, l, &[
        ((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 8.0)),
        ((10.0, 8.0), (0.0, 8.0)), ((0.0, 8.0), (0.0, 0.0)),
    ]);
    let rads = [(2.0, 0.2, 0.0), (9.8, 4.0, 0.0), (4.0, 7.8, 0.0)]
        .map(|at| place(&mut m, "Radiator", "1000x500", l, at, 0.0));
    for (name, port, x) in [("Flow", "Supply", 5.5), ("Return", "Return", 5.8)] {
        let mut r = NetReq::new(name, SystemKind::Heating, l, RouteFrom::Riser { x, y: 0.6 });
        r.to = rads.iter().map(|c| (*c, port.to_string())).collect();
        let p = m.mep_plan_net(&r).unwrap();
        assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
        // an outside wall is 0.2 m thick on its axis: past 0.1 m a pipe is outdoors
        for (_, s) in &p.build.runs {
            for q in s.pts() {
                let inside = (-0.1..=10.1).contains(&q.x) && (-0.1..=8.1).contains(&q.y);
                assert!(inside, "{name}: {q:?}");
            }
        }
        m.mep_build(&p.build).unwrap();
    }
}

/// Radiators hosted at their wall's axis, as the assistant places them: one side of the wall is
/// outdoors, and which one the radiator faces depends on the direction the wall was drawn in.
#[test]
fn pipes_to_radiators_placed_on_the_wall_axis_stay_in_the_house() {
    let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let mut out = vec![];
    for clockwise in [false, true] {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        m.add_level("L2", 3.0).unwrap();
        let mut p = ring.to_vec();
        if clockwise {
            p.reverse();
        }
        let walls: Vec<_> = (0..4).map(|i| (p[i], p[(i + 1) % 4])).collect();
        house(&mut m, l, &walls);
        let f = m.load_library_family("Radiator").unwrap();
        let ct = m.comp_type_id(f, "1000x500").unwrap().unwrap();
        let ids: Vec<i64> = {
            let mut st = m.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
            let r = st.query_map([], |r| r.get(0)).unwrap();
            r.map(Result::unwrap).collect()
        };
        let rads = [ids[0], ids[1], ids[2]].map(|w| {
            let mut s = CompSpec::at(l, ct, 2.0, 0.0);
            s.host = crate::CompHost::Wall(w);
            m.add_component(&s).unwrap()
        });
        for (name, port, x) in [("Flow", "Supply", 5.5), ("Return", "Return", 5.8)] {
            let mut r = NetReq::new(name, SystemKind::Heating, l, RouteFrom::Riser { x, y: 0.6 });
            r.to = rads.iter().map(|c| (*c, port.to_string())).collect();
            let p = m.mep_plan_net(&r).unwrap();
            assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
            for (_, s) in &p.build.runs {
                for q in s.pts() {
                    // an outside wall is 0.2 m thick on its axis: past 0.1 m a pipe is outdoors
                    let (x, y) = ((-0.1..=10.1).contains(&q.x), (-0.1..=8.1).contains(&q.y));
                    if !(x && y) {
                        out.push((clockwise, name, q));
                    }
                }
            }
            m.mep_build(&p.build).unwrap();
        }
    }
    assert!(out.is_empty(), "{out:?}");
}

/// A storey with more circuits than one conduit takes: the trunk is a tray, the conduits leave
/// it, and nothing is filled past the limit.
#[test]
fn many_circuits_run_in_a_tray_and_branch_off_in_conduits() {
    let (mut m, l, panel, sockets) = office();
    let mut devs: Vec<(i64, String)> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    for i in 0..10 {
        for j in 0..5 {
            let at = (1.0 + 2.0 * i as f64, 1.0 + 2.0 * j as f64, 2.6);
            let id = place(&mut m, "Ceiling Panel Light", "600x1200", l, at, 0.0);
            devs.push((id, "Power".to_string()));
        }
    }
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    assert!(plan.build.circuits.len() > 6, "{}", plan.build.circuits.len());
    m.mep_build(&plan.build).unwrap();
    let fill = m.mep_cable_fill().unwrap().runs;
    let of = |d: Domain| fill.iter().filter(|f| f.domain == d).count();
    assert!(of(Domain::CableTray) > 0 && of(Domain::Conduit) > of(Domain::CableTray), "{fill:?}");
    let worst = fill.iter().max_by(|a, b| a.fill.total_cmp(&b.fill)).unwrap();
    assert!(worst.fill <= crate::mep::cable_fill_limit() + 1e-6, "{worst:?}");
    assert!(m.mep_network(None).unwrap().open_ends.is_empty());
}

/// A storey planned in two steps: the connection of the board carries the cables of both.
#[test]
fn a_board_planned_in_two_steps_has_room_for_the_cables_of_both() {
    // the widest carrier after the first step alone, by what it was told of the second
    let mut widest = vec![];
    for told in [0, 1, 2] {
        let (mut m, l, panel, sockets) = office();
        let devs: Vec<(i64, String)> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
        // a circuit each
        for (c, port) in &devs {
            m.mep_set_port_flow(*c, port, Some(2_800.0)).unwrap();
        }
        let (first, second) = devs.split_at(2);
        let later: Vec<(i64, String)> = (0..told).flat_map(|_| second.iter().cloned()).collect();
        let part = |later: &[(i64, String)]| LayoutPart {
            layer: 2.7,
            ceiling: 3.0,
            soffit: 3.0,
            riser: (0.0, 1_000.0, 2),
            lowest: true,
            later: later.to_vec(),
            ..LayoutPart::default()
        };
        let at = (8.0, 1.0);
        for (d, later, hang) in [(first, &later[..], true), (second, &[][..], false)] {
            let plan = m.mep_plan_power_in(panel, d, l, 0, Some(part(later)), Some(("Power", at, hang))).unwrap();
            assert!(plan.metrics.failed.is_empty(), "told {told}: {:?}", plan.metrics.failed);
            m.mep_build(&plan.build).unwrap();
            if hang {
                let area = |id: i64| match m.mep_run(id).unwrap().section.envelope() {
                    Shape::Round { d } => std::f64::consts::PI * d * d / 4.0,
                    Shape::Rect { w, h } | Shape::Oval { w, h } => w * h,
                };
                widest.push(m.mep_runs(None).unwrap().into_iter().map(area).fold(0.0, f64::max));
            }
        }
        // every circuit of both steps reaches the board and is counted in what leaves it
        let rows = m.panel_schedule(panel).unwrap().rows;
        let cut = rows.iter().filter(|r| r.length <= 0.0).count();
        assert_eq!((rows.len(), cut), (devs.len(), 0), "told {told}");
        let fill = m.mep_cable_fill().unwrap().runs;
        assert_eq!(fill.iter().map(|f| f.cables).max(), Some(devs.len()), "told {told}");
        let worst = fill.iter().max_by(|a, b| a.fill.total_cmp(&b.fill)).unwrap();
        assert!(worst.fill <= crate::mep::cable_fill_limit() + 1e-6, "told {told}: {worst:?}");
    }
    // the circuits of this room fit the smallest tray, twice as many of the second step do not
    assert!(widest[2] > widest[0], "room is kept for the circuits still to come: {widest:?}");
}

/// A carrier too small for its cables, as one resized by hand is, is told by the cable fill.
#[test]
fn a_conduit_made_too_small_by_hand_is_told_overfilled() {
    let (mut m, l, panel, sockets) = office();
    let devs: Vec<(i64, String)> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let flagged = |m: &Model| {
        let rows = m.panel_schedule(panel).unwrap().rows;
        rows.iter().filter(|r| r.issues.iter().any(|i| matches!(i, CircuitIssue::Crowded { .. }))).count()
    };
    assert_eq!(flagged(&m), 0, "as planned");
    let conduit = |m: &Model, id: i64| m.mep_run(id).unwrap().section.domain == Domain::Conduit;
    let shared = m.mep_cable_fill().unwrap().runs.into_iter().find(|f| f.cables >= 2 && conduit(&m, f.run)).unwrap();
    let mut run = m.mep_run(shared.run).unwrap();
    run.section = Section::new(Domain::Conduit, Shape::Round { d: 0.02 });
    m.update_mep_run(shared.run, &run).unwrap();
    let now = m.mep_cable_fill().unwrap().runs.into_iter().find(|f| f.run == shared.run).unwrap();
    // two cables of 10 mm or more in a 16.9 mm bore
    assert!(now.fill > crate::mep::cable_fill_limit() + 0.2, "{now:?}");
    // the panel schedule names it on each circuit that runs there; the stretches of one run
    // carry different circuits, so they are counted over all of them
    let over = m.mep_cable_fill().unwrap().over;
    let there: std::collections::BTreeSet<i64> = over.iter().filter(|o| o.1.run == shared.run).map(|o| o.0).collect();
    assert!(there.len() >= shared.cables, "{over:?}");
    assert_eq!(flagged(&m), there.len(), "{over:?}");
}

/// A board whose load no feeder carries is named; the runs of the rest are still counted.
#[test]
fn a_board_without_a_feeder_is_named() {
    let (mut m, l, panel, sockets) = office();
    let far = place(&mut m, "Distribution Board", "400x600", l, (15.0, 0.1, 1.2), 0.0);
    let mut devs: Vec<(i64, String)> = sockets[1..].iter().map(|s| (*s, "Power".to_string())).collect();
    devs.extend(ports_of(&m, &[far], SystemKind::Power));
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let mut heavy = CircuitSpec::new(far, CircuitKind::Power, vec![]);
    heavy.devices = vec![CircuitDevice { comp: sockets[0], connector: "Power".into(), load: Some(5_000_000.0) }];
    m.add_circuit(&heavy).unwrap();
    let fill = m.mep_cable_fill().unwrap();
    assert!(!fill.runs.is_empty());
    assert_eq!(fill.no_feeder.len(), 1, "{:?}", fill.no_feeder);
    assert_eq!(fill.no_feeder[0].0, far);
    assert!(fill.no_feeder[0].1.contains("5000 kW"), "{:?}", fill.no_feeder);
}

/// A pipe beside the slab's edge, at a corner and beside a hole cuts what slab there is.
#[test]
fn a_hole_at_the_edge_stays_inside_the_outline() {
    let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)].map(|p| v2(p.0, p.1));
    let box_of = |x: f64, y: f64| (v2(x - 0.12, y - 0.12), v2(x + 0.12, y + 0.12));
    let holes = [(v2(4.0, 4.0), v2(5.0, 5.0))];
    for (x, y) in [(0.1, 4.0), (9.92, 7.93), (5.1, 4.5), (6.0, 2.0)] {
        let (lo, hi) = box_of(x, y);
        let (a, b) = within(&ring, &holes, v2(x, y), lo, hi).unwrap_or_else(|| panic!("no hole at {x}, {y}"));
        // inside the outline or reaching its edge, never beyond
        assert!(a.x >= 0.0 && a.y >= 0.0 && b.x <= 10.0 && b.y <= 8.0, "{a:?} {b:?}");
        assert!(a.x < b.x && a.y < b.y, "{a:?} {b:?}");
        // the run and its clearance are cut whole, beside an opening too
        assert!(a.x <= lo.x.max(0.0) && a.y <= lo.y.max(0.0) && b.x >= hi.x.min(10.0) && b.y >= hi.y.min(8.0), "{a:?} {b:?}");
    }
    let (lo, hi) = box_of(-1.0, 4.0);
    assert!(within(&ring, &holes, v2(-1.0, 4.0), lo, hi).is_none(), "no slab there");
}

/// An opening holds the run and its clearance whole, however near the slab's edge it lies.
#[test]
fn an_opening_is_never_smaller_than_the_run_and_its_clearance() {
    let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)].map(|p| v2(p.0, p.1));
    for (x, y) in [(5.0, 4.0), (0.07, 4.0), (5.0, 7.97), (9.95, 0.04)] {
        let (lo, hi) = (v2(x - 0.06, y - 0.06), v2(x + 0.06, y + 0.06));
        let (a, b) = within(&ring, &[], v2(x, y), lo, hi).unwrap_or_else(|| panic!("no opening at {x}, {y}"));
        let (lo, hi) = (v2(lo.x.max(0.0), lo.y.max(0.0)), v2(hi.x.min(10.0), hi.y.min(8.0)));
        assert!(a.x <= lo.x && a.y <= lo.y && b.x >= hi.x && b.y >= hi.y, "{x}, {y}: {a:?} {b:?}");
    }
}

/// A strip of slab narrower than 50 mm between an opening and the edge is cut away with it;
/// a wider one stays.
#[test]
fn a_sliver_between_an_opening_and_the_edge_goes_with_the_opening() {
    let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)].map(|p| v2(p.0, p.1));
    let (a, b) = within(&ring, &[], v2(5.0, 7.9), v2(4.94, 7.84), v2(5.06, 7.96)).unwrap();
    assert_eq!((a, b), (v2(4.94, 7.84), v2(5.06, 8.0)), "40 mm strip goes");
    let (a, b) = within(&ring, &[], v2(5.0, 7.87), v2(4.94, 7.81), v2(5.06, 7.93)).unwrap();
    assert_eq!((a, b), (v2(4.94, 7.81), v2(5.06, 7.93)), "70 mm strip stays");
}

/// The rules of a cut beside openings: (a) inside one, no cut; (b) over its edge, the cut alone,
/// the opening untouched; (c) a notch at the slab's edge only where no opening is met; (d) a
/// sliver to an opening goes with the cut.
#[test]
fn a_cut_never_reshapes_an_opening_or_opens_it_to_the_edge() {
    let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)].map(|p| v2(p.0, p.1));
    let shaft = [(v2(2.0, 0.03), v2(4.0, 2.0))];
    let sq = |x: f64, y: f64| (v2(x - 0.06, y - 0.06), v2(x + 0.06, y + 0.06));
    // (a)
    let (lo, hi) = sq(3.0, 1.0);
    assert_eq!(within(&ring, &shaft, v2(3.0, 1.0), lo, hi), None);
    // (b)
    let (lo, hi) = sq(4.0, 1.0);
    assert_eq!(within(&ring, &shaft, v2(4.0, 1.0), lo, hi), Some((lo, hi)));
    // (c): beside the slab's edge and far from openings, a notch; meeting the shaft, no notch
    let (lo, hi) = sq(6.0, 0.05);
    assert_eq!(within(&ring, &shaft, v2(6.0, 0.05), lo, hi), Some((v2(lo.x, 0.0), hi)));
    let (lo, hi) = sq(4.03, 0.1);
    let (a, _) = within(&ring, &shaft, v2(4.03, 0.1), lo, hi).unwrap();
    assert!(a.y > 0.0, "{a:?}");
    // (d)
    let (lo, hi) = sq(4.1, 1.0);
    let (a, b) = within(&ring, &shaft, v2(4.1, 1.0), lo, hi).unwrap();
    assert_eq!((a, b), (v2(4.0, lo.y), hi), "the 40 mm sliver goes with the cut");
}

/// Beams right across a hall close its bays to each other: heads hung under the beams are fed
/// from under them.
#[test]
fn heads_under_beams_are_fed_from_under_the_beams() {
    use crate::{BeamJoin, BeamSpec, Just, MemberShape};
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 4.2).unwrap();
    house(&mut m, l, &[
        ((0.0, 0.0), (24.0, 0.0)), ((24.0, 0.0), (24.0, 8.0)),
        ((24.0, 8.0), (0.0, 8.0)), ((0.0, 8.0), (0.0, 0.0)),
    ]);
    let t = m.add_member_type("RC 300x800", &MemberShape::Rect { b: 0.3, h: 0.8 }, "Concrete").unwrap();
    for x in [6.0, 12.0, 18.0] {
        m.add_beam(&BeamSpec {
            top_level: None,
            level: l,
            member_type: t,
            a: (x, -0.2, 3.6),
            b: (x, 8.2, 3.6),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        })
        .unwrap();
    }
    let mut r = NetReq::new("Sprinkler", SystemKind::Sprinkler, l, RouteFrom::Riser { x: 1.0, y: 1.0 });
    for x in [3.0, 9.0, 15.0, 21.0] {
        let c = place(&mut m, "Sprinkler Head", "Pendent", l, (x, 4.0, 2.6), 0.0);
        r.to.push((c, "Inlet".to_string()));
    }
    let p = m.mep_plan_net(&r).unwrap();
    assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
    assert_eq!(p.metrics.clashes, 0);
    // a room is as low as its own beams; one along its wall does not count
    let room = |x0: f64, x1: f64| vec![(x0, 0.1), (x1, 0.1), (x1, 7.9), (x0, 7.9)];
    let low = m.mep_soffits(l, &[room(0.1, 5.9), room(5.0, 11.95)]).unwrap();
    assert!((low[0] - m.mep_underside(l).unwrap()).abs() < 1e-9, "{low:?}");
    assert!((low[1] - 3.2).abs() < 1e-6, "{low:?}");
    // the same beams carry the floor above and hang over the hall
    let [below, over] = m.mep_beams_at(l2).unwrap();
    assert!(over.is_empty() && below.len() == 3, "{below:?} {over:?}");
    assert!(below.iter().all(|b| (b.1 .0 - b.0 .0 - 0.3).abs() < 1e-6 && b.1 .1 - b.0 .1 > 8.0), "{below:?}");
    assert_eq!(m.mep_beams_at(l).unwrap(), [vec![], below]);
    // nothing is placed in a column
    m.add_column(&crate::ColumnSpec {
        level: l,
        top_level: Some(l2),
        member_type: t,
        structural: true,
        at: (3.0, 2.0),
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    let on = m.mep_columns_on(l).unwrap();
    assert!(on.len() == 1 && on[0].0 .0 < 2.86 && on[0].1 .0 > std::f64::consts::PI, "{on:?}");
    assert_eq!(m.mep_columns_on(l2).unwrap(), vec![]);
}

/// What the router keeps free is what the model builds: rectangular ducts lie flat on every level
/// straight, and nothing of one system lies in another.
#[test]
fn what_is_built_takes_the_place_the_router_booked() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_level("L2", 3.8).unwrap();
    house(&mut m, l, &[
        ((0.0, 0.0), (24.0, 0.0)), ((24.0, 0.0), (24.0, 12.0)),
        ((24.0, 12.0), (0.0, 12.0)), ((0.0, 12.0), (0.0, 0.0)),
    ]);
    let mut nets = vec![
        (NetReq::new("Supply air", SystemKind::SupplyAir, l, RouteFrom::Riser { x: 1.0, y: 6.0 }), 3.2),
        (NetReq::new("Extract air", SystemKind::ReturnAir, l, RouteFrom::Riser { x: 23.0, y: 6.0 }), 2.9),
        (NetReq::new("Sprinkler", SystemKind::Sprinkler, l, RouteFrom::Riser { x: 1.0, y: 1.0 }), 3.4),
    ];
    for i in 0..5 {
        for (n, y0) in [(0, 2.0), (1, 3.4), (2, 2.7)] {
            for y in [y0, y0 + 6.0] {
                let at = (3.0 + 4.0 * f64::from(i) + 0.7 * n as f64, y, 2.6);
                let (family, ty, port) = match n {
                    2 => ("Sprinkler Head", "Pendent", "Inlet"),
                    _ => ("Supply Diffuser", "600x600", "Air"),
                };
                let c = place(&mut m, family, ty, l, at, 0.0);
                if n < 2 {
                    m.mep_set_port_flow(c, port, Some(700.0)).unwrap();
                }
                nets[n].0.to.push((c, port.to_string()));
            }
        }
    }
    let reqs: Vec<NetReq> = nets
        .into_iter()
        .map(|(mut r, layer)| {
            r.rect = r.kind != SystemKind::Sprinkler;
            let flow = if r.rect { 7000.0 } else { 0.0 };
            r.part = Some(LayoutPart {
                layer,
                hops: vec![3.5, 3.2, 2.95],
                ceiling: 3.8,
                soffit: 3.8,
                riser: (flow, 700.0, 10),
                lowest: true,
                ..LayoutPart::default()
            });
            r
        })
        .collect();
    let (build, parts) = m.mep_plan_layout(&reqs, &[]).unwrap();
    let parts: Vec<RouteMetrics> = parts.into_iter().map(|p| p.unwrap()).collect();
    let lost: Vec<_> = parts.iter().flat_map(|p| p.why.iter().zip(&p.shut)).collect();
    m.mep_build(&build).unwrap();
    let mut seen = 0;
    for (run, p, s) in m.mep_network(None).unwrap().pieces {
        let ((w, h), (a, b)) = (s.shape.wh(), p.ends());
        let ddc_geom::mep::Piece::Straight { frame, .. } = p else { continue };
        if w > h + 1e-6 && (a.z - b.z).abs() < 1e-6 {
            assert!(frame.side.z.abs() < 1e-6, "run {run} stands on its edge: {a:?} {b:?}");
            seen += 1;
        }
    }
    assert!(seen > 10, "{seen}");
    let met = m.mep_crossings().unwrap();
    assert!(met.is_empty(), "{:?}", met.iter().map(|h| (h.a.clone(), h.b.clone(), h.at())).collect::<Vec<_>>());
    // ten grilles 0.7 m beside the other system's, under one slab: a few may find no straight length
    // left for a tee. No end is ever lost for another reason
    assert!(lost.iter().all(|l| *l.0 == ddc_geom::mep::route3d::Why::NoTee), "{lost:?}");
    assert!(lost.len() <= 4, "{lost:?}");
}

#[test]
fn undo_of_a_deleted_system_gives_its_circuits_their_network_back() {
    let (mut m, _, panel, sockets) = office();
    let sys = m.add_mep_system("Power", SystemKind::ColdWater).unwrap();
    let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![CircuitDevice { comp: sockets[0], connector: "Power".into(), load: None }]);
    c.system = Some(sys);
    m.add_circuit(&c).unwrap();
    m.delete_mep_system(sys).unwrap();
    assert_eq!(m.circuits(None).unwrap()[0].spec.system, None);
    m.undo().unwrap();
    assert_eq!(m.circuits(None).unwrap()[0].spec.system, Some(sys));
}
