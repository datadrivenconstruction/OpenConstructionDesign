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

/// Both ends of every pipe of the valve line stay on one side of the unit at x = 5.
fn sides_kept(m: &Model) -> bool {
    m.mep_runs(None).unwrap().iter().all(|r| {
        let p = m.mep_run(*r).unwrap().points;
        (p[0].0 - 5.0) * (p[1].0 - 5.0) > 0.0
    })
}

#[test]
fn a_valve_turned_end_for_end_keeps_each_pipe_on_its_side() {
    let (mut m, cw, comp) = valve_in_line();
    let before = ends(&m);
    let mut s = m.component(comp).unwrap();
    s.rotation += std::f64::consts::PI;
    m.mep_update_device(comp, &s).unwrap();
    assert!(joined(&m, comp) && sides_kept(&m), "{:?} {:?}", ports(&m, comp), ends(&m));
    assert_eq!(torn(&m, cw), vec![]);
    m.undo().unwrap();
    assert_eq!(ends(&m), before);
}

#[test]
fn a_mirrored_valve_keeps_each_pipe_on_its_side() {
    let (mut m, cw, comp) = valve_in_line();
    m.mirror_elements(&[crate::Target::Component(comp)], (5.0, -1.0), (5.0, 1.0), false).unwrap();
    assert!(joined(&m, comp) && sides_kept(&m), "{:?} {:?}", ports(&m, comp), ends(&m));
    assert_eq!(torn(&m, cw), vec![]);
}

#[test]
fn a_valve_moved_past_the_far_end_of_its_pipe_is_refused() {
    let (mut m, _, comp) = valve_in_line();
    let before = ends(&m);
    let mut s = m.component(comp).unwrap();
    s.at.0 = -5.0;
    let e = m.mep_update_device(comp, &s).unwrap_err();
    assert_eq!(e.to_string(), Error::Invalid("mep.err.follow_blocked".into()).to_string());
    assert_eq!(ends(&m), before);
}

#[test]
fn two_units_that_do_not_fit_are_both_reported() {
    let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (0.12, 0.0, 3.0)]);
    let short = vec![(0.0, 5.0, 3.0), (0.12, 5.0, 3.0)];
    m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, 100, short).unwrap()).unwrap();
    let fam = m.load_library_family("Linear Valve").unwrap();
    let t = m.comp_type_id(fam, "DN100").unwrap().unwrap();
    let ids: Vec<i64> = [0.0, 5.0]
        .iter()
        .map(|&y| {
            let mut s = CompSpec::at(l, t, 0.06, y);
            s.at.2 = 2.95;
            m.add_component(&s).unwrap()
        })
        .collect();
    crate::take_follow_problems();
    m.mep_seat_inline(&ids).unwrap();
    let said = crate::take_follow_problems();
    for c in ids {
        assert!(said.iter().any(|(_, i)| i.comp() == Some(c)), "{c}: {said:?}");
    }
}

#[test]
fn a_type_edit_among_ten_thousand_runs_reads_them_a_few_times_only() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let mut first = None;
    for k in 0..20 {
        let y = f64::from(k);
        let pts = vec![(0.0, y, 3.0), (10.0, y, 3.0)];
        let run = m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, 100, pts).unwrap()).unwrap();
        let comp = m.mep_place(&valve(l, (5.0, y, 3.0))).unwrap().comp;
        first.get_or_insert((run, comp));
    }
    let (run, comp) = first.unwrap();
    let other = m.add_mep_system("Far", SystemKind::ColdWater).unwrap();
    m.sql()
        .execute(
            "WITH RECURSIVE n(k) AS (SELECT 1 UNION ALL SELECT k+1 FROM n WHERE k<10000) \
             INSERT INTO mep_run(system,level,domain,shape,w,h,wall,insulation,lining,material,dn,bend,slope,points,cap0,cap1,roll) \
             SELECT ?1,level,domain,shape,w,h,wall,insulation,lining,material,dn,bend,slope,?2,cap0,cap1,roll \
             FROM mep_run, n WHERE mep_run.id=?3",
            params![other, points_text(&[(0.0, 1000.0, 3.0), (1.0, 1000.0, 3.0)]), run],
        )
        .unwrap();
    let t = m.component(comp).unwrap().ctype;
    let mut vals = m.comp_type_values(t).unwrap();
    vals.retain(|v| v.0 != "Length");
    vals.push(("Length".into(), ParamValue::Num(0.5)));
    super::RUN_READS.with(|c| c.set(0));
    m.set_comp_type_values(t, &vals).unwrap();
    let reads = super::RUN_READS.with(std::cell::Cell::get);
    assert!(reads < 80_000, "{reads} reads of 10 040 runs");
    assert!(joined(&m, comp));
}

