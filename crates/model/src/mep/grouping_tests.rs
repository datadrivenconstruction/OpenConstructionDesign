// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Circuits that share a tray or conduit heat each other: the check judges each cable as it runs.

use ddc_geom::mep::{Domain, Section, Shape};

use super::autoroute_tests::{office, place};
use super::circuit::input;
use super::*;

/// What a report says of a circuit's cable: name, circuits together, current it carries, A.
type Seen = (String, u32, f64);

fn at(m: &Model, comp: i64) -> (String, (f64, f64, f64)) {
    let p = m.component_ports(Some(comp)).unwrap().into_iter().find(|p| matches!(p.domain, Domain::Conduit | Domain::CableTray)).unwrap();
    (p.name, p.at)
}

/// One circuit per socket, each in a conduit of its own that goes up from the panel, along the
/// shared way at 2.8 m to y 5 and then to its socket. `routed` false: stored without a network.
fn wire(m: &mut Model, panel: i64, sockets: &[i64], routed: bool) {
    wire_at(m, panel, sockets, routed, LOAD);
}

/// The load of a socket circuit here, W: some 10 A.
const LOAD: f64 = 2000.0;

fn wire_at(m: &mut Model, panel: i64, sockets: &[i64], routed: bool, load: f64) {
    let l = m.level_list().unwrap()[0].0;
    let sys = m.add_mep_system(&format!("Power {panel}"), SystemKind::Power).unwrap();
    let p = at(m, panel).1;
    for &s in sockets {
        let (name, q) = at(m, s);
        let pts = vec![p, (p.0, p.1, 2.8), (p.0, 5.0, 2.8), (q.0, 5.0, 2.8), (q.0, q.1, 2.8), q];
        let section = Section::new(Domain::Conduit, Shape::Round { d: 0.02 });
        m.add_mep_run(&RunSpec::new(sys, l, section, pts)).unwrap();
        let dev = CircuitDevice { comp: s, connector: name, load: Some(load) };
        let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![dev]);
        c.name = format!("S{s}");
        c.system = routed.then_some(sys);
        m.add_circuit(&c).unwrap();
    }
}

