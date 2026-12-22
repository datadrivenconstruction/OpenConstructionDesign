// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Devices whose type, size or definition changes, and units put into a run and taken out again.
use super::autoroute_tests::office;
use super::*;
use crate::{CompSpec, ParamValue};

type P3 = (f64, f64, f64);

fn near(a: P3, b: P3) -> bool {
    (v3(a.0, a.1, a.2) - v3(b.0, b.1, b.2)).len() < 1e-6
}

/// One cold water pipe of steel DN `dn`.
fn line(dn: u32, pts: Vec<P3>) -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let run = m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, dn, pts).unwrap()).unwrap();
    (m, l, cw, run)
}

fn valve(l: i64, at: P3) -> DeviceSpec {
    let mut place = CompSpec::at(l, 0, at.0, at.1);
    // the axis of the DN100 valve lies 50 mm above its insertion point
    place.at.2 = at.2 - 0.05;
    DeviceSpec { family: "Linear Valve".into(), ty: "DN100".into(), place, system: None, flow: None }
}

/// The valve in the middle of a 10 m pipe at height 3 m.
fn valve_in_line() -> (Model, i64, i64) {
    let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    let comp = m.mep_place(&valve(l, (5.0, 0.0, 3.0))).unwrap().comp;
    (m, cw, comp)
}

fn ports(m: &Model, comp: i64) -> Vec<P3> {
    m.component_ports(Some(comp)).unwrap().into_iter().map(|p| p.at).collect()
}

fn ends(m: &Model) -> Vec<P3> {
    let runs = m.mep_runs(None).unwrap();
    runs.iter()
        .flat_map(|r| {
            let p = m.mep_run(*r).unwrap().points;
            [p[0], p[p.len() - 1]]
        })
        .collect()
}

/// Every connector of `comp` has the end of exactly one run on it.
fn joined(m: &Model, comp: i64) -> bool {
    let e = ends(m);
    ports(m, comp).iter().all(|p| e.iter().filter(|q| near(**q, *p)).count() == 1)
}

fn type_id(m: &Model, comp: i64, name: &str) -> i64 {
    let t = m.component(comp).unwrap().ctype;
    let fam: i64 = m.sql().query_row("SELECT family FROM comp_type WHERE id=?1", [t], |r| r.get(0)).unwrap();
    m.comp_type_id(fam, name).unwrap().unwrap()
}

fn torn(m: &Model, system: i64) -> Vec<MepIssue> {
    let mut all = m.mep_check(system).unwrap().issues;
    all.retain(|i| {
        matches!(
            i,
            MepIssue::Network { .. }
                | MepIssue::Broken { .. }
                | MepIssue::NotConnected { .. }
                | MepIssue::WrongSystem { .. }
                | MepIssue::PortApproach { .. }
                | MepIssue::PortSize { .. }
        )
    });
    all
}

fn transitions(m: &Model, system: i64) -> usize {
    m.mep_network(Some(system)).unwrap().count(FittingKind::Transition)
}

#[test]
fn a_valve_put_on_a_pipe_splits_it_and_joins_both_ends() {
    let (mut m, l, cw, run) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    let was = m.mep_run(run).unwrap();
    let ops = m.op_top().unwrap();
    let placed = m.mep_place(&valve(l, (5.0, 0.0, 3.0))).unwrap();
    assert_eq!(m.op_top().unwrap(), ops + 1, "one undo step");
    assert_eq!(m.mep_runs(Some(cw)).unwrap().len(), 2);
    assert_eq!(placed.linked.len(), 2, "{:?}", placed.linked);
    assert!(joined(&m, placed.comp), "{:?} {:?}", ports(&m, placed.comp), ends(&m));
    assert_eq!(m.mep_port_links(Some(cw)).unwrap().len(), 2);
    assert_eq!(torn(&m, cw), vec![]);
    assert_eq!(m.mep_network(Some(cw)).unwrap().open_ends.len(), 2, "only the ends of the line");
    m.undo().unwrap();
    assert_eq!(m.mep_runs(Some(cw)).unwrap(), vec![run]);
    assert_eq!(m.mep_run(run).unwrap(), was);
    assert!(m.components(None).unwrap().is_empty());
}

