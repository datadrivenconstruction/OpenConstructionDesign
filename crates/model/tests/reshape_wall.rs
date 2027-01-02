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
fn a_corner_at_a_curved_wall_left_open_is_named() {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    let arc = wall(&mut m, l, t, (4.0, 0.0), (4.0, 3.0));
    m.set_wall_bulge(arc, 0.3).unwrap();
    let up = |m: &mut Model, w, y| m.move_elements(&[ddc_model::Target::Wall(w)], (0.0, y)).unwrap();
    ddc_model::take_left_open();
    up(&mut m, p, -1.0);
    assert_eq!(ddc_model::take_left_open(), vec![(arc, Stayed::Curved)], "the straight wall moved");
    up(&mut m, p, 1.0);
    ddc_model::take_left_open();
    up(&mut m, arc, 1.0);
    assert_eq!(ddc_model::take_left_open(), vec![(p, Stayed::Curved)], "the curved wall moved");
    m.undo().unwrap();
    // both together leave nothing open
    m.move_elements(&[ddc_model::Target::Wall(p), ddc_model::Target::Wall(arc)], (0.0, 1.0)).unwrap();
    assert!(ddc_model::take_left_open().is_empty());
    // the pulled end names it too
    assert_eq!(m.reshape_wall(p, (0.0, 1.0), (4.0, 1.5)).unwrap(), vec![(arc, Stayed::Curved)]);
}

#[test]
fn partitions_above_follow_a_wall_of_two_storeys_that_turns() {
    let (mut m, l, t) = setup();
    let up = m.add_level("L1", 3.0).unwrap();
    let tall = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: l, base_offset: 0.0, height: 6.0, wall_type: t, offset0: None })
        .unwrap();
    let above = wall(&mut m, up, t, (4.0, 0.0), (4.0, 3.0));
    assert!(m.reshape_wall(tall, (0.0, 0.0), (8.0, 2.0)).unwrap().is_empty());
    close(axis(&m, above).0, (4.0, 1.0));
    close(axis(&m, above).1, (4.0, 3.0));
    m.undo().unwrap();
    close(axis(&m, above).0, (4.0, 0.0));
    close(axis(&m, tall).1, (8.0, 0.0));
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
            Stayed::Curved => unreachable!("a_corner_at_a_curved_wall_left_open_is_named"),
            Stayed::PinnedBeam => unreachable!("aligning_a_wall_names_the_pinned_beam_left_behind"),
            Stayed::AboveTop => unreachable!("a_wall_edit_passes_over_windows_that_stood_too_high"),
            Stayed::OffEnd => unreachable!("a_partition_its_wall_no_longer_reaches_is_named"),
            Stayed::Grouped => unreachable!("a_wall_beside_a_group_moves_and_the_group_stays_whole"),
            Stayed::GroupedBeam => unreachable!("a_wall_moves_from_under_a_beam_of_a_group"),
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
    m.add_drawn_slab(&ddc_model::SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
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
fn a_pulled_start_leaves_the_door_where_it_stands() {
    let (mut m, l, t) = setup();
    let w = wall(&mut m, l, t, (0.0, 0.0), (6.0, 0.0));
    let d = door(&mut m, w, 3.0);
    for (start, want) in [((1.0, 0.0), 2.0), ((-2.0, 0.0), 5.0), ((1.0, 0.2), 2.0), ((6.0, -4.0), 3.0)] {
        m.reshape_wall(w, start, (6.0, 0.0)).unwrap();
        assert!((along(&m, d) - want).abs() < 1e-9, "start {start:?}: {}", along(&m, d));
        m.undo().unwrap();
        assert_eq!((along(&m, d), axis(&m, w)), (3.0, ((0.0, 0.0), (6.0, 0.0))));
    }
    m.reshape_wall(w, (0.0, 0.0), (5.0, 0.0)).unwrap();
    assert_eq!(along(&m, d), 3.0, "the other end");
    m.undo().unwrap();

    // both ends set one after the other, as the fields of the panel do: a wall moved sideways
    for off in [0.3, 1.0, 5.0] {
        for start_first in [true, false] {
            let (a, b) = ((0.0, off), (6.0, off));
            if start_first {
                m.reshape_wall(w, a, (6.0, 0.0)).unwrap();
            } else {
                m.reshape_wall(w, (0.0, 0.0), b).unwrap();
            }
            m.reshape_wall(w, a, b).unwrap();
            assert!((along(&m, d) - 3.0).abs() < 1e-9, "{off} m, start first {start_first}: {}", along(&m, d));
            m.undo().unwrap();
            m.undo().unwrap();
        }
    }

    // neither end goes past the door: refused by name, nothing changes
    for (a, b) in [((4.5, 0.0), (6.0, 0.0)), ((0.0, 0.0), (2.0, 0.0))] {
        let e = m.reshape_wall(w, a, b).unwrap_err().to_string();
        assert!(e.contains("opening"), "{e}");
        assert_eq!((along(&m, d), axis(&m, w)), (3.0, ((0.0, 0.0), (6.0, 0.0))));
    }
}

#[test]
fn a_pulled_start_of_a_curved_wall_leaves_the_door_at_its_distance_from_the_end() {
    let (mut m, l, t) = setup();
    let s = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: l, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    let w = m.add_arc_wall(&s, 0.3).unwrap();
    let d = door(&mut m, w, 3.0);
    let rest = m.wall_length(w).unwrap() - 3.0;
    m.reshape_wall(w, (-1.0, 0.0), (6.0, 0.0)).unwrap();
    assert!((m.wall_length(w).unwrap() - along(&m, d) - rest).abs() < 1e-9);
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
    // the floor was drawn along the walls, so it follows them, moved or pulled
    assert!((after.2 - 6.0).abs() < 1e-9 && (whole.2 - 6.0).abs() < 1e-9, "{after:?} {whole:?}");
}

/// Bulge 0.3 over a chord of 4 m: the middle of the arc lies 0.3 * 4 / 2 = 0.6 m below the chord,
/// where both halves run level although their chords do not.
#[test]
fn the_halves_of_a_divided_curved_wall_are_no_corner_left_open() {
    let (mut m, l, t) = setup();
    let arc = wall(&mut m, l, t, (0.0, 0.0), (4.0, 0.0));
    m.set_wall_bulge(arc, 0.3).unwrap();
    let halves = m.divide_wall(arc, 2).unwrap();
    close(axis(&m, halves[0]).1, (2.0, -0.6));
    let stem = wall(&mut m, l, t, (2.0, -4.0), (2.0, -0.6));
    let down = |m: &mut Model| m.move_elements(&[ddc_model::Target::Wall(stem)], (0.0, -1.0)).unwrap();
    ddc_model::take_left_open();
    down(&mut m);
    assert_eq!(ddc_model::take_left_open(), vec![]);
    m.undo().unwrap();
    // one half alone ends there: that corner is left open
    m.delete_items("wall_delete_items", &[("wall", halves[1])]).unwrap();
    down(&mut m);
    assert_eq!(ddc_model::take_left_open(), vec![(halves[0], Stayed::Curved)]);
}

/// Wall of 8 m with a partition on it at x = `foot`.
fn with_partition(foot: f64) -> (Model, i64, i64) {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (8.0, 0.0));
    let stem = wall(&mut m, l, t, (foot, 0.0), (foot, 3.0));
    ddc_model::take_left_open();
    (m, p, stem)
}

