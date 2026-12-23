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
