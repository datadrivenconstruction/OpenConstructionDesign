// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pulling a wall end: the walls joined there follow, or stay and are named.
use ddc_model::{LayerSpec, Model, OpeningSpec, Stayed, WallSpec};

type P = (f64, f64);

fn wall(m: &mut Model, level: i64, wall_type: i64, a: P, b: P) -> i64 {
    m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
}

fn setup() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L0", 0.0).unwrap();
    let t = m.add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    (m, l, t)
}

fn axis(m: &Model, id: i64) -> (P, P) {
    m.sql()
        .query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [id], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))
        .unwrap()
}

fn along(m: &Model, id: i64) -> f64 {
    m.sql().query_row("SELECT along FROM opening WHERE id=?1", [id], |r| r.get(0)).unwrap()
}

fn close(a: P, b: P) {
    assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{a:?} vs {b:?}");
}

fn door(m: &mut Model, wall: i64, along: f64) -> i64 {
    let o = OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    m.add_opening(wall, &o).unwrap()
}

#[test]
fn a_free_neighbour_keeps_its_direction_at_any_corner_angle() {
    for angle in [90.0_f64, 60.0, 170.0] {
        let (mut m, l, t) = setup();
        let turn = (180.0 - angle).to_radians();
        let u = (turn.cos(), turn.sin());
        let far = (4.0 + 3.0 * u.0, 3.0 * u.1);
        let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
        let n = wall(&mut m, l, t, (4.0, 0.0), far);
        let (q, d) = ((4.5, 0.2), (0.5, 0.2));
        assert!(m.reshape_wall(p, (0.0, 0.0), q).unwrap().is_empty());
        let along_u = d.0 * u.0 + d.1 * u.1;
        let shift = (d.0 - along_u * u.0, d.1 - along_u * u.1);
        close(axis(&m, p).1, q);
        close(axis(&m, n).0, q);
        close(axis(&m, n).1, (far.0 + shift.0, far.1 + shift.1));
        m.undo().unwrap();
        close(axis(&m, p).1, (4.0, 0.0));
        close(axis(&m, n).0, (4.0, 0.0));
        close(axis(&m, n).1, far);
    }
}

#[test]
fn openings_of_the_neighbour_stay_where_they_were() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    let n = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    let o = door(&mut m, n, 1.5);
    // pulled sideways: the wall turns, the neighbour is shortened from its start
    assert!(m.reshape_wall(p, (0.0, 0.0), (4.0, 0.5)).unwrap().is_empty());
    close(axis(&m, n).0, (4.0, 0.5));
    close(axis(&m, n).1, (4.0, 3.0));
    assert!((along(&m, o) - 1.0).abs() < 1e-9);
    m.undo().unwrap();
    assert!((along(&m, o) - 1.5).abs() < 1e-9);
}

#[test]
fn a_rectangle_keeps_every_corner() {
    let (mut m, l, t) = setup();
    let thin = m.add_wall_type("W100", &[LayerSpec { material: "Brick".into(), thickness: 0.1 }]).unwrap();
    let w = [
        wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0)),
        wall(&mut m, l, thin, (5.0, 0.0), (5.0, 4.0)),
        wall(&mut m, l, t, (5.0, 4.0), (0.0, 4.0)),
        wall(&mut m, l, thin, (0.0, 4.0), (0.0, 0.0)),
    ];
    // along its own line: the crosswise neighbour travels, the far wall is lengthened
    assert!(m.reshape_wall(w[0], (0.0, 0.0), (6.0, 0.0)).unwrap().is_empty());
    close(axis(&m, w[1]).0, (6.0, 0.0));
    close(axis(&m, w[1]).1, (6.0, 4.0));
    close(axis(&m, w[2]).0, (6.0, 4.0));
    close(axis(&m, w[2]).1, (0.0, 4.0));
    close(axis(&m, w[3]).1, (0.0, 0.0));
}

