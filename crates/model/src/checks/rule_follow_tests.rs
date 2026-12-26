// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{LayerSpec, Model, OpeningSpec, SlabSpec, StairSpec, WallSpec};

fn found(m: &Model, rule: &str) -> Vec<Finding> {
    run_all(m, Some(&[rule]), &CheckScope::All, 100).unwrap()
}

fn base() -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 2.8).unwrap();
    let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    (m, l1, l2, t)
}

fn wall(m: &mut Model, level: i64, t: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
    m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 2.5, wall_type: t, offset0: None }).unwrap()
}

#[test]
fn a_room_higher_than_its_storey_is_found() {
    let (mut m, l1, l2, _) = base();
    let st = m.add_slab_type("S", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(-2.0, -2.0), (12.0, -2.0), (12.0, 8.0), (-2.0, 8.0)];
    m.add_level("Reference", 1.4).unwrap();
    m.add_slab(&SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    let room = |h: f64, n: &str| crate::RoomSpec { level: l1, name: n.into(), number: n.into(), point: (1.0, 1.0), height: h };
    let tall = m.add_room(&room(3.0, "1")).unwrap();
    m.add_room(&room(2.8, "2")).unwrap();
    let got = found(&m, "room_above_storey");
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].elements, vec![("room".to_string(), tall)]);
}

#[test]
fn a_stair_arriving_over_the_hole_is_found() {
    let (mut m, l1, l2, _) = base();
    let st = m.add_slab_type("S", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(-2.0, -2.0), (12.0, -2.0), (12.0, 8.0), (-2.0, 8.0)];
    let slab = m.add_slab(&SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: ring.clone(), holes: vec![] }).unwrap();
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (1.0, 1.0), 0.0)).unwrap();
    m.cut_stair_well(stair, 0.05).unwrap();
    assert!(found(&m, "stair_no_arrival").is_empty(), "floor right at the last riser");
    let hole = vec![(1.0, -0.5), (9.0, -0.5), (9.0, 2.5), (1.0, 2.5)];
    m.set_slab_boundary(slab, &ring, &[hole]).unwrap();
    let got = found(&m, "stair_no_arrival");
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].elements, vec![("stair".to_string(), stair)]);
}

#[test]
fn a_partition_ending_inside_a_window_is_found() {
    let (mut m, l1, _, t) = base();
    let host = wall(&mut m, l1, t, (0.0, 0.0), (8.0, 0.0));
    m.add_opening(host, &OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() }).unwrap();
    wall(&mut m, l1, t, (5.0, 0.0), (5.0, 3.0));
    assert!(found(&m, "wall_in_opening").is_empty(), "beside the window");
    let into = wall(&mut m, l1, t, (2.6, 0.0), (2.6, 3.0));
    let got = found(&m, "wall_in_opening");
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].elements[0], ("wall".to_string(), into));
}

#[test]
fn a_grid_the_building_left_is_found() {
    let (mut m, l1, _, t) = base();
    wall(&mut m, l1, t, (0.0, 0.0), (8.0, 0.0));
    m.add_grid_row("A", (-1.0, 0.0), (9.0, 0.0), (0.0, 20.0), 2).unwrap();
    let got = found(&m, "grid_clear");
    assert_eq!(got.len(), 1, "{got:?}");
}
