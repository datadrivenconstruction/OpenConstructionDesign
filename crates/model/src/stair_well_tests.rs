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
    m.update_level(l2, "L2", 3.9).unwrap();
    assert_ne!(m.shaft_ids().unwrap(), vec![well], "cut anew");
    let want = hole(&m, stair, 3.7);
    assert!((area(&m, slab) - (100.0 - want)).abs() < 1e-6, "{} with a hole of {want}", area(&m, slab));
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

const SIDE: f64 = 0.05;

/// A stair with its well in the floor over it, and the floor.
fn welled() -> (Model, i64, i64, i64, i64) {
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert_eq!(m.cut_stair_well(stair, SIDE).unwrap().len(), 1);
    (m, l1, l2, slab, stair)
}

fn is_clear(m: &Model) -> bool {
    headroom(m).map_or(true, |h| h >= 2.0 - 1e-9)
}

fn ring_x(m: &Model, shaft: i64) -> (f64, f64) {
    let r = m.shaft_ring(shaft).unwrap();
    r.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)))
}

fn logged(m: &Model) -> i64 {
    m.sql().query_row("SELECT count(*) FROM op", [], |r| r.get(0)).unwrap()
}

/// `edit` is one undo step, after it the head is clear; undo gives the old well back, and the edit
/// made again the same new one.
fn follows(m: &mut Model, slab: i64, edit: impl Fn(&mut Model)) {
    let (was, ids, n) = (area(m, slab), m.shaft_ids().unwrap(), logged(m));
    edit(m);
    assert!(is_clear(m), "{:?}", headroom(m));
    assert_eq!(m.shaft_ids().unwrap().len(), 1);
    assert_eq!(logged(m), n + 1, "one undo step");
    assert!(m.check_integrity().unwrap().is_empty());
    let now = area(m, slab);
    m.undo().unwrap();
    assert_eq!(m.shaft_ids().unwrap(), ids);
    assert!((area(m, slab) - was).abs() < 1e-9);
    edit(m);
    assert_eq!(m.shaft_ids().unwrap().len(), 1);
    assert!((area(m, slab) - now).abs() < 1e-9);
    assert!(is_clear(m));
}

#[test]
fn a_well_follows_a_stair_moved_or_turned() {
    let (mut m, _, _, slab, stair) = welled();
    let was = area(&m, slab);
    follows(&mut m, slab, |m| m.move_elements(&[crate::Target::Stair(stair)], (2.0, 3.0)).unwrap());
    assert!((area(&m, slab) - was).abs() < 1e-6, "the floor behind it is closed");
    follows(&mut m, slab, |m| {
        m.rotate_elements(&[crate::Target::Stair(stair)], (3.0, 4.0), std::f64::consts::FRAC_PI_2, false).unwrap();
    });
    let (a, b) = ring_x(&m, m.shaft_ids().unwrap()[0]);
    assert!(b - a < 1.5, "the well has turned: {a}..{b}");
}

#[test]
fn a_well_follows_the_storey_and_the_floor_over_it() {
    let (mut m, _, l2, slab, _) = welled();
    follows(&mut m, slab, |m| m.update_level(l2, "L2", 3.6).unwrap());
    let ty: i64 = m.sql().query_row("SELECT stype FROM slab WHERE id=?1", [slab], |r| r.get(0)).unwrap();
    follows(&mut m, slab, |m| m.apply_edits(&[crate::Edit::Slab { id: slab, level: l2, slab_type: ty, offset: -0.15 }]).unwrap());
    follows(&mut m, slab, |m| {
        m.set_slab_type(ty, "S400", &[LayerSpec { material: "Concrete".into(), thickness: 0.4 }]).unwrap();
    });
}

#[test]
fn a_floor_drawn_after_the_stair_is_opened_and_one_drawn_again_too() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let st = m.add_slab_type("S200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert!(m.cut_stair_well(stair, SIDE).unwrap().is_empty(), "no floor yet");
    let ring = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 9.0), (-1.0, 9.0)];
    let floor = SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: ring, holes: vec![] };
    for _ in 0..2 {
        let slab = m.add_slab(&floor).unwrap();
        assert_eq!(m.shaft_ids().unwrap().len(), 1);
        assert!(is_clear(&m), "{:?}", headroom(&m));
        assert!(area(&m, slab) < 99.0);
        m.delete_slab(slab).unwrap();
        assert!(m.shaft_ids().unwrap().is_empty(), "no floor, no opening in it");
    }
}

