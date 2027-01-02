// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Depth of doors and windows and the hole the wall leaves around them, against numbers worked
//! out by hand. The generated window has a frame 80 mm deep.

use ddc_geom::member::Shape;
use ddc_geom::wall_edit::Wrap;

use crate::{
    ColumnSpec, DepthFrom, Laps, LayerSpec, Model, OpeningReveal, OpeningSpec, RevealRefusal, Swing, Target, WallSpec,
};

/// Render, insulation, masonry, plaster; the outer face lies at -0.1675 from the axis.
const LAYERS: [f64; 4] = [0.02, 0.1, 0.2, 0.015];

fn wall_type(m: &mut Model, name: &str, ts: &[f64]) -> i64 {
    let l: Vec<LayerSpec> = ts.iter().enumerate().map(|(i, t)| LayerSpec { material: format!("M{i}"), thickness: *t }).collect();
    m.add_wall_type(name, &l).unwrap()
}

fn wall(m: &mut Model, lv: i64, wt: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
    let w = WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    m.add_walls_bound(&[w], &[0.0]).unwrap()[0]
}

fn window(m: &mut Model, w: i64, along: f64) -> i64 {
    let o = OpeningSpec { along, width: 1.0, sill: 0.9, height: 1.5, kind: "window".into() };
    m.add_opening(w, &o).unwrap()
}

/// An 8 m wall 3 m high with a window 1.0 x 1.5 m at 2 m: 24 - 1.5 = 22.5 m2.
fn one() -> (Model, i64, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = wall_type(&mut m, "Clad", &LAYERS);
    let w = wall(&mut m, lv, wt, (0.0, 0.0), (8.0, 0.0));
    let o = window(&mut m, w, 2.0);
    (m, lv, wt, w, o)
}

/// Frame against the outer face of the masonry.
fn at_masonry(laps: Laps) -> OpeningReveal {
    OpeningReveal { from: Some(DepthFrom::Layer(2)), offset: 0.0, laps }
}

fn even(v: f64) -> Laps {
    Laps { start: v, end: v, top: v, bottom: v }
}

fn returning(m: &mut Model, wt: i64) {
    let mut s = m.wall_structure(wt, 3.0).unwrap();
    s.wraps = vec![true, false, false, true];
    s.core = (2, 3);
    s.at_inserts = Wrap::Both;
    m.set_wall_structure(wt, &s).unwrap();
}

