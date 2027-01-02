// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sketch shapes for loop tools: every shape on every element kind.

use super::loop_shapes::{set_shape, SketchShape};
use super::{arm, Kind};
use crate::editor::Editor;
use crate::wall_tool::{Event, Key, Mode};
use ddc_geom::v2;
use ddc_ui::i18n::Lang;
use std::f64::consts::PI;

fn ed() -> Editor {
    Editor::new_in_memory().unwrap()
}

fn count(e: &Editor, table: &str) -> i64 {
    e.model
        .sql()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn click(e: &mut Editor, x: f64, y: f64) {
    e.handle(Event::Move(v2(x, y)));
    e.handle(Event::Click(v2(x, y)));
}

fn start(kind: Kind, shape: SketchShape) -> Editor {
    let mut e = ed();
    arm(&mut e, kind, Lang::En);
    set_shape(e.model_tool_mut().unwrap(), shape);
    e
}

fn pts(e: &Editor) -> usize {
    e.model_tool().map_or(0, |a| a.pts.len())
}

fn area_perim(r: &[(f64, f64)]) -> (f64, f64) {
    let n = r.len();
    let (mut a, mut p) = (0.0, 0.0);
    for i in 0..n {
        let (x0, y0) = r[i];
        let (x1, y1) = r[(i + 1) % n];
        a += x0 * y1 - x1 * y0;
        p += ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
    }
    (a / 2.0, p)
}

/// Table and ring of the first created element (None: ring not readable for roofs).
fn ring_of(e: &Editor, kind: Kind) -> Option<Vec<(f64, f64)>> {
    match kind {
        Kind::Floor | Kind::StructSlab => Some(e.model.slab_rings(1).unwrap().remove(0)),
        Kind::Ceiling => Some(e.model.ceiling_rings(1).unwrap().remove(0)),
        Kind::Shaft => Some(e.model.shaft_ring(1).unwrap()),
        _ => None,
    }
}

fn table(kind: Kind) -> &'static str {
    match kind {
        Kind::Floor | Kind::StructSlab => "slab",
        Kind::Roof => "roof",
        Kind::Ceiling => "ceiling",
        _ => "shaft",
    }
}

const KINDS: [Kind; 5] = [
    Kind::Floor,
    Kind::StructSlab,
    Kind::Roof,
    Kind::Ceiling,
    Kind::Shaft,
];

fn undo_removes(e: &mut Editor, kind: Kind) {
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(count(e, table(kind)), 0, "{kind:?}: one undo step removes it");
}

#[test]
fn rect_floor_one_undo() {
    let mut e = start(Kind::Floor, SketchShape::Rect);
    click(&mut e, 0.0, 0.0);
    assert_eq!(pts(&e), 1);
    assert_eq!(count(&e, "slab"), 0);
    click(&mut e, 6.0, 4.0);
    assert_eq!(count(&e, "slab"), 1);
    assert_eq!(pts(&e), 0);
    let (a, p) = area_perim(&ring_of(&e, Kind::Floor).unwrap());
    assert!((a - 24.0).abs() < 1e-6 && (p - 20.0).abs() < 1e-6, "{a} {p}");
    undo_removes(&mut e, Kind::Floor);
}

#[test]
fn rect_every_kind() {
    for k in KINDS {
        let mut e = start(k, SketchShape::Rect);
        click(&mut e, 1.0, 1.0);
        click(&mut e, 4.0, 3.0);
        assert_eq!(count(&e, table(k)), 1, "{k:?}");
        if let Some(r) = ring_of(&e, k) {
            let (a, p) = area_perim(&r);
            assert!((a - 6.0).abs() < 1e-6 && (p - 10.0).abs() < 1e-6, "{k:?}");
        }
        undo_removes(&mut e, k);
    }
}

#[test]
fn circle_every_kind() {
    for k in KINDS {
        let mut e = start(k, SketchShape::Circle);
        click(&mut e, 0.0, 0.0);
        click(&mut e, 2.0, 0.0);
        assert_eq!(count(&e, table(k)), 1, "{k:?}");
        if let Some(r) = ring_of(&e, k) {
            assert!(r.len() >= 12, "{k:?}");
            let (a, p) = area_perim(&r);
            assert!((a - PI * 4.0).abs() / (PI * 4.0) < 1e-2, "{k:?} area {a}");
            assert!((p - 4.0 * PI).abs() / (4.0 * PI) < 1e-2, "{k:?} perimeter {p}");
        }
        undo_removes(&mut e, k);
    }
}

