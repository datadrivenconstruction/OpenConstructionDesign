// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall finishes of a room under a roof end at the roof's underside.

use crate::checks::norm_pack::PackSet;
use crate::{LayerSpec, Model, RoofKind, RoofSpec, RoomSpec, WallSpec};

/// Roof build-up, m.
const T: f64 = 0.2;

/// House with axes 10 x 8, walls 0.2, a room `h` high and one roof over `x` m of its length.
fn house(h: f64, roof: Option<(f64, f64, [Option<f64>; 4])>) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 1.5).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let slab_type = m.add_slab_type("Roof", &[layer("Rafters", T)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2)]).unwrap();
    let rect = |w: f64| vec![(0.0, 0.0), (w, 0.0), (w, 8.0), (0.0, 8.0)];
    let p = rect(10.0);
    for i in 0..4 {
        m.add_wall(&WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    }
    m.add_room(&RoomSpec { level, name: "Attic".into(), number: "1".into(), point: (5.0, 4.0), height: h }).unwrap();
    if let Some((x, offset, slopes)) = roof {
        let kind = RoofKind::Footprint { ring: rect(x), slopes: slopes.to_vec(), mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    }
    m
}

fn gable() -> [Option<f64>; 4] {
    [Some(35.0), None, Some(35.0), None]
}

/// Height of the underside at the eave's axis and its rise per metre.
fn eave(deg: f64) -> (f64, f64) {
    let a = deg.to_radians();
    (3.0 - T / a.cos(), a.tan())
}

fn check(m: &Model, want: f64) {
    let f = m.room_finishes(&PackSet::shipped().resolve("generic").unwrap()).unwrap();
    assert_eq!(f.len(), 1);
    assert!((f[0].floor_area - 9.8 * 7.8).abs() < 1e-6, "the floor stays whole: {}", f[0].floor_area);
    assert!((f[0].wall_area - want).abs() < 1e-3, "walls {} vs {want}", f[0].wall_area);
}

#[test]
fn wall_finish_under_a_gable_ends_at_the_roof() {
    let (c, k) = eave(35.0);
    check(&house(6.0, Some((10.0, 3.0, gable()))), 2.0 * 9.8 * (c + 0.1 * k) + 2.0 * 7.8 * (c + 2.05 * k));
}

#[test]
fn wall_finish_below_a_flat_ceiling_loses_the_low_strips() {
    let (c, k) = eave(35.0);
    let run = (3.0 - c) / k - 0.1;
    check(&house(3.0, Some((10.0, 3.0, gable()))), 2.0 * 9.8 * (c + 0.1 * k) + 2.0 * (7.8 * 3.0 - k * run * run));
}

/// The step from the lower part to the full height is no wall of the room.
#[test]
fn a_step_of_the_roof_inside_a_room_is_no_wall() {
    let (c, k) = eave(10.0);
    let run = (4.0 - c) / k - 0.1;
    let south = 4.9 * (c + 0.1 * k) + 4.9 * 4.0;
    let west = 7.8 * 4.0 - k * run * run / 2.0;
    check(&house(4.0, Some((5.0, 3.0, [Some(10.0), None, None, None]))), south + 9.8 * 4.0 + west + 7.8 * 4.0);
}

#[test]
fn a_room_the_roof_leaves_nothing_of_has_no_wall_finish() {
    let m = house(3.0, Some((10.0, 0.1, [Some(1.0), None, Some(1.0), None])));
    assert!(m.room_bodies(m.level_list().unwrap()[0].0).unwrap().values().all(Option::is_none));
    check(&m, 0.0);
}

#[test]
fn rooms_no_roof_reaches_into_keep_perimeter_times_height() {
    check(&house(3.0, None), 2.0 * (9.8 + 7.8) * 3.0);
    check(&house(2.5, Some((10.0, 3.0, gable()))), 2.0 * (9.8 + 7.8) * 2.5);
}

/// The second room of a region has no quantities of its own, so no walls either.
#[test]
fn a_second_room_in_the_same_walls_counts_no_wall_twice() {
    let mut m = house(6.0, Some((10.0, 3.0, gable())));
    let level = m.level_list().unwrap()[0].0;
    m.add_room(&RoomSpec { level, name: "Attic".into(), number: "2".into(), point: (2.0, 2.0), height: 6.0 }).unwrap();
    let f = m.room_finishes(&PackSet::shipped().resolve("generic").unwrap()).unwrap();
    let (c, k) = eave(35.0);
    let want = 2.0 * 9.8 * (c + 0.1 * k) + 2.0 * 7.8 * (c + 2.05 * k);
    assert_eq!(f.len(), 2);
    assert!((f[0].wall_area - want).abs() < 1e-3, "the first room: {} vs {want}", f[0].wall_area);
    assert_eq!((f[1].floor_area, f[1].wall_area), (0.0, 0.0), "the second room");
}

/// A roof that only touches a room leaves a curved wall its true length, not that of its chords.
#[test]
fn a_curved_wall_keeps_its_length_under_a_roof() {
    let (c, k) = eave(35.0);
    let h = c + 0.1 * k + 1e-5;
    let mut m = house(h, Some((10.0, 3.0, gable())));
    let south: i64 = m.db.query_row("SELECT min(id) FROM wall", [], |r| r.get(0)).unwrap();
    m.set_wall_bulge(south, -0.2).unwrap();
    let level = m.level_list().unwrap()[0].0;
    assert!(m.room_bodies(level).unwrap().values().any(Option::is_some), "the roof reaches into the room");
    let f = m.room_finishes(&PackSet::shipped().resolve("generic").unwrap()).unwrap();
    let full = m.room_quantities(f[0].room).unwrap().unwrap().perimeter * h;
    let less = full - f[0].wall_area;
    assert!((-1e-6..2e-4).contains(&less), "{less} m2 less than {full}");
}

/// The body is made of prisms side by side: it has more upright faces than the room has walls.
fn assert_prisms(m: &Model, walls: f64) {
    let bodies = m.room_bodies(m.level_list().unwrap()[0].0).unwrap();
    let b = bodies.values().flatten().next().expect("the roof reaches into the room");
    let n = b.triangles.iter().map(|t| {
        let [p, q, r] = t.map(|i| b.positions[i as usize]);
        (q - p).cross(r - p)
    });
    let upright: f64 = n.filter(|n| n.z.abs() <= 1e-6 * n.len()).map(|n| n.len() / 2.0).sum();
    assert!(upright > walls + 1.0, "one shell, the case is not met: {upright} m2 for walls of {walls}");
}

/// The roof cuts off a strip thinner than a hair along the eaves; its inner faces are no walls.
#[test]
fn a_hair_thin_strip_along_a_wall_adds_no_wall() {
    let (c, k) = eave(35.0);
    let h = c + 0.1 * k + 1e-5;
    let m = house(h, Some((10.0, 3.0, gable())));
    let want = 2.0 * (9.8 + 7.8) * h;
    assert_prisms(&m, want);
    check(&m, want);
}

#[test]
fn walls_around_a_core_inside_the_room_count_once() {
    let (c, k) = eave(35.0);
    let h = c + 0.1 * k + 1e-5;
    let mut m = house(h, Some((10.0, 3.0, gable())));
    let level = m.level_list().unwrap()[0].0;
    let wall_type: i64 = m.db.query_row("SELECT min(wtype) FROM wall", [], |r| r.get(0)).unwrap();
    let p = [(6.0, 2.0), (9.0, 2.0), (9.0, 5.0), (6.0, 5.0)];
    for i in 0..4 {
        m.add_wall(&WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    }
    let f = m.room_finishes(&PackSet::shipped().resolve("generic").unwrap()).unwrap();
    let want = (2.0 * (9.8 + 7.8) + 4.0 * 3.2) * h;
    assert_prisms(&m, want);
    assert!((f[0].wall_area - want).abs() < 1e-3, "walls {} vs {want}", f[0].wall_area);
}