fn rows(m: &Model, w: i64) -> Vec<f64> {
    m.sql()
        .prepare("SELECT volume FROM wall_qty WHERE wall=?1 ORDER BY pos")
        .unwrap()
        .query_map([w], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn body(m: &Model, w: i64) -> Vec<f64> {
    let mut v = vec![0.0; LAYERS.len()];
    for (k, b) in m.joined_parts("wall", w).unwrap() {
        v[k as usize] += b.to_mesh().volume();
    }
    v
}

fn near(a: &[f64], b: &[f64], what: &str) {
    assert!(a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6), "{what}: {a:?} against {b:?}");
}

fn y(m: &Model, o: i64) -> f64 {
    m.opening_frame_place(o).unwrap().unwrap().y
}

#[test]
fn the_text_of_a_reveal_reads_back() {
    for from in [None, Some(DepthFrom::Axis), Some(DepthFrom::Layer(0)), Some(DepthFrom::Layer(3))] {
        let r = OpeningReveal { from, offset: -0.0125, laps: Laps { start: 0.01, end: 0.02, top: 0.03, bottom: 0.0 } };
        assert_eq!(OpeningReveal::parse(&r.text()), Some(r));
    }
    for bad in ["", "axis", "axis 0 0 0 0", "axis 0 -0.1 0 0 0", "axis NaN 0 0 0 0", "face 0 0 0 0 0", "layerx 0 0 0 0 0"] {
        assert_eq!(OpeningReveal::parse(bad), None, "{bad}");
    }
}

#[test]
fn the_overlap_stays_in_the_layers_in_front_of_the_frame() {
    let (mut m, _, _, w, o) = one();
    let before = rows(&m, w);
    near(&before, &[0.45, 2.25, 4.5, 0.3375], "square hole");
    m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
    // -0.1675 + 0.12 + 0.08 / 2
    assert!((y(&m, o) + 0.0075).abs() < 1e-9);
    // 1.5 - 0.9 x 1.4 = 0.24 m2 more render and insulation
    let want = [0.45 + 0.24 * 0.02, 2.25 + 0.24 * 0.1, 4.5, 0.3375];
    near(&rows(&m, w), &want, "quantities");
    near(&body(&m, w), &want, "body");
    assert_eq!(m.opening_reveal_refusal(o).unwrap(), None);
    let b = m.opening_reveal_boxes(w).unwrap();
    assert_eq!((b.len(), b[0].0, b[0].1.len()), (1, o, 2));
    near(&b[0].1[0], &[2.05, -0.1675, 0.95, 2.95, -0.0475, 2.35], "outer part");
    near(&b[0].1[1], &[2.0, -0.0475, 0.9, 3.0, 0.1675, 2.4], "inner part");
    // the row of the schedules keeps its size
    let size: (f64, f64) = m.sql().query_row("SELECT width, height FROM opening WHERE id=?1", [o], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(size, (1.0, 1.5));
    m.undo().unwrap();
    assert_eq!(rows(&m, w), before);
    assert!(m.opening_reveal(o).unwrap().is_none() && m.opening_frame_place(o).unwrap().is_none());
    m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
    near(&rows(&m, w), &want, "set again");
    m.set_opening_reveal(o, None).unwrap();
    near(&rows(&m, w), &before, "taken back");
    assert!(y(&m, o).abs() < 1e-12 && m.host_cuts().unwrap().is_empty());
}

#[test]
fn a_wrapping_layer_lines_the_hole_up_to_the_frame() {
    let (mut m, _, wt, w, o) = one();
    returning(&mut m, wt);
    m.set_opening_reveal(o, Some(&at_masonry(Laps::default()))).unwrap();
    // render 1.04 x 1.54 - 1.5 = 0.1016 m2 through 0.1 m of insulation; plaster
    // 1.03 x 1.53 - 1.5 = 0.0759 m2 through the 0.12 m of masonry behind the frame
    let (r, p) = (0.1016 * 0.1, 0.0759 * 0.12);
    let want = [0.45 + r, 2.25 - r, 4.5 - p, 0.3375 + p];
    near(&rows(&m, w), &want, "quantities");
    near(&body(&m, w), &want, "body");
}

#[test]
fn the_sides_that_layers_return_to_are_told_apart() {
    let (mut m, lv, wt, _, o) = one();
    assert!(m.level_frame_lines(lv).unwrap().is_empty() && m.level_returns(lv).unwrap().is_empty());
    m.set_opening_reveal(o, Some(&at_masonry(Laps::default()))).unwrap();
    // -0.1675 + 0.12 + 0.08 / 2
    assert!((m.level_frame_lines(lv).unwrap()[&o] + 0.0075).abs() < 1e-9);
    assert!(m.level_returns(lv).unwrap().is_empty(), "no layer returns yet");
    for (at, want) in [(Wrap::Both, [true, true]), (Wrap::Exterior, [true, false]), (Wrap::Interior, [false, true])] {
        returning(&mut m, wt);
        let mut s = m.wall_structure(wt, 3.0).unwrap();
        s.at_inserts = at;
        m.set_wall_structure(wt, &s).unwrap();
        assert_eq!(m.level_returns(lv).unwrap().get(&o), Some(&want), "{}", at.as_str());
    }
}

fn drawn(m: &Model, lv: i64, w: i64) -> Vec<f64> {
    let all = m.reveal_wall_parts(lv, &mut |_, _, build| build()).unwrap();
    let mut v = vec![0.0; LAYERS.len()];
    for (k, b) in all[&w].as_ref().unwrap() {
        v[*k as usize] += b.to_mesh().volume();
    }
    v
}

#[test]
fn layers_return_around_a_window_that_says_nothing_of_its_depth() {
    let (mut m, lv, wt, w, o) = one();
    assert!(m.reveal_wall_parts(lv, &mut |_, _, build| build()).unwrap().is_empty());
    returning(&mut m, wt);
    // on the axis, 0.1675 m deep: render 0.1016 m2 through 0.1 m of insulation and 0.0475 m of masonry,
    // plaster 0.0759 m2 through the 0.1525 m of masonry behind
    let (r, p) = (0.1016, 0.0759);
    let want = [0.45 + r * 0.1475, 2.25 - r * 0.1, 4.5 - r * 0.0475 - p * 0.1525, 0.3375 + p * 0.1525];
    let figures = rows(&m, w);
    near(&drawn(&m, lv, w), &want, "drawn");
    assert_eq!(m.level_returns(lv).unwrap().get(&o), Some(&[true, true]));
    // only the picture: figures, joined body and hole boxes stay
    assert_eq!(rows(&m, w), figures);
    near(&body(&m, w), &[0.45, 2.25, 4.5, 0.3375], "joined body");
    assert!(m.opening_reveal_boxes(w).unwrap().is_empty() && m.walls_with_reveal(lv).unwrap().is_empty());
}

#[test]
fn layers_return_to_the_middle_of_the_wall_in_a_plain_hole() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = wall_type(&mut m, "Clad", &LAYERS);
    returning(&mut m, wt);
    // drawn along its outer face: the axis is no measure of the middle
    let s = WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) };
    let w = m.add_wall(&s).unwrap();
    m.add_opening(w, &OpeningSpec { along: 2.0, width: 1.0, sill: 0.9, height: 1.5, kind: "void".into() }).unwrap();
    let (r, p) = (0.1016, 0.0759);
    let want = [0.45 + r * 0.1475, 2.25 - r * 0.1, 4.5 - r * 0.0475 - p * 0.1525, 0.3375 + p * 0.1525];
    near(&drawn(&m, lv, w), &want, "drawn");
}

