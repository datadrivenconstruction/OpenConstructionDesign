// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The clash check on every category that has a body: a brace through a beam is found, one that
//! ends on the beam is joined and is not, a column through a footing is found.

use ddc_geom::member::Shape;
use ddc_model::links::{clash_deep, Body};
use ddc_model::{CompSpec, BeamJoin, BeamSpec, BraceSpec, ClashParams, ClashSide, ColumnSpec, FootingSpec, FootingStep, Model};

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