#[test]
fn a_retype_tells_its_count_and_stops_on_cancel() {
    let (mut m, _, comp) = valve_in_line();
    let before = ends(&m);
    let big = type_id(&m, comp, "DN200");
    let tok = ddc_geom::cancel::Token::new();
    tok.cancel();
    let r = ddc_geom::cancel::scope(&tok, || m.set_components_type(&[comp], big));
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert_eq!(ends(&m), before);
    let heard = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let h = heard.clone();
    let tick: crate::TickFn = std::sync::Arc::new(move |kind, _, _| {
        if kind == "follow" {
            h.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    crate::with_ticks(tick, || m.set_components_type(&[comp], big)).unwrap();
    assert!(heard.load(std::sync::atomic::Ordering::Relaxed));
}

/// A pump on feet: its connectors sit 300 mm above its base.
const PUMP: &str = "family Footed Pump\ncategory equipment\nifc IfcPump CIRCULATOR\nparam L length type 400mm\n\
    extrude Body rect(-L / 2, -100mm, L / 2, 100mm) z(0mm, 400mm)\n\
    connector Inlet pipe cold_water at(-L / 2, 0, 300mm) dir(-1, 0, 0) size(100mm)\n\
    connector Outlet pipe cold_water at(L / 2, 0, 300mm) dir(1, 0, 0) size(100mm)\ntype \"P\" L=400mm\n";

const SUPPLY: &str = "family Water Supply\ncategory equipment\nparam Source number type 1\nparam W length type 200mm\n\
    extrude Body rect(0mm, -W / 2, W, W / 2) z(-W / 2, W / 2)\n\
    connector Out pipe cold_water at(0, 0, 0) dir(-1, 0, 0) size(100mm)\ntype \"S\" W=200mm\n";

fn of_family(m: &mut Model, def: &str, l: i64, at: P3) -> CompSpec {
    let fam = m.load_family(def).unwrap();
    let mut s = CompSpec::at(l, m.comp_types(fam).unwrap()[0].0, at.0, at.1);
    s.at.2 = at.2;
    s
}

fn said_key(said: &[(i64, MepIssue)], key: &str) -> bool {
    said.iter().any(|(_, i)| i.key() == key)
}

#[test]
fn a_standing_pump_is_not_lifted_to_a_high_pipe_and_a_low_cut_is_named() {
    let (mut m, l, _, run) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    let s = of_family(&mut m, PUMP, l, (5.0, 0.0, 0.0));
    m.mep_add_component(&s, true).unwrap();
    assert_eq!(m.mep_runs(None).unwrap(), vec![run], "the ceiling pipe stays whole");

    let (mut m, l, _, _) = line(100, vec![(0.0, 0.0, 0.5), (10.0, 0.0, 0.5)]);
    let s = of_family(&mut m, PUMP, l, (5.0, 0.0, 0.0));
    crate::take_follow_problems();
    m.mep_add_component(&s, true).unwrap();
    assert_eq!(m.mep_runs(None).unwrap().len(), 2);
    let said = crate::take_follow_problems();
    assert!(said_key(&said, "mep.issue.run_cut"), "{said:?}");
    assert!(said_key(&said, "mep.issue.flow_check"), "no source, so no direction: {said:?}");
}

#[test]
fn a_pump_turns_with_the_flow_from_the_source() {
    let (mut m, l, _, _) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    // the source sits at x = 10: the water runs towards x = 0
    let s = of_family(&mut m, SUPPLY, l, (10.0, 0.0, 3.0));
    m.add_component(&s).unwrap();
    let s = of_family(&mut m, PUMP, l, (5.0, 0.0, 2.7));
    let pump = m.mep_add_component(&s, false).unwrap();
    let ports = m.component_ports(Some(pump)).unwrap();
    let x = |n: &str| ports.iter().find(|p| p.name == n).unwrap().at.0;
    assert!(x("Inlet") > x("Outlet"), "{ports:?}");
    assert!(joined(&m, pump));
}

#[test]
fn a_gap_that_cannot_be_closed_is_named() {
    let (mut m, _, comp) = valve_in_line();
    m.sql()
        .execute_batch(
            "CREATE TEMP TRIGGER no_insert BEFORE INSERT ON mep_run BEGIN SELECT RAISE(ABORT,'no'); END;\
             CREATE TEMP TRIGGER no_update BEFORE UPDATE ON mep_run BEGIN SELECT RAISE(ABORT,'no'); END;",
        )
        .unwrap();
    crate::take_follow_problems();
    m.delete_component(comp).unwrap();
    assert!(m.components(None).unwrap().is_empty());
    let said = crate::take_follow_problems();
    assert!(said_key(&said, "mep.issue.gap_open"), "{said:?}");
}

const UP: &str = "family Outlet Up\ncategory plumbing\nparam W length type 200mm\n\
    extrude Body rect(-W / 2, -W / 2, W / 2, W / 2) z(-W, 0mm)\n\
    connector A pipe cold_water at(0, 0, 0) dir(0, 0, 1) size(100mm)\ntype \"S\" W=200mm\n";

const SIDE: &str = "family Outlet Side\ncategory plumbing\nparam W length type 200mm\n\
    extrude Body rect(-W, -W / 2, 0mm, W / 2) z(-W / 2, W / 2)\n\
    connector A pipe cold_water at(0, 0, 0) dir(1, 0, 0) size(100mm)\ntype \"S\" W=200mm\n";

/// A main along x at height 3 m and one straight branch from it to the terminal at `at`.
fn branch_to(def: &str, at: P3) -> (Model, i64, i64) {
    let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    let s = of_family(&mut m, def, l, at);
    let comp = m.add_component(&s).unwrap();
    let pts = vec![(5.0, 0.0, 3.0), at];
    let run = m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, 100, pts).unwrap()).unwrap();
    (m, comp, run)
}

fn move_to(m: &mut Model, comp: i64, at: P3) -> Result<(), Error> {
    let mut s = m.component(comp).unwrap();
    s.at = at;
    m.mep_update_device(comp, &s)
}

#[test]
fn a_terminal_moved_across_its_main_takes_the_branch_along() {
    let (mut m, comp, run) = branch_to(UP, (5.0, 2.0, 3.0));
    move_to(&mut m, comp, (5.0, -2.0, 3.0)).unwrap();
    let p = m.mep_run(run).unwrap().points;
    assert!(near(p[0], (5.0, 0.0, 3.0)) && near(p[1], (5.0, -2.0, 3.0)), "{p:?}");
}

#[test]
fn a_terminal_moved_past_the_level_of_its_drop_takes_it_along() {
    for (from, to) in [(2.0, 4.0), (4.0, 2.0)] {
        let (mut m, comp, run) = branch_to(SIDE, (5.0, 0.0, from));
        move_to(&mut m, comp, (5.0, 0.0, to)).unwrap();
        let p = m.mep_run(run).unwrap().points;
        assert!(near(p[1], (5.0, 0.0, to)), "{p:?}");
    }
}

#[test]
fn a_drop_that_would_run_back_through_its_terminal_is_refused() {
    let (mut m, comp, run) = branch_to(UP, (5.0, 0.0, 2.0));
    let was = m.mep_run(run).unwrap();
    let e = move_to(&mut m, comp, (5.0, 0.0, 4.0)).unwrap_err();
    assert_eq!(e.to_string(), Error::Invalid("mep.err.follow_blocked".into()).to_string());
    assert_eq!(m.mep_run(run).unwrap(), was);
}

const LOW_PUMP: &str = "family Low Pump\ncategory equipment\nhost floor\nparam L length type 400mm\n\
    extrude Body rect(-L / 2, -100mm, L / 2, 100mm) z(0mm, 120mm)\n\
    connector Inlet pipe cold_water at(-L / 2, 0, 60mm) dir(-1, 0, 0) size(100mm)\n\
    connector Outlet pipe cold_water at(L / 2, 0, 60mm) dir(1, 0, 0) size(100mm)\ntype \"P\" L=400mm\n";

#[test]
fn a_low_pump_of_the_floor_is_not_lifted_to_a_high_pipe() {
    let (mut m, l, _, run) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    let s = of_family(&mut m, LOW_PUMP, l, (5.0, 0.0, 0.0));
    m.mep_add_component(&s, true).unwrap();
    assert_eq!(m.mep_runs(None).unwrap(), vec![run]);
}

#[test]
fn a_valve_on_a_sloped_pipe_turned_in_plan_keeps_each_pipe_on_its_side() {
    let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 2.7)]);
    let comp = m.mep_place(&valve(l, (5.0, 0.0, 2.85))).unwrap().comp;
    assert!(joined(&m, comp));
    let mut s = m.component(comp).unwrap();
    s.rotation += std::f64::consts::PI;
    m.mep_update_device(comp, &s).unwrap();
    assert!(joined(&m, comp) && sides_kept(&m), "{:?} {:?}", ports(&m, comp), ends(&m));
    assert_eq!(torn(&m, cw), vec![]);
}

