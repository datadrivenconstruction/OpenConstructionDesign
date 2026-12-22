// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A stop is heard inside one view, counted in checks of the cancel token, not in seconds.

use ddc_geom::cancel::{self, Token};
use ddc_model::{PlanView, PlanViewSpec, ViewPrim};

use super::dset::{footprint, plan_drawing_set, DsetOptions, Foot};
use super::dset_fixture::building;
use super::set::{Ctx, PlanMarks};
use super::table::Table;
use super::LengthUnits;

/// Runs `f` under a token that stops at check `at`; the result and the checks it made.
fn run<T>(at: Option<u64>, f: impl FnOnce() -> T) -> (T, u64) {
    let c0 = cancel::checks();
    cancel::trip_at(at.map(|n| c0 + n));
    let r = cancel::scope(&Token::new(), f);
    cancel::trip_at(None);
    (r, cancel::checks() - c0)
}

/// A section of one room whose name must leave a comb of cut lines: a long search for a place.
fn crowded_room() -> PlanView {
    let comb = (0..=40).map(|k| (-2.0 + 0.1 * f64::from(k), if k % 2 == 0 { -1.5 } else { 1.5 })).collect();
    let tag = ViewPrim::RoomTag {
        room: 1,
        pos: (0.0, 0.0),
        name: "Hall".into(),
        number: "1".into(),
        area: 20.0,
        finish: None,
        cut: Some((12.0, 10.0)),
    };
    let cut = ViewPrim::SectionCut { table: "slab", element: 1, material: "concrete".into(), rings: comb, holes: vec![] };
    PlanView { prims: vec![cut, tag], bbox: [-6.0, -5.0, 6.0, 5.0] }
}

/// The name search stopped halfway gives no place: the view is an error, never a sheet with the
/// name where the search happened to be.
#[test]
fn a_stop_in_the_search_for_a_name_ends_the_view_with_an_error() {
    let d = crowded_room();
    let none = |_: &str| -> Option<Table> { None };
    let text = |k: &str| k.to_string();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let foot = |at| {
        let (r, n) = run(at, || footprint(&d, 50.0, "iso", None, &ctx, "A-A", &[], &PlanMarks::default(), None));
        (r.map_err(|e| e.0), n)
    };
    let (whole, all) = foot(None);
    let whole: Foot = whole.unwrap();
    assert!(all > 100, "the search looks for a stop as it goes: {all} checks");
    for at in [1, all / 4, all / 2, all - 1] {
        let (r, seen) = foot(Some(at));
        assert_eq!(r.unwrap_err(), "cancelled", "stopped at check {at} of {all}");
        assert!(seen <= all);
    }
    assert_eq!(foot(None), (Ok(whole), all), "the next run is the same");
}

/// Walls look for a stop as they go, a stopped view is not kept, and the set
/// planned after stops is the set of a model nobody ever stopped.
#[test]
fn a_stop_inside_a_view_of_a_model_leaves_nothing_behind() {
    let m = building(2).unwrap().0;
    let none = |_: &str| -> Option<Table> { None };
    let text = |k: &str| k.to_string();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let plan = |m: &ddc_model::Model| plan_drawing_set(m, &DsetOptions::default(), &ctx).map_err(|e| e.0).map(|p| format!("{:?}", p.plan));
    let fresh = plan(&building(2).unwrap().0).unwrap();
    let views = plan_drawing_set(&building(2).unwrap().0, &DsetOptions::default(), &ctx).unwrap().plan.views;
    let section = &views[0];
    let level = m.level_list().unwrap()[0].0;
    let walls = PlanViewSpec { level, cut_height: 1.2, grids: vec![] };

    let grids = m.grid_axes(None).unwrap();
    let (r, all) = run(None, || m.section_view(section, &grids));
    r.unwrap();
    let other = building(2).unwrap().0;
    let (r, _) = run(Some(all / 2), || other.section_view(section, &grids));
    assert!(r.is_err());
    let (r, _) = run(None, || other.section_view(section, &grids));
    assert_eq!(r.unwrap(), m.section_view(section, &grids).unwrap(), "no half view was kept");

    let other = building(2).unwrap().0;
    let (r, all) = run(None, || other.plan_view(&walls));
    r.unwrap();
    let walls_cut = building(2).unwrap().1.walls_per_level as u64;
    assert!(all >= walls_cut, "every wall looks for a stop: {all} checks, {walls_cut} walls");

    let (_, all) = run(None, || plan(&building(2).unwrap().0));
    for at in [all / 4, all / 2, all - 1] {
        let (r, _) = run(Some(at), || plan(&m));
        assert_eq!(r.unwrap_err(), "cancelled", "stopped at check {at} of {all}");
    }
    assert_eq!(plan(&m).unwrap(), fresh, "the run after the stops gives the same sheets");
}
