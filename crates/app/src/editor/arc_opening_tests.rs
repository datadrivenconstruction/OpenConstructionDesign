// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Doors and windows of curved walls in the editor: the filling stands in its hole, the plan
//! symbol over it, picking and dragging follow it, and a hole that leaves the wall is told.

use super::*;
use crate::opening_tool::{validate, void_under_ray, PlaceError};
use ddc_geom::arc::ArcAxis;
use ddc_model::WallSpec;

/// (radius, sweep, along, width): tight and wide, both directions, near an end.
const HOLES: [(f64, f64, f64, f64); 5] = [
    (1.4, 2.4, 1.2, 0.9),
    (1.4, -2.4, 1.2, 0.9),
    (25.0, 0.3, 4.0, 1.4),
    (25.0, -0.3, 4.0, 1.4),
    (5.0, 1.0, 0.05, 0.9),
];

/// One arc wall about the origin with one built-in opening.
fn editor(r: f64, sweep: f64, o: (f64, f64), kind: Kind, flip: Flip) -> (Editor, ArcAxis) {
    let mut e = Editor::new_in_memory().unwrap();
    let (a, b) = ((r, 0.0), (r * sweep.cos(), r * sweep.sin()));
    let bulge = (sweep / 4.0).tan();
    let s = WallSpec {
        a,
        b,
        level: e.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: e.types[0].id,
        offset0: None,
    };
    let w = e.model.add_arc_wall(&s, bulge).unwrap();
    let (sill, height) = if kind == Kind::Window { (0.9, 1.2) } else { (0.0, 2.1) };
    let spec = OpeningSpec { along: o.0, width: o.1, sill, height, kind: kind.model_name().into() };
    e.model.add_opening_with(w, &spec, ddc_model::Swing { side: flip.side, hinge: flip.hinge }).unwrap();
    e.reload().unwrap();
    let ax = ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()).unwrap();
    (e, ax)
}

/// Middle of the hole and the direction along it.
fn hole(ax: &ArcAxis, along: f64, width: f64) -> (V2, V2) {
    let m = along + width / 2.0;
    (ax.chord_point(m, width), ax.tangent_at(m))
}

#[test]
fn the_filling_stands_in_the_hole_of_a_curved_wall() {
    for (r, sweep, along, width) in HOLES {
        for kind in [Kind::Door, Kind::Window] {
            for (side, hinge) in [(false, false), (true, false), (false, true), (true, true)] {
                let (e, ax) = editor(r, sweep, (along, width), kind, Flip { side, hinge });
                let (c, d) = hole(&ax, along, width);
                let o = e.openings[0];
                let (sc, issues) = e.scene_report();
                assert!(issues.is_empty(), "{issues:?}");
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                let (mut left, mut right) = (f64::NEG_INFINITY, f64::INFINITY);
                let at = |p: &[f32; 3]| (v2(f64::from(p[0]), f64::from(p[1])) - c, f64::from(p[2]));
                for m in sc.meshes.iter().filter(|m| m.element == 1) {
                    for (q, _) in m.positions.iter().map(at) {
                        let u = q.dot(d);
                        // trims and sills reach past the opening by their own width
                        assert!(u.abs() < width / 2.0 + 0.1, "r {r}: filling {u} off its hole");
                        assert!(q.dot(v2(-d.y, d.x)).abs() < e.host_of(o.wall).unwrap().half + 0.3);
                        lo = lo.min(u);
                        hi = hi.max(u);
                    }
                }
                // the wall's faces between sill and head, by the middle of each triangle
                for m in sc.meshes.iter().filter(|m| m.element == 0) {
                    for t in &m.triangles {
                        let v = t.map(|i| at(&m.positions[i as usize]));
                        let (q, z) = ((v[0].0 + v[1].0 + v[2].0) * (1.0 / 3.0), (v[0].1 + v[1].1 + v[2].1) / 3.0);
                        if z > o.sill + 1e-3 && z < o.sill + o.height - 1e-3 {
                            let u = q.dot(d);
                            if u < 0.0 { left = left.max(u) } else { right = right.min(u) }
                        }
                    }
                }
                // from jamb to jamb, as in a straight wall
                assert!(lo < -width / 2.0 + 1e-4 && hi > width / 2.0 - 1e-4, "r {r}: {lo} {hi}");
                assert!((left + width / 2.0).abs() < 1e-4 && (right - width / 2.0).abs() < 1e-4, "r {r}: hole {left} {right}");
            }
        }
    }
}