#[test]
fn a_reducing_unit_turned_end_for_end_gets_reducers() {
    let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (4.8, 0.0, 3.0)]);
    let far = vec![(5.2, 0.0, 3.0), (10.0, 0.0, 3.0)];
    m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, 50, far).unwrap()).unwrap();
    let def = FILTER.replace("dir(1, 0, 0) size(100mm)", "dir(1, 0, 0) size(50mm)");
    let s = of_family(&mut m, &def, l, (5.0, 0.0, 3.0));
    let comp = m.add_component(&s).unwrap();
    for c in ["A", "B"] {
        m.mep_attach(comp, c, Some(cw)).unwrap();
    }
    assert_eq!(transitions(&m, cw), 0);
    let mut s = m.component(comp).unwrap();
    s.rotation += std::f64::consts::PI;
    m.mep_update_device(comp, &s).unwrap();
    assert!(joined(&m, comp) && sides_kept(&m), "{:?} {:?}", ports(&m, comp), ends(&m));
    assert_eq!(transitions(&m, cw), 2);
    assert_eq!(torn(&m, cw), vec![]);
}

#[test]
fn a_cancel_after_the_type_is_written_takes_everything_back() {
    let (mut m, _, comp) = valve_in_line();
    let (before, was) = (ends(&m), m.component(comp).unwrap());
    let big = type_id(&m, comp, "DN200");
    let tok = ddc_geom::cancel::Token::new();
    let stop = tok.clone();
    let told = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // the first count comes from the check before the write, the second from the follow after it
    let tick: crate::TickFn = std::sync::Arc::new(move |_, _, _| {
        if told.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
            stop.cancel();
        }
    });
    let r = ddc_geom::cancel::scope(&tok, || crate::with_ticks(tick, || m.set_components_type(&[comp], big)));
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert_eq!((ends(&m), m.component(comp).unwrap()), (before, was));
}