#[test]
fn a_valve_turns_onto_a_pipe_along_y_and_onto_a_riser() {
    for pts in [vec![(0.0, 0.0, 3.0), (0.0, 8.0, 3.0)], vec![(0.0, 0.0, 0.0), (0.0, 0.0, 6.0)]] {
        let mid = ((pts[0].0 + pts[1].0) / 2.0, (pts[0].1 + pts[1].1) / 2.0, (pts[0].2 + pts[1].2) / 2.0);
        let (mut m, l, cw, _) = line(100, pts.clone());
        let comp = m.mep_place(&valve(l, mid)).unwrap().comp;
        assert_eq!(m.mep_runs(None).unwrap().len(), 2, "{pts:?}");
        assert!(joined(&m, comp), "{pts:?}: {:?} {:?}", ports(&m, comp), ends(&m));
        assert_eq!(torn(&m, cw), vec![]);
    }
}

#[test]
fn a_valve_on_a_smaller_pipe_gets_a_reducer_on_each_side() {
    let (mut m, l, cw, _) = line(50, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    let comp = m.mep_place(&valve(l, (5.0, 0.0, 3.0))).unwrap().comp;
    assert_eq!(transitions(&m, cw), 2);
    assert!(joined(&m, comp));
    assert_eq!(torn(&m, cw), vec![]);
}

#[test]
fn a_device_beside_a_pipe_or_of_another_service_leaves_the_pipe_whole() {
    let (mut m, l, cw, run) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    m.mep_place(&valve(l, (5.0, 1.0, 3.0))).unwrap();
    assert_eq!(m.mep_runs(Some(cw)).unwrap(), vec![run]);
    let hw = m.add_mep_system("H", SystemKind::Heating).unwrap();
    let hot = [(0.0, 5.0, 3.0), (10.0, 5.0, 3.0)].to_vec();
    let hot = m.add_mep_run(&RunSpec::pipe(hw, l, PipeMaterial::Steel, 100, hot).unwrap()).unwrap();
    m.mep_place(&valve(l, (5.0, 5.0, 3.0))).unwrap();
    assert_eq!(m.mep_runs(Some(hw)).unwrap(), vec![hot]);
}

#[test]
fn a_valve_taken_out_lets_the_two_ends_meet() {
    let (mut m, cw, comp) = valve_in_line();
    let before = ends(&m);
    let ops = m.op_top().unwrap();
    m.delete_component(comp).unwrap();
    assert_eq!(m.op_top().unwrap(), ops + 1, "one undo step");
    let net = m.mep_network(Some(cw)).unwrap();
    assert_eq!(net.open_ends.len(), 2, "only the ends of the line: {:?}", net.open_ends);
    assert_eq!(net.parts(), 1);
    assert_eq!(ends(&m).iter().filter(|e| near(**e, (5.0, 0.0, 3.0))).count(), 2);
    m.undo().unwrap();
    assert_eq!(ends(&m), before);
    assert!(joined(&m, comp));
}

#[test]
fn a_larger_type_keeps_both_pipes_joined_with_reducers() {
    let (mut m, cw, comp) = valve_in_line();
    let (e0, p0) = (ends(&m), ports(&m, comp));
    let big = type_id(&m, comp, "DN200");
    let ops = m.op_top().unwrap();
    m.set_components_type(&[comp], big).unwrap();
    assert_eq!(m.op_top().unwrap(), ops + 1, "one undo step");
    let p = ports(&m, comp);
    assert!((v3(p[1].0, p[1].1, p[1].2) - v3(p[0].0, p[0].1, p[0].2)).len() > 0.39, "{p:?}");
    assert!(joined(&m, comp), "{p:?} {:?}", ends(&m));
    assert!(ends(&m).iter().all(|e| (e.2 - 3.0).abs() < 1e-6), "the pipes stay level: {:?}", ends(&m));
    assert_eq!(transitions(&m, cw), 2);
    assert_eq!(torn(&m, cw), vec![]);
    m.undo().unwrap();
    assert_eq!((ends(&m), ports(&m, comp)), (e0, p0));
}

#[test]
fn the_reducers_of_a_unit_go_with_it() {
    let (mut m, cw, comp) = valve_in_line();
    let big = type_id(&m, comp, "DN200");
    m.set_components_type(&[comp], big).unwrap();
    assert_eq!(transitions(&m, cw), 2);
    m.delete_component(comp).unwrap();
    assert_eq!(transitions(&m, cw), 0);
    assert_eq!(m.mep_network(Some(cw)).unwrap().open_ends.len(), 2);
}

#[test]
fn a_size_without_room_for_a_reducer_is_a_warning() {
    let (mut m, cw, comp) = valve_in_line();
    let l = m.component(comp).unwrap().level;
    let branch = vec![(4.6, 0.0, 3.0), (4.6, 3.0, 3.0)];
    m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, 25, branch).unwrap()).unwrap();
    let big = type_id(&m, comp, "DN200");
    crate::take_follow_problems();
    m.set_components_type(&[comp], big).unwrap();
    let said = crate::take_follow_problems();
    assert!(
        said.iter().any(|(s, i)| *s == cw && matches!(i, MepIssue::PortSize { comp: c, .. } if *c == comp)),
        "{said:?}"
    );
    assert!(joined(&m, comp), "the pipe stays on the connector");
    assert!(torn(&m, cw).iter().any(|i| matches!(i, MepIssue::PortSize { .. })), "and in the check");
}

