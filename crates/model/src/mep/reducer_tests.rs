// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use ddc_geom::mep::{Domain, FittingKind, Section, Shape, SystemKind};

use crate::{CompSpec, DeviceSpec, MepIssue, MepLimit, Model, RunSpec, WallSpec};

/// A unit with its return connector, and a narrower straight duct of 5 m leaving it.
fn narrow() -> (Model, RunSpec, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let lib = crate::library().unwrap();
    let ahu = lib.iter().find(|f| f.name == "Air Handling Unit").expect("a library family");
    let device = DeviceSpec {
        family: ahu.name.clone(),
        ty: ahu.types[0].name.clone(),
        place: CompSpec::at(level, 0, 0.0, 0.0),
        system: None,
        flow: None,
    };
    let comp = m.mep_place_on(&device, false).unwrap().comp;
    let ports = m.component_ports(Some(comp)).unwrap();
    let p = ports.iter().find(|p| p.name == "Return").expect("the connector");
    let sys = m.add_mep_system("RA", SystemKind::ReturnAir).unwrap();
    let far = (p.at.0 + p.dir.0 * 5.0, p.at.1 + p.dir.1 * 5.0, p.at.2 + p.dir.2 * 5.0);
    let shape = Shape::Round { d: 0.2 };
    let section = Section { domain: Domain::Duct, shape, wall: 0.001, insulation: 0.0, lining: 0.0 };
    (m, RunSpec::new(sys, level, section, vec![p.at, far]), sys)
}

fn reducers(m: &Model) -> usize {
    let net = m.mep_network(None).unwrap();
    net.fittings.iter().filter(|f| f.kind == FittingKind::Transition).count()
}

fn no_reducer(m: &Model, sys: i64) -> Option<(i64, u8)> {
    m.mep_check(sys).unwrap().issues.into_iter().find_map(|i| match i {
        MepIssue::NoReducer { run, end } => Some((run, end)),
        _ => None,
    })
}

fn mark(m: &Model, run: i64) -> Option<String> {
    let sql = "SELECT CAST(value AS TEXT) FROM prop WHERE kind='mep_run' AND ref=?1 AND key='Mark'";
    m.sql().query_row(sql, [run], |r| r.get(0)).ok()
}

#[test]
fn a_drawn_or_edited_run_is_not_cut_and_the_check_names_the_change_of_size() {
    let (mut m, spec, sys) = narrow();
    let run = m.mep_draw("RA", SystemKind::ReturnAir, &spec).unwrap();
    let mut s = m.mep_run(run).unwrap();
    s.section.insulation = 0.02;
    m.mep_set_run(run, &s).unwrap();
    assert_eq!(m.mep_runs(None).unwrap(), vec![run], "nothing is built by itself");
    assert_eq!(no_reducer(&m, sys), Some((run, 0)));
}

#[test]
fn the_button_puts_in_an_ordinary_run_with_the_properties_in_one_step() {
    let (mut m, spec, sys) = narrow();
    let run = m.add_mep_run(&spec).unwrap();
    m.sql()
        .execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('mep_run',?1,'Mark','R1','')", [run])
        .unwrap();
    m.mep_add_reducer(run, 0).unwrap();
    assert_eq!(reducers(&m), 1);
    assert_eq!(no_reducer(&m, sys), None);
    let piece = m.mep_runs(None).unwrap().into_iter().find(|r| *r != run).expect("the piece");
    assert_eq!((mark(&m, run), mark(&m, piece)), (Some("R1".into()), Some("R1".into())));
    m.undo().unwrap();
    assert_eq!(m.mep_runs(None).unwrap(), vec![run]);
    assert_eq!(mark(&m, run), Some("R1".into()));
}

#[test]
fn a_change_of_size_without_room_is_named_too() {
    let (mut m, mut spec, sys) = narrow();
    let (a, b) = (spec.points[0], spec.points[1]);
    // 6 cm of the 5 m: too short for any reducer
    let t = 0.012;
    spec.points[1] = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t);
    let run = m.add_mep_run(&spec).unwrap();
    assert_eq!(no_reducer(&m, sys), Some((run, 0)));
    assert!(m.mep_add_reducer(run, 0).is_err());
    assert_eq!(m.mep_runs(None).unwrap(), vec![run]);
}

#[test]
fn a_conduit_of_another_size_than_the_connector_is_named_and_reduced() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    // the board hangs on a wall
    let wt = m.add_wall_type("W200", &super::super::autoroute_tests::layer(0.2)).unwrap();
    let (a, b) = ((0.0, 0.0), (4.0, 0.0));
    m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap();
    let at = (2.0, 0.1, 1.2);
    let comp = super::super::autoroute_tests::place(&mut m, "Distribution Board", "400x600", level, at, 0.0);
    let p = m.component_ports(Some(comp)).unwrap().remove(0);
    let sys = m.add_mep_system("PW", SystemKind::Power).unwrap();
    let far = (p.at.0 + p.dir.0 * 3.0, p.at.1 + p.dir.1 * 3.0, p.at.2 + p.dir.2 * 3.0);
    let section = Section::new(Domain::Conduit, Shape::Round { d: 0.025 });
    let run = m.add_mep_run(&RunSpec::new(sys, level, section, vec![p.at, far])).unwrap();
    assert_eq!(no_reducer(&m, sys), Some((run, 0)));
    m.mep_add_reducer(run, 0).unwrap();
    assert_eq!(reducers(&m), 1);
}

#[test]
fn sizing_by_flow_leaves_the_piece_at_its_connector() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let sys = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let mut place = |name: &str, extra: &str, x: f64, side: f64, d: &str| {
        let text = format!(
            "family {name}\ncategory equipment\nhost none\n{extra}extrude B rect(-100mm, -100mm, 100mm, 100mm) z(0, 200mm)\n\
             connector A duct supply_air at({}mm, 0, 100mm) dir({side}, 0, 0) size({d})\ntype \"S\"\n",
            side * 100.0
        );
        let fam = m.load_family(&text).unwrap();
        let ty = m.comp_types(fam).unwrap()[0].0;
        let comp = m.add_component(&CompSpec::at(level, ty, x, 0.0)).unwrap();
        m.mep_attach(comp, "A", Some(sys)).unwrap();
    };
    place("Fan", "param Source number type 1\n", 0.0, 1.0, "160mm");
    place("Outlet", "param Flow number type 1000\n", 6.0, -1.0, "315mm");
    let shape = Shape::Round { d: 0.315 };
    let section = Section { domain: Domain::Duct, shape, wall: 0.001, insulation: 0.0, lining: 0.0 };
    let run = m.add_mep_run(&RunSpec::new(sys, level, section, vec![(0.1, 0.0, 0.1), (5.9, 0.0, 0.1)])).unwrap();
    m.mep_add_reducer(run, 0).unwrap();
    let piece = m.mep_runs(None).unwrap().into_iter().find(|r| *r != run).expect("the piece");
    let sizes = m.mep_plan_sizes(sys, MepLimit::Speed(4.0)).unwrap();
    assert!(sizes.iter().all(|z| z.run != piece), "{sizes:?}");
    m.mep_apply_sizes(sys, &sizes).unwrap();
    assert_eq!(no_reducer(&m, sys), None);
}