#[test]
fn seating_under_a_hold_recomputes_nothing_else_and_seats_the_same() {
    let seated = |held: bool| {
        let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
        let fam = m.load_library_family("Linear Valve").unwrap();
        let ty = m.comp_type_id(fam, "DN100").unwrap().unwrap();
        if held {
            m.hold_derived();
        }
        // one unit on the line, one away from every run
        let ids: Vec<i64> = [(5.0, 0.0), (5.0, 4.0)]
            .iter()
            .map(|&(x, y)| {
                let mut s = CompSpec::at(l, ty, x, y);
                s.at.2 = 2.95;
                m.add_component(&s).unwrap()
            })
            .collect();
        let before = crate::regen::stats();
        m.mep_seat_inline(&ids).unwrap();
        if held {
            assert_eq!(crate::regen::stats(), before, "no recompute while the hold lasts");
            m.settle_derived().unwrap();
        }
        assert!(joined(&m, ids[0]), "{:?} {:?}", ports(&m, ids[0]), ends(&m));
        assert_eq!(torn(&m, cw), vec![]);
        (ends(&m), ports(&m, ids[0]), ports(&m, ids[1]))
    };
    assert_eq!(seated(true), seated(false));
}

/// Every table but the journal and `meta` (its project uid is random), without identity and time columns, rows in column order.
fn whole_model(m: &Model) -> Vec<(String, Vec<String>)> {
    let strings = |sql: &str| -> Vec<String> {
        let mut st = m.sql().prepare(sql).unwrap();
        let r = st.query_map([], |r| r.get(0)).unwrap();
        r.map(Result::unwrap).collect()
    };
    let tables = strings(
        "SELECT name FROM sqlite_master WHERE type='table' AND sql NOT LIKE '%VIRTUAL%' AND name NOT LIKE 'sqlite%' ORDER BY name",
    );
    let skip = |n: &str| ["guid", "uid", "time", "stamp", "created"].iter().any(|w| n.contains(w));
    tables
        .into_iter()
        .filter(|t| t != "op" && t != "meta" && !t.starts_with("ai_") && !skip(t))
        .map(|t| {
            let mut cols = strings(&format!("SELECT name FROM pragma_table_info('{t}')"));
            cols.retain(|c| !skip(c));
            let list = cols.iter().map(|c| format!("quote(\"{c}\")")).collect::<Vec<_>>().join("||'|'||");
            let rows = strings(&format!("SELECT {list} FROM \"{t}\" ORDER BY 1"));
            (t, rows)
        })
        .collect()
}