#[test]
fn symbol_pick_and_drag_follow_the_hole_of_a_curved_wall() {
    for (r, sweep, along, width) in HOLES {
        let (mut e, ax) = editor(r, sweep, (along, width), Kind::Door, Flip::default());
        let (c, d) = hole(&ax, along, width);
        let half = e.host_of(e.openings[0].wall).unwrap().half;
        let gap = &e.opening_symbols()[0].1.gap;
        assert_eq!(gap.len(), 4);
        for q in gap {
            let q = *q - c;
            assert!((q.dot(d).abs() - width / 2.0).abs() < 1e-9);
            assert!((q.dot(v2(-d.y, d.x)).abs() - half).abs() < 1e-9);
        }
        let id = e.openings[0].id;
        assert_eq!(e.opening_at(c), Some(id));
        // a drag along the wall moves the door by the same length of the arc
        let len = ax.length();
        let to = if along + width + 0.4 < len { along + 0.3 } else { along - 0.3 };
        e.selection = vec![Sel::Opening(id)];
        e.otool.step = 0.0;
        assert!(e.handle_drag(Event::Press(ax.point_at(along + width / 2.0))));
        e.handle_drag(Event::Move(ax.point_at(to + width / 2.0)));
        let got = e.drag.as_ref().unwrap().along;
        assert!((got - to).abs() < e.tool.radius + 1e-9, "r {r}: {got} for {to}");
    }
}

#[test]
fn an_empty_opening_of_a_curved_wall_is_picked_where_it_is() {
    let (r, sweep, along, width) = HOLES[0];
    let (e, ax) = editor(r, sweep, (along, width), Kind::Void, Flip::default());
    let (c, d) = hole(&ax, along, width);
    let n = v2(-d.y, d.x);
    let ray = |u: f64| {
        let o = c + d * u - n * 5.0;
        void_under_ray(&e, [o.x, o.y, 1.0], [n.x, n.y, 0.0], f64::MAX)
    };
    assert!(ray(0.0).is_some() && ray(width * 0.49).is_some() && ray(-width * 0.49).is_some());
    assert!(ray(width * 0.52).is_none() && ray(-width * 0.52).is_none());
}

#[test]
fn a_hole_that_leaves_a_curved_wall_is_told_with_the_wall_it_needs() {
    let (r, sweep, ..) = HOLES[0];
    let (e, ax) = editor(r, sweep, (1.2, 0.9), Kind::Door, Flip::default());
    let h = e.host_of(e.openings[0].wall).unwrap();
    let m = h.margin(0.9);
    assert!((m - e.model.opening_margin(h.id, 0.9).unwrap()).abs() < 1e-12 && m > 0.0);
    let t = |width: f64| OpeningType { width, ..OpeningType::door() };
    assert!(validate(&h, &[], None, m, &t(0.9)).is_ok());
    match validate(&h, &[], None, 0.0, &t(0.9)) {
        Err(PlaceError::Outside { len, from, to }) => {
            assert!((len - ax.length()).abs() < 1e-9 && (from + m).abs() < 1e-12 && (to - 0.9 - m).abs() < 1e-12);
        }
        other => panic!("{other:?}"),
    }
    let inner = 2.0 * (r - h.half);
    match validate(&h, &[], None, 0.1, &t(inner + 0.05)) {
        Err(PlaceError::Outside { len, from, to }) => assert!(from < 0.0 && to - from > len),
        other => panic!("{other:?}"),
    }
}

