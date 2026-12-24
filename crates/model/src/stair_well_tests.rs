// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use crate::checks::norm_kinds::{run_pack, PackCtx, PlanFacts};
use crate::checks::CheckScope;
use crate::{LayerSpec, Model, SlabSpec, StairSpec};
use ddc_geom::stair::Shape;
use ddc_geom::{poly, v2};

/// Two levels `height` apart, a 200 mm slab over the whole plan at the upper one.
fn building(height: f64) -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", height).unwrap();
    let st = m.add_slab_type("S200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 9.0), (-1.0, 9.0)];
    let slab = m.add_slab(&SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    (m, l1, l2, slab)
}

fn area(m: &Model, slab: i64) -> f64 {
    m.slab_quantities(slab).unwrap()[0].area
}

fn headroom(m: &Model) -> Option<f64> {
    let gen = crate::hvac_profile::packs().resolve("generic").unwrap();
    PlanFacts::from_model(m, &gen).unwrap().stairs[0].vals.get("headroom").copied()
}

fn ring_area(m: &Model, shaft: i64) -> f64 {
    let r: Vec<_> = m.shaft_ring(shaft).unwrap().into_iter().map(|p| v2(p.0, p.1)).collect();
    poly::area(&r).abs()
}

/// The hole a straight stair 1.2 wide needs in a floor whose underside is at `under`: over the
/// treads that leave less than 2 m of head.
fn hole(m: &Model, stair: i64, under: f64) -> f64 {
    let q = m.stair_quantities(stair).unwrap();
    let treads = q.risers - 1;
    let first = (0..treads).find(|&i| under - (i + 1) as f64 * q.riser < 2.0 - 1e-9).unwrap();
    1.2 * q.tread * (treads - first) as f64
}

#[test]
fn a_straight_stair_cuts_the_floor_over_the_treads_that_would_hit_a_head() {
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert!((area(&m, slab) - 100.0).abs() < 1e-9);
    let h = headroom(&m).unwrap();
    assert!(h > 0.0 && h < 2.0, "the slab is over the stair: {h}");

    // treads from the one whose nosing is higher than 2.8 - 2.0 m up to the top
    let q = m.stair_quantities(stair).unwrap();
    let treads = q.risers - 1;
    let first = (0..treads).find(|&i| 2.8 - (i + 1) as f64 * q.riser < 2.0 - 1e-9).unwrap();
    assert!(first > 0 && first < treads, "the lower treads keep their floor clear: {first}");
    let want = 1.2 * q.tread * (treads - first) as f64;

    let ids = m.cut_stair_well(stair, 0.0).unwrap();
    assert_eq!(ids.len(), 1);
    assert!((ring_area(&m, ids[0]) - want).abs() < 1e-6, "{} vs {want}", ring_area(&m, ids[0]));
    assert!((area(&m, slab) - (100.0 - want)).abs() < 1e-6, "{}", area(&m, slab));
    assert!(headroom(&m).map_or(true, |h| h >= 2.0 - 1e-9), "the head is clear now: {:?}", headroom(&m));
    assert!(m.check_integrity().unwrap().is_empty());

    // a second call finds the well open
    assert!(m.cut_stair_well(stair, 0.0).unwrap().is_empty());
    assert_eq!(m.shaft_ids().unwrap(), ids);

    // one undo step takes the whole well back
    m.undo().unwrap();
    assert!((area(&m, slab) - 100.0).abs() < 1e-9);
    assert!(m.shaft_ids().unwrap().is_empty());
    assert!(headroom(&m).unwrap() < 2.0);
}

#[test]
fn a_margin_widens_the_well_and_a_hand_made_opening_is_respected() {
    let (mut m, l1, l2, _) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert!(m.cut_stair_well(stair, -0.1).is_err(), "a negative margin is refused");
    let plain = m.cut_stair_well(stair, 0.0).unwrap();
    let a0 = ring_area(&m, plain[0]);
    m.undo().unwrap();
    let wide = m.cut_stair_well(stair, 0.1).unwrap();
    assert!(ring_area(&m, wide[0]) > a0 + 0.1, "{} vs {a0}", ring_area(&m, wide[0]));
    // a hole of the slab itself over the flight is as good: nothing is cut twice
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    m.add_slab_opening(slab, &[(0.0, 0.0), (8.0, 0.0), (8.0, 3.0), (0.0, 3.0)]).unwrap();
    assert!(m.cut_stair_well(stair, 0.0).unwrap().is_empty());
    assert!(m.shaft_ids().unwrap().is_empty());
}

#[test]
fn an_l_stair_opens_the_flights_and_the_landing_without_double_cutting() {
    let (mut m, l1, l2, slab) = building(3.0);
    let mut s = StairSpec::straight(l1, l2, (1.0, 1.0), 0.0);
    s.shape = Shape::L { left: true, first: None };
    let stair = m.add_stair(&s).unwrap();
    let ids = m.cut_stair_well(stair, 0.0).unwrap();
    assert_eq!(ids.len(), 3, "the part of the first flight, the landing, the second flight");
    let sum: f64 = ids.iter().map(|i| ring_area(&m, *i)).sum();
    assert!((area(&m, slab) - (100.0 - sum)).abs() < 1e-6, "{} vs {sum}", area(&m, slab));
    assert!(headroom(&m).map_or(true, |h| h >= 2.0 - 1e-9), "{:?}", headroom(&m));
}

#[test]
fn a_spiral_stair_gets_one_round_opening() {
    let (mut m, l1, l2, slab) = building(3.0);
    let mut s = StairSpec::straight(l1, l2, (4.0, 4.0), 0.0);
    s.shape = Shape::Spiral { radius: 1.6, core: 0.1, turn: 5.54 };
    let stair = m.add_stair(&s).unwrap();
    let ids = m.cut_stair_well(stair, 0.0).unwrap();
    assert_eq!(ids.len(), 1, "one opening for all the winders under the floor");
    let a = ring_area(&m, ids[0]);
    assert!(a > 3.0 && a < std::f64::consts::PI * 1.6 * 1.6 + 1e-6, "{a}");
    assert!((area(&m, slab) - (100.0 - a)).abs() < 1e-6);
    assert!(headroom(&m).map_or(true, |h| h >= 2.0 - 1e-9), "{:?}", headroom(&m));
}

#[test]
fn a_stair_with_nothing_over_it_or_a_high_floor_cuts_nothing() {
    // the only slab is 5 m up: a stair to 2 m has more than 2 m of head all along
    let (mut m, l1, _, _) = building(5.0);
    let mid = m.add_level("Mid", 2.0).unwrap();
    let stair = m.add_stair(&StairSpec::straight(l1, mid, (1.0, 1.0), 0.0)).unwrap();
    assert!(m.cut_stair_well(stair, 0.0).unwrap().is_empty());
    let (mut m, l1, l2, _) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (30.0, 30.0), 0.0)).unwrap();
    assert!(m.cut_stair_well(stair, 0.0).unwrap().is_empty(), "the stair is beside the slab");
    assert!(m.shaft_ids().unwrap().is_empty());
}

