// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::curtain::Section;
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

/// Basement -2.8, storeys at 0, 3.2 and 6.1, top at 9.0: the ground floor goes from 3.2 to 3.5 m.
#[test]
fn a_higher_storey_moves_only_what_stands_above_it() {
    let mut m = Model::open(":memory:").unwrap();
    let z = [("B", -2.8), ("L1", 0.0), ("L2", 3.2), ("L3", 6.1), ("Top", 9.0)];
    let lv = z.map(|(n, z)| m.add_level(n, z).unwrap());
    let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let wall = |m: &mut Model, level: usize, x: f64, height: f64| {
        let w = WallSpec { a: (x, 0.0), b: (x, 4.0), level: lv[level], base_offset: 0.0, height, wall_type: t, offset0: None };
        m.add_wall(&w).unwrap()
    };
    let height = |m: &Model, table: &str, id: i64| -> f64 {
        m.sql().query_row(&format!("SELECT height FROM {table} WHERE id=?1"), [id], |r| r.get(0)).unwrap()
    };
    // walls that end at the next level, and one of the ground floor that stands free
    let full: Vec<i64> = [2.8, 3.2, 2.9, 2.9].iter().enumerate().map(|(i, h)| wall(&mut m, i, 0.0, *h)).collect();
    for (w, up) in full.iter().zip(&lv[1..]) {
        let bound: bool = m
            .sql()
            .query_row("SELECT EXISTS(SELECT 1 FROM constraint_rule WHERE kind='top_level' AND walls=?1)", [format!("{w} {up}")], |r| r.get(0))
            .unwrap();
        if !bound {
            m.add_constraint(&ConstraintSpec { kind: ConstraintKind::TopToLevel, walls: vec![*w, *up], value: Some(0.0) }).unwrap();
        }
    }
    let free = wall(&mut m, 1, 2.0, 1.1);
    // a room of the second storey that is as high as the storey is while the levels move one by one
    let pts = [(10.0, 0.0), (14.0, 0.0), (14.0, 4.0), (10.0, 4.0)];
    for i in 0..4 {
        let w = WallSpec { a: pts[i], b: pts[(i + 1) % 4], level: lv[2], base_offset: 0.0, height: 2.0, wall_type: t, offset0: None };
        m.add_wall(&w).unwrap();
    }
    let hall = RoomSpec { level: lv[2], name: "Hall".into(), number: "1".into(), point: (12.0, 2.0), height: 3.2 };
    let hall = m.add_room(&hall).unwrap();
    let state = |m: &Model| {
        let e: Vec<f64> = m.level_list().unwrap().iter().map(|l| l.2).collect();
        let h: Vec<f64> = full.iter().chain([&free]).map(|w| height(m, "wall", *w)).collect();
        (e, h, height(m, "room", hall))
    };
    let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9);
    let before = state(&m);
    m.update_levels(&[
        (lv[1], "L1".into(), 0.0),
        (lv[2], "L2".into(), 3.5),
        (lv[3], "L3".into(), 6.4),
        (lv[4], "Top".into(), 9.3),
    ])
    .unwrap();
    let (e, h, room) = state(&m);
    assert!(near(&e, &[-2.8, 0.0, 3.5, 6.4, 9.3]), "{e:?}");
    assert!(near(&h, &[2.8, 3.5, 2.9, 2.9, 1.1]), "only the ground floor's bound wall grows: {h:?}");
    assert!((room - 3.2).abs() < 1e-9, "the second storey kept its 2.9 m, so its room keeps 3.2 m: {room}");
    m.undo().unwrap();
    let back = state(&m);
    assert!(near(&back.0, &before.0) && near(&back.1, &before.1) && back.2 == before.2, "one undo step");
}

/// The level goes up past the next one, which moves on as well: no wall is turned over on the way.
#[test]
fn levels_that_move_together_are_one_step() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("A", 0.0).unwrap();
    let b = m.add_level("B", 3.0).unwrap();
    let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (4.0, 0.0), level: a, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    let w = m.add_wall(&w).unwrap();
    m.add_constraint(&ConstraintSpec { kind: ConstraintKind::TopToLevel, walls: vec![w, b], value: Some(0.0) }).unwrap();
    m.update_levels(&[(a, "A".into(), 3.5), (b, "B".into(), 6.3)]).unwrap();
    let h: f64 = m.sql().query_row("SELECT height FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
    assert!((h - 2.8).abs() < 1e-9, "6.3 - 3.5: {h}");
    // a bad one among them writes none
    let z = |m: &Model| m.level_list().unwrap().iter().map(|l| l.2).collect::<Vec<_>>();
    assert!(m.update_levels(&[(a, "A".into(), 1.0), (b, "A".into(), 4.0)]).is_err());
    assert_eq!(z(&m), [3.5, 6.3]);
}