#[test]
fn a_partition_its_wall_no_longer_reaches_is_named() {
    let shift = |m: &mut Model, w, v| m.move_elements(&[ddc_model::Target::Wall(w)], v).unwrap();
    let (mut m, p, stem) = with_partition(6.0);
    assert!(m.reshape_wall(p, (0.0, 0.0), (6.5, 0.0)).unwrap().is_empty(), "it still stands on the wall");
    assert_eq!(m.reshape_wall(p, (0.0, 0.0), (5.0, 0.0)).unwrap(), vec![(stem, Stayed::OffEnd)]);
    close(axis(&m, stem).0, (6.0, 0.0));

    // along its own line, 1 m and then 3 m: the wall ends at 7 and at 5
    for (x, want) in [(-1.0, vec![]), (-3.0, vec![(stem, Stayed::OffEnd)])] {
        let (mut m, p, _) = with_partition(6.0);
        shift(&mut m, p, (x, 0.0));
        assert_eq!(ddc_model::take_left_open(), want, "by {x}");
        close(axis(&m, stem).0, (6.0, 0.0));
    }

    // aslant: the partition is lengthened to y = 1 at x = 7.5, the wall ends at 7
    let (mut m, p, stem) = with_partition(7.5);
    shift(&mut m, p, (-1.0, 1.0));
    close(axis(&m, p).1, (7.0, 1.0));
    close(axis(&m, stem).0, (7.5, 1.0));
    assert_eq!(ddc_model::take_left_open(), vec![(stem, Stayed::OffEnd)]);
}