fn flight_findings(m: &Model, key: &str) -> Vec<(String, i64)> {
    let gen = crate::hvac_profile::packs().resolve("generic").unwrap();
    let pack = m.with_country_rules(gen).unwrap();
    let ctx = PackCtx { typology: Some("house".into()), ..PackCtx::default() };
    let rep = run_pack(m, &pack, &CheckScope::All, &ctx).unwrap();
    rep.findings
        .into_iter()
        .filter(|f| f.rule_id.contains(key))
        .map(|f| f.elements[0].clone())
        .collect()
}

#[test]
fn a_flight_higher_than_the_country_allows_is_found_and_a_landing_splits_it() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.5).unwrap();
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert!(flight_findings(&m, "flight_rise_max").is_empty(), "no country, no judgement");
    m.set_project_country("no").unwrap();
    assert_eq!(flight_findings(&m, "flight_rise_max"), vec![("stair".to_string(), stair)], "3.5 m in one flight, 3.3 m allowed");
    // the same height in two flights with a landing: each flight rises about 1.75 m
    let mut s = m.stair(stair).unwrap();
    s.shape = Shape::L { left: true, first: None };
    m.update_stair(stair, &s).unwrap();
    assert!(flight_findings(&m, "flight_rise_max").is_empty());
}

#[test]
fn a_stair_is_fitted_to_the_riser_and_tread_of_the_country() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let mut s = StairSpec::straight(l1, l2, (1.0, 1.0), 0.0);
    s.max_riser = 0.25;
    let stair = m.add_stair(&s).unwrap();
    m.set_project_country("nl").unwrap();
    let broken = |m: &Model| {
        let mut v = flight_findings(m, "stair.riser_max");
        v.extend(flight_findings(m, "stair.tread_min"));
        v
    };
    assert_eq!(broken(&m).len(), 2, "a 0.25 m riser and a 0.13 m tread against 0.188 and 0.22 for a house");
    let n = m.stair_norm("house").unwrap();
    assert_eq!((n.riser_max, n.tread_min), (Some(0.188), Some(0.22)));
    assert!(m.fit_stair_to_norm(stair, "house").unwrap());
    let q = m.stair_quantities(stair).unwrap();
    assert!(q.riser <= 0.188 + 1e-9 && q.tread >= 0.22 - 1e-9, "{} {}", q.riser, q.tread);
    assert_eq!(q.risers, 16);
    assert!(broken(&m).is_empty());
    assert!(!m.fit_stair_to_norm(stair, "house").unwrap(), "a stair that fits is left alone");
    m.undo().unwrap();
    assert_eq!(m.stair_quantities(stair).unwrap().risers, 12, "one undo step");
}

