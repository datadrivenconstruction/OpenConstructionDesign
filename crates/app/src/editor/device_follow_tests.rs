// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pipes and cables that follow a device: each edit is one undo step and comes back with redo.
use std::sync::Arc;

use ddc_geom::mep::{PipeMaterial, SystemKind};
use ddc_model::{CompHost, CompSpec, DeviceSpec, Error, Model, RunSpec, WallSpec};

use super::{Editor, OpFn};

fn op(e: &mut Editor, f: impl Fn(&mut Model) -> Result<(), Error> + Send + Sync + 'static) {
    e.run_op(OpFn(Arc::new(f))).unwrap();
}

/// Everything that has to come back: runs, links, devices with their connectors, cables.
fn state(m: &Model) -> Vec<String> {
    let mut out = vec![];
    for id in m.mep_runs(None).unwrap() {
        out.push(format!("run {id} {:?}", m.mep_run(id).unwrap()));
    }
    for l in m.mep_port_links(None).unwrap() {
        out.push(format!("link {} {} {:?}", l.comp, l.connector, l.system));
    }
    for c in m.components(None).unwrap() {
        out.push(format!("comp {c} {:?}", m.component(c).unwrap()));
    }
    let mut st = m.sql().prepare("SELECT points FROM elec_cable ORDER BY id").unwrap();
    out.extend(st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap));
    out
}

/// The edit just made is undone in one step to `was` and redone to what it gave.
fn there_and_back(e: &mut Editor, was: &[String]) {
    let now = state(&e.model);
    assert_ne!(now, was, "the edit changed something");
    e.undo();
    assert_eq!(state(&e.model), was, "one undo step");
    e.redo();
    assert_eq!(state(&e.model), now, "redo");
}

fn ends_on_connectors(m: &Model, comp: i64) -> bool {
    let ends: Vec<_> = m
        .mep_runs(None)
        .unwrap()
        .into_iter()
        .flat_map(|r| {
            let p = m.mep_run(r).unwrap().points;
            [p[0], p[p.len() - 1]]
        })
        .collect();
    let near = |a: (f64, f64, f64), b: (f64, f64, f64)| (a.0 - b.0).hypot(a.1 - b.1).hypot(a.2 - b.2) < 1e-6;
    let ports = m.component_ports(Some(comp)).unwrap();
    ports.len() == 2 && ports.iter().all(|p| ends.iter().any(|q| near(*q, p.at)))
}

#[test]
fn a_valve_put_in_enlarged_and_taken_out_is_undone_and_redone_step_by_step() {
    let mut e = Editor::new_in_memory().unwrap();
    let level = e.level;
    let cw = e.model.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let pts = vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)];
    let run = RunSpec::pipe(cw, level, PipeMaterial::Steel, 100, pts).unwrap();
    e.model.add_mep_run(&run).unwrap();
    e.model.load_library_family("Linear Valve").unwrap();
    e.reload().unwrap();

    let was = state(&e.model);
    let mut place = CompSpec::at(level, 0, 5.0, 0.0);
    place.at.2 = 2.95;
    let d = DeviceSpec { family: "Linear Valve".into(), ty: "DN100".into(), place, system: None, flow: None };
    op(&mut e, move |m| m.mep_place(&d).map(|_| ()));
    let comp = e.model.components(None).unwrap()[0];
    assert_eq!(e.model.mep_runs(None).unwrap().len(), 2);
    assert!(ends_on_connectors(&e.model, comp));
    there_and_back(&mut e, &was);

    let was = state(&e.model);
    let fam = e.model.family_id("Linear Valve").unwrap().unwrap();
    let big = e.model.comp_type_id(fam, "DN200").unwrap().unwrap();
    op(&mut e, move |m| m.set_components_type(&[comp], big));
    assert!(ends_on_connectors(&e.model, comp));
    there_and_back(&mut e, &was);

    let was = state(&e.model);
    op(&mut e, move |m| m.delete_component(comp));
    let open = e.model.mep_network(Some(cw)).unwrap().open_ends;
    assert_eq!(open.len(), 2, "only the ends of the line: {open:?}");
    there_and_back(&mut e, &was);
}

#[test]
fn a_cable_that_follows_a_new_device_type_is_undone_and_redone() {
    let mut e = Editor::new_in_memory().unwrap();
    let level = e.level;
    let fam = e.model.load_library_family("Distribution Board").unwrap();
    let small = e.model.comp_type_id(fam, "400x600").unwrap().unwrap();
    let big = e.model.comp_type_id(fam, "600x800").unwrap().unwrap();
    let wall_type: i64 =
        e.model.sql().query_row("SELECT min(id) FROM wall_type", [], |r| r.get(0)).unwrap();
    let wall = WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level,
        base_offset: 0.0,
        height: 3.2,
        wall_type,
        offset0: None,
    };
    let wall = e.model.add_wall(&wall).unwrap();
    let mut board = CompSpec::at(level, small, 3.0, 0.1);
    board.at.2 = 1.2;
    board.host = CompHost::Wall(wall);
    let comp = e.model.add_component(&board).unwrap();
    let a = e.model.component_ports(Some(comp)).unwrap()[0].at;
    e.model
        .sql()
        .execute(
            "INSERT INTO elec_cable(circuit,level,points) VALUES (7,1,?1)",
            [ddc_model::points_text(&[(a.0 + 2.0, a.1 + 2.0, a.2), a])],
        )
        .unwrap();
    e.reload().unwrap();
    let was = state(&e.model);
    op(&mut e, move |m| m.set_components_type(&[comp], big));
    let b = e.model.component_ports(Some(comp)).unwrap()[0].at;
    assert_ne!(a, b, "the connector moved");
    let cable = state(&e.model).pop().unwrap();
    let end = ddc_model::parse_points(&cable).unwrap()[1];
    assert!((end.0 - b.0).hypot(end.1 - b.1).hypot(end.2 - b.2) < 1e-6, "{end:?} {b:?}");
    there_and_back(&mut e, &was);
}

#[test]
fn two_valves_moved_by_one_plan_keep_the_pipe_between_them() {
    use crate::ai::exec::{exec_all, ModelStep};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let pts = vec![(0.0, 0.0, 3.0), (20.0, 0.0, 3.0)];
    m.add_mep_run(&RunSpec::pipe(cw, level, PipeMaterial::Steel, 100, pts).unwrap()).unwrap();
    let comps: Vec<i64> = [3.0, 7.0]
        .iter()
        .map(|&x| {
            let mut place = CompSpec::at(level, 0, x, 0.0);
            place.at.2 = 2.95;
            let d = DeviceSpec { family: "Linear Valve".into(), ty: "DN100".into(), place, system: None, flow: None };
            m.mep_place(&d).unwrap().comp
        })
        .collect();
    // one by one the first valve would pass the second and turn the pipe between them round
    let steps: Vec<ModelStep> = comps
        .iter()
        .map(|&id| {
            let mut spec = m.component(id).unwrap();
            spec.at.0 += 6.0;
            ModelStep::Comp { id, spec }
        })
        .collect();
    exec_all(&mut m, &steps).unwrap();
    assert!(comps.iter().all(|&c| ends_on_connectors(&m, c)));
}
