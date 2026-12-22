// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The clash check on every category that has a body: a brace through a beam is found, one that
//! ends on the beam is joined and is not, a column through a footing is found.

use ddc_geom::math::{v2, v3, V3};
use ddc_geom::member::Shape;
use ddc_geom::mep::clash::Body as Solid;
use ddc_geom::mep::{Domain, Section, Shape as MepShape, SystemKind};
use ddc_model::links::{clash_deep, Body};
use ddc_model::{
    BeamJoin, BeamSpec, BraceSpec, ClashParams, ClashSide, ColumnSpec, CompSpec, FootingSpec, FootingStep, Model, RunSpec, StripFootingSpec,
    CLASH_CATS,
};

fn pair(a: &str, b: &str) -> ClashParams {
    ClashParams { a: ClashSide::cats(&[a]), b: ClashSide::cats(&[b]), tolerance: 0.0, clearance: false }
}

#[test]
fn a_brace_through_a_beam_is_a_clash_and_one_that_ends_on_it_is_a_joint() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("IPE 200", &Shape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355").unwrap();
    let beam = m
        .add_beams(&[BeamSpec {
            top_level: None,
            level: l0,
            member_type: t,
            a: (0.0, 0.0, 3.0),
            b: (6.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::None,
            join_end: BeamJoin::None,
        }])
        .unwrap()[0];
    let brace = |a: (f64, f64, f64), b: (f64, f64, f64)| BraceSpec { level: l0, member_type: t, a, b, start: None, end: None, rotation: 0.0 };
    // one runs through the beam at mid span, one ends on its axis
    let ids = m.add_braces(&[brace((3.0, -1.5, 1.0), (3.0, 1.5, 5.0)), brace((4.0, 0.0, 3.0), (4.0, 2.0, 1.0))]).unwrap();
    let hits = m.clash_find(&pair("brace", "beam")).unwrap();
    let found: Vec<_> = hits.iter().map(|h| (h.a.clone(), h.b.clone())).collect();
    assert_eq!(found, vec![(("beam".to_string(), beam), ("brace".to_string(), ids[0]))], "{hits:?}");
    // the same hit from the other side, and by the name of the category the person picks
    assert_eq!(m.clash_find(&pair("beam", "brace")).unwrap().len(), 1);
}

#[test]
fn a_column_through_a_footing_is_a_clash() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("HEA 200", &Shape::I { h: 0.19, b: 0.2, tw: 0.0065, tf: 0.01 }, "S355").unwrap();
    let col = m
        .add_columns(&[ColumnSpec { level: l0, top_level: None, member_type: t, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None }])
        .unwrap()[0];
    let pad = m
        .add_footing(&FootingSpec {
            level: l0,
            column: None,
            at: (0.0, 0.0),
            rotation: 0.0,
            round: false,
            steps: vec![FootingStep { w: 1.0, l: 1.0, h: 0.5 }],
            top_offset: 1.0,
            material: "concrete".into(),
        })
        .unwrap();
    let hits = m.clash_find(&pair("footing", "column")).unwrap();
    let found: Vec<_> = hits.iter().map(|h| (h.a.clone(), h.b.clone())).collect();
    assert_eq!(found, vec![(("column".to_string(), col), ("footing".to_string(), pad))], "{hits:?}");
}

fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Body {
    let pos = (0..8)
        .map(|k| [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }])
        .collect();
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let tri = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
    Body { pos, tri }
}

/// Bodies that only touch face to face (a column on its footing, a stair or a family on a slab, a
/// roof on a wall top, a railing on a stair) are no clash; ones that go into each other are.
#[test]
fn touching_bodies_are_no_clash_and_penetrating_ones_are() {
    let slab = cuboid([0.0, 0.0, -0.2], [4.0, 4.0, 0.0]);
    // standing on it, flush; with a tolerance gap; a corner column inside the footprint
    for lo in [0.0, 0.0005, -0.0005] {
        let on = cuboid([1.0, 1.0, lo], [1.3, 1.3, 3.0]);
        assert!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&on), 0.001, 1).is_empty(), "lo {lo}");
    }
    // side by side sharing a face (a roof slab on the wall top is the same contact turned)
    let wall = cuboid([4.0, 0.0, 0.0], [4.2, 4.0, 3.0]);
    assert!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&wall), 0.001, 1).is_empty());
    // a body that is rotated 45 degrees, resting on the slab with an edge on its plane
    let k = std::f64::consts::FRAC_1_SQRT_2 * 0.5;
    let tilt = Body {
        pos: vec![[2.0, 2.0 - k, 0.0], [2.0 + k, 2.0, 0.0], [2.0, 2.0 + k, 0.0], [2.0 - k, 2.0, 0.0], [2.0, 2.0, 1.0]],
        tri: vec![[0, 2, 1], [0, 3, 2], [0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
    };
    assert!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&tilt), 0.001, 1).is_empty());
    // a real penetration of 5 cm and one through it
    for lo in [-0.05, -1.0] {
        let into = cuboid([1.0, 1.0, lo], [1.3, 1.3, 3.0]);
        assert_eq!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&into), 0.001, 1).len(), 1, "lo {lo}");
    }
    // one body wholly inside another
    let inner = cuboid([1.0, 1.0, -0.15], [1.3, 1.3, -0.05]);
    assert_eq!(clash_deep(std::slice::from_ref(&slab), std::slice::from_ref(&inner), 0.001, 1).len(), 1);
}