#[test]
fn an_edit_elsewhere_keeps_the_well_as_it_is() {
    let (mut m, l1, _, slab, _) = welled();
    let (ids, was) = (m.shaft_ids().unwrap(), area(&m, slab));
    m.update_level(l1, "Ground", 0.0).unwrap();
    m.add_shaft(&crate::ShaftSpec {
        level: l1,
        top_level: l1,
        base_offset: 0.0,
        top_offset: 1.0,
        ring: vec![(20.0, 20.0), (21.0, 20.0), (21.0, 21.0), (20.0, 21.0)],
    })
    .unwrap();
    assert!(m.shaft_ids().unwrap().starts_with(&ids));
    assert_eq!(area(&m, slab), was);
}

#[test]
fn a_ceiling_over_the_stair_is_opened_as_the_floor_is() {
    let (mut m, l1, _, slab, stair) = welled();
    let was = area(&m, slab);
    let st = m.add_slab_type("C", &[LayerSpec { material: "Gypsum".into(), thickness: 0.02 }]).unwrap();
    let outer = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 9.0), (-1.0, 9.0)];
    let c = m.add_ceiling(&crate::CeilingSpec { level: l1, slab_type: st, height: 2.6, outer, holes: vec![] }).unwrap();
    assert_eq!(m.shaft_ids().unwrap().len(), 2, "one in the floor, one in the ceiling");
    let cut = |m: &Model| -> f64 {
        m.shaft_ids().unwrap().iter().flat_map(|s| m.shaft_cuts(*s).unwrap()).filter(|x| x.kind == "ceiling" && x.id == c).map(|x| x.area).sum()
    };
    let open = cut(&m);
    assert!(open > 1.0, "{open}");
    assert!((area(&m, slab) - was).abs() < 1e-6);
    m.move_elements(&[crate::Target::Stair(stair)], (1.0, 2.0)).unwrap();
    assert!((cut(&m) - open).abs() < 1e-6);
    m.delete_ceiling(c).unwrap();
    assert_eq!(m.shaft_ids().unwrap().len(), 1);
}

/// A ramp up to L2 along x, the floor over all of it.
fn ramped() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let st = m.add_slab_type("S200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(-5.0, -5.0), (60.0, -5.0), (60.0, 15.0), (-5.0, 15.0)];
    let slab = m.add_slab(&SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    let mut s = crate::RampSpec::new(l1, Some(l2), vec![(0.0, 0.0), (40.0, 0.0)]);
    m.fit_ramp(&mut s).unwrap();
    let ramp = m.add_ramp(&s).unwrap();
    (m, slab, ramp)
}

/// Along the axis of a ramp at `y`: every place with less than 2 m under the floor is in a shaft.
fn ramp_is_clear(m: &Model, ramp: i64, y: f64) {
    let rings: Vec<Vec<_>> = (m.shaft_ids().unwrap().iter())
        .map(|s| m.shaft_ring(*s).unwrap().into_iter().map(|p| v2(p.0, p.1)).collect())
        .collect();
    let lay = crate::ramps::layout_of(&m.db, ramp).unwrap();
    let mut low = 0;
    for f in &lay.flights {
        for i in 1..20 {
            let k = i as f64 / 20.0;
            let p = f.start + f.dir * (f.len * k);
            assert!((p.y - y).abs() < 1e-9);
            if f.z0 + (f.z1 - f.z0) * k > 0.8 + 1e-6 {
                low += 1;
                assert!(rings.iter().any(|r| crate::cuts::overlap(std::slice::from_ref(r), &square(p)) > 1e-9), "closed over {p:?}");
            }
        }
    }
    assert!(low > 10);
}

fn square(p: ddc_geom::V2) -> Vec<ddc_geom::V2> {
    let d = 0.01;
    vec![v2(p.x - d, p.y - d), v2(p.x + d, p.y - d), v2(p.x + d, p.y + d), v2(p.x - d, p.y + d)]
}

#[test]
fn a_ramp_opens_the_floor_it_climbs_through_and_takes_the_opening_along() {
    let (mut m, slab, ramp) = ramped();
    let full = area(&m, slab);
    assert!(!m.cut_ramp_well(ramp, SIDE).unwrap().is_empty());
    let open = area(&m, slab);
    assert!(open < full - 20.0, "{open} of {full}");
    ramp_is_clear(&m, ramp, 0.0);
    let n = logged(&m);
    m.move_elements(&[crate::Target::Ramp(ramp)], (2.0, 6.0)).unwrap();
    assert_eq!(logged(&m), n + 1);
    ramp_is_clear(&m, ramp, 6.0);
    assert!((area(&m, slab) - open).abs() < 1e-6, "closed where it was: {} vs {open}", area(&m, slab));
    m.delete_ramp(ramp).unwrap();
    assert!((area(&m, slab) - full).abs() < 1e-6);
    assert!(m.shaft_ids().unwrap().is_empty());
}

#[test]
fn a_stair_beside_a_floor_cuts_no_strip_off_it() {
    let (mut m, l1, l2, slab) = building(3.0);
    // the floor ends at y=9, the stair is 1.2 wide about its axis
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 9.6), 0.0)).unwrap();
    m.cut_stair_well(stair, SIDE).unwrap();
    assert!((area(&m, slab) - 100.0).abs() < 1e-9);
    assert!(m.shaft_ids().unwrap().is_empty());
}