#[test]
fn the_through_wall_of_a_tee_never_moves() {
    let (mut m, l, t) = setup();
    let left = wall(&mut m, l, t, (0.0, 0.0), (3.0, 0.0));
    let right = wall(&mut m, l, t, (3.0, 0.0), (6.0, 0.0));
    let stem = wall(&mut m, l, t, (3.0, -3.0), (3.0, 0.0));
    m.reshape_wall(stem, (3.0, -3.0), (3.4, 0.0)).unwrap();
    close(axis(&m, left).1, (3.0, 0.0));
    close(axis(&m, right).0, (3.0, 0.0));
    let whole = wall(&mut m, l, t, (0.0, 5.0), (6.0, 5.0));
    let on_body = wall(&mut m, l, t, (2.0, 2.0), (2.0, 5.0));
    m.reshape_wall(on_body, (2.0, 2.0), (2.5, 5.0)).unwrap();
    close(axis(&m, whole).0, (0.0, 5.0));
    close(axis(&m, whole).1, (6.0, 5.0));
}

#[test]
fn a_curved_neighbour_and_another_level_are_not_touched() {
    let (mut m, l, t) = setup();
    let up = m.add_level("L1", 3.0).unwrap();
    let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    let arc = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    m.set_wall_bulge(arc, 0.3).unwrap();
    let above = wall(&mut m, up, t, (4.0, 0.0), (7.0, 0.0));
    m.reshape_wall(p, (0.0, 0.0), (4.0, 0.5)).unwrap();
    close(axis(&m, arc).0, (4.0, 0.0));
    close(axis(&m, above).0, (4.0, 0.0));
}

#[test]
fn a_neighbour_that_may_not_follow_stays_and_is_named() {
    for why in [Stayed::Pinned, Stayed::JoinOff, Stayed::NoRoom] {
        let (mut m, l, t) = setup();
        let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
        let n = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
        match why {
            Stayed::Pinned => {
                m.pin(&[("wall", n)]).unwrap();
            }
            Stayed::JoinOff => {
                let mut prefs = m.wall_join(n, 0).unwrap();
                prefs.allowed = false;
                m.set_wall_join(n, 0, prefs).unwrap();
            }
            Stayed::NoRoom => {
                door(&mut m, n, 0.1);
            }
            Stayed::PinnedHosted => unreachable!("a_pinned_door_keeps_its_wall_and_not_the_pull"),
            Stayed::Curved => unreachable!("an_arc_wall_on_the_lost_part_is_named"),
        }
        assert_eq!(m.reshape_wall(p, (0.0, 0.0), (4.0, 0.5)).unwrap(), vec![(n, why)]);
        close(axis(&m, p).1, (4.0, 0.5));
        close(axis(&m, n).0, (4.0, 0.0));
    }
}

#[test]
fn a_pinned_wall_is_refused_and_nothing_moves() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    let n = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    m.pin(&[("wall", p)]).unwrap();
    assert!(m.reshape_wall(p, (0.0, 0.0), (5.0, 0.0)).is_err());
    close(axis(&m, p).1, (4.0, 0.0));
    close(axis(&m, n).0, (4.0, 0.0));
}

#[test]
fn the_preview_is_what_the_release_writes() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    let n = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    let seen = m.reshape_preview(p, (0.0, 0.0), (5.0, 0.4)).unwrap();
    close(axis(&m, n).0, (4.0, 0.0));
    m.reshape_wall(p, (0.0, 0.0), (5.0, 0.4)).unwrap();
    assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), vec![p, n]);
    for (id, a, b) in seen {
        close(axis(&m, id).0, a);
        close(axis(&m, id).1, b);
    }
}

#[test]
fn a_pinned_door_keeps_its_wall_and_not_the_pull() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    let n = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    let o = door(&mut m, n, 1.5);
    m.pin(&[("opening", o)]).unwrap();
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (4.0, 0.5)).unwrap(), vec![(n, Stayed::PinnedHosted)]);
    close(axis(&m, p).1, (4.0, 0.5));
    close(axis(&m, n).0, (4.0, 0.0));
    assert!((along(&m, o) - 1.5).abs() < 1e-9);
}