#[test]
fn a_column_standing_on_its_footing_is_no_clash() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("HEA 200", &Shape::I { h: 0.19, b: 0.2, tw: 0.0065, tf: 0.01 }, "S355").unwrap();
    m.add_columns(&[ColumnSpec { level: l0, top_level: None, member_type: t, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None }]).unwrap();
    m.add_footing(&FootingSpec {
        level: l0,
        column: None,
        at: (0.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.0, l: 1.0, h: 0.5 }],
        top_offset: 0.0,
        material: "concrete".into(),
    })
    .unwrap();
    let hits = m.clash_find(&pair("footing", "column")).unwrap();
    assert!(hits.is_empty(), "{hits:?}");
}

/// A family is tested by its real body: a column under a table top, between its legs, is no clash
/// (the box of the table holds it); one that goes up through the top is.
#[test]
fn a_family_is_tested_by_its_body_not_by_its_box() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let fam = m.load_library_family("Table").unwrap();
    let ty = m.comp_type_id(fam, "1600x800").unwrap().unwrap();
    m.add_component(&CompSpec::at(l0, ty, 0.0, 0.0)).unwrap();
    let t = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    let col = |top: f64| ColumnSpec { level: l0, top_level: None, member_type: t, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: top, rotation: 0.0, top_at: None };
    let c = m.add_columns(&[col(0.5)]).unwrap()[0];
    assert!(m.clash_find(&pair("comp", "column")).unwrap().is_empty());
    m.delete_column(c).unwrap();
    m.add_columns(&[col(1.2)]).unwrap();
    assert_eq!(m.clash_find(&pair("comp", "column")).unwrap().len(), 1);
}

fn strip(level: i64) -> StripFootingSpec {
    StripFootingSpec {
        level,
        wall: None,
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        bulge: 0.0,
        width: 0.6,
        depth: 0.4,
        ecc: 0.0,
        top_offset: 0.0,
        material: "concrete".into(),
    }
}

/// A pipe across the strip at depth `z`, 100 mm.
fn pipe(m: &mut Model, level: i64, z: f64) -> i64 {
    let sys = m.add_mep_system(&format!("CW {z}"), SystemKind::ColdWater).unwrap();
    let s = Section::new(Domain::Pipe, MepShape::Round { d: 0.1 });
    m.add_mep_run(&RunSpec::new(sys, level, s, vec![(3.0, -2.0, z), (3.0, 2.0, z)])).unwrap()
}

/// A surface that goes through an opening does not touch the body; beside the opening it does.
#[test]
fn a_surface_through_an_opening_is_no_clash() {
    let sq = |a: f64, b: f64| vec![v2(a, a), v2(b, a), v2(b, b), v2(a, b)];
    let slab = Solid::prism_with_holes(&sq(0.0, 4.0), &[sq(1.0, 3.0)], -0.2, 0.0);
    let tris = |b: &Body| -> Vec<[V3; 3]> {
        b.tri.iter().map(|t| t.map(|i| v3(b.pos[i as usize][0], b.pos[i as usize][1], b.pos[i as usize][2]))).collect()
    };
    // free in the opening, and flush with all four sides of it
    for (a, b) in [(1.5, 2.5), (1.0, 3.0)] {
        let through = cuboid([a, a, -1.0], [b, b, 1.0]);
        assert_eq!(slab.surface_inside(&tris(&through), 0.001), None, "{a}..{b}");
    }
    // 10 cm into the edge of the opening
    let hit = slab.surface_inside(&tris(&cuboid([0.9, 1.5, -1.0], [2.0, 2.5, 1.0])), 0.001).expect("a clash");
    assert!((hit.min.x - 0.9).abs() < 1e-6 && (hit.max.x - 1.0).abs() < 0.002, "{hit:?}");
    // a slab thinner than the tolerance is still gone through
    let plain = Solid::prism_with_holes(&sq(0.0, 4.0), &[], -0.2, 0.0);
    assert!(plain.surface_inside(&tris(&cuboid([1.5, 1.5, -1.0], [2.5, 2.5, 1.0])), 0.5).is_some());
}

