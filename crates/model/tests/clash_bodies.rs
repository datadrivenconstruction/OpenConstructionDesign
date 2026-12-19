// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The clash check on every category that has a body: a brace through a beam is found, one that
//! ends on the beam is joined and is not, a column through a footing is found.

use ddc_geom::member::Shape;
use ddc_model::{BeamJoin, BeamSpec, BraceSpec, ClashParams, ClashSide, ColumnSpec, FootingSpec, FootingStep, Model};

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
