// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::autoroute_tests::office;
use super::*;


fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn conduit(s: i64, l: i64, pts: Vec<(f64, f64, f64)>) -> RunSpec {
    RunSpec::new(s, l, Section::new(Domain::Conduit, Shape::Round { d: 0.02 }), pts)
}

fn key(m: &Model, run: i64) -> Vec<(f64, f64, f64)> {
    m.mep_run(run).unwrap().points
}

fn refusal(key: &str) -> String {
    Error::Invalid(key.into()).to_string()
}

#[test]
fn the_end_leg_turns_in_plan_and_keeps_its_length_and_rise() {
    let s = conduit(1, 1, vec![(0.0, 0.0, 3.0), (3.0, 0.0, 3.5)]);
    assert!(close(end_heading(&s, false).unwrap(), 0.0));
    let t = with_end_heading(&s, std::f64::consts::FRAC_PI_2, false).unwrap();
    let e = t.points[1];
    assert!(e.0.abs() < 1e-9 && close(e.1, 3.0) && close(e.2, 3.5), "{e:?}");
    let v = conduit(1, 1, vec![(0.0, 0.0, 0.0), (0.0, 0.0, 3.0)]);
    assert!(end_heading(&v, false).is_none());
    assert_eq!(
        with_end_heading(&v, 1.0, false).unwrap_err().to_string(),
        refusal("mep.err.angle_vertical")
    );
}

#[test]
fn a_stretched_end_moves_the_joined_run_and_is_one_undo_step() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let p = m.add_mep_system("P", SystemKind::Power).unwrap();
    let main = m.add_mep_run(&conduit(p, l, vec![(0.0, 0.0, 3.0), (4.0, 0.0, 3.0)])).unwrap();
    let br = m.add_mep_run(&conduit(p, l, vec![(4.0, 0.0, 3.0), (4.0, 3.0, 3.0)])).unwrap();
    let (a, b) = (key(&m, main), key(&m, br));
    m.mep_stretch_end(main, false, 2.0).unwrap();
    assert!(close(run_axis_length(&m.mep_run(main).unwrap()), 6.0));
    assert_eq!(key(&m, br)[0], (6.0, 0.0, 3.0), "the joined run follows the end");
    assert_eq!(key(&m, br)[1], (4.0, 3.0, 3.0), "its far end stays");
    m.undo().unwrap();
    assert_eq!((key(&m, main), key(&m, br)), (a, b));
    // the first end shortens: the run keeps its other end
    m.mep_stretch_end(main, true, -1.5).unwrap();
    assert_eq!(key(&m, main), vec![(1.5, 0.0, 3.0), (4.0, 0.0, 3.0)]);
    // a drag past the other end is refused and nothing is written
    let now = key(&m, main);
    assert!(m.mep_stretch_end(main, true, -5.0).is_err());
    assert_eq!(key(&m, main), now);
}

#[test]
fn a_heading_edit_turns_the_end_and_a_device_end_refuses_with_its_reason() {
    let (mut m, l, panel, _) = office();
    let port = m
        .component_ports(Some(panel))
        .unwrap()
        .into_iter()
        .find(|w| matches!(w.domain, Domain::Conduit | Domain::CableTray))
        .expect("a power connector");
    let p = m.add_mep_system("P", SystemKind::Power).unwrap();
    let a = port.at;
    let free = m
        .add_mep_run(&conduit(p, l, vec![(a.0, a.1 + 1.0, a.2), (a.0, a.1 + 3.0, a.2)]))
        .unwrap();
    m.mep_set_heading(free, 0.0).unwrap();
    assert_eq!(key(&m, free)[1], (a.0 + 2.0, a.1 + 1.0, a.2));
    // a run whose last end sits on the device connector cannot turn that end
    let on = m.add_mep_run(&conduit(p, l, vec![(a.0, a.1 + 3.0, a.2 + 1.0), a])).unwrap();
    let before = key(&m, on);
    let e = m.mep_set_heading(on, 1.0).unwrap_err();
    assert_eq!(e.to_string(), refusal("mep.err.follow_device"));
    assert_eq!(key(&m, on), before);
}