#[test]
fn a_partition_on_a_wall_that_is_bent_is_named() {
    let (mut m, p, stem) = with_partition(6.0);
    m.set_wall_bulge(p, 0.3).unwrap();
    assert_eq!(ddc_model::take_left_open(), vec![(stem, Stayed::OffEnd)]);
    close(axis(&m, stem).0, (6.0, 0.0));
}

#[test]
fn walls_that_still_meet_without_the_one_that_left_are_not_named() {
    let (mut m, l, t) = setup();
    wall(&mut m, l, t, (0.0, 0.0), (3.0, 0.0));
    wall(&mut m, l, t, (3.0, 0.0), (6.0, 0.0));
    let stem = wall(&mut m, l, t, (3.0, -3.0), (3.0, 0.0));
    ddc_model::take_left_open();
    m.move_elements(&[ddc_model::Target::Wall(stem)], (0.0, -1.0)).unwrap();
    close(axis(&m, stem).1, (3.0, -1.0));
    assert_eq!(ddc_model::take_left_open(), vec![]);
}

/// Wall along x and a wall up from its end with a door 0.5 m to 1.4 m from the corner.
fn door_near_the_corner() -> (Model, i64, i64, i64) {
    let (mut m, l, t) = setup();
    let p = wall(&mut m, l, t, (0.0, 0.0), (8.0, 0.0));
    let n = wall(&mut m, l, t, (8.0, 0.0), (8.0, 4.0));
    let d = door(&mut m, n, 0.5);
    (m, p, n, d)
}

#[test]
fn a_move_past_a_door_of_the_joined_wall_is_refused_and_its_preview_says_so() {
    let (mut m, p, n, d) = door_near_the_corner();
    let ts = [ddc_model::Target::Wall(p)];
    let h = m.content_hash().unwrap();
    let said = m.move_preview(&ts, (0.0, 0.7)).unwrap_err().to_string();
    assert!(said.contains("opening"), "{said}");
    assert_eq!(m.move_elements(&ts, (0.0, 0.7)).unwrap_err().to_string(), said);
    assert_eq!(m.content_hash().unwrap(), h);
    // up to the door both let it
    let seen = m.move_preview(&ts, (0.0, 0.5)).unwrap();
    assert!(seen.iter().any(|x| x.0 == n && (x.1 .1 - 0.5).abs() < 1e-9), "{seen:?}");
    m.move_elements(&ts, (0.0, 0.5)).unwrap();
    close(axis(&m, n).0, (8.0, 0.5));
    assert!(along(&m, d).abs() < 1e-9);
}

#[test]
fn a_pull_past_the_own_door_is_refused_by_the_preview_too() {
    let (mut m, _, n, d) = door_near_the_corner();
    for (a, b) in [((8.0, 0.7), (8.0, 4.0)), ((8.0, 0.0), (8.0, 1.0))] {
        let said = m.reshape_preview(n, a, b).unwrap_err().to_string();
        assert_eq!(m.reshape_wall(n, a, b).unwrap_err().to_string(), said);
        assert!(said.contains("opening"), "{said}");
    }
    assert_eq!((axis(&m, n), along(&m, d)), (((8.0, 0.0), (8.0, 4.0)), 0.5));
    assert!(m.reshape_preview(n, (8.0, 0.0), (8.0, 1.5)).is_ok());
}

