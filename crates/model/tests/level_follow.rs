// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::*;

/// A house: two storeys of 3 m, four walls and a room upstairs, a gable roof the walls end on.
fn house() -> (Model, i64, i64, [i64; 4], i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let top = m.add_level("Roof", 6.0).unwrap();
    let t = m.add_wall_type("ext", &[LayerSpec { material: "brick".into(), thickness: 0.3 }]).unwrap();
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let walls = std::array::from_fn(|i| {
        let w = WallSpec { a: pts[i], b: pts[(i + 1) % 4], level: l2, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&w).unwrap()
    });
    let room = m.add_room(&RoomSpec { level: l2, name: "R".into(), number: "1".into(), point: (4.0, 3.0), height: 3.0 }).unwrap();
    let st = m.add_slab_type("roof", &[LayerSpec { material: "tile".into(), thickness: 0.2 }]).unwrap();
    let kind = RoofKind::Footprint { ring: pts.to_vec(), slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level: top, slab_type: st, offset: 0.0, overhang: 0.3, fascia: 0.0, kind }).unwrap();
    m.set_roof_walls(roof, &walls).unwrap();
    (m, l2, top, walls, room)
}

/// The highest point of each wall above the model's zero, and the room's height.
fn state(m: &Model, walls: &[i64; 4], room: i64) -> (Vec<f64>, f64) {
    let tops = walls
        .iter()
        .map(|w| {
            let z: f64 = m.sql().query_row("SELECT l.elevation + w.base_offset FROM wall w JOIN level l ON l.id=w.level WHERE w.id=?1", [w], |r| r.get(0)).unwrap();
            let h: f64 = m.sql().query_row("SELECT height FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
            let top = m.wall_top_profile(*w).unwrap();
            z + top.map_or(h, |p| p.iter().map(|q| q.1).fold(0.0, f64::max))
        })
        .collect();
    let h = m.sql().query_row("SELECT height FROM room WHERE id=?1", [room], |r| r.get(0)).unwrap();
    (tops, h)
}

#[test]
fn gables_and_rooms_follow_a_lower_storey() {
    let (mut m, l2, top, walls, room) = house();
    let before = state(&m, &walls, room);
    m.update_level(l2, "L2", 2.8).unwrap();
    m.update_level(top, "Roof", 5.6).unwrap();
    let after = state(&m, &walls, room);
    for (a, b) in before.0.iter().zip(&after.0) {
        assert!((a - 0.4 - b).abs() < 1e-3, "tops {:?} then {:?}: the roof and its gables came down by 0.4", before.0, after.0);
    }
    assert!((after.1 - 2.8).abs() < 1e-9, "room height {}", after.1);
    m.undo().unwrap();
    m.undo().unwrap();
    let back = state(&m, &walls, room);
    assert!(back.0.iter().zip(&before.0).all(|(a, b)| (a - b).abs() < 1e-9) && back.1 == before.1, "{back:?} {before:?}");
}

fn height(m: &Model, room: i64) -> f64 {
    m.sql().query_row("SELECT height FROM room WHERE id=?1", [room], |r| r.get(0)).unwrap()
}

#[test]
fn a_height_typed_by_hand_stays_though_it_equals_the_storey() {
    let (mut m, l2, top, _, room) = house();
    let spec = |h| RoomSpec { level: l2, name: "R".into(), number: "1".into(), point: (4.0, 3.0), height: h };
    m.update_room(room, &spec(2.5)).unwrap();
    m.update_room(room, &spec(3.0)).unwrap();
    m.update_level(top, "Roof", 5.6).unwrap();
    assert!((height(&m, room) - 3.0).abs() < 1e-9, "{}", height(&m, room));
}

#[test]
fn a_room_from_before_the_marks_is_left_and_named() {
    let (mut m, l2, top, _, room) = house();
    m.sql().execute("UPDATE meta SET value=?1 WHERE key='rooms_unmarked'", [room]).unwrap();
    let before = m.level_elevations().unwrap();
    m.update_level(top, "Roof", 6.4).unwrap();
    assert!((height(&m, room) - 3.0).abs() < 1e-9);
    assert!(m.storey_leftovers(&before).unwrap().iter().any(|x| (x.0, x.1) == ("room", room)));
    let fresh = m.add_room(&RoomSpec { level: l2, name: "N".into(), number: "2".into(), point: (2.0, 2.0), height: 3.4 }).unwrap();
    m.update_level(top, "Roof", 6.0).unwrap();
    assert!((height(&m, fresh) - 3.0).abs() < 1e-9, "a room made since follows");
}

#[test]
fn a_room_with_its_own_height_is_left_alone() {
    let (mut m, _, top, _, room) = house();
    m.sql().execute("UPDATE room SET height=2.5 WHERE id=?1", [room]).unwrap();
    m.update_level(top, "Roof", 5.6).unwrap();
    let h: f64 = m.sql().query_row("SELECT height FROM room WHERE id=?1", [room], |r| r.get(0)).unwrap();
    assert!((h - 2.5).abs() < 1e-9);
}

#[test]
fn a_raised_storey_names_the_walls_left_short() {
    let (mut m, l2, ..) = house();
    let l1: i64 = m.sql().query_row("SELECT id FROM level WHERE name='L1'", [], |r| r.get(0)).unwrap();
    let t = m.add_wall_type("in", &[LayerSpec { material: "brick".into(), thickness: 0.1 }]).unwrap();
    let w = WallSpec { a: (1.0, 1.0), b: (5.0, 1.0), level: l1, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    let wall = m.add_wall(&w).unwrap();
    let before = m.level_elevations().unwrap();
    m.update_level(l2, "L2", 3.4).unwrap();
    let left = m.storey_leftovers(&before).unwrap();
    assert!(left.iter().any(|x| x.0 == "wall" && x.1 == wall), "{left:?}");
}