/// L2 and L3 are linked 3 m apart.
#[test]
fn linked_levels_keep_their_distance_or_nothing_moves() {
    let mut m = Model::open(":memory:").unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let l3 = m.add_level("L3", 6.0).unwrap();
    let link = ConstraintSpec { kind: ConstraintKind::LevelGap, walls: vec![l2, l3], value: None };
    m.add_constraint(&link).unwrap();
    let is = |m: &Model, want: [f64; 2]| {
        let z: Vec<f64> = m.level_list().unwrap().iter().map(|l| l.2).collect();
        assert!(z.len() == 2 && z.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{z:?}, not {want:?}");
    };
    m.update_levels(&[(l2, "L2".into(), 3.4), (l3, "L3".into(), 6.4)]).unwrap();
    is(&m, [3.4, 6.4]);
    let e = m.update_levels(&[(l2, "L2".into(), 3.8), (l3, "L3".into(), 6.9)]).unwrap_err();
    assert!(matches!(e, Error::Conflict(_)) && e.to_string().contains("level_gap"), "{e}");
    is(&m, [3.4, 6.4]);
    // the linked one follows when it is not in the list
    m.update_levels(&[(l2, "L2".into(), 3.5)]).unwrap();
    is(&m, [3.5, 6.5]);
    m.undo().unwrap();
    m.undo().unwrap();
    is(&m, [3.0, 6.0]);
}

/// Two levels that come to stand at one height leave the wall between them no height.
#[test]
fn a_wall_left_without_height_refuses_all_the_levels() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("A", 0.0).unwrap();
    let b = m.add_level("B", 3.0).unwrap();
    let c = m.add_level("C", 6.0).unwrap();
    let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (4.0, 0.0), level: a, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    // held by the levels on both ends
    let w = m.add_arc_wall_bound(&w, 0.0).unwrap();
    let was = m.level_list().unwrap();
    for low in [3.5, 3.0] {
        let e = m.update_levels(&[(a, "A1".into(), 3.5), (b, "B1".into(), low), (c, "C1".into(), 9.0)]).unwrap_err();
        assert!(matches!(e, Error::Conflict(_)) && e.to_string().contains("top_level"), "{e}");
        assert_eq!(m.level_list().unwrap(), was, "names and elevations stay");
        let h: f64 = m.sql().query_row("SELECT height FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        assert_eq!(h, 3.0);
    }
}

#[test]
fn a_curtain_wall_and_a_ceiling_the_new_storey_does_not_fit_are_named() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let section = Section::Rect { w: 0.05, d: 0.15 };
    let curtain = m
        .add_curtain_wall(&CurtainSpec {
            level: l1,
            name: "C".into(),
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: GridLines::Spacing(1.5),
            v: GridLines::Spacing(1.5),
            interior: section,
            border: section,
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    let st = m.add_slab_type("C20", &[LayerSpec { material: "gypsum".into(), thickness: 0.02 }]).unwrap();
    let outer = vec![(0.0, 1.0), (4.0, 1.0), (4.0, 4.0), (0.0, 4.0)];
    let ceiling = m.add_ceiling(&CeilingSpec { level: l1, slab_type: st, height: 2.7, outer, holes: vec![] }).unwrap();
    let named = |m: &Model, before: &Elevations| -> Vec<(&str, i64)> {
        m.storey_leftovers(before).unwrap().into_iter().map(|x| (x.0, x.1)).collect()
    };
    let before = m.level_elevations().unwrap();
    m.update_level(l2, "L2", 3.6).unwrap();
    assert_eq!(named(&m, &before), [("curtain_wall", curtain)]);
    m.undo().unwrap();
    m.update_level(l2, "L2", 2.5).unwrap();
    assert_eq!(named(&m, &before), [("ceiling", ceiling), ("curtain_wall", curtain)]);
}