#[test]
fn polygon_every_kind() {
    for k in KINDS {
        let mut e = start(k, SketchShape::Polygon);
        e.model_tool_mut().unwrap().opts.sides = 4;
        click(&mut e, 0.0, 0.0);
        click(&mut e, 2.0, 0.0);
        assert_eq!(count(&e, table(k)), 1, "{k:?}");
        if let Some(r) = ring_of(&e, k) {
            assert_eq!(r.len(), 4);
            // square inscribed in a circle of radius 2: area 8, perimeter 8 * sqrt(2) / 2 * 2
            let (a, p) = area_perim(&r);
            assert!((a - 8.0).abs() < 1e-6, "{k:?} area {a}");
            assert!((p - 8.0 * 2f64.sqrt()).abs() < 1e-6, "{k:?} perimeter {p}");
        }
        undo_removes(&mut e, k);
    }
}

#[test]
fn zero_size_refused_every_kind() {
    for shape in [SketchShape::Rect, SketchShape::Circle, SketchShape::Polygon] {
        for k in KINDS {
            let mut e = start(k, shape);
            click(&mut e, 2.0, 2.0);
            click(&mut e, 2.0, 2.0);
            assert_eq!(count(&e, table(k)), 0, "{k:?} {shape:?}");
            assert_eq!(pts(&e), 1, "first point stays");
            assert!(e.status.is_some(), "reason is shown");
        }
    }
    // a flat rectangle is zero size too
    let mut e = start(Kind::Floor, SketchShape::Rect);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 5.0, 0.0);
    assert_eq!(count(&e, "slab"), 0);
}

#[test]
fn escape_cancels_shape_and_a_cycles_shapes() {
    let mut e = start(Kind::Floor, SketchShape::Rect);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Key(Key::Escape));
    assert_eq!(pts(&e), 0);
    assert_eq!(count(&e, "slab"), 0);
    let shape = |e: &Editor| e.model_tool().unwrap().opts.shape;
    e.handle(Event::Key(Key::Arc));
    assert_eq!(shape(&e), SketchShape::Circle);
    e.handle(Event::Key(Key::Arc));
    e.handle(Event::Key(Key::Arc));
    assert_eq!(shape(&e), SketchShape::Points);
}

#[test]
fn ceiling_auto_is_left_when_a_shape_is_chosen() {
    let mut e = start(Kind::Ceiling, SketchShape::Rect);
    assert!(!e.model_tool().unwrap().opts.pick);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 3.0, 3.0);
    assert_eq!(count(&e, "ceiling"), 1);
}

#[test]
fn points_mode_unchanged() {
    let mut e = start(Kind::Shaft, SketchShape::Points);
    for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)] {
        click(&mut e, x, y);
    }
    assert_eq!(count(&e, "shaft"), 0);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(count(&e, "shaft"), 1);
}

#[test]
fn roof_pick_mode_after_a_shape_draws_by_picking() {
    let mut e = start(Kind::Roof, SketchShape::Rect);
    let a = e.model_tool_mut().unwrap();
    assert!(super::loop_shapes::active(a));
    // the mode combo picks "inside a loop" after the shape switch turned picking off
    a.opts.pick = true;
    super::roof::mode_switched(&mut a.opts);
    assert_eq!(a.opts.shape, SketchShape::Points);
    assert!(!super::loop_shapes::active(a));
    // back to drawing keeps the points shape until the user picks another
    a.opts.pick = false;
    super::roof::mode_switched(&mut a.opts);
    assert_eq!(a.opts.shape, SketchShape::Points);
}

/// Edges of the newest roof without a slope, as (along x, along y).
fn gables(e: &Editor) -> (usize, usize) {
    let id = e.model.sql().query_row("SELECT MAX(id) FROM roof", [], |r| r.get(0)).unwrap();
    let ddc_model::RoofKind::Footprint { ring, slopes, .. } = e.model.roof(id).unwrap().kind else { panic!("a footprint") };
    let (mut x, mut y) = (0, 0);
    for (i, s) in slopes.iter().enumerate() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        match s {
            Some(_) => {}
            None if (a.1 - b.1).abs() < 1e-9 => x += 1,
            None => y += 1,
        }
    }
    (x, y)
}