#[test]
fn a_far_wall_that_may_not_follow_is_named_by_the_pull_and_by_the_move() {
    for why in [Stayed::Pinned, Stayed::JoinOff] {
        for whole in [false, true] {
            let (mut m, l, t) = setup();
            let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
            let n = wall(&mut m, l, t, (5.0, 0.0), (5.0, 4.0));
            let far = wall(&mut m, l, t, (5.0, 4.0), (0.0, 4.0));
            if why == Stayed::Pinned {
                m.pin(&[("wall", far)]).unwrap();
            } else {
                let mut prefs = m.wall_join(far, 0).unwrap();
                prefs.allowed = false;
                m.set_wall_join(far, 0, prefs).unwrap();
            }
            ddc_model::take_left_open();
            if whole {
                m.move_elements(&[ddc_model::Target::Wall(n)], (1.0, 0.0)).unwrap();
            } else {
                m.reshape_wall(p, (0.0, 0.0), (6.0, 0.0)).unwrap();
            }
            assert_eq!(ddc_model::take_left_open(), vec![(far, why)], "whole move: {whole}");
            close(axis(&m, far).0, (5.0, 4.0));
        }
    }
}

#[test]
fn a_spline_neighbour_is_named() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    let spec = ddc_model::SplineWallSpec::through(l, t, &[(4.0, 0.0), (6.0, 1.0), (8.0, 0.0)], 3.0).unwrap();
    let s = m.add_spline_wall(&spec).unwrap();
    let first = m.spline_wall_pieces(s).unwrap()[0];
    let stayed = m.reshape_wall(p, (0.0, 0.0), (4.0, 0.5)).unwrap();
    assert_eq!(stayed, vec![(first, Stayed::JoinOff)]);
}

/// A 5 x 4 m box with a room, a slab under it and a dimension across its width.
fn furnished() -> (Model, [i64; 4], i64) {
    let (mut m, l, t) = setup();
    let w = [
        wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0)),
        wall(&mut m, l, t, (5.0, 0.0), (5.0, 4.0)),
        wall(&mut m, l, t, (5.0, 4.0), (0.0, 4.0)),
        wall(&mut m, l, t, (0.0, 4.0), (0.0, 0.0)),
    ];
    let room = m
        .add_room(&ddc_model::RoomSpec { level: l, name: "R".into(), number: "1".into(), point: (2.0, 2.0), height: 3.0 })
        .unwrap();
    let st = m.add_slab_type("Floor", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
    m.add_slab(&ddc_model::SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    m.add_dim(&ddc_model::DimSpec {
        level: l,
        kind: ddc_model::DimKind::Linear,
        refs: vec![ddc_model::DimRef::AxisEnd { wall: w[0], end: 0 }, ddc_model::DimRef::AxisEnd { wall: w[1], end: 0 }],
        dir: (1.0, 0.0),
        side: 1.0,
        offset: 1.0,
        tier: -1,
        auto: false,
    })
    .unwrap();
    (m, w, room)
}

/// (room area, dimension value, slab's far x)
fn read_box(m: &Model, room: i64) -> (f64, f64, f64) {
    let area = m.room_quantities(room).unwrap().unwrap().area;
    let dim = match &m.dims(m.sql().query_row("SELECT level FROM dim", [], |r| r.get(0)).unwrap()).unwrap()[0].geom {
        ddc_model::DimGeom::Linear(d) => (d.b.x - d.a.x).abs(),
        g => panic!("not linear: {g:?}"),
    };
    let slab = m.sql().query_row("SELECT max(x) FROM slab_vertex", [], |r| r.get::<_, f64>(0)).unwrap();
    (area, dim, slab)
}

#[test]
fn room_dimension_and_slab_after_a_pull_are_as_after_moving_the_wall() {
    let (mut pulled, w, room) = furnished();
    let before = read_box(&pulled, room);
    assert!((before.1 - 5.0).abs() < 1e-9, "{before:?}");
    pulled.reshape_wall(w[0], (0.0, 0.0), (6.0, 0.0)).unwrap();
    let after = read_box(&pulled, room);
    let (mut moved, w, room) = furnished();
    moved.move_elements(&[ddc_model::Target::Wall(w[1])], (1.0, 0.0)).unwrap();
    let whole = read_box(&moved, room);
    assert!((after.1 - 6.0).abs() < 1e-9, "{after:?}");
    // one metre more of a box whose clear depth is under 4 m
    assert!(after.0 - before.0 > 3.7 && after.0 - before.0 < 4.05, "{before:?} {after:?}");
    assert!((after.0 - whole.0).abs() < 1e-9 && (after.1 - whole.1).abs() < 1e-9, "{after:?} {whole:?}");
    // a slab does not follow walls, moved or pulled
    assert!((after.2 - 5.0).abs() < 1e-9 && (whole.2 - 5.0).abs() < 1e-9, "{after:?} {whole:?}");
}

#[test]
fn a_wall_shortened_past_a_tee_takes_it_to_its_new_end() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
    let stem = wall(&mut m, l, t, (4.0, 3.0), (4.0, 0.0));
    let o = door(&mut m, stem, 1.5);
    let branch = wall(&mut m, l, t, (4.0, 2.0), (7.0, 2.0));
    let near = wall(&mut m, l, t, (1.0, 0.0), (1.0, 3.0));
    assert!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap().is_empty());
    assert_eq!(axis(&m, p), ((0.0, 0.0), (3.0, 0.0)));
    close(axis(&m, stem).0, (3.0, 3.0));
    close(axis(&m, stem).1, (3.0, 0.0));
    assert!((along(&m, o) - 1.5).abs() < 1e-9);
    close(axis(&m, branch).0, (3.0, 2.0));
    close(axis(&m, branch).1, (7.0, 2.0));
    close(axis(&m, near).0, (1.0, 0.0));
    // one undo step for all of it
    m.undo().unwrap();
    close(axis(&m, p).1, (5.0, 0.0));
    close(axis(&m, stem).1, (4.0, 0.0));
    close(axis(&m, branch).0, (4.0, 2.0));
}