/// The returns of the first reach to 3.02 m; the square hole of the second begins at 3.03 m, its returns at 3.01 m.
#[test]
fn a_window_without_a_rule_does_not_cost_its_neighbour_the_reveal() {
    let (mut m, lv, wt, w, o) = one();
    returning(&mut m, wt);
    m.set_opening_reveal(o, Some(&at_masonry(Laps::default()))).unwrap();
    let alone = m.level_returns(lv).unwrap();
    assert!(alone.contains_key(&o));
    window(&mut m, w, 3.03);
    assert_eq!(m.level_returns(lv).unwrap(), alone, "the second keeps its square hole, the first its returns");
    assert_eq!(m.opening_reveal_refusal(o).unwrap(), None);
}

#[test]
fn a_wall_without_a_reveal_keeps_its_figures() {
    let (mut m, _, wt, w, o) = one();
    returning(&mut m, wt);
    let before = rows(&m, w);
    let other = window(&mut m, w, 5.0);
    let with_two = rows(&m, w);
    m.set_opening_reveal(other, Some(&at_masonry(even(0.05)))).unwrap();
    m.undo().unwrap();
    assert_eq!(rows(&m, w), with_two);
    m.undo().unwrap();
    assert_eq!(rows(&m, w), before);
    assert!(m.host_cuts().unwrap().is_empty() && m.opening_reveal_boxes(w).unwrap().is_empty());
    assert!(m.opening_reveal(o).unwrap().is_none());
}

#[test]
fn a_depth_alone_moves_the_frame_and_nothing_else() {
    let (mut m, _, _, w, o) = one();
    let before = rows(&m, w);
    for (from, offset, want) in [
        (DepthFrom::Axis, 0.05, 0.05),
        (DepthFrom::Layer(0), 0.03, -0.1675 + 0.03 + 0.04),
        (DepthFrom::Layer(2), -0.02, -0.0475 - 0.02 + 0.04),
    ] {
        m.set_opening_reveal(o, Some(&OpeningReveal { from: Some(from), offset, laps: Laps::default() })).unwrap();
        assert!((y(&m, o) - want).abs() < 1e-9, "{from:?}: {}", y(&m, o));
        near(&rows(&m, w), &before, "volumes");
        assert!(m.host_cuts().unwrap().is_empty());
    }
    // dragged: what it is measured from stays, the frame stays between the faces
    let (r, at) = m.opening_reveal_at(o, 0.0125).unwrap();
    assert!((at - 0.0125).abs() < 1e-9);
    assert!(r.from == Some(DepthFrom::Layer(2)) && (r.offset - 0.02).abs() < 1e-9, "{r:?}");
    let (r, _) = m.opening_reveal_at(o, 9.0).unwrap();
    assert!((r.offset - (0.215 - 0.08)).abs() < 1e-9, "{r:?}");
}