/// The clearance is in the section of the run already: a gap below it is found, one above is not.
#[test]
fn a_clearance_is_kept_from_a_footing() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    // the underside of the strip is at -0.4: the pipe is 30 mm below it
    let p = pipe(&mut m, l0, -0.48);
    let find = |m: &Model, tolerance: f64| {
        m.clash_find(&ClashParams { tolerance, clearance: true, ..pair("pipe", "footing") }).unwrap()
    };
    assert!(m.clash_find(&pair("pipe", "footing")).unwrap().is_empty());
    let hits = find(&m, 0.05);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].a == ("pipe".to_string(), p) || hits[0].b == ("pipe".to_string(), p));
    assert!(find(&m, 0.02).is_empty());
}

#[test]
fn a_level_filter_and_the_group_of_a_strip_footing_find_the_same_pair() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    pipe(&mut m, l0, -0.2);
    let on = |level: i64| {
        let mut p = pair("pipe", "footing");
        p.b.level = Some(level);
        p
    };
    let hits = m.clash_find(&on(l0)).unwrap();
    assert_eq!(hits.len(), 1);
    // the box is the crossing itself: 0.6 m along the pipe, its diameter across
    let d = [0, 1, 2].map(|k| hits[0].hi[k] - hits[0].lo[k]);
    assert!((d[1] - 0.6).abs() < 0.01 && d[0] < 0.12 && d[0] > 0.08 && d[2] > 0.08, "{d:?}");
    assert!(m.clash_find(&on(l1)).unwrap().is_empty());
    let key = m.clash_group_key(&hits[0].a, &hits[0].b).unwrap();
    assert_eq!(m.clash_group_hits(&key).unwrap().len(), 1);
}

/// The status of a pair goes with its brace and comes back with undo.
#[test]
fn deleting_a_brace_takes_its_pairs_and_undo_brings_them_back() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    let t = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    let b = m
        .add_braces(&[BraceSpec { level: l0, member_type: t, a: (2.0, -2.0, -1.2), b: (2.0, 2.0, 0.8), start: None, end: None, rotation: 0.0 }])
        .unwrap()[0];
    let p = pair("brace", "footing");
    let hits = m.clash_find(&p).unwrap();
    assert_eq!(hits.len(), 1);
    m.clash_merge(&p.test_key(), &hits).unwrap();
    m.delete_struct("brace", b).unwrap();
    assert!(m.clash_items().unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.clash_items().unwrap().len(), 1);
}

/// Extents of a footing by its kind and by its table; an empty model has no pairs.
#[test]
fn bounds_of_footings_and_an_empty_model() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    assert!(m.clash_find(&ClashParams { a: ClashSide::cats(&CLASH_CATS), b: ClashSide::cats(&CLASH_CATS), ..Default::default() }).unwrap().is_empty());
    let id = m.add_strip_footings(&[strip(l0)]).unwrap()[0];
    let b = m.clash_element_bounds(&[("strip_footing".to_string(), id), ("strip_footing".to_string(), id + 1)]).unwrap();
    let have = b[0].expect("a body");
    assert!((have.min.z + 0.4).abs() < 1e-6 && have.max.z.abs() < 1e-6, "{have:?}");
    assert_eq!(b[1], None);
}

/// Ten thousand braces side by side: every one is checked, none touches another, and the check
/// stops when it is told to.
#[test]
fn ten_thousand_braces_are_checked_and_can_be_cancelled() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    m.add_strip_footings(&[strip(l0)]).unwrap();
    let t = m.add_member_type("HEA 100", &Shape::I { h: 0.096, b: 0.1, tw: 0.005, tf: 0.008 }, "S355").unwrap();
    let all: Vec<BraceSpec> = (0..10_000)
        .map(|i| {
            let (x, y) = ((i % 100) as f64 * 2.0, 5.0 + (i / 100) as f64 * 3.0);
            BraceSpec { level: l0, member_type: t, a: (x, y, 0.0), b: (x, y + 2.0, 2.0), start: None, end: None, rotation: 0.0 }
        })
        .collect();
    m.add_braces(&all).unwrap();
    let input = m.clash_input(&pair("brace", "brace")).unwrap();
    assert_eq!(input.len(), 10_000);
    assert!(input.run(&|_, _| true).is_empty());
    let asked = std::cell::Cell::new(0);
    input.run(&|_, _| {
        asked.set(asked.get() + 1);
        asked.get() < 5
    });
    assert!(asked.get() <= 6, "{}", asked.get());
}