/// A gable 3 m at the eaves and 5 m at 4.0: a window from 2.5 to 4.0 goes in, one up to 5.2 is
/// above the wall everywhere. The batch check holds the same wall.
#[test]
fn the_window_tool_reaches_into_a_gable() {
    let mut e = Editor::new_in_memory().unwrap();
    let s = WallSpec {
        a: (0.0, 0.0),
        b: (8.0, 0.0),
        level: e.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: e.types[0].id,
        offset0: None,
    };
    let w = e.model.add_wall(&s).unwrap();
    e.model.set_wall_top_profile(w, Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
    e.reload().unwrap();
    let win = |height: f64| OpeningType { width: 1.0, height, sill: 2.5, ..OpeningType::window() };
    let loaded = crate::fit_check::Fit::load(&e.model).unwrap().walls[&w].clone();
    for h in [e.host_of(w).unwrap(), loaded] {
        assert_eq!(validate(&h, &[], None, 3.5, &win(1.5)), Ok(()));
        match validate(&h, &[], None, 3.5, &win(2.7)) {
            // 3 + 2 * 3.5 / 4 over the start of the window
            Err(PlaceError::TooTall { height, .. }) => assert_eq!(height, 4.75),
            other => panic!("{other:?}"),
        }
    }
}

/// A window 3.6..4.6 over 0..1 of a gable 3.0 at the eaves and 5.0 at 4.0: the top there is 3.0
/// to 3.5. A stored one may come down, not go up, and does not hold up the window beside it.
#[test]
fn the_window_tool_keeps_under_the_low_end_of_a_gable() {
    use ddc_model::Edit;
    let mut e = Editor::new_in_memory().unwrap();
    let s = WallSpec {
        a: (0.0, 0.0),
        b: (8.0, 0.0),
        level: e.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: e.types[0].id,
        offset0: None,
    };
    let w = e.model.add_wall(&s).unwrap();
    e.model.set_wall_top_profile(w, Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
    let spec = |along: f64, sill: f64| OpeningSpec { along, width: 1.0, sill, height: 1.0, kind: "window".into() };
    e.reload().unwrap();
    let h = e.host_of(w).unwrap();
    let ty = OpeningType { width: 1.0, height: 1.0, sill: 3.6, ..OpeningType::window() };
    assert_eq!(validate(&h, &[], None, 0.0, &ty), Err(PlaceError::TooTall { top: 4.6, height: 3.0 }));
    let screen = |e: &Editor, edit: Edit| crate::multi_edit::screen_openings(e, vec![edit]).1.len();
    assert_eq!(screen(&e, Edit::NewOpening { wall: w, spec: spec(0.0, 3.6), swing: Default::default() }), 1);

    let high = e.model.add_opening(w, &spec(0.0, 3.6)).unwrap();
    let near = e.model.add_opening(w, &spec(3.5, 2.5)).unwrap();
    e.reload().unwrap();
    let to = |id: i64, along: f64, sill: f64| Edit::Opening { id, wall: w, spec: spec(along, sill) };
    assert_eq!(screen(&e, to(high, 0.0, 3.2)), 0);
    assert_eq!(screen(&e, to(high, 0.0, 3.7)), 1);
    assert_eq!(screen(&e, to(near, 3.5, 3.0)), 0);
    e.set_opening_dims(high, 1.0, 1.0, 3.7);
    assert_eq!(e.opening(high).unwrap().sill, 3.6);
    e.set_opening_dims(high, 1.0, 1.0, 3.2);
    assert_eq!(e.opening(high).unwrap().sill, 3.2);
}

/// The drawn line is the right face of the wall: its body lies at 0..t to the left. The empty
/// opening is drawn, picked and boxed there, not half beside the wall.
#[test]
fn an_opening_lies_in_the_body_of_a_wall_drawn_by_its_face() {
    let mut e = Editor::new_in_memory().unwrap();
    let s = WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level: e.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: e.types[0].id,
        offset0: Some(0.0),
    };
    let w = e.model.add_wall(&s).unwrap();
    let spec = OpeningSpec { along: 2.0, width: 1.0, sill: 0.0, height: 2.1, kind: "void".into() };
    let id = e.model.add_opening(w, &spec).unwrap();
    e.reload().unwrap();
    let h = e.host_of(w).unwrap();
    let t = 2.0 * h.half;
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
    let ys = |q: &[V2]| q.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |r, p| (r.0.min(p.y), r.1.max(p.y)));
    let gap = e.opening_symbols().into_iter().find(|x| x.0 == id).unwrap().1.gap;
    near(ys(&gap).0, 0.0);
    near(ys(&gap).1, t);
    e.tool.radius = t / 10.0;
    assert_eq!(e.opening_at(v2(2.5, 0.95 * t)), Some(id));
    assert_eq!(e.opening_at(v2(2.5, -0.4 * t)), None);
    let loaded = crate::fit_check::Fit::load(&e.model).unwrap().walls[&w].clone();
    near(loaded.mid, h.half);
}

/// A curved wall drawn by its face needs the room its real inner face asks for.
#[test]
fn a_curved_wall_drawn_by_its_face_keeps_the_margin_of_the_model() {
    for off in [Some(0.0), Some(-0.02), None] {
        let mut e = Editor::new_in_memory().unwrap();
        let s = WallSpec {
            a: (0.0, 0.0),
            b: (3.0, 0.0),
            level: e.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: e.types[0].id,
            offset0: off,
        };
        let w = e.model.add_arc_wall(&s, 0.4).unwrap();
        e.reload().unwrap();
        let (h, m) = (e.host_of(w).unwrap(), e.model.opening_margin(w, 0.9).unwrap());
        assert!((h.margin(0.9) - m).abs() < 1e-9 && m > 0.0, "{off:?}");
    }
}