#[test]
fn the_rule_follows_the_wall() {
    let (mut m, _, _, w, o) = one();
    let r = at_masonry(Laps { start: 0.02, end: 0.06, top: 0.05, bottom: 0.0 });
    m.set_opening_reveal(o, Some(&r)).unwrap();
    // 1.5 - 0.92 x 1.45 = 0.166 m2
    let want = [0.45 + 0.166 * 0.02, 2.25 + 0.166 * 0.1, 4.5, 0.3375];
    near(&body(&m, w), &want, "set");
    m.flip_wall(w).unwrap();
    let l = m.opening_reveal(o).unwrap().unwrap().laps;
    assert_eq!((l.start, l.end, l.top), (0.06, 0.02, 0.05));
    assert!((y(&m, o) + 0.0075).abs() < 1e-9, "still against the masonry");
    near(&rows(&m, w), &want, "quantities of the flipped wall");
    near(&body(&m, w), &want, "body of the flipped wall");
    m.undo().unwrap();
    // the other side and the other hand of the window leave the wall as it is
    m.set_opening_swing(o, Swing { side: true, hinge: true }).unwrap();
    assert_eq!(m.opening_reveal(o).unwrap(), Some(r));
    assert!((y(&m, o) + 0.0075).abs() < 1e-9);
    near(&body(&m, w), &want, "flipped window");
    // a mirrored copy has the overlaps the other way round
    let copy = m.mirror_elements(&[Target::Wall(w)], (20.0, 0.0), (20.0, 1.0), true).unwrap();
    let c = copy.iter().find_map(|t| if let Target::Wall(i) = t { Some(*i) } else { None }).unwrap();
    near(&body(&m, c), &want, "copy");
    let co: i64 = m.sql().query_row("SELECT id FROM opening WHERE wall=?1", [c], |r| r.get(0)).unwrap();
    let l = m.opening_reveal(co).unwrap().unwrap().laps;
    assert_eq!((l.start, l.end), (0.06, 0.02));
}

#[test]
fn another_wall_type_moves_the_frame_with_its_layer() {
    let (mut m, _, _, w, o) = one();
    let thin = wall_type(&mut m, "Thin", &[0.05, 0.2]);
    let one = OpeningReveal { from: Some(DepthFrom::Layer(1)), offset: 0.0, laps: Laps::default() };
    m.set_opening_reveal(o, Some(&one)).unwrap();
    assert!((y(&m, o) + 0.1075).abs() < 1e-9, "-0.1675 + 0.02 + 0.04");
    m.set_wall_type(w, thin).unwrap();
    assert!((y(&m, o) + 0.035).abs() < 1e-9, "-0.125 + 0.05 + 0.04");
    m.undo().unwrap();
    assert!((y(&m, o) + 0.1075).abs() < 1e-9);
    // the second type ends where its third layer would begin: the frame ends at the inner face
    m.set_opening_reveal(o, Some(&at_masonry(Laps::default()))).unwrap();
    m.set_wall_type(w, thin).unwrap();
    assert!((y(&m, o) - 0.085).abs() < 1e-9, "0.125 - 0.04");
}

#[test]
fn near_another_wall_the_hole_stays_square_and_body_and_figures_agree() {
    // (second wall, place of the window along the first)
    let cases = [
        ("corner", (0.0, 0.0), (0.0, 5.0), 0.05),
        ("T-joint", (4.0, 0.0), (4.0, 5.0), 3.5),
        ("crossing", (4.0, -5.0), (4.0, 5.0), 3.5),
    ];
    for (name, a, b, along) in cases {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = wall_type(&mut m, "Clad", &LAYERS);
        let w = wall(&mut m, lv, wt, (0.0, 0.0), (8.0, 0.0));
        wall(&mut m, lv, wt, a, b);
        let far = window(&mut m, w, 6.0);
        m.set_opening_reveal(far, Some(&at_masonry(even(0.05)))).unwrap();
        assert_eq!(m.opening_reveal_refusal(far).unwrap(), None, "{name}");
        near(&body(&m, w), &rows(&m, w), name);
        let o = window(&mut m, w, along);
        let square = rows(&m, w);
        m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
        assert_eq!(m.opening_reveal_refusal(o).unwrap(), Some(RevealRefusal::Joint), "{name}");
        assert!((y(&m, o) + 0.0075).abs() < 1e-9, "{name}: the depth works there too");
        near(&rows(&m, w), &square, name);
        near(&body(&m, w), &square, name);
    }
}