#[test]
fn both_walls_of_a_cross_follow_the_new_end() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
    let up = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    let down = wall(&mut m, l, t, (4.0, -3.0), (4.0, 0.0));
    assert!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap().is_empty());
    close(axis(&m, up).0, (3.0, 0.0));
    close(axis(&m, up).1, (3.0, 3.0));
    close(axis(&m, down).0, (3.0, -3.0));
    close(axis(&m, down).1, (3.0, 0.0));
}

#[test]
fn a_tee_on_a_neighbour_that_got_shorter_follows() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
    let side = wall(&mut m, l, t, (5.0, 0.0), (5.0, 4.0));
    let tee = wall(&mut m, l, t, (5.0, 1.0), (8.0, 1.0));
    // the corner goes up past the foot of the tee
    assert!(m.reshape_wall(p, (0.0, 0.0), (5.0, 2.0)).unwrap().is_empty());
    close(axis(&m, side).0, (5.0, 2.0));
    close(axis(&m, tee).0, (5.0, 2.0));
    close(axis(&m, tee).1, (8.0, 2.0));
}

#[test]
fn a_tee_that_cannot_follow_a_shortened_wall_is_named() {
    for why in [Stayed::Pinned, Stayed::JoinOff, Stayed::NoRoom] {
        let (mut m, l, t) = setup();
        let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
        let stem = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
        match why {
            Stayed::Pinned => {
                m.pin(&[("wall", stem)]).unwrap();
            }
            Stayed::JoinOff => {
                let mut prefs = m.wall_join(stem, 0).unwrap();
                prefs.allowed = false;
                m.set_wall_join(stem, 0, prefs).unwrap();
            }
            // the wall at the pulled corner lands on the same line: two walls in one place
            _ => {
                wall(&mut m, l, t, (5.0, 0.0), (5.0, 3.0));
            }
        }
        assert_eq!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap(), vec![(stem, why)]);
        close(axis(&m, p).1, (3.0, 0.0));
        close(axis(&m, stem).0, (4.0, 0.0));
        close(axis(&m, stem).1, (4.0, 3.0));
    }
}

