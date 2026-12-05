// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A plan view (what the auto sheets draw) carries the MEP runs of its level.

use ddc_model::{
    LineClass, MepDomain, MepSection, MepShape, Model, PlanViewSpec, RunSpec, SystemKind, ViewPrim,
};

fn runs_in(v: &ddc_model::PlanView, run: i64) -> Vec<(f64, f64)> {
    v.prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Edge { table: "mep_run", element, class: LineClass::Projection, a, .. } if *element == run => {
                Some(*a)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_duct_run_is_drawn_on_its_level_plan_and_not_on_another() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let s = m.add_mep_system("SA-1", SystemKind::SupplyAir).unwrap();
    let duct = MepSection::new(MepDomain::Duct, MepShape::Rect { w: 0.4, h: 0.2 });
    let run = m
        .add_mep_run(&RunSpec::new(s, l1, duct, vec![(0.0, 0.0, 2.6), (6.0, 0.0, 2.6), (6.0, 4.0, 2.6)]))
        .unwrap();
    let spec = |level| PlanViewSpec { level, cut_height: 1.2, grids: vec![] };
    let own = m.plan_view(&spec(l1)).unwrap();
    let edges = runs_in(&own, run);
    // two outline lines per straight piece, so the run is a double line, not a point
    assert!(edges.len() >= 4, "{edges:?}");
    assert!(edges.iter().any(|p| (p.1 - 0.2).abs() < 1e-6 || (p.1 + 0.2).abs() < 1e-6), "{edges:?}");
    assert!(runs_in(&m.plan_view(&spec(l2)).unwrap(), run).is_empty());
}

#[test]
fn a_level_without_runs_gets_no_mep_lines() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let v = m.plan_view(&PlanViewSpec { level: l1, cut_height: 1.2, grids: vec![] }).unwrap();
    assert_eq!(v.count(|p| matches!(p, ViewPrim::Edge { table: "mep_run", .. })), 0);
}