#[test]
fn a_wall_across_the_hole_counts_only_where_it_stands() {
    // (second wall, its height, the hole stays square)
    let cases = [
        ("ends at the inner face", (4.0, 0.1675), (4.0, 5.0), 3.0, true),
        ("ends short of the wall", (4.0, 0.5), (4.0, 5.0), 3.0, false),
        ("lower than the window", (4.0, 0.0), (4.0, 5.0), 0.8, false),
        ("beside the window", (2.0, 0.0), (2.0, 5.0), 3.0, false),
        ("a lining along the wall", (1.0, 0.335), (7.0, 0.335), 3.0, false),
    ];
    for (name, a, b, height, square) in cases {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = wall_type(&mut m, "Clad", &LAYERS);
        let w = wall(&mut m, lv, wt, (0.0, 0.0), (8.0, 0.0));
        let s = WallSpec { a, b, level: lv, base_offset: 0.0, height, wall_type: wt, offset0: None };
        m.add_walls_bound(&[s], &[0.0]).unwrap();
        let o = window(&mut m, w, 3.5);
        m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
        assert_eq!(m.opening_reveal_refusal(o).unwrap(), square.then_some(RevealRefusal::Joint), "{name}");
        near(&body(&m, w), &rows(&m, w), name);
    }
}

#[test]
fn a_wall_across_the_hole_counts_as_high_as_it_is_built_there() {
    // (height, top line from the hole outwards, the hole stays square); the hole begins at 0.9 m
    let cases = [
        ("raised above its height", 0.8, [(0.0, 3.0), (5.0, 3.0)], true),
        ("rises away from the hole", 0.8, [(0.0, 0.8), (5.0, 3.0)], false),
        ("lowered below the hole", 3.0, [(0.0, 0.8), (5.0, 0.8)], false),
    ];
    for (name, height, line, square) in cases {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = wall_type(&mut m, "Clad", &LAYERS);
        let w = wall(&mut m, lv, wt, (0.0, 0.0), (8.0, 0.0));
        let s = WallSpec { a: (4.0, 0.0), b: (4.0, 5.0), level: lv, base_offset: 0.0, height, wall_type: wt, offset0: None };
        let other = m.add_walls_bound(&[s], &[0.0]).unwrap()[0];
        let o = window(&mut m, w, 3.5);
        m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
        // the hole follows the other wall, which alone is changed here
        m.set_wall_top_profile(other, Some(&line)).unwrap();
        assert_eq!(m.opening_reveal_refusal(o).unwrap(), square.then_some(RevealRefusal::Joint), "{name}");
        near(&body(&m, w), &rows(&m, w), name);
        m.set_wall_top_profile(other, None).unwrap();
        assert_eq!(m.opening_reveal_refusal(o).unwrap(), (height > 0.9).then_some(RevealRefusal::Joint), "{name}: level again");
        near(&body(&m, w), &rows(&m, w), name);
    }
}

