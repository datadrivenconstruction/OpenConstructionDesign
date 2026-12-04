// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Each edge of an outline roof can overhang by its own amount: the plane of an edge stays, so
//! the eave of a longer overhang sits lower. The overhangs survive edits of the roof and undo.

use ddc_model::{LayerSpec, Model, RoofKind, RoofSpec};

fn roof() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let st = m.add_slab_type("R", &[LayerSpec { material: "tile".into(), thickness: 0.1 }]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let id = m
        .add_roof(&RoofSpec {
            level: l,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Footprint { ring, slopes: vec![Some(45.0); 4], mansard: None },
        })
        .unwrap();
    (m, id)
}

fn top(m: &Model, id: i64, x: f64, y: f64) -> Option<f64> {
    m.roof_geometry(id).unwrap().top_at(ddc_geom::v2(x, y))
}

#[test]
fn an_edge_overhangs_by_its_own_amount_and_undo_takes_it_back() {
    let (mut m, id) = roof();
    assert_eq!(m.roof_edge_overhangs(id).unwrap(), vec![None; 4]);
    assert!(top(&m, id, 5.0, -0.5).is_none(), "no overhang yet");
    m.set_roof_edge_overhangs(id, &[Some(1.0), None, Some(0.5), None]).unwrap();
    assert_eq!(m.roof_edge_overhangs(id).unwrap(), vec![Some(1.0), None, Some(0.5), None]);
    let z = top(&m, id, 5.0, -0.5).expect("the south plane runs out to its overhang");
    assert!((z - 2.5).abs() < 1e-9, "{z}");
    assert!(top(&m, id, 5.0, -1.2).is_none());
    assert!(top(&m, id, 5.0, 6.7).is_none() && top(&m, id, 5.0, 6.4).is_some());
    assert!(top(&m, id, 10.2, 3.0).is_none(), "the east edge takes the roof's own overhang, 0");
    m.undo().unwrap();
    assert_eq!(m.roof_edge_overhangs(id).unwrap(), vec![None; 4]);
    assert!(top(&m, id, 5.0, -0.5).is_none());
}

#[test]
fn edge_overhangs_survive_an_edit_of_the_roof_and_bad_lists_are_refused() {
    let (mut m, id) = roof();
    m.set_roof_edge_overhangs(id, &[Some(1.0), None, None, None]).unwrap();
    let mut s = m.roof(id).unwrap();
    s.offset = 4.0;
    m.update_roof(id, &s).unwrap();
    assert_eq!(m.roof_edge_overhangs(id).unwrap()[0], Some(1.0));
    assert!(m.set_roof_edge_overhangs(id, &[Some(1.0)]).is_err(), "one per edge");
    assert!(m.set_roof_edge_overhangs(id, &[Some(-1.0), None, None, None]).is_err());
    assert!(m.set_roof_edge_overhangs(id, &[Some(f64::NAN), None, None, None]).is_err());
    assert_eq!(m.roof_edge_overhangs(id).unwrap()[0], Some(1.0), "a refused list changes nothing");
}