#[test]
fn a_shaft_of_the_user_is_never_changed() {
    let (mut m, _, l2, _, stair) = welled();
    let spec = crate::ShaftSpec {
        level: l2,
        top_level: l2,
        base_offset: -0.2,
        top_offset: 0.0,
        ring: vec![(6.0, 6.0), (8.0, 6.0), (8.0, 8.0), (6.0, 8.0)],
    };
    let mine = m.add_shaft(&spec).unwrap();
    let ring = m.shaft_ring(mine).unwrap();
    m.move_elements(&[crate::Target::Stair(stair)], (0.5, 4.0)).unwrap();
    m.update_level(l2, "L2", 3.6).unwrap();
    m.delete_stair(stair).unwrap();
    assert_eq!(m.shaft_ids().unwrap(), vec![mine]);
    assert_eq!(m.shaft_ring(mine).unwrap(), ring);
}

#[test]
fn a_well_deleted_by_hand_stays_shut_until_it_is_asked_for() {
    let (mut m, _, l2, slab, stair) = welled();
    let well = m.shaft_ids().unwrap()[0];
    m.delete_shaft(well).unwrap();
    m.move_elements(&[crate::Target::Stair(stair)], (0.5, 0.5)).unwrap();
    m.update_level(l2, "L2", 3.6).unwrap();
    assert!(m.shaft_ids().unwrap().is_empty());
    assert!((area(&m, slab) - 100.0).abs() < 1e-9);
    assert_eq!(m.cut_stair_well(stair, SIDE).unwrap().len(), 1);
    follows(&mut m, slab, |m| m.move_elements(&[crate::Target::Stair(stair)], (0.5, 0.5)).unwrap());
}

#[test]
fn a_well_moved_by_hand_stays_when_its_stair_moves_or_goes() {
    let (mut m, _, _, _, stair) = welled();
    let well = m.shaft_ids().unwrap()[0];
    m.move_elements(&[crate::Target::Shaft(well)], (0.0, 0.4)).unwrap();
    let ring = m.shaft_ring(well).unwrap();
    m.move_elements(&[crate::Target::Stair(stair)], (2.0, 3.0)).unwrap();
    assert_eq!(m.shaft_ids().unwrap(), vec![well]);
    m.delete_stair(stair).unwrap();
    assert_eq!(m.shaft_ids().unwrap(), vec![well]);
    assert_eq!(m.shaft_ring(well).unwrap(), ring);
}

