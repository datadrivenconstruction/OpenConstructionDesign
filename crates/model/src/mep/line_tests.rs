// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::mep::{RunSpec, Section};
use ddc_geom::mep::{Domain, Shape, SystemKind};

fn duct(m: &mut Model, system: i64, level: i64, pts: &[(f64, f64, f64)]) -> i64 {
    let section = Section::new(Domain::Duct, Shape::Round { d: 0.3 });
    m.add_mep_run(&RunSpec::new(system, level, section, pts.to_vec())).unwrap()
}

#[test]
fn a_size_is_carried_to_the_next_branch_and_undone_in_one_step() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    // three pieces in a line, a branch where the second ends
    let a = duct(&mut m, sa, level, &[(0.0, 0.0, 3.0), (4.0, 0.0, 3.0)]);
    let b = duct(&mut m, sa, level, &[(4.0, 0.0, 3.0), (8.0, 0.0, 3.0), (8.0, 4.0, 3.0)]);
    let c = duct(&mut m, sa, level, &[(8.0, 4.0, 3.0), (8.0, 8.0, 3.0)]);
    let on = duct(&mut m, sa, level, &[(8.0, 8.0, 3.0), (8.0, 12.0, 3.0)]);
    let branch = duct(&mut m, sa, level, &[(8.0, 8.0, 3.0), (12.0, 8.0, 3.0)]);
    assert_eq!(m.mep_line(b, MepScope::Line).unwrap(), vec![a, b, c]);
    assert_eq!(m.mep_line(b, MepScope::System).unwrap(), vec![a, b, c, on, branch]);

    let mut s = m.mep_run(b).unwrap();
    s.section.shape = Shape::Round { d: 0.5 };
    m.update_mep_run(b, &s).unwrap();
    let d = |m: &Model, id: i64| m.mep_run(id).unwrap().section.shape.wh().0;
    assert_eq!(m.mep_set_line_size(b, &[a, b, c]).unwrap(), 2);
    assert_eq!([a, b, c, on, branch].map(|r| d(&m, r)), [0.5, 0.5, 0.5, 0.3, 0.3]);
    assert!(m.mep_network(Some(sa)).is_ok());
    m.undo().unwrap();
    assert_eq!([a, b, c].map(|r| d(&m, r)), [0.3, 0.5, 0.3]);
}

#[test]
fn a_branch_in_the_middle_of_a_run_stops_the_line() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let sys = m.add_mep_system("CW", ddc_geom::mep::SystemKind::ColdWater).unwrap();
    let mut pipe = |a: (f64, f64), b: (f64, f64)| {
        let pts = vec![(a.0, a.1, 2.0), (b.0, b.1, 2.0)];
        let s = crate::RunSpec::pipe(sys, level, ddc_geom::mep::PipeMaterial::Steel, 50, pts).unwrap();
        m.add_mep_run(&s).unwrap()
    };
    let first = pipe((0.0, 0.0), (4.0, 0.0));
    let tapped = pipe((4.0, 0.0), (12.0, 0.0));
    let beyond = pipe((12.0, 0.0), (16.0, 0.0));
    let _branch = pipe((8.0, 3.0), (8.0, 0.0));
    assert_eq!(m.mep_line(first, crate::MepScope::Line).unwrap(), vec![first, tapped]);
    assert_eq!(m.mep_line(tapped, crate::MepScope::Line).unwrap(), vec![tapped]);
    assert_eq!(m.mep_line(beyond, crate::MepScope::Line).unwrap(), vec![tapped, beyond]);
}