fn seen(m: &Model) -> Vec<Seen> {
    let mut out: Vec<Seen> = m
        .circuits(None)
        .unwrap()
        .iter()
        .map(|c| {
            let r = m.circuit_report(c).unwrap();
            let held = r.rules.iter().find(|f| f.rule == "EL-BRK-02").unwrap().limit;
            (r.name, r.grouped, held)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn wired(n: usize, routed: bool) -> Vec<Seen> {
    let (mut m, _l, panel, sockets) = office();
    wire(&mut m, panel, &sockets[..n], routed);
    seen(&m)
}

#[test]
fn a_circuit_alone_in_its_run_carries_what_it_did() {
    let alone = wired(1, true);
    assert_eq!(alone, wired(1, false));
    assert_eq!(alone[0].1, 1);
}

#[test]
fn every_circuit_more_in_the_run_takes_current_from_each() {
    let each: Vec<f64> = (1..=4)
        .map(|n| {
            let got = wired(n, true);
            assert!(got.iter().all(|c| c.1 == n as u32 && c.2 == got[0].2), "{n}: {got:?}");
            got[0].2
        })
        .collect();
    assert!(each.windows(2).all(|w| w[1] < w[0]), "{each:?}");
}

#[test]
fn runs_far_apart_do_not_count_each_other() {
    let (mut m, l, panel, sockets) = office();
    let far = place(&mut m, "Distribution Board", "400x600", l, (16.0, 0.1, 1.2), 0.0);
    wire(&mut m, panel, &sockets[..2], true);
    // the same two circuits again beside a board whose way up and along is metres away
    let p = at(&m, far).1;
    let sys = m.add_mep_system("Far", SystemKind::Power).unwrap();
    for &s in &sockets[8..10] {
        let (port, q) = at(&m, s);
        let pts = vec![p, (p.0, p.1, 2.8), (p.0, 7.0, 2.8), (q.0, 7.0, 2.8), (q.0, q.1, 2.8), q];
        let section = Section::new(Domain::Conduit, Shape::Round { d: 0.02 });
        m.add_mep_run(&RunSpec::new(sys, l, section, pts)).unwrap();
        let dev = CircuitDevice { comp: s, connector: port, load: Some(LOAD) };
        let mut c = CircuitSpec::new(far, CircuitKind::Power, vec![dev]);
        c.system = Some(sys);
        m.add_circuit(&c).unwrap();
    }
    let got = seen(&m);
    assert!(got.len() == 4 && got.iter().all(|c| c.1 == 2), "{got:?}");
}

#[test]
fn the_order_of_the_circuits_changes_nothing() {
    let (mut m, _l, panel, sockets) = office();
    let back: Vec<i64> = sockets[..3].iter().rev().copied().collect();
    wire(&mut m, panel, &back, true);
    assert_eq!(seen(&m), wired(3, true));
}

// PUE wire in pipe, 2.5 mm2: 27 A x 0.935 (30 C) x the model's ratio. At 2000 W a neighbour takes
// 10.2 of 16 A, 0.41 of its heat: 8 circuits make 3.86, ratio 0.653, 16 A; 9 make 4.27, 15 A.
#[test]
fn a_chosen_cable_stays_and_the_finding_names_the_size_it_needs() {
    for (n, amps, needs) in [(8, 16.0, None), (9, 15.0, Some(4.0))] {
        let (mut m, _l, panel, sockets) = office();
        wire(&mut m, panel, &sockets[..n], true);
        for c in m.circuits(Some(panel)).unwrap() {
            let r = m.circuit_report(&c).unwrap();
            assert_eq!((r.cable, r.grouped), (2.5, n as u32));
            assert_eq!(r.rules.iter().find(|f| f.rule == "EL-BRK-02").unwrap().limit, amps, "{n}");
            let found = r.issues.iter().find(|i| i.key() == "mep.circuit.shared");
            let section: Option<f64> = found.map(|i| i.args().iter().find(|a| a.0 == "section").unwrap().1.parse().unwrap());
            assert_eq!(section, needs, "{n}: {:?}", r.issues);
        }
    }
}

#[test]
fn planned_circuits_are_sized_for_the_runs_they_share() {
    let (mut m, l, panel, sockets) = office();
    let devs: Vec<_> = sockets.iter().map(|s| (*s, "Power".to_string())).collect();
    let plan = m.mep_plan_power(panel, &devs, l, 0).unwrap();
    m.mep_build(&plan.build).unwrap();
    let s = m.panel_schedule(panel).unwrap();
    assert!(s.rows.iter().all(|r| r.grouped > 1), "{:?}", s.rows);
    for r in &s.rows {
        assert!(r.rules.iter().all(|f| f.ok), "{} {:?}", r.cable, r.rules);
    }
}

#[test]
fn a_neighbour_counts_by_the_current_it_takes() {
    let held = |load: f64| {
        let (mut m, _l, panel, sockets) = office();
        wire_at(&mut m, panel, &sockets[..6], true, load);
        let got = seen(&m);
        assert!(got.iter().all(|c| c.1 == 6), "{got:?}");
        got[0].2
    };
    let (idle, busy, over) = (held(100.0), held(2000.0), held(3600.0));
    assert!(idle > busy && busy > over, "{idle} {busy} {over}");
    // a load nobody knows counts as the rating of the breaker
    assert!(held(0.0) <= over, "{}", held(0.0));
}

/// Thirty circuits of one board in one way, each with `load` W: group size and finding of each.
fn thirty(load: f64) -> Vec<(u32, Option<&'static str>)> {
    let (mut m, l, panel, _) = office();
    let sockets: Vec<i64> = (0..30).map(|k| place(&mut m, "Socket Outlet", "Single", l, (0.4 + 0.64 * f64::from(k), 9.9, 1.2), std::f64::consts::PI)).collect();
    wire_at(&mut m, panel, &sockets, true, load);
    m.circuits(None)
        .unwrap()
        .iter()
        .map(|c| {
            let r = m.circuit_report(c).unwrap();
            (r.grouped, r.issues.iter().map(CircuitIssue::key).find(|k| k.starts_with("mep.circuit.shared")))
        })
        .collect()
}

#[test]
fn a_big_group_is_judged_by_its_heat_and_not_by_its_number() {
    let light = thirty(100.0);
    assert!(light.iter().all(|c| *c == (30, None)), "{light:?}");
    let full = thirty(3600.0);
    assert!(full.iter().all(|c| c.0 == 30 && c.1.is_some()), "{full:?}");
}

// Left thin it stays hot and heats its neighbours: it goes to the largest section the table has.
#[test]
fn a_planned_circuit_no_section_holds_in_the_crowd_still_gets_thicker() {
    let (mut m, l, panel, _) = office();
    let sockets: Vec<i64> = (0..31).map(|k| place(&mut m, "Socket Outlet", "Single", l, (0.4 + 0.62 * f64::from(k), 9.9, 1.2), std::f64::consts::PI)).collect();
    wire_at(&mut m, panel, &sockets[..30], true, 3600.0);
    let p = at(&m, panel).1;
    let (port, q) = at(&m, sockets[30]);
    let pts = vec![p, (p.0, p.1, 2.8), (p.0, 5.0, 2.8), (q.0, 5.0, 2.8), (q.0, q.1, 2.8), q];
    let sys = m.circuits(Some(panel)).unwrap()[0].spec.system.unwrap();
    let section = Section::new(Domain::Conduit, Shape::Round { d: 0.02 });
    let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![CircuitDevice { comp: sockets[30], connector: port, load: Some(LOAD) }]);
    c.system = Some(sys);
    let (rules, standard) = (m.cable_rules().unwrap(), m.elec_standard().unwrap());
    let carries = |c: &CircuitSpec, s: f64| rules.derated(&input(standard, &CircuitSpec { cable: s, ..c.clone() }, 0.0, 0.0, None)).ok();
    let usable: Vec<f64> = rules.sections.iter().copied().filter(|s| carries(&c, *s).is_some()).collect();
    let [.., second, top] = usable[..] else { panic!("{usable:?}") };
    // a breaker the second largest section holds alone, so the largest is not needed without neighbours
    let alone = carries(&c, second).unwrap();
    c.breaker = rules.breakers.iter().copied().rfind(|b| *b <= alone).unwrap();
    let mut build = MepBuild { runs: vec![(SysRef::Id(sys), RunSpec::new(sys, l, section, pts))], circuits: vec![(Some(SysRef::Id(sys)), c)], ..MepBuild::default() };
    m.size_planned(&mut build).unwrap();
    assert_eq!(build.circuits[0].1.cable, top);
}

#[test]
fn a_board_planned_into_a_shared_way_counts_the_circuits_that_stand() {
    let (mut m, l, panel, sockets) = office();
    wire(&mut m, panel, &sockets[..8], true);
    let p = at(&m, panel).1;
    let (port, q) = at(&m, sockets[8]);
    let pts = vec![p, (p.0, p.1, 2.8), (p.0, 5.0, 2.8), (q.0, 5.0, 2.8), (q.0, q.1, 2.8), q];
    let sys = m.circuits(Some(panel)).unwrap()[0].spec.system.unwrap();
    let section = Section::new(Domain::Conduit, Shape::Round { d: 0.02 });
    let mut c = CircuitSpec::new(panel, CircuitKind::Power, vec![CircuitDevice { comp: sockets[8], connector: port, load: Some(LOAD) }]);
    c.system = Some(sys);
    let mut build = MepBuild { runs: vec![(SysRef::Id(sys), RunSpec::new(sys, l, section, pts))], circuits: vec![(Some(SysRef::Id(sys)), c)], ..MepBuild::default() };
    let before = m.circuits(None).unwrap();
    m.size_planned(&mut build).unwrap();
    assert!(build.circuits[0].1.cable > 2.5, "{}", build.circuits[0].1.cable);
    assert_eq!(m.circuits(None).unwrap(), before);
}

#[test]
fn ten_thousand_circuits_of_a_board_share_one_tree() {
    let (mut m, _l, panel, sockets) = office();
    wire(&mut m, panel, &sockets[..1], true);
    let mut c = m.circuits(Some(panel)).unwrap()[0].spec.clone();
    (c.number, c.devices) = (0, vec![]);
    for _ in 1..10_000 {
        m.add_circuit(&c).unwrap();
    }
    let before = super::grouping::TREES.get();
    m.circuit_groups().unwrap();
    assert_eq!(super::grouping::TREES.get() - before, 1);
}
