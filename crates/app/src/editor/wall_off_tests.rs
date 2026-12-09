// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A wall's location line and side offset reach every place that is not the 3D body section: the
//! plan strip of a wall nothing cuts, the scoped plan reload, the wall tool's draft (plan and 3D
//! band) and the face snaps. A wall whose left face is on the axis lies at y in [-t, 0] when it
//! runs along +x; with the centred rule it would lie at [-t/2, t/2].
use crate::editor::{Editor, OpFn, WallLine};
use crate::interact::Prim;
use crate::wall_tool::{Event, Mode};
use ddc_geom::{v2, V2};
use ddc_model::{Edit, Model, WallSpec};
use std::sync::Arc;

const EPS: f64 = 1e-6;

fn thickness(e: &Editor) -> f64 {
    e.current_type().unwrap().thickness()
}

/// Adds a straight wall of the current type along +x at `y`, base `base`, with `offset0`.
fn add(e: &mut Editor, y: f64, base: f64, height: f64, offset0: Option<f64>) -> i64 {
    let spec = WallSpec {
        a: (0.0, y),
        b: (6.0, y),
        level: e.level,
        base_offset: base,
        height,
        wall_type: e.current_type().unwrap().id,
        offset0,
    };
    e.model.add_wall(&spec).unwrap()
}

fn y_span(rings: &[Vec<V2>]) -> (f64, f64) {
    rings
        .iter()
        .flatten()
        .fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.y), a.1.max(p.y)))
}

fn plan_span(e: &Editor, id: i64) -> (f64, f64) {
    let i = e.walls.iter().position(|w| w.id == id).expect("wall loaded");
    y_span(&e.plan[i])
}

fn close(got: (f64, f64), lo: f64, hi: f64, what: &str) {
    assert!((got.0 - lo).abs() < EPS && (got.1 - hi).abs() < EPS, "{what}: {got:?}, want ({lo}, {hi})");
}

/// A wall nothing cuts takes the strip path: its plan lies on its location line, also high above
/// the cut plane and with a side offset.
#[test]
fn an_uncut_wall_lies_on_its_location_line_in_the_plan() {
    let mut e = Editor::new_in_memory().unwrap();
    let t = thickness(&e);
    let low = add(&mut e, 0.0, 0.0, 3.0, Some(-t));
    let high = add(&mut e, 10.0, 5.0, 1.0, Some(0.0));
    let shifted = add(&mut e, 20.0, 0.0, 3.0, Some(-t / 2.0 + 0.5));
    e.reload().unwrap();
    close(plan_span(&e, low), -t, 0.0, "left face on the axis");
    close(plan_span(&e, high), 10.0, 10.0 + t, "right face on the axis, above the cut plane");
    close(plan_span(&e, shifted), 20.5 - t / 2.0, 20.5 + t / 2.0, "centred wall shifted 0.5 m");
}

/// The scoped reload after an edit rebuilds the plan strip on the same line as the full reload.
#[test]
fn the_scoped_reload_keeps_the_wall_on_its_location_line() {
    let mut e = Editor::new_in_memory().unwrap();
    let t = thickness(&e);
    let id = add(&mut e, 0.0, 0.0, 3.0, Some(-t));
    add(&mut e, 10.0, 0.0, 3.0, Some(0.0));
    e.reload().unwrap();
    let set = move |m: &mut Model, h: f64| -> Result<(), ddc_model::Error> {
        let (mut s, bulge) = crate::query::wall_spec(m, id)?;
        s.height = h;
        m.apply_edits(&[Edit::Wall { id, spec: s, bulge }])
    };
    // the first op after a load regenerates everything and keys the level cache
    e.run_op(OpFn(Arc::new(move |m: &mut Model| set(m, 3.0)))).unwrap();
    let h = crate::editor::scoped::hits();
    e.run_op(OpFn(Arc::new(move |m: &mut Model| set(m, 2.5)))).unwrap();
    assert_eq!(crate::editor::scoped::hits(), h + 1, "the edit takes the scoped reload");
    close(plan_span(&e, id), -t, 0.0, "after the scoped reload");
}

fn draft(line: WallLine, shift: f64) -> Editor {
    let mut e = Editor::new_in_memory().unwrap();
    e.wall_line = line;
    e.wall_offset = shift;
    e.set_mode(Mode::Polyline);
    e.handle(Event::Move(v2(0.0, 0.0)));
    e.handle(Event::Click(v2(0.0, 0.0)));
    e.handle(Event::Move(v2(6.0, 0.0)));
    e
}

/// The rubber band in the plan lies where the wall will be built.
#[test]
fn the_plan_draft_lies_on_the_chosen_location_line_and_offset() {
    let e = draft(WallLine::Left, 0.0);
    let t = thickness(&e);
    close(y_span(&e.preview_plan()), -t, 0.0, "left face on the axis");
    let e = draft(WallLine::Centre, 0.5);
    close(y_span(&e.preview_plan()), 0.5 - t / 2.0, 0.5 + t / 2.0, "centre line shifted 0.5 m");
}

fn justify(e: &Editor) -> f64 {
    let p = e.preview_prims();
    p.0.iter()
        .find_map(|x| match x {
            Prim::Band { justify, .. } => Some(*justify),
            _ => None,
        })
        .expect("draft band")
}

/// The band the 3D view draws for the draft sits on the same line: justify is the body centre
/// across the axis as a fraction of the thickness.
#[test]
fn the_3d_draft_band_lies_on_the_chosen_location_line_and_offset() {
    let e = draft(WallLine::Left, 0.0);
    let t = thickness(&e);
    assert!((justify(&e) + 0.5).abs() < EPS, "left face on the axis: {}", justify(&e));
    let e = draft(WallLine::Centre, 0.5);
    assert!((justify(&e) - 0.5 / t).abs() < EPS, "shifted 0.5 m: {}", justify(&e));
    let e = draft(WallLine::Centre, 0.0);
    assert!(justify(&e).abs() < EPS, "centred stays centred");
}

/// The wall tool's and the editor's snap walls carry the faces of the offset body.
#[test]
fn the_snap_walls_carry_the_faces_of_the_offset_body() {
    let mut e = Editor::new_in_memory().unwrap();
    let t = thickness(&e);
    let id = add(&mut e, 0.0, 0.0, 3.0, Some(-t));
    let centred = add(&mut e, 10.0, 0.0, 3.0, None);
    e.reload().unwrap();
    for (id, lo, hi) in [(id, -t, 0.0), (centred, 10.0 - t / 2.0, 10.0 + t / 2.0)] {
        let i = e.walls.iter().position(|w| w.id == id).unwrap();
        let w = e.walls[i].a.y;
        let f = e.tool.walls[i].faces();
        assert!((f[0] - (hi - w)).abs() < EPS && (f[1] - (lo - w)).abs() < EPS, "wall {id}: {f:?}");
    }
}