#[test]
fn a_partition_on_the_part_a_trim_cuts_off_is_named() {
    use ddc_model::Reference;
    for corner in [true, false] {
        let (mut m, p, stem) = with_partition(7.0);
        let (l, t) = m.sql().query_row("SELECT level, wtype FROM wall WHERE id=?1", [p], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let cut = wall(&mut m, l, t, (5.0, -2.0), (5.0, 2.0));
        ddc_model::take_left_open();
        let keep = Some((2.0, 0.0));
        let seen = if corner {
            let seen = m.trim_corner_preview(p, cut, keep, Some((5.0, -1.0))).unwrap();
            m.trim_corner_at(p, cut, keep, Some((5.0, -1.0))).unwrap();
            seen
        } else {
            let seen = m.trim_preview(p, Reference::Wall(cut), keep).unwrap();
            m.trim_to_at(p, Reference::Wall(cut), keep).unwrap();
            seen
        };
        close(axis(&m, p).1, (5.0, 0.0));
        close(axis(&m, stem).0, (7.0, 0.0));
        for (id, a, b) in seen {
            close(axis(&m, id).0, a);
            close(axis(&m, id).1, b);
        }
        assert_eq!(ddc_model::take_left_open(), vec![(stem, Stayed::OffEnd)], "corner: {corner}");
    }
}

/// A wall of 8 m and one across it at x = 5; a click at x = 2 keeps the start of the long one.
fn crossing() -> (Model, i64, i64) {
    let (mut m, l, t) = setup();
    let long = wall(&mut m, l, t, (0.0, 0.0), (8.0, 0.0));
    let cut = wall(&mut m, l, t, (5.0, -2.0), (5.0, 2.0));
    (m, long, cut)
}

/// The preview and the click of Extend to `cut`, kept at `keep`: refused in the same words or both done.
fn preview_and_click(m: &mut Model, long: i64, cut: i64, keep: P) -> Option<String> {
    use ddc_model::Reference;
    let h = m.content_hash().unwrap();
    let seen = m.trim_preview(long, Reference::Wall(cut), Some(keep));
    assert_eq!(m.content_hash().unwrap(), h, "a preview writes nothing");
    let done = m.trim_to_at(long, Reference::Wall(cut), Some(keep));
    match (seen, done) {
        (Ok(v), Ok(())) => {
            close(axis(m, long).0, v[0].1);
            close(axis(m, long).1, v[0].2);
            None
        }
        (Err(a), Err(b)) => {
            assert_eq!(a.to_string(), b.to_string());
            assert_eq!(m.content_hash().unwrap(), h);
            Some(a.to_string())
        }
        (a, b) => panic!("preview {a:?}, click {b:?}"),
    }
}

#[test]
fn a_trim_preview_is_refused_by_a_pin_as_the_click_is() {
    let (mut m, long, cut) = crossing();
    m.pin(&[("wall", long)]).unwrap();
    let said = preview_and_click(&mut m, long, cut, (2.0, 0.0)).expect("the wall is pinned");
    assert!(said.contains(&format!("element is pinned: wall {long}")), "{said}");
    let corner = m.trim_corner_preview(cut, long, Some((5.0, -1.0)), Some((2.0, 0.0))).unwrap_err().to_string();
    assert!(corner.contains("element is pinned"), "{corner}");

    // a pinned door holds the start of its wall, not its end
    let (mut m, long, cut) = crossing();
    let d = door(&mut m, long, 6.0);
    m.pin(&[("opening", d)]).unwrap();
    let said = preview_and_click(&mut m, long, cut, (7.0, 0.0)).expect("the door is pinned");
    assert!(said.contains(&format!("element is pinned: opening {d}")), "{said}");
    let (mut m, long, cut) = crossing();
    let d = door(&mut m, long, 1.0);
    m.pin(&[("opening", d)]).unwrap();
    assert_eq!(preview_and_click(&mut m, long, cut, (2.0, 0.0)), None);
    close(axis(&m, long).1, (5.0, 0.0));
    assert!((along(&m, d) - 1.0).abs() < 1e-9);
}

#[test]
fn a_trim_preview_is_refused_by_a_locked_length_as_the_click_is() {
    use ddc_model::{ConstraintKind, ConstraintSpec};
    let (mut m, long, cut) = crossing();
    let lock = |w: i64| ConstraintSpec { kind: ConstraintKind::LockLength, walls: vec![w], value: None };
    m.add_constraint(&lock(long)).unwrap();
    let said = preview_and_click(&mut m, long, cut, (2.0, 0.0)).expect("the length is locked");
    assert!(said.contains("breaks constraints"), "{said}");
    // a lock on the boundary does not hold the trimmed wall
    let (mut m, long, cut) = crossing();
    m.add_constraint(&lock(cut)).unwrap();
    assert_eq!(preview_and_click(&mut m, long, cut, (2.0, 0.0)), None);
    close(axis(&m, long).1, (5.0, 0.0));
}

#[test]
fn a_trim_preview_is_refused_for_one_wall_of_a_group_as_the_click_is() {
    let (mut m, long, cut) = crossing();
    let (_, inst) = m.group_create("Cross", &[("wall", long), ("wall", cut)]).unwrap();
    m.guard_groups(true);
    let said = preview_and_click(&mut m, long, cut, (2.0, 0.0)).expect("the other wall stays");
    assert!(said.contains(ddc_model::GROUP_MEMBER_MSG), "{said}");
    m.edit_group(Some(inst));
    assert_eq!(preview_and_click(&mut m, long, cut, (2.0, 0.0)), None);
}