/// Space while a roof rectangle is drawn puts gables on the short sides, then on the long ones,
/// then none, in whichever direction it is drawn.
#[test]
fn space_over_a_roof_rectangle_sets_the_gables() {
    for (from, to) in [((0.0, 0.0), (10.0, 6.0)), ((10.0, 6.0), (0.0, 0.0)), ((0.0, 6.0), (10.0, 0.0))] {
        for (presses, want) in [(0, (0, 0)), (1, (0, 2)), (2, (2, 0)), (3, (0, 0))] {
            let mut e = start(Kind::Roof, SketchShape::Rect);
            click(&mut e, from.0, from.1);
            e.handle(Event::Move(v2(to.0, to.1)));
            for _ in 0..presses {
                e.handle(Event::Char(' '));
            }
            click(&mut e, to.0, to.1);
            assert_eq!(gables(&e), want, "{from:?} to {to:?}, {presses} presses");
        }
    }
}

/// A round roof has no single edge to turn into a gable: Space says so.
#[test]
fn space_over_a_round_roof_says_why_nothing_changes() {
    let mut e = start(Kind::Roof, SketchShape::Circle);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(4.0, 0.0)));
    e.handle(Event::Char(' '));
    let want = e.model_tool().unwrap().t("roof_edge.space_shape");
    assert_eq!(e.status.as_deref(), Some(want.as_str()));
    click(&mut e, 4.0, 0.0);
    assert_eq!(gables(&e), (0, 0));
}

/// What the second click of a tool means.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Second {
    /// One click inserts.
    None,
    /// The end of a straight segment: the angle step may pull it.
    Direction,
    /// A corner, a radius or a route's far end: taken where it is clicked.
    Place,
}

/// No wildcard: a new tool has to say here what its second click means.
fn second(kind: Kind, shape: SketchShape) -> Second {
    use Kind::*;
    match kind {
        Column | StructColumn | Component | Footing | Terminal | Fixture | Light | Device => Second::None,
        Equipment | Connect | Disconnect | Zone | Room => Second::None,
        Beam | Stair | Grid | RefPlane | StripFooting | Brace | Truss | RoomSep => Second::Direction,
        Railing | Duct | Pipe | Tray | Conduit | Ramp | Raft | BeamSystem => Second::Direction,
        Route | Gridshell => Second::Place,
        Roof | Ceiling | Shaft | Floor | StructSlab => match shape {
            SketchShape::Points => Second::Direction,
            SketchShape::Rect | SketchShape::Circle | SketchShape::Polygon => Second::Place,
        },
    }
}

fn type_in(e: &mut Editor, text: &str) {
    for c in text.chars() {
        e.handle(Event::Char(c));
    }
    e.handle(Event::Key(Key::Enter));
}

/// Every tool with a second click, the same point 34 degrees off the axis; a typed length and
/// a typed angle are taken as typed.
#[test]
fn only_a_direction_is_pulled_to_the_angle_step() {
    let at = v2(6.0, 4.0);
    for kind in Kind::ALL {
        for shape in SketchShape::ALL {
            let want = second(kind, shape);
            assert_eq!(want == Second::None, kind.shape() == super::Shape::Point, "{kind:?}");
            let sketched = super::loop_shapes::supports(kind);
            if want == Second::None || (!sketched && shape != SketchShape::Points) {
                continue;
            }
            let drawing = || {
                let mut e = ed();
                // a stair needs a level above
                e.model.add_level("Floor 2", 3.0).unwrap();
                arm(&mut e, kind, Lang::En);
                let a = e.model_tool_mut().unwrap();
                a.opts.pick = false;
                a.opts.walls = false;
                set_shape(a, shape);
                click(&mut e, 0.0, 0.0);
                e.handle(Event::Move(at));
                e
            };
            let e = drawing();
            let off = (e.wall_snapped() - at).len();
            if want == Second::Direction {
                assert_eq!(pts(&e), 1, "{kind:?} {shape:?}: the first click");
                assert!(off > 0.1, "{kind:?} {shape:?}: not aided, {off}");
                let turned = 20f64.to_radians();
                for (text, want) in [("5m", None), ("5m<20", Some(v2(turned.cos(), turned.sin()) * 5.0))] {
                    let mut e = drawing();
                    type_in(&mut e, text);
                    let got = e.model_tool().unwrap().cur;
                    assert!((got.len() - 5.0).abs() < 1e-9, "{kind:?} {shape:?} {text}: {got:?}");
                    if let Some(w) = want {
                        assert!((got - w).len() < 1e-9, "{kind:?} {shape:?} {text}: {got:?}");
                    }
                }
            } else {
                assert!(off < 1e-9, "{kind:?} {shape:?}: moved by {off}");
            }
        }
    }
    for mode in [Mode::Polyline, Mode::Rect] {
        let mut e = ed();
        e.set_mode(mode);
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(at));
        let off = (e.wall_snapped() - at).len();
        assert_eq!(off > 0.1, mode == Mode::Polyline, "wall {mode:?}: {off}");
    }
    // a locked angle: the point under the cursor goes onto it and no step moves it along
    let mut e = ed();
    e.set_mode(Mode::Polyline);
    click(&mut e, 0.0, 0.0);
    type_in(&mut e, "<0");
    e.handle(Event::Move(at));
    assert!((e.wall_snapped() - v2(6.0, 0.0)).len() < 1e-9, "{:?}", e.wall_snapped());
}