#[test]
fn editing_a_stair_moves_the_well_it_has_and_one_it_never_had_stays_shut() {
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    // no well was cut for it: editing the stair does not open the floor behind the user's back
    m.update_stair(stair, &StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert!(m.shaft_ids().unwrap().is_empty());

    let first = m.cut_stair_well(stair, 0.05).unwrap();
    assert_eq!(first.len(), 1);
    let full = area(&m, slab);
    // turned to run along y, so the whole cut stays inside the slab
    let spec = StairSpec::straight(l1, l2, (5.0, 1.0), std::f64::consts::FRAC_PI_2);
    m.update_stair(stair, &spec).unwrap();
    let now = m.shaft_ids().unwrap();
    assert_eq!(now.len(), 1, "the old opening is gone, one new opening stands: {now:?}");
    assert!(!first.contains(&now[0]));
    let ring = m.shaft_ring(now[0]).unwrap();
    assert!(ring.iter().all(|p| p.0 > 4.0), "the well follows the stair to x=5: {ring:?}");
    assert!((area(&m, slab) - full).abs() < 1e-6, "the same area is cut: {} vs {full}", area(&m, slab));
    assert!(headroom(&m).map_or(true, |h| h >= 2.0 - 1e-9));
    assert!(m.check_integrity().unwrap().is_empty());
}

#[test]
fn a_recut_that_fails_changes_nothing() {
    let (mut m, l1, l2, _) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    m.cut_stair_well(stair, 0.0).unwrap();
    let (top, wells) = (m.op_top().unwrap(), m.shaft_ids().unwrap());
    let z = |m: &Model| -> f64 { m.sql().query_row("SELECT elevation FROM level WHERE id=?1", [l2], |r| r.get(0)).unwrap() };
    let was = z(&m);
    m.sql().execute_batch("CREATE TEMP TRIGGER no_shaft BEFORE INSERT ON shaft BEGIN SELECT RAISE(ABORT, 'no'); END").unwrap();
    assert!(m.update_level(l2, "L2", 3.9).is_err());
    assert_eq!((m.op_top().unwrap(), m.shaft_ids().unwrap()), (top, wells));
    assert_eq!(z(&m), was);
}

#[test]
fn a_well_moved_with_its_stair_is_still_cut_anew() {
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    let well = m.cut_stair_well(stair, 0.0).unwrap()[0];
    m.move_elements(&[crate::Target::Stair(stair), crate::Target::Shaft(well)], (0.4, 0.3)).unwrap();
    let was = area(&m, slab);
    m.update_level(l2, "L2", 3.9).unwrap();
    assert_ne!(m.shaft_ids().unwrap(), vec![well], "cut anew");
    let want = hole(&m, stair, 3.7);
    assert!((area(&m, slab) - (100.0 - want)).abs() < 1e-6, "{} vs a hole of {want}", area(&m, slab));
}

#[test]
fn a_well_with_no_outline_mark_is_kept() {
    let (mut m, l1, l2, _) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    let well = m.cut_stair_well(stair, 0.0).unwrap()[0];
    m.sql().execute("DELETE FROM prop WHERE kind='stair_well' AND key='outline'", []).unwrap();
    m.update_level(l2, "L2", 3.9).unwrap();
    assert_eq!(m.shaft_ids().unwrap(), vec![well]);
}

#[test]
fn a_well_edited_by_hand_is_kept_and_named() {
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    let well = m.cut_stair_well(stair, 0.0).unwrap()[0];
    m.move_elements(&[crate::Target::Shaft(well)], (0.4, 0.3)).unwrap();
    let was = area(&m, slab);
    let before = m.level_elevations().unwrap();
    m.update_level(l2, "L2", 3.9).unwrap();
    assert_eq!(m.shaft_ids().unwrap(), vec![well]);
    assert!((area(&m, slab) - was).abs() < 1e-9, "the hand's outline stays");
    let left = m.storey_leftovers(&before).unwrap();
    assert!(left.iter().any(|x| x.0 == "stair" && x.1 == stair), "{left:?}");
}

#[test]
fn a_well_is_cut_anew_when_the_storey_changes_and_is_no_case_round_the_stair() {
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert!(!m.cut_stair_well(stair, 0.0).unwrap().is_empty());
    let cased = |m: &Model| {
        let found = crate::checks::realism::critique(m, &CheckScope::All).unwrap();
        found.iter().filter(|f| f.rule == "stair_outside_shaft").count()
    };
    assert_eq!(cased(&m), 0, "the program's own opening is not a shaft the stair runs out of");
    let was = area(&m, slab);
    m.update_level(l2, "L2", 3.9).unwrap();
    let wells = m.shaft_ids().unwrap();
    assert_eq!(wells.len(), 1);
    assert!(headroom(&m).map_or(true, |h| h >= 2.0 - 1e-9), "{:?}", headroom(&m));
    let want = hole(&m, stair, 3.7);
    assert!((want - (100.0 - was)).abs() > 0.01, "the new risers need another hole: {want}");
    assert!((area(&m, slab) - (100.0 - want)).abs() < 1e-6, "the hole follows the new risers: {}", area(&m, slab));
    m.undo().unwrap();
    assert!((area(&m, slab) - was).abs() < 1e-9, "one undo step");
}