#[test]
fn a_deleted_stair_takes_its_well_and_undo_brings_both() {
    let (mut m, _, _, slab, stair) = welled();
    let (was, ids) = (area(&m, slab), m.shaft_ids().unwrap());
    m.delete_stair(stair).unwrap();
    assert!(m.shaft_ids().unwrap().is_empty());
    assert!((area(&m, slab) - 100.0).abs() < 1e-9);
    let left: i64 = m.sql().query_row("SELECT count(*) FROM prop WHERE kind IN ('stair_well','well_stair')", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
    m.undo().unwrap();
    assert_eq!(m.shaft_ids().unwrap(), ids);
    assert!((area(&m, slab) - was).abs() < 1e-9);
    follows(&mut m, slab, |m| m.move_elements(&[crate::Target::Stair(stair)], (1.0, 1.0)).unwrap());
}

#[test]
fn a_copied_stair_has_a_well_of_its_own() {
    let (mut m, _, _, slab, stair) = welled();
    let well = m.shaft_ids().unwrap()[0];
    let was = area(&m, slab);
    // with its well picked too, and without it: the same result
    for with in [true, false] {
        let mut ts = vec![crate::Target::Stair(stair)];
        if with {
            ts.push(crate::Target::Shaft(well));
        }
        let made = m.copy_elements(&ts, &[(0.0, 3.0)]).unwrap();
        let copy = made.iter().find_map(|t| if let crate::Target::Stair(s) = t { Some(*s) } else { None }).unwrap();
        assert_eq!(m.shaft_ids().unwrap().len(), 2);
        assert!((area(&m, slab) - (2.0 * was - 100.0)).abs() < 1e-6, "{}", area(&m, slab));
        m.move_elements(&[crate::Target::Stair(copy)], (1.0, 1.0)).unwrap();
        assert_eq!(m.shaft_ids().unwrap().len(), 2);
        assert!((area(&m, slab) - (2.0 * was - 100.0)).abs() < 1e-6);
        m.undo().unwrap();
        m.undo().unwrap();
        assert_eq!(m.shaft_ids().unwrap(), vec![well]);
        assert!((area(&m, slab) - was).abs() < 1e-9);
    }
}

#[test]
fn a_well_of_an_older_file_follows_too() {
    let (mut m, _, _, slab, stair) = welled();
    m.sql().execute("DELETE FROM prop WHERE kind='well_stair' OR kind='stair_well' AND key='span'", []).unwrap();
    follows(&mut m, slab, |m| m.move_elements(&[crate::Target::Stair(stair)], (1.0, 3.0)).unwrap());
}

#[test]
fn a_stair_kept_to_the_slabs_it_was_cut_in_opens_no_others() {
    let (mut m, l1, l2, slab) = building(3.0);
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    assert!(m.cut_stair_well_but(stair, SIDE, &[slab]).unwrap().is_empty());
    m.move_elements(&[crate::Target::Stair(stair)], (1.0, 1.0)).unwrap();
    assert!(m.shaft_ids().unwrap().is_empty(), "whoever made the slab opens it");
}

#[test]
fn a_floor_split_beside_the_stair_stays_open_whichever_part_is_new() {
    for (a, b) in [((-2.0, 5.0), (10.0, 5.0)), ((10.0, 5.0), (-2.0, 5.0))] {
        let (mut m, l1, l2, slab) = building(3.0);
        let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
        // kept to the slabs it is cut in
        assert_eq!(m.cut_stair_well_but(stair, SIDE, &[]).unwrap().len(), 1);
        let (ids, was) = (m.shaft_ids().unwrap(), area(&m, slab));
        let part = m.split_slab(slab, a, b).unwrap();
        assert_eq!(m.shaft_ids().unwrap(), ids, "{a:?} to {b:?}");
        assert!(is_clear(&m), "{:?}", headroom(&m));
        assert!((area(&m, slab) + area(&m, part) - was).abs() < 1e-6);
        m.move_elements(&[crate::Target::Stair(stair)], (1.0, 0.5)).unwrap();
        assert!(is_clear(&m), "{:?}", headroom(&m));
        m.undo().unwrap();
        m.undo().unwrap();
        assert_eq!(m.shaft_ids().unwrap(), ids);
        assert!((area(&m, slab) - was).abs() < 1e-9);
        let part_rows: i64 = m
            .sql()
            .query_row("SELECT count(*) FROM prop WHERE key LIKE 'slab:%'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(part_rows, 1);
    }
}

#[test]
fn a_well_in_a_group_keeps_its_place_there() {
    let (mut m, _, l2, _, stair) = welled();
    let well = m.shaft_ids().unwrap()[0];
    let (_, inst) = m.group_create("Stair", &[("stair", stair), ("shaft", well)]).unwrap();
    m.update_level(l2, "L2", 3.6).unwrap();
    let now = m.shaft_ids().unwrap();
    assert_ne!(now, vec![well]);
    assert_eq!(m.group_of("shaft", now[0]).unwrap(), Some(inst));
    assert!(m.check_integrity().unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.group_of("shaft", well).unwrap(), Some(inst));
    assert_eq!(m.group_of("shaft", now[0]).unwrap(), None);
    assert!(m.check_integrity().unwrap().is_empty());
}

#[test]
fn stairs_arrayed_along_a_line_take_their_openings_off_the_floor() {
    let (mut m, _, _, slab, stair) = welled();
    let was = area(&m, slab);
    let path = [((1.0, 1.0), 0.0), ((1.0, 7.0), 0.0)];
    let made = m
        .array_path(&[crate::Target::Stair(stair)], (1.0, 1.0), &path, false, crate::PathCount::Count(3), false)
        .unwrap();
    assert_eq!(made.len(), 2);
    assert_eq!(m.shaft_ids().unwrap().len(), 3);
    assert!((area(&m, slab) - (100.0 - 3.0 * (100.0 - was))).abs() < 1e-6, "{}", area(&m, slab));
    let cut: f64 = m.shaft_ids().unwrap().iter().flat_map(|s| m.shaft_cuts(*s).unwrap()).map(|c| c.area).sum();
    assert!((cut - 3.0 * (100.0 - was)).abs() < 1e-6, "the stored cuts are of now: {cut}");
    m.undo().unwrap();
    assert!((area(&m, slab) - was).abs() < 1e-9);
}

fn all_clear(m: &Model) -> bool {
    let gen = crate::hvac_profile::packs().resolve("generic").unwrap();
    let f = PlanFacts::from_model(m, &gen).unwrap();
    f.stairs.iter().all(|s| s.vals.get("headroom").map_or(true, |h| *h >= 2.0 - 1e-9))
}

fn of_table(made: &[(String, i64)], t: &str) -> i64 {
    made.iter().find(|x| x.0 == t).unwrap().1
}

#[test]
fn a_pasted_stair_has_an_opening_that_follows_it() {
    let same = |dy: f64| crate::PasteOpts { dx: 0.0, dy, level: crate::PlaceLevel::Same };
    let (mut m, _, _, slab, stair) = welled();
    let well = m.shaft_ids().unwrap()[0];
    let was = area(&m, slab);
    for items in [vec![("stair", stair), ("shaft", well)], vec![("stair", stair)]] {
        let clip = m.clip_copy(&items).unwrap();
        let made = m.clip_paste(&clip, &same(3.0)).unwrap().created;
        for _ in 0..2 {
            assert_eq!(m.shaft_ids().unwrap().len(), 2, "{items:?}");
            assert!((area(&m, slab) - (2.0 * was - 100.0)).abs() < 1e-6, "{}", area(&m, slab));
            assert!(all_clear(&m));
            m.move_elements(&[crate::Target::Stair(of_table(&made, "stair"))], (1.0, 1.0)).unwrap();
        }
        for _ in 0..3 {
            m.undo().unwrap();
        }
        assert_eq!(m.shaft_ids().unwrap(), vec![well]);
        assert!((area(&m, slab) - was).abs() < 1e-9);
        assert!(m.check_integrity().unwrap().is_empty());

        // into another project, through the text of the clipboard
        let clip = crate::Clip::from_text(&clip.to_text()).unwrap();
        let (mut other, _, _, floor) = building(3.0);
        let made = other.clip_paste(&clip, &same(0.0)).unwrap().created;
        for _ in 0..2 {
            assert_eq!(other.shaft_ids().unwrap().len(), 1, "{items:?}");
            assert!((area(&other, floor) - was).abs() < 1e-6);
            other.move_elements(&[crate::Target::Stair(of_table(&made, "stair"))], (1.0, 3.0)).unwrap();
        }
    }
}

#[test]
fn a_pasted_stair_whose_well_a_hand_took_away_stays_shut() {
    let (mut m, _, _, slab, stair) = welled();
    let well = m.shaft_ids().unwrap()[0];
    m.delete_shaft(well).unwrap();
    let clip = m.clip_copy(&[("stair", stair)]).unwrap();
    m.clip_paste(&clip, &crate::PasteOpts { dx: 0.0, dy: 3.0, level: crate::PlaceLevel::Same }).unwrap();
    assert!(m.shaft_ids().unwrap().is_empty());
    assert!((area(&m, slab) - 100.0).abs() < 1e-9);
}

#[test]
fn a_stair_placed_as_a_group_has_an_opening_that_follows_it() {
    for (rot, mirror) in [(0.0, false), (std::f64::consts::FRAC_PI_2, false), (0.0, true)] {
        let (mut m, l1, l2, slab, stair) = welled();
        let well = m.shaft_ids().unwrap()[0];
        let was = area(&m, slab);
        let (group, first) = m.group_create("Stair", &[("stair", stair), ("shaft", well)]).unwrap();
        let inst = m.group_place_turned(group, l1, 6.0, 5.8, rot, mirror).unwrap();
        assert_eq!(m.shaft_ids().unwrap().len(), 2);
        assert!((area(&m, slab) - (2.0 * was - 100.0)).abs() < 1e-6, "{rot} {mirror}: {}", area(&m, slab));
        let in_groups = |m: &Model| -> Vec<Option<i64>> {
            m.shaft_ids().unwrap().iter().map(|s| m.group_of("shaft", *s).unwrap()).collect()
        };
        let both = |v: Vec<Option<i64>>| v.contains(&Some(first)) && v.contains(&Some(inst));
        m.update_level(l2, "L2", 3.6).unwrap();
        assert_eq!(m.shaft_ids().unwrap().len(), 2);
        assert!(all_clear(&m), "{rot} {mirror}");
        assert!(both(in_groups(&m)));
        // an edit of the definition leaves both wells following
        m.group_finish_edit(first, &[], &[]).unwrap();
        m.update_level(l2, "L2", 3.2).unwrap();
        assert_eq!(m.shaft_ids().unwrap().len(), 2);
        assert!(all_clear(&m), "{rot} {mirror}");
        assert!(both(in_groups(&m)));
        assert!(m.check_integrity().unwrap().is_empty());
        for _ in 0..4 {
            m.undo().unwrap();
        }
        assert_eq!(m.shaft_ids().unwrap(), vec![well]);
        assert!((area(&m, slab) - was).abs() < 1e-9);
    }
}

#[test]
fn a_scaled_floor_knows_its_area_and_its_openings() {
    let (mut m, _, _, slab, _) = welled();
    let was = area(&m, slab);
    let cut = |m: &Model| -> f64 {
        m.shaft_ids().unwrap().iter().flat_map(|s| m.shaft_cuts(*s).unwrap()).map(|c| c.area).sum()
    };
    m.scale_elements(&[crate::Target::Slab(slab)], (-1.0, -1.0), 2.0, false).unwrap();
    assert!((area(&m, slab) - (300.0 + was)).abs() < 1e-6, "{}", area(&m, slab));
    assert!((cut(&m) - (100.0 - was)).abs() < 1e-6);
    m.undo().unwrap();
    // scaled away from over the stair
    m.scale_elements(&[crate::Target::Slab(slab)], (9.0, 9.0), 0.1, false).unwrap();
    assert!(m.shaft_ids().unwrap().is_empty());
    assert!((area(&m, slab) - 1.0).abs() < 1e-6, "{}", area(&m, slab));
    m.undo().unwrap();
    assert!((area(&m, slab) - was).abs() < 1e-9);
    assert!((cut(&m) - (100.0 - was)).abs() < 1e-6);
}

#[test]
fn the_wells_of_floor_and_ceiling_keep_their_own_places_in_a_group() {
    let (mut m, l1, l2, slab, stair) = welled();
    // the well of the ceiling is the older one
    let floor = m.sql().query_row("SELECT stype FROM slab WHERE id=?1", [slab], |r| r.get::<_, i64>(0)).unwrap();
    m.delete_slab(slab).unwrap();
    let thin = m.add_slab_type("C", &[LayerSpec { material: "Gypsum".into(), thickness: 0.02 }]).unwrap();
    let outer = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 9.0), (-1.0, 9.0)];
    m.add_ceiling(&crate::CeilingSpec { level: l1, slab_type: thin, height: 2.6, outer: outer.clone(), holes: vec![] }).unwrap();
    m.add_slab(&SlabSpec { level: l2, slab_type: floor, offset: 0.0, outer, holes: vec![] }).unwrap();
    let on = |m: &Model, level: i64| -> i64 {
        m.sql().query_row("SELECT id FROM shaft WHERE level=?1", [level], |r| r.get(0)).unwrap()
    };
    let (up, low) = (on(&m, l2), on(&m, l1));
    assert!(low < up, "{low} {up}");
    m.group_create("Stair", &[("stair", stair), ("shaft", up), ("shaft", low)]).unwrap();
    assert_eq!(m.pin(&[("shaft", up)]).unwrap(), 1);
    m.move_elements(&[crate::Target::Stair(stair)], (1.0, 2.0)).unwrap();
    let key = |m: &Model, shaft: i64| -> i64 {
        m.sql().query_row("SELECT key FROM group_member WHERE kind='shaft' AND ref=?1", [shaft], |r| r.get(0)).unwrap()
    };
    let (now_up, now_low) = (on(&m, l2), on(&m, l1));
    assert!(now_up != up && now_low != low);
    assert_eq!((key(&m, now_up), key(&m, now_low)), (up, low));
    assert!(m.is_pinned("shaft", now_up).unwrap() && !m.is_pinned("shaft", now_low).unwrap());
    m.undo().unwrap();
    assert_eq!((key(&m, up), key(&m, low)), (up, low));
    assert!(m.is_pinned("shaft", up).unwrap() && !m.is_pinned("shaft", low).unwrap());
}