/// A real point beats the angle step.
#[test]
fn a_corner_beats_the_angle_step() {
    let mut e = ed();
    e.set_mode(Mode::Polyline);
    click(&mut e, 6.0, 4.0);
    click(&mut e, 9.0, 4.0);
    e.handle(Event::Key(Key::Enter)); // the chain becomes a wall only when finished
    assert_eq!(count(&e, "wall"), 1);
    e.set_mode(Mode::Select);
    arm(&mut e, Kind::Beam, Lang::En);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(6.0, 4.0)));
    assert!((e.wall_snapped() - v2(6.0, 4.0)).len() < 1e-9, "{:?}", e.wall_snapped());
}

/// The size beside a sketched shape reads in the units of the project, as every other length.
#[test]
fn the_size_of_a_shape_is_in_project_units() {
    use super::loop_shapes::dim_label;
    use crate::units::{format_length, Units};
    let mut e = start(Kind::Floor, SketchShape::Rect);
    click(&mut e, 0.0, 0.0);
    let a = e.model_tool().unwrap();
    for u in [Units::Metric, Units::Imperial] {
        let want = format!("{} x {}", format_length(3.0, u), format_length(2.0, u));
        assert_eq!(dim_label(a, v2(3.0, -2.0), u), Some(want));
    }
    assert_eq!(dim_label(a, v2(3.0, -2.0), Units::Metric).as_deref(), Some("3000 x 2000"));
}

/// A typed width and height go to the side of the first corner the cursor is on.
#[test]
fn a_typed_rectangle_goes_to_the_side_of_the_cursor() {
    for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
        let mut e = start(Kind::Floor, SketchShape::Rect);
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(v2(3.0 * x, 2.0 * y)));
        "6000;4000".chars().for_each(|c| e.handle(Event::Char(c)));
        let to = crate::tools::shown(&e, e.model_tool().unwrap());
        assert!((to - v2(6.0 * x, 4.0 * y)).len() < 1e-9, "{to:?}");
    }
}

/// A floor by walls takes the wall under the cursor: on either face, also zoomed in close, and at
/// a corner the one that is pointed at, not the first drawn.
#[test]
fn an_outline_by_walls_takes_the_wall_under_the_cursor() {
    let mut e = ed();
    crate::modify_tools::tests::walls(&mut e, &[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0))]);
    e.reload().unwrap();
    let (one, two) = (e.walls[0].id, e.walls[1].id);
    let face = e.type_by_id(e.walls[0].wall_type).unwrap().thickness() / 2.0 - 0.001;
    for (radius, x, y, want) in [
        (0.01, 1.0, face, one),
        (0.01, 1.0, -face, one),
        (0.01, 4.0 + face, 2.0, two),
        (0.3, 3.9, 0.0, one),
        (0.3, 4.0, 0.1, two),
    ] {
        arm(&mut e, Kind::Floor, Lang::En);
        let a = e.model_tool_mut().unwrap();
        (a.opts.walls, a.opts.pick) = (true, false);
        (e.tool.radius, e.tool.grid_on) = (radius, false);
        click(&mut e, x, y);
        assert_eq!(e.model_tool().unwrap().picked, [want], "at {x};{y}: {:?}", e.status);
    }
}

/// A rectangle the model refuses keeps its first corner for another second one.
#[test]
fn a_refused_rectangle_keeps_its_first_corner() {
    let mut e = start(Kind::Floor, SketchShape::Rect);
    e.model
        .sql()
        .execute_batch("CREATE TEMP TRIGGER no_slab BEFORE INSERT ON slab BEGIN SELECT RAISE(ABORT, 'no'); END")
        .unwrap();
    click(&mut e, 1.0, 1.0);
    click(&mut e, 4.0, 3.0);
    assert_eq!(count(&e, "slab"), 0);
    assert_eq!(e.model_tool().unwrap().pts, vec![v2(1.0, 1.0)], "{:?}", e.status);
    e.model.sql().execute_batch("DROP TRIGGER no_slab").unwrap();
    click(&mut e, 4.0, 3.0);
    assert_eq!(count(&e, "slab"), 1, "{:?}", e.status);
}