#[test]
fn edited_type_values_take_the_pipes_along_for_every_instance() {
    let (mut m, cw, a) = valve_in_line();
    let l = m.component(a).unwrap().level;
    let b = m.mep_place(&valve(l, (2.0, 0.0, 3.0))).unwrap().comp;
    let before = ends(&m);
    let t = m.component(a).unwrap().ctype;
    let mut vals = m.comp_type_values(t).unwrap();
    vals.retain(|v| v.0 != "Length");
    vals.push(("Length".into(), ParamValue::Num(0.5)));
    m.set_comp_type_values(t, &vals).unwrap();
    assert!(joined(&m, a) && joined(&m, b), "{:?}", ends(&m));
    assert_eq!(torn(&m, cw), vec![]);
    m.undo().unwrap();
    assert_eq!(ends(&m), before);
}

#[test]
fn a_type_changed_while_derived_tables_are_held_keeps_the_pipes() {
    let (mut m, cw, comp) = valve_in_line();
    let before = ends(&m);
    let big = type_id(&m, comp, "DN200");
    m.step(|m| m.with_derived_held(|m| m.set_components_type(&[comp], big))).unwrap();
    assert!(joined(&m, comp), "{:?} {:?}", ports(&m, comp), ends(&m));
    assert_eq!(torn(&m, cw), vec![]);
    m.undo().unwrap();
    assert_eq!(ends(&m), before);
}

const FILTER: &str = "family Strainer\ncategory plumbing\nparam L length type 400mm\n\
    extrude Body rect(-L / 2, -50mm, L / 2, 50mm) z(-50mm, 50mm)\n\
    connector A pipe cold_water at(-L / 2, 0, 0) dir(-1, 0, 0) size(100mm)\n\
    connector B pipe cold_water at(L / 2, 0, 0) dir(1, 0, 0) size(100mm)\ntype \"S\" L=400mm\n";

/// The strainer between two pipes, both linked to it.
fn strainer() -> (Model, i64, i64, i64) {
    let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (4.8, 0.0, 3.0)]);
    let far = vec![(5.2, 0.0, 3.0), (10.0, 0.0, 3.0)];
    m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, 100, far).unwrap()).unwrap();
    let fam = m.load_family(FILTER).unwrap();
    let mut s = CompSpec::at(l, m.comp_types(fam).unwrap()[0].0, 5.0, 0.0);
    s.at.2 = 3.0;
    let comp = m.add_component(&s).unwrap();
    for c in ["A", "B"] {
        m.mep_attach(comp, c, Some(cw)).unwrap();
    }
    (m, cw, fam, comp)
}