#[test]
fn a_cable_piece_stays_on_the_connector_when_the_device_moves() {
    let (mut m, _l, panel, _) = office();
    let port = m
        .component_ports(Some(panel))
        .unwrap()
        .into_iter()
        .find(|w| matches!(w.domain, Domain::Conduit | Domain::CableTray))
        .expect("a power connector");
    let a = port.at;
    let far = (a.0 + 2.0, a.1 + 2.0, a.2);
    let text = points_text(&[far, a]);
    m.sql()
        .execute("INSERT INTO elec_cable(circuit,level,points) VALUES (7,1,?1)", params![text])
        .unwrap();
    let read = |m: &Model| -> Vec<(f64, f64, f64)> {
        let t: String = m
            .sql()
            .query_row("SELECT points FROM elec_cable WHERE circuit=7", [], |r| r.get(0))
            .unwrap();
        parse_points(&t).unwrap()
    };
    let mut s = m.component(panel).unwrap();
    s.at.2 += 0.2;
    m.mep_update_device(panel, &s).unwrap();
    let now = m
        .component_ports(Some(panel))
        .unwrap()
        .into_iter()
        .find(|w| w.name == port.name)
        .unwrap()
        .at;
    assert!((now.2 - a.2).abs() > 0.1, "the connector moved");
    let t = read(&m);
    assert_eq!(t[0], far, "the far end of the cable stays");
    assert_eq!(t[1], now, "the cable end follows the connector");
    m.undo().unwrap();
    assert_eq!(read(&m), parse_points(&text).unwrap(), "device and cable come back in one step");
}

#[test]
fn a_cable_on_the_connector_is_not_passed_by_in_a_plan() {
    let moved = |follow_all: bool| {
        let (mut m, _, panel, _) = office();
        let port = m
            .component_ports(Some(panel))
            .unwrap()
            .into_iter()
            .find(|w| matches!(w.domain, Domain::Conduit | Domain::CableTray))
            .expect("a power connector");
        let a = port.at;
        let text = points_text(&[(a.0 + 2.0, a.1 + 2.0, a.2), a]);
        m.sql()
            .execute("INSERT INTO elec_cable(circuit,level,points) VALUES (7,1,?1)", params![text])
            .unwrap();
        super::follow::FOLLOW_ALL.with(|f| f.set(follow_all));
        let before = super::follow::PASSED_BY.with(std::cell::Cell::get);
        let held = m.mep_runs(None).unwrap();
        let (_, torn) = with_deferred_follow(|| {
            with_held_runs(held, || {
                let mut s = m.component(panel).unwrap();
                s.at.2 += 0.2;
                m.mep_update_device(panel, &s).unwrap()
            })
        });
        super::follow::FOLLOW_ALL.with(|f| f.set(false));
        let passed = super::follow::PASSED_BY.with(std::cell::Cell::get) - before;
        let q = "SELECT points FROM elec_cable WHERE circuit=7";
        let route = parse_points(&m.sql().query_row(q, [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        let end = m.component_ports(Some(panel)).unwrap().into_iter().find(|w| w.name == port.name).unwrap().at;
        (route, end, m.torn_runs(&torn).unwrap(), passed)
    };
    let (fast, slow) = (moved(false), moved(true));
    assert_eq!(fast.3, 0, "a connector with a cable was passed by");
    assert_eq!((&fast.0, &fast.2), (&slow.0, &slow.2), "the same route, so the same length");
    let gap = (fast.0[1].0 - fast.1.0).hypot(fast.0[1].1 - fast.1.1).hypot(fast.0[1].2 - fast.1.2);
    assert!(gap < PORT_TOL, "the cable ends on the moved connector: {:?} {:?}", fast.0, fast.1);
}