#[test]
fn the_nearest_tee_takes_the_new_end_and_no_branch_turns_round() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (10.0, 0.0));
    let far = wall(&mut m, l, t, (8.0, 0.0), (8.0, 6.0));
    let near = wall(&mut m, l, t, (5.0, 0.0), (5.0, 6.0));
    let branch = wall(&mut m, l, t, (5.0, 4.0), (8.0, 4.0));
    let o = door(&mut m, branch, 0.5);
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap(), vec![(far, Stayed::NoRoom)]);
    close(axis(&m, near).0, (3.0, 0.0));
    close(axis(&m, far).0, (8.0, 0.0));
    close(axis(&m, branch).0, (3.0, 4.0));
    close(axis(&m, branch).1, (8.0, 4.0));
    // the door stays where it stood, 5.5 m along x
    assert!((along(&m, o) - 2.5).abs() < 1e-9);
}

#[test]
fn a_branch_that_would_turn_round_keeps_its_tee() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (10.0, 0.0));
    let stem = wall(&mut m, l, t, (8.0, 0.0), (8.0, 6.0));
    let branch = wall(&mut m, l, t, (5.0, 4.0), (8.0, 4.0));
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap(), vec![(stem, Stayed::NoRoom)]);
    close(axis(&m, stem).0, (8.0, 0.0));
    close(axis(&m, branch).0, (5.0, 4.0));
    close(axis(&m, branch).1, (8.0, 4.0));
}

#[test]
fn a_tee_does_not_land_in_the_pulled_wall() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 2.0), (5.0, 0.0));
    wall(&mut m, l, t, (5.0, 0.0), (5.0, 4.0));
    let tee = wall(&mut m, l, t, (5.0, 1.0), (3.0, 1.0));
    assert_eq!(m.reshape_wall(p, (0.0, 2.0), (5.0, 2.0)).unwrap(), vec![(tee, Stayed::NoRoom)]);
    close(axis(&m, tee).0, (5.0, 1.0));
}

#[test]
fn a_tee_whose_other_end_would_come_off_its_wall_is_named() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
    let stem = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    wall(&mut m, l, t, (3.5, 3.0), (9.0, 3.0));
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap(), vec![(stem, Stayed::NoRoom)]);
    close(axis(&m, stem).1, (4.0, 3.0));
}

#[test]
fn an_arc_wall_on_the_lost_part_is_named() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
    let arc = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    m.set_wall_bulge(arc, 0.3).unwrap();
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap(), vec![(arc, Stayed::Curved)]);
    close(axis(&m, arc).0, (4.0, 0.0));
}

#[test]
fn a_partition_does_not_pass_a_door_of_the_wall_it_ends_on() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (10.0, 0.0));
    let stem = wall(&mut m, l, t, (8.0, 0.0), (8.0, 6.0));
    let top = wall(&mut m, l, t, (0.0, 6.0), (10.0, 6.0));
    let o = door(&mut m, top, 5.0);
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap(), vec![(stem, Stayed::NoRoom)]);
    close(axis(&m, stem).1, (8.0, 6.0));
    assert!((along(&m, o) - 5.0).abs() < 1e-9);
}

#[test]
fn a_partition_does_not_pass_an_element_fixed_to_the_wall_it_ends_on() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (10.0, 0.0));
    let stem = wall(&mut m, l, t, (8.0, 0.0), (8.0, 6.0));
    let top = wall(&mut m, l, t, (0.0, 6.0), (10.0, 6.0));
    m.sql()
        .execute(
            "INSERT INTO comp(level,ctype,x,y,z,rotation,mirror,host_wall,vals) VALUES(?1,1,5.0,0.0,1.0,0.0,0,?2,'')",
            [l, top],
        )
        .unwrap();
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (3.0, 0.0)).unwrap(), vec![(stem, Stayed::NoRoom)]);
    close(axis(&m, stem).1, (8.0, 6.0));
}