#[test]
fn a_joined_column_does_not_take_the_added_volume() {
    let (mut m, lv, _, w, o) = one();
    let t = m.add_member_type("C300", &Shape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
    let c = ColumnSpec {
        level: lv,
        top_level: None,
        member_type: t,
        structural: true,
        at: (6.0, 0.0),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    let c = m.add_column(&c).unwrap();
    m.join_geometry(("col", c), ("wall", w)).unwrap();
    let before = rows(&m, w);
    m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
    let want: Vec<f64> = before.iter().zip([0.24 * 0.02, 0.24 * 0.1, 0.0, 0.0]).map(|(a, b)| a + b).collect();
    near(&rows(&m, w), &want, "quantities");
    near(&body(&m, w), &want, "body");
}

#[test]
fn what_cannot_be_built_is_refused() {
    let (mut m, _, _, w, o) = one();
    let set = |m: &mut Model, o: i64, r: OpeningReveal| m.set_opening_reveal(o, Some(&r)).is_err();
    assert!(set(&mut m, o, at_masonry(Laps { start: 0.5, end: 0.5, ..Laps::default() })), "nothing left open");
    assert!(set(&mut m, o, at_masonry(Laps { top: -0.01, ..Laps::default() })), "negative");
    assert!(set(&mut m, o, OpeningReveal { from: Some(DepthFrom::Axis), offset: 0.3, laps: Laps::default() }), "beside the wall");
    assert!(m.opening_reveal(o).unwrap().is_none() && m.opening_frame_place(o).unwrap().is_none());
    let v = OpeningSpec { along: 5.0, width: 1.0, sill: 0.5, height: 1.0, kind: "void".into() };
    let v = m.add_opening(w, &v).unwrap();
    assert!(set(&mut m, v, at_masonry(Laps::default())), "a void has no frame");
}

#[test]
fn a_door_on_the_floor_has_no_overlap_below() {
    let (mut m, _, _, w, _) = one();
    let d = OpeningSpec { along: 5.0, width: 1.0, sill: 0.0, height: 2.0, kind: "door".into() };
    let d = m.add_opening(w, &d).unwrap();
    let before = rows(&m, w);
    m.set_opening_reveal(d, Some(&at_masonry(even(0.05)))).unwrap();
    // 2 - 0.9 x 1.95 = 0.245 m2
    let want: Vec<f64> = before.iter().zip([0.245 * 0.02, 0.245 * 0.1, 0.0, 0.0]).map(|(a, b)| a + b).collect();
    near(&rows(&m, w), &want, "quantities");
    near(&body(&m, w), &want, "body");
}

#[test]
fn a_plain_door_or_window_is_dragged_with_its_whole_frame() {
    let (mut m, _, _, w, o) = one();
    let d = OpeningSpec { along: 5.0, width: 1.0, sill: 0.0, height: 2.0, kind: "door".into() };
    let d = m.add_opening(w, &d).unwrap();
    // half the wall 0.1675 less half the frame: 80 mm window, 100 mm door
    for (id, want) in [(o, 0.1275), (d, 0.1175)] {
        let (r, at) = m.opening_reveal_at(id, 9.0).unwrap();
        assert!((at - want).abs() < 1e-9 && (r.offset - want).abs() < 1e-9, "{r:?}");
        m.set_opening_reveal(id, Some(&r)).unwrap();
        assert!((y(&m, id) - want).abs() < 1e-9, "{}", y(&m, id));
    }
}

#[test]
fn the_first_drag_reads_the_frame_of_the_projects_own_type() {
    let (mut m, _, _, w, o) = one();
    m.set_opening_reveal(o, Some(&at_masonry(Laps::default()))).unwrap();
    let t: i64 = m
        .sql()
        .query_row("SELECT c.ctype FROM opening_comp l JOIN comp c ON c.id=l.comp WHERE l.opening=?1", [o], |r| r.get(0))
        .unwrap();
    let num = ddc_geom::component::Value::Num;
    let vals = [("Width", 1.0), ("Height", 1.5), ("Sill", 0.9), ("FrameD", 0.12)];
    m.set_comp_type_values(t, &vals.map(|(n, v)| (n.to_string(), num(v)))).unwrap();
    // the same size takes that type; another size is made from the first type of the family, 80 mm
    let small = OpeningSpec { along: 6.0, width: 0.8, sill: 0.9, height: 1.2, kind: "window".into() };
    let ids = [window(&mut m, w, 4.0), m.add_opening(w, &small).unwrap()];
    for (id, frame) in ids.into_iter().zip([0.12, 0.08]) {
        let want = 0.1675 - frame / 2.0;
        assert!(m.opening_frame_place(id).unwrap().is_none(), "plain");
        let (r, at) = m.opening_reveal_at(id, 9.0).unwrap();
        assert!((at - want).abs() < 1e-9, "{at}");
        m.set_opening_reveal(id, Some(&r)).unwrap();
        let p = m.opening_frame_place(id).unwrap().unwrap();
        assert!((p.frame - frame).abs() < 1e-9 && (p.y - want).abs() < 1e-9, "{p:?}");
    }
}

#[test]
fn an_edit_measures_only_the_walls_around_it() {
    use crate::regen::{set_verify, stats, walls_redone};
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = wall_type(&mut m, "Clad", &LAYERS);
    returning(&mut m, wt);
    // 25 houses of four walls, 20 m apart, a window with an overlap in every wall
    let (mut walls, mut wins) = (vec![], vec![]);
    for k in 0..25 {
        let (x, y) = (20.0 * (k % 5) as f64, 20.0 * (k / 5) as f64);
        let p = [(x, y), (x + 8.0, y), (x + 8.0, y + 8.0), (x, y + 8.0)];
        for i in 0..4 {
            walls.push(wall(&mut m, lv, wt, p[i], p[(i + 1) % 4]));
            wins.push(window(&mut m, walls[walls.len() - 1], 3.0));
        }
    }
    for &o in &wins {
        m.set_opening_reveal(o, Some(&at_masonry(even(0.03)))).unwrap();
    }
    assert_eq!(m.host_cuts().unwrap().len(), 100);
    // every partial pass is compared with a full one, table by table
    set_verify(true);
    let mut edit = |what: &str, most: u64, f: &mut dyn FnMut(&mut Model)| {
        let (was, n) = (stats(), walls_redone());
        f(&mut m);
        let (now, n) = (stats(), walls_redone() - n);
        assert_eq!((now.0 - was.0, now.1 - was.1), (1, 0), "{what}: one partial pass");
        assert!((1..=most).contains(&n), "{what}: {n} walls of 100");
    };
    // the wall and the two it meets at its corners
    edit("overlap", 3, &mut |m| m.set_opening_reveal(wins[40], Some(&at_masonry(even(0.05)))).unwrap());
    edit("undo", 3, &mut |m| m.undo().unwrap());
    edit("depth", 3, &mut |m| {
        let r = OpeningReveal { offset: 0.02, ..at_masonry(even(0.03)) };
        m.set_opening_reveal(wins[7], Some(&r)).unwrap()
    });
    let moved = OpeningSpec { along: 4.0, width: 1.0, sill: 0.9, height: 1.5, kind: "window".into() };
    edit("moved", 3, &mut |m| m.update_opening(wins[60], &moved).unwrap());
    edit("rule taken away", 3, &mut |m| m.set_opening_reveal(wins[12], None).unwrap());
    // a partition ends in the wall beside its window
    let part = WallSpec { a: (22.0, 0.0), b: (22.0, 4.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    edit("a neighbour", 4, &mut |m| {
        m.add_wall(&part).unwrap();
    });
    set_verify(false);
}

/// `n` walls far apart, each with a window that has a depth and an overlap.
#[cfg(feature = "sql-count")]
fn street(n: usize) -> (Model, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = wall_type(&mut m, "Clad", &LAYERS);
    let wins = (0..n)
        .map(|k| {
            let y = 5.0 * k as f64;
            let w = wall(&mut m, lv, wt, (0.0, y), (8.0, y));
            let o = window(&mut m, w, 2.0);
            m.set_opening_reveal(o, Some(&at_masonry(even(0.03)))).unwrap();
            o
        })
        .collect();
    m.count_sql().unwrap();
    (m, wins)
}

#[cfg(feature = "sql-count")]
#[test]
fn an_edit_takes_the_same_statements_however_many_windows_have_a_rule() {
    let taken = |n: usize| {
        let (m, wins) = street(n);
        crate::sql_count::take();
        super::place_fills(&m.db).unwrap();
        let place = crate::sql_count::take().statements;
        m.db.execute("UPDATE opening SET reveal=NULL WHERE id=?1", [wins[1]]).unwrap();
        crate::sql_count::take();
        crate::host_voids::sync(&m.db).unwrap();
        let sync = crate::sql_count::take().statements;
        assert_eq!(m.host_cuts().unwrap().len(), n - 1);
        let own: i64 = m.db.query_row("SELECT count(*) FROM host_cut_reveal", [], |r| r.get(0)).unwrap();
        assert_eq!(own as usize, n - 1);
        (place, sync)
    };
    let few = taken(3);
    assert!(few.0 > 0 && few.1 > 0);
    assert_eq!(taken(12), few);
}

#[test]
fn filled_openings_without_a_rule_keep_their_figures_in_a_partial_pass() {
    use crate::regen::{set_verify, stats};
    let (mut m, _, _, w, o) = one();
    // given a component by a rule that is taken away again
    m.set_opening_reveal(o, Some(&at_masonry(Laps::default()))).unwrap();
    m.set_opening_reveal(o, None).unwrap();
    assert!(m.opening_reveal(o).unwrap().is_none() && m.opening_frame_place(o).unwrap().is_some());
    set_verify(true);
    let was = stats();
    let moved = OpeningSpec { along: 5.0, width: 1.0, sill: 0.9, height: 1.5, kind: "window".into() };
    m.update_opening(o, &moved).unwrap();
    m.undo().unwrap();
    // the window goes with its component and comes back
    m.delete_opening(o).unwrap();
    m.undo().unwrap();
    assert!(m.opening_frame_place(o).unwrap().is_some());
    let now = stats();
    assert!(now.0 - was.0 >= 2, "partial passes: {}", now.0 - was.0);
    set_verify(false);
    // 24 - 1.5 = 22.5 m2
    near(&rows(&m, w), &LAYERS.map(|t| 22.5 * t), "volumes");
}

#[test]
fn an_earlier_version_can_still_write_its_cuts() {
    let (mut m, _, _, _, o) = one();
    m.set_opening_reveal(o, Some(&at_masonry(even(0.03)))).unwrap();
    m.sql().execute("INSERT INTO host_cut VALUES (?1,?2,?3)", rusqlite::params![999, "wall", 999]).unwrap();
}

#[test]
fn a_frame_deeper_than_the_wall_stands_in_its_middle() {
    for i in 0..1000 {
        let (offset0, t) = (-0.0137 * i as f64, 0.01 + 0.00007 * i as f64);
        let at = super::kept_in(9.0, offset0, &[t], 0.1);
        let half = 0.1f64.min(t) / 2.0;
        assert!((at - (offset0 + t - half)).abs() < 1e-9, "{i}: {at}");
    }
}

#[test]
fn the_walls_of_a_level_read_together_are_the_same() {
    let (mut m, lv, wt, w, o) = one();
    let w2 = wall(&mut m, lv, wt, (0.0, 5.0), (8.0, 5.0));
    let o2 = window(&mut m, w2, 4.0);
    for o in [o, o2] {
        m.set_opening_reveal(o, Some(&at_masonry(even(0.04)))).unwrap();
    }
    let mut keys = vec![];
    let all = m
        .reveal_wall_parts(lv, &mut |w, key, build| {
            keys.push((w, key));
            build()
        })
        .unwrap();
    assert_eq!(all.len(), 2);
    // another window: only the text of its own wall changes
    m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
    let mut now = vec![];
    m.reveal_wall_parts(lv, &mut |w, key, _| now.push((w, key))).unwrap();
    assert!(keys.len() == 2 && now.len() == 2);
    let changed: Vec<i64> = keys.iter().zip(&now).filter(|(a, b)| a != b).map(|(a, _)| a.0).collect();
    assert_eq!(changed, vec![w]);
    m.undo().unwrap();
    for w in [w, w2] {
        let mut v = vec![0.0; LAYERS.len()];
        for (k, b) in all[&w].as_ref().unwrap() {
            v[*k as usize] += b.to_mesh().volume();
        }
        near(&v, &body(&m, w), "together");
    }
}

#[test]
fn an_earlier_file_gets_an_empty_column() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE opening(id INTEGER PRIMARY KEY); INSERT INTO opening VALUES (1)").unwrap();
    super::migrate(&db).unwrap();
    super::migrate(&db).unwrap();
    let t: Option<String> = db.query_row("SELECT reveal FROM opening", [], |r| r.get(0)).unwrap();
    assert_eq!(t, None);
}

/// The question every edit asks takes the same work however many openings have no rule.
#[cfg(feature = "sql-count")]
#[test]
fn asking_for_a_rule_does_not_read_every_opening() {
    let steps = |n: usize| {
        let (mut m, _, _, w, _) = one();
        for k in 1..n {
            let o = OpeningSpec { along: 3.2 + 0.25 * k as f64, width: 0.2, sill: 0.9, height: 0.5, kind: "window".into() };
            m.add_opening(w, &o).unwrap();
        }
        m.count_sql().unwrap();
        crate::sql_count::take();
        assert!(!super::any(&m.db).unwrap());
        crate::sql_count::take().steps
    };
    let few = steps(2);
    assert!(few > 0);
    assert_eq!(steps(16), few);
}

/// A file written without the index gets it on open, once; the format number, the rules and the
/// quantities stay.
#[test]
fn a_file_without_the_reveal_index_gets_it_on_open() {
    let dir = std::env::temp_dir().join(format!("reveal_index_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.ocd").to_string_lossy().into_owned();
    let count = |m: &Model, what: &str| -> i64 {
        m.sql().query_row(&format!("SELECT count(*) FROM {what}"), [], |r| r.get(0)).unwrap()
    };
    let index = "sqlite_master WHERE type='index' AND name='opening_reveal'";
    let (w, want, format) = {
        let mut m = Model::open(&path).unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = wall_type(&mut m, "Clad", &LAYERS);
        let w = wall(&mut m, lv, wt, (0.0, 0.0), (8.0, 0.0));
        let o = window(&mut m, w, 2.0);
        window(&mut m, w, 5.0);
        m.set_opening_reveal(o, Some(&at_masonry(even(0.05)))).unwrap();
        assert_eq!(count(&m, index), 1);
        m.sql().execute_batch("DROP INDEX opening_reveal").unwrap();
        (w, rows(&m, w), m.schema_version().unwrap())
    };
    for _ in 0..2 {
        let m = Model::open(&path).unwrap();
        assert_eq!(count(&m, index), 1);
        assert_eq!(count(&m, "opening INDEXED BY opening_reveal WHERE reveal IS NOT NULL"), 1);
        assert_eq!(m.schema_version().unwrap(), format);
        near(&rows(&m, w), &want, "quantities");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