#[test]
fn an_edited_definition_takes_the_pipes_and_their_links_along() {
    let (mut m, cw, fam, comp) = strainer();
    assert!(joined(&m, comp));
    let before = ends(&m);
    let def = FILTER.replace("connector A ", "connector In ").replace("connector B ", "connector Out ").replace(
        "at(L / 2, 0, 0) dir(1",
        "at(L / 2 + 100mm, 0, 0) dir(1",
    );
    m.reload_family(fam, &def).unwrap();
    assert!(joined(&m, comp), "{:?} {:?}", ports(&m, comp), ends(&m));
    let names: Vec<String> = m.mep_port_links(Some(cw)).unwrap().into_iter().map(|l| l.connector).collect();
    assert_eq!(names, ["In", "Out"]);
    m.undo().unwrap();
    assert_eq!(ends(&m), before);
    assert_eq!(m.mep_port_links(Some(cw)).unwrap()[0].connector, "A");
}

#[test]
fn a_connector_lost_under_a_pipe_refuses_and_a_dangling_link_is_a_finding() {
    let (mut m, cw, fam, comp) = strainer();
    let before = ends(&m);
    let def: String = FILTER.lines().filter(|l| !l.starts_with("connector B")).map(|l| format!("{l}\n")).collect();
    let e = m.reload_family(fam, &def).unwrap_err();
    assert_eq!(e.to_string(), Error::Invalid("mep.err.follow_port_lost".into()).to_string());
    assert_eq!(ends(&m), before);
    m.sql()
        .execute("INSERT INTO mep_port(comp,connector,system) VALUES (?1,'Gone',?2)", params![comp, cw])
        .unwrap();
    let lost = |i: &MepIssue| matches!(i, MepIssue::NotConnected { connector, .. } if connector == "Gone");
    assert!(torn(&m, cw).iter().any(lost));
}

#[test]
fn a_feeder_takes_the_new_size_of_its_connector() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let sec = Section::new(Domain::Duct, Shape::Round { d: 0.4 });
    m.add_mep_run(&RunSpec::new(sa, l, sec, vec![(0.0, 0.0, 3.5), (8.0, 0.0, 3.5)])).unwrap();
    let mut place = CompSpec::at(l, 0, 3.0, 2.0);
    place.at.2 = 2.7;
    let d = DeviceSpec {
        family: "Supply Diffuser".into(),
        ty: "600x600".into(),
        place,
        system: Some(sa),
        flow: None,
    };
    let p = m.mep_place(&d).unwrap();
    let was = m.mep_run(p.runs[0]).unwrap();
    let t = m.component(p.comp).unwrap().ctype;
    let mut vals = m.comp_type_values(t).unwrap();
    vals.retain(|v| v.0 != "NeckD");
    vals.push(("NeckD".into(), ParamValue::Num(0.2)));
    m.set_comp_type_values(t, &vals).unwrap();
    let (w, h) = m.mep_run(p.runs[0]).unwrap().section.shape.wh();
    assert!((w - 0.2).abs() < 1e-9 && (h - 0.2).abs() < 1e-9, "{w} x {h}");
    assert!(joined(&m, p.comp));
    m.undo().unwrap();
    assert_eq!(m.mep_run(p.runs[0]).unwrap(), was);
}

#[test]
fn a_cable_follows_the_connector_when_the_device_type_changes() {
    let (mut m, _, panel, _) = office();
    let port = |m: &Model| ports(m, panel)[0];
    let a = port(&m);
    let far = (a.0 + 2.0, a.1 + 2.0, a.2);
    let text = points_text(&[far, a]);
    m.sql()
        .execute("INSERT INTO elec_cable(circuit,level,points) VALUES (7,1,?1)", params![text])
        .unwrap();
    let read = |m: &Model| -> Vec<P3> {
        let q = "SELECT points FROM elec_cable WHERE circuit=7";
        let t: String = m.sql().query_row(q, [], |r| r.get(0)).unwrap();
        parse_points(&t).unwrap()
    };
    let big = type_id(&m, panel, "600x800");
    m.set_components_type(&[panel], big).unwrap();
    let b = port(&m);
    assert!((b.2 - a.2 - 0.2).abs() < 1e-6, "the connector rose with the height: {a:?} {b:?}");
    assert_eq!(read(&m)[0], far, "the far end of the cable stays");
    assert!(near(read(&m)[1], b), "{:?} {b:?}", read(&m));
    m.undo().unwrap();
    assert_eq!(read(&m), parse_points(&text).unwrap(), "device and cable come back in one step");
}