#[test]
fn a_pull_sees_what_was_written_since_the_last_one() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (5.0, 0.0));
    let to = |m: &Model| m.reshape_preview(p, (0.0, 0.0), (5.0, 1.0)).unwrap().len();
    assert_eq!(to(&m), 1);
    let n = wall(&mut m, l, t, (5.0, 0.0), (5.0, 4.0));
    assert_eq!(to(&m), 2);
    m.set_wall_axis(n, (6.0, 0.0), (6.0, 4.0)).unwrap();
    assert_eq!(to(&m), 1);
    m.undo().unwrap();
    assert_eq!(to(&m), 2);
    m.undo().unwrap();
    assert_eq!(to(&m), 1);
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn of<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }
}

/// Walls and doors as they stand: id, axis, doors as (id, from, to) along the axis.
type Plan = Vec<(i64, P, P, Vec<(i64, f64, f64)>)>;

fn plan_of(m: &Model, ids: &[i64]) -> Plan {
    ids.iter()
        .map(|&w| {
            let (a, b) = axis(m, w);
            let mut st = m.sql().prepare("SELECT id, along, along+width FROM opening WHERE wall=?1 ORDER BY id").unwrap();
            let doors = st.query_map([w], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|d| d.unwrap()).collect();
            (w, a, b, doors)
        })
        .collect()
}