#[test]
fn seating_a_held_batch_ends_as_with_a_full_recompute() {
    let run = |full: bool| {
        super::inline::SEAT_BY_FULL_RECOMPUTE.set(full);
        let (mut m, l, cw, _) = line(100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
        // too short for a valve: a note instead of a connection
        let short = vec![(0.0, 3.0, 3.0), (0.12, 3.0, 3.0)];
        m.add_mep_run(&RunSpec::pipe(cw, l, PipeMaterial::Steel, 100, short).unwrap()).unwrap();
        let air = m.add_mep_system("Supply", SystemKind::SupplyAir).unwrap();
        let round = Section::new(Domain::Duct, Shape::Round { d: 0.2 });
        m.add_mep_run(&RunSpec::new(air, l, round, vec![(0.0, 8.0, 2.0), (7.0, 8.0, 2.0)])).unwrap();
        let fam = m.load_library_family("Linear Valve").unwrap();
        let valve_ty = m.comp_type_id(fam, "DN100").unwrap().unwrap();
        let fam = m.load_library_family("Exhaust Grille").unwrap();
        let grille_ty = m.comp_type_id(fam, "200x200").unwrap().unwrap();
        crate::take_follow_problems();
        m.hold_derived();
        // on the line, on the short run, away from everything, by the duct end; then a second
        // batch on the pieces the first one left
        let batches: [&[(i64, f64, f64, f64)]; 2] = [
            &[(valve_ty, 3.0, 0.0, 2.95), (valve_ty, 0.06, 3.0, 2.95), (valve_ty, 5.0, 5.0, 2.95), (grille_ty, 7.0, 8.0, 2.0)],
            &[(valve_ty, 7.0, 0.0, 2.95), (valve_ty, 3.6, 0.0, 2.95)],
        ];
        // added by an earlier step and not seated: it has no derived rows yet
        let mut stray = CompSpec::at(l, valve_ty, 8.0, 5.0);
        stray.at.2 = 2.95;
        let mut all = vec![m.add_component(&stray).unwrap()];
        for batch in batches {
            let ids: Vec<i64> = batch
                .iter()
                .map(|&(ty, x, y, z)| {
                    let mut s = CompSpec::at(l, ty, x, y);
                    s.at.2 = z;
                    m.add_component(&s).unwrap()
                })
                .collect();
            m.mep_seat_inline(&ids).unwrap();
            all.extend(ids);
        }
        m.settle_derived().unwrap();
        super::inline::SEAT_BY_FULL_RECOMPUTE.set(false);
        let notes = format!("{:?}", crate::take_follow_problems());
        let devices: Vec<_> = all.iter().map(|&c| (ports(&m, c), m.component_quantities(c).map(|q| q.placement).ok())).collect();
        let networks = [cw, air].map(|s| (m.mep_port_links(Some(s)).unwrap().len(), format!("{:?}", m.mep_check(s).unwrap().issues)));
        assert!(joined(&m, all[1]), "the first valve is in the line");
        (format!("{devices:?}"), ends(&m), networks, notes, whole_model(&m))
    };
    let (fast, full) = (run(false), run(true));
    assert_eq!(fast.0, full.0, "devices");
    assert_eq!(fast.1, full.1, "run ends");
    assert_eq!(fast.2, full.2, "connections and findings");
    assert_eq!(fast.3, full.3, "notes");
    assert_eq!(fast.4.len(), full.4.len());
    for (a, b) in fast.4.iter().zip(&full.4) {
        assert_eq!(a, b, "table {}", a.0);
    }
}