#[test]
fn a_floor_that_follows_a_distributed_wall_off_the_stair_closes_its_opening() {
    use crate::{EdgeLink, LinkFace, SketchHost};
    use ddc_geom::sketch::{Sketch, SketchCurve};
    let (mut m, _, l2, slab, _) = welled();
    let was = area(&m, slab);
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let mut wall = |x: f64| {
        m.add_wall(&crate::WallSpec {
            a: (x, -1.0),
            b: (x, 9.0),
            level: l2,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap()
    };
    let (a, w, b) = (wall(-7.0), wall(9.0), wall(10.0));
    let c = [v2(-1.0, -1.0), v2(9.0, -1.0), v2(9.0, 9.0), v2(-1.0, 9.0)];
    let curves = (0..4).map(|k| SketchCurve::Line { a: c[k], b: c[(k + 1) % 4] }).collect();
    let link = EdgeLink { edge: 1, wall: w, face: LinkFace::Axis, offset: 0.0 };
    m.finish_linked_sketch(SketchHost::Slab(slab), &Sketch { curves }, &[link]).unwrap();
    assert!((area(&m, slab) - was).abs() < 1e-6);
    let ids = m.shaft_ids().unwrap();
    // the wall and the edge on it go to x = 1.5, short of the treads that need the well
    m.distribute_between(a, b, &[crate::Target::Wall(w)]).unwrap();
    assert!(m.shaft_ids().unwrap().is_empty());
    assert!((area(&m, slab) - 25.0).abs() < 1e-6, "{}", area(&m, slab));
    m.undo().unwrap();
    assert_eq!(m.shaft_ids().unwrap(), ids);
    assert!((area(&m, slab) - was).abs() < 1e-6);
}