fn less(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn times(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

/// Place of `p` along the wall `a`-`b`, if it stands on it.
fn foot(p: P, a: P, b: P) -> Option<f64> {
    let d = less(b, a);
    let l = times(d, d).sqrt();
    let t = times(less(p, a), d) / l;
    let off = ((p.0 - a.0) * d.1 - (p.1 - a.1) * d.0).abs() / l;
    (off < 2e-4 && t > -2e-4 && t < l + 2e-4).then_some(t)
}

/// A pulled wall with branches on both sides, walls between the branches, sometimes a wall along
/// their other ends and at the corner, doors, and now and then a wall that may not follow.
fn branches(m: &mut Model, l: i64, t: i64, r: &mut Rng) -> Vec<i64> {
    let mut ids = vec![wall(m, l, t, (0.0, 0.0), (10.0, 0.0))];
    for side in [1.0, -1.0] {
        let mut xs: Vec<f64> = (1..10).map(f64::from).filter(|_| r.below(3) == 0).collect();
        if r.below(3) == 0 {
            xs.push(10.0);
        }
        let lean = r.of(&[0.0, 0.0, 1.0, -0.5]);
        for &x in &xs {
            let (foot, top) = ((x, 0.0), (x + lean, 6.0 * side));
            ids.push(if r.below(2) == 0 { wall(m, l, t, foot, top) } else { wall(m, l, t, top, foot) });
        }
        for pair in xs.windows(2) {
            if r.below(2) == 0 {
                let k = r.of(&[1.0, 2.0, 4.0]);
                let at = |x: f64| (x + lean * k / 6.0, k * side);
                let (a, b) = (at(pair[0]), at(pair[1]));
                ids.push(if r.below(2) == 0 { wall(m, l, t, a, b) } else { wall(m, l, t, b, a) });
            }
        }
        if r.below(3) == 0 {
            ids.push(wall(m, l, t, (0.0, 6.0 * side), (r.of(&[6.0, 11.0]), 6.0 * side)));
        }
    }
    for &w in &ids {
        let (a, b) = axis(m, w);
        let d = less(b, a);
        let room = times(d, d).sqrt() - 1.1;
        if room > 0.0 && r.below(2) == 0 {
            door(m, w, 0.1 + room * r.of(&[0.0, 0.3, 0.7, 1.0]));
        }
    }
    // a curved branch near the end that is pulled
    if r.below(4) == 0 {
        let arc = wall(m, l, t, (9.5, 0.0), (9.5, 2.0));
        m.set_wall_bulge(arc, 0.2).unwrap();
        ids.push(arc);
    }
    let odd = ids[r.below(ids.len())];
    if odd != ids[0] && r.below(3) == 0 {
        if r.below(2) == 0 {
            m.pin(&[("wall", odd)]).unwrap();
        } else {
            let mut prefs = m.wall_join(odd, 0).unwrap();
            prefs.allowed = false;
            m.set_wall_join(odd, 0, prefs).unwrap();
        }
    }
    ids
}

/// What must hold after the first wall was pulled.
fn followed(was: &Plan, now: &Plan, stayed: &[(i64, Stayed)], said: &str) {
    let named = |w: i64| stayed.iter().any(|s| s.0 == w);
    for (o, n) in was.iter().zip(now).skip(1) {
        assert!(times(less(o.2, o.1), less(n.2, n.1)) > 0.0, "wall {} turned back: {said}", o.0);
        if named(o.0) {
            assert_eq!((o.1, o.2), (n.1, n.2), "wall {} is named but moved: {said}", o.0);
        }
        // a foot on the pulled wall stands on some wall still, or its wall is named
        for (e, f) in [(o.1, n.1), (o.2, n.2)] {
            let stood = foot(e, was[0].1, was[0].2).is_some();
            let stands = now.iter().any(|h| h.0 != n.0 && foot(f, h.1, h.2).is_some());
            assert!(!stood || stands || named(o.0), "wall {} hangs and is not named: {said}", o.0);
        }
    }
    for (i, (h, g)) in was.iter().zip(now).enumerate() {
        // doors of the pulled wall go with its start
        if i == 0 && less(h.1, g.1) != (0.0, 0.0) {
            continue;
        }
        for (o, n) in was.iter().zip(now).filter(|(o, _)| o.0 != h.0) {
            for (e, f) in [(o.1, n.1), (o.2, n.2)] {
                let (Some(s), Some(t)) = (foot(e, h.1, h.2), foot(f, g.1, g.2)) else { continue };
                for (d, k) in h.3.iter().zip(&g.3) {
                    let before = s > d.1 + 1e-3 || t < k.1 + 1e-3;
                    let after = s < d.2 - 1e-3 || t > k.2 - 1e-3;
                    assert!(before && after, "door {} is on the other side of wall {}: {said}", d.0, o.0);
                }
            }
        }
    }
}

fn pulls(seed: u64) -> (usize, usize) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let (mut m, l, t) = setup();
    let ids = branches(&mut m, l, t, &mut r);
    let (mut went, mut held) = (0, 0);
    let mut said = format!("seed {seed}: {:?}", plan_of(&m, &ids));
    for _ in 0..3 {
        let (a, b) = axis(&m, ids[0]);
        let to = (r.of(&[2.5, 3.0, 4.5, 6.0, 8.0, 12.0]), r.of(&[0.0, 0.0, 0.0, 1.5, -1.0]));
        let (na, nb) = if r.below(4) == 0 { ((r.of(&[-1.0, 0.5, 2.0]), a.1), b) } else { (a, to) };
        said += &format!("; {na:?}-{nb:?}");
        let was = plan_of(&m, &ids);
        let seen = m.reshape_preview(ids[0], na, nb);
        let Ok(stayed) = m.reshape_wall(ids[0], na, nb) else {
            assert_eq!(plan_of(&m, &ids), was, "a refused pull left something: {said}");
            continue;
        };
        let now = plan_of(&m, &ids);
        for (w, a, b) in seen.unwrap() {
            assert_eq!(axis(&m, w), (a, b), "the preview of wall {w}: {said}");
        }
        followed(&was, &now, &stayed, &said);
        went += was.iter().zip(&now).skip(1).filter(|(o, n)| (o.1, o.2) != (n.1, n.2)).count();
        held += stayed.len();
        m.undo().unwrap();
        assert_eq!(plan_of(&m, &ids), was, "undo: {said}");
        m.reshape_wall(ids[0], na, nb).unwrap();
        assert_eq!(plan_of(&m, &ids), now, "pulled again: {said}");
    }
    (went, held)
}

#[test]
fn any_pull_among_branches_tees_and_doors_keeps_the_rules() {
    let (mut went, mut held) = (0, 0);
    let mut failed = vec![];
    // every plan is run, so that one fault does not hide another
    for seed in 1..=300u64 {
        match std::panic::catch_unwind(|| pulls(seed)) {
            Ok(n) => (went, held) = (went + n.0, held + n.1),
            Err(_) => failed.push(seed),
        }
    }
    assert!(failed.is_empty(), "plans that broke a rule: {failed:?}");
    assert!(went >= 100 && held >= 50, "{went} {held}");
}
