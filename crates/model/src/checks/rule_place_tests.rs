// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{CompSpec, LayerSpec, RailingHost, RailingSpec, ShaftSpec, SlabSpec, StairSpec};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

/// Three levels 3 m apart with a 10 x 10 m slab on each.
fn three() -> (Model, [i64; 3]) {
    let mut m = Model::open(":memory:").unwrap();
    let ls = [0.0, 3.0, 6.0].map(|z| m.add_level(&format!("L{}", z as i64 / 3 + 1), z).unwrap());
    let st = m.add_slab_type("S200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    for l in ls {
        let s = SlabSpec { level: l, slab_type: st, offset: 0.0, outer: rect(0.0, 0.0, 10.0, 10.0), holes: vec![] };
        m.add_slab(&s).unwrap();
    }
    (m, ls)
}

fn run(m: &Model, rule: &str) -> Vec<Finding> {
    run_all(m, Some(&[rule]), &CheckScope::All, 50).unwrap()
}

fn grille(m: &mut Model, level: i64, z: f64) -> i64 {
    let f = m.load_library_family("Exhaust Grille").unwrap();
    let t = m.comp_type_id(f, "200x200").unwrap().unwrap();
    let mut s = CompSpec::at(level, t, 2.0, 2.0);
    s.at.2 = z;
    m.add_component(&s).unwrap()
}

#[test]
fn a_fixture_one_storey_too_high_or_under_its_level_is_found() {
    let (mut m, [_, l2, l3]) = three();
    let ok = grille(&mut m, l2, 0.0);
    let high = grille(&mut m, l2, 3.0);
    let top = grille(&mut m, l3, 3.0);
    let low = grille(&mut m, l2, -1.0);
    let found = run(&m, "off_level");
    let on = |id: i64| found.iter().filter(|f| f.elements.contains(&("comp".to_string(), id))).count();
    assert_eq!((on(ok), on(high), on(top), on(low)), (0, 1, 1, 1), "{found:?}");
    let f = found.iter().find(|f| f.elements[0].1 == high).unwrap();
    assert_eq!(f.msg_key, "ai.check.off_level_above");
    assert_eq!(f.args[1].1, "6.000");
    assert_eq!(found.iter().find(|f| f.elements[0].1 == low).unwrap().msg_key, "ai.check.off_level_below");
}

#[test]
fn a_drawn_railing_under_its_level_is_found() {
    let (mut m, [l1, l2, _]) = three();
    let on = m.add_railing(&RailingSpec::new(l2, RailingHost::Path(vec![(0.0, 0.0, 0.0), (3.0, 0.0, 0.0)]))).unwrap();
    let under = m.add_railing(&RailingSpec::new(l2, RailingHost::Path(vec![(0.0, 1.0, -3.0), (3.0, 1.0, -3.0)]))).unwrap();
    let ground = m.add_railing(&RailingSpec::new(l1, RailingHost::Path(vec![(0.0, 2.0, 0.0), (3.0, 2.0, 0.0)]))).unwrap();
    let ids: Vec<i64> = run(&m, "off_level").iter().map(|f| f.elements[0].1).collect();
    assert_eq!(ids, vec![under], "on {on}, ground {ground}");
}

#[test]
fn a_shaft_that_cuts_nothing_is_found_and_one_on_level_two_cuts() {
    let (mut m, [_, l2, l3]) = three();
    let cuts = m
        .add_shaft(&ShaftSpec { level: l2, top_level: l3, base_offset: 0.0, top_offset: 0.0, ring: rect(1.0, 1.0, 3.0, 3.0) })
        .unwrap();
    let outside = m
        .add_shaft(&ShaftSpec { level: l2, top_level: l3, base_offset: 0.0, top_offset: 0.0, ring: rect(20.0, 1.0, 22.0, 3.0) })
        .unwrap();
    let ids: Vec<i64> = run(&m, "shaft_cuts_nothing").iter().map(|f| f.elements[0].1).collect();
    assert_eq!(ids, vec![outside], "shaft {cuts} cuts the slabs of L2 and L3");
}

#[test]
fn a_stair_running_out_of_its_shaft_is_found() {
    let (mut m, [l1, l2, _]) = three();
    // a 1.2 m wide straight flight up 3 m runs about 4.5 m along x, a landing may follow
    let ring = rect(0.5, 0.5, 8.0, 2.5);
    let shaft = m.add_shaft(&ShaftSpec { level: l1, top_level: l2, base_offset: 0.0, top_offset: 0.5, ring }).unwrap();
    let inside = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.5), 0.0)).unwrap();
    assert!(run(&m, "stair_outside_shaft").is_empty(), "stair {inside} is inside");
    let out = m.add_stair(&StairSpec::straight(l1, l2, (6.0, 1.5), 0.0)).unwrap();
    let found = run(&m, "stair_outside_shaft");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].elements, vec![("stair".to_string(), out), ("shaft".to_string(), shaft)]);
    assert!(found[0].measure.unwrap().value > 1.0, "{:?}", found[0].measure);
    // a stair far from any shaft is no business of this rule
    m.add_stair(&StairSpec::straight(l1, l2, (1.0, 6.0), 0.0)).unwrap();
    assert_eq!(run(&m, "stair_outside_shaft").len(), 1);
}

#[test]
fn the_critic_sees_the_placement_rules() {
    let (mut m, [_, l2, _]) = three();
    grille(&mut m, l2, 3.0);
    let found = realism::critique(&m, &CheckScope::All).unwrap();
    assert!(found.iter().any(|f| f.rule == "off_level"), "{found:?}");
}

#[test]
fn the_storey_band_of_the_top_level_is_one_storey() {
    let (m, [l1, _, l3]) = three();
    assert_eq!(m.storey_band(l1).unwrap(), (0.0, 3.0));
    assert_eq!(m.storey_band(l3).unwrap(), (6.0, 9.0));
}

#[test]
fn an_opening_through_one_floor_is_no_case_round_the_stair() {
    let (mut m, [l1, l2, _]) = three();
    m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.5), 0.0)).unwrap();
    // drawn by hand over the upper half of the flight, as deep as the floor
    let ring = rect(3.0, 0.8, 6.0, 2.2);
    m.add_shaft(&ShaftSpec { level: l2, top_level: l2, base_offset: -0.2, top_offset: 0.0, ring }).unwrap();
    assert!(run(&m, "stair_outside_shaft").is_empty());
}
