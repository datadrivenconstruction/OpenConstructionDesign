// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Direction aids and selection through real pointer sequences: the editor takes the pointer of a
//! plan or 3D adapter at several zoom levels, walls stand turned, and the answers are read back
//! from the tool (the rubber point) and from the model (the dragged wall).
use crate::editor::{Editor, Sel};
use crate::interact::adapter::{PlanAdapter, View3dAdapter, ViewAdapter};
use crate::interact::pointer::WorkPlane;
use crate::interact::{Btn, Input};
use crate::snap::SnapKind;
use crate::wall_tool::{Event, Mode};
use ddc_geom::{v2, v3, V2};

fn dir(deg: f64) -> V2 {
    let r = deg.to_radians();
    v2(r.cos(), r.sin())
}

fn editor_with(segs: &[((f64, f64), (f64, f64))]) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::modify_tools::tests::walls(&mut ed, segs);
    ed.tool.grid_on = false;
    ed.set_mode(Mode::Select);
    ed
}

/// A view and the zoom the user works at: the snap radius follows it as in the plan window.
struct View {
    name: String,
    ad: Box<dyn ViewAdapter>,
    scale: f64,
}

fn views(ed: &Editor, around: V2) -> Vec<View> {
    let mut out: Vec<View> = [20.0, 100.0, 800.0]
        .into_iter()
        .map(|scale| View {
            name: format!("plan {scale} px/m"),
            ad: Box::new(PlanAdapter {
                center: around,
                scale,
                canvas: [400.0, 300.0],
                level: ed.level,
                z: ed.elevation,
            }),
            scale,
        })
        .collect();
    for ortho in [false, true] {
        let cam = ddc_render::OrbitCamera {
            target: ddc_render::glam::Vec3::new(
                around.x as f32,
                around.y as f32,
                ed.elevation as f32,
            ),
            yaw: -2.2,
            pitch: 0.9,
            distance: 22.0,
            ortho,
            ..Default::default()
        };
        let plane = WorkPlane::level(ed.level, ed.elevation);
        out.push(View {
            name: format!("3d ortho={ortho}"),
            ad: Box::new(View3dAdapter::new(
                &cam,
                [0.0, 0.0],
                [800.0, 600.0],
                ed.elevation,
                plane,
            )),
            scale: 100.0,
        });
    }
    out
}

fn feed(ed: &mut Editor, v: &View, p: V2, click: bool) {
    ed.tool.radius = crate::snap_refine::radius_m(crate::snap_refine::snap_px(), v.scale);
    let s =
        v.ad.project_at(v3(p.x, p.y, ed.elevation))
            .expect("on screen");
    let ptr = v.ad.pointer_at(s);
    ed.input(Input::Move(ptr));
    if click {
        ed.input(Input::Click(ptr, Btn::Left));
    }
}

fn cross(a: V2, b: V2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Selecting is not drawing: hovering, moving over walls and clicking never offers a snap, so
/// nothing jumps to a vertex and no snap mark is drawn.
#[test]
fn hover_and_click_in_select_mode_do_not_snap() {
    let mut ed = editor_with(&[((0.0, 0.0), (5.0, 0.0)), ((5.0, 0.0), (5.0, 4.0))]);
    for v in views(&ed, v2(3.0, 1.0)) {
        for p in [
            v2(5.01, 0.01),
            v2(2.5, 0.02),
            v2(0.0, 0.0),
            v2(5.0, 2.0),
            v2(4.97, 3.99),
        ] {
            feed(&mut ed, &v, p, false);
            assert!(
                ed.tool.snap().is_none(),
                "{}: a snap at {p:?}: {:?}",
                v.name,
                ed.tool.snaps
            );
            assert_eq!(ed.tool.snaps.len(), 1, "{}: only the free point", v.name);
            assert!(
                (ed.wall_snapped() - p).len() < 1e-6,
                "{}: the pointer is not moved",
                v.name
            );
        }
    }
    // the same pointer in a drawing tool does snap: the aid is not gone, it belongs to drawing
    ed.set_mode(Mode::Polyline);
    let v = views(&ed, v2(3.0, 1.0)).remove(1);
    feed(&mut ed, &v, v2(5.01, 0.01), false);
    assert_eq!(ed.tool.snap().map(|s| s.kind), Some(SnapKind::Endpoint));
    // and leaving the tool takes them away again
    ed.set_mode(Mode::Select);
    feed(&mut ed, &v, v2(5.01, 0.01), false);
    assert!(ed.tool.snap().is_none());
}

/// A click in select mode picks what is under the pointer, not under the nearest vertex.
#[test]
fn a_selection_click_picks_under_the_pointer() {
    let mut ed = editor_with(&[((0.0, 0.0), (5.0, 0.0)), ((5.0, 0.0), (5.0, 4.0))]);
    let (first, second) = (ed.walls[0].id, ed.walls[1].id);
    let v = views(&ed, v2(3.0, 1.0)).remove(1);
    // 0.05 from the second wall, 0.15 from the first, 0.07 from their corner: the corner snap
    // would have picked at (5, 0), where the walls tie and the first one wins
    feed(&mut ed, &v, v2(4.95, 0.15), true);
    assert_eq!(ed.selection, vec![Sel::Wall(second)]);
    feed(&mut ed, &v, v2(4.5, 0.0), true);
    assert_eq!(ed.selection, vec![Sel::Wall(first)]);
}

/// The strict lock in a building turned by 17 degrees: the segment goes along the wall it starts
/// on, across it, or along the project axes, whichever is nearest; plan and 3D, every zoom.
#[test]
fn the_lock_follows_the_axes_of_a_turned_building() {
    let b = dir(17.0) * 10.0;
    for vi in 0..5 {
        let mut ed = editor_with(&[((0.0, 0.0), (b.x, b.y))]);
        ed.set_mode(Mode::Polyline);
        ed.tool.ortho = true;
        let v = views(&ed, b).remove(vi);
        feed(&mut ed, &v, b, true);
        assert_eq!(
            ed.chain().len(),
            1,
            "{}: the chain starts on the wall end",
            v.name
        );
        for (aim, want) in [
            (23.0, 17.0),
            (12.0, 17.0),
            (100.0, 107.0),
            (1.0, 0.0),
            (80.0, 90.0),
        ] {
            feed(&mut ed, &v, b + dir(aim) * 4.0, false);
            let d = ed.wall_snapped() - b;
            assert!(d.len() > 1.0, "{}", v.name);
            assert!(
                cross(d, dir(want)).abs() < 1e-6,
                "{}: aim {aim} goes {d:?}, want {want}",
                v.name
            );
        }
    }
}

/// Shift frees the lock, and the Alt key frees everything.
#[test]
fn shift_frees_the_lock() {
    let mut ed = editor_with(&[]);
    ed.set_mode(Mode::Polyline);
    ed.tool.ortho = true;
    let v = views(&ed, v2(0.0, 0.0)).remove(1);
    feed(&mut ed, &v, v2(0.0, 0.0), true);
    let aim = dir(23.0) * 4.0;
    feed(&mut ed, &v, aim, false);
    assert!(
        (ed.wall_snapped() - v2(aim.x, 0.0)).len() < 1e-6,
        "locked on the axis: {:?}",
        ed.wall_snapped()
    );
    ed.tool.ortho_flip = true;
    feed(&mut ed, &v, aim, false);
    assert!(
        (ed.wall_snapped() - aim).len() < 1e-6,
        "Shift: the point is the pointer's"
    );
}

/// The held axis does not flip between two frames when the pointer rests between them.
#[test]
fn the_axis_does_not_flicker_between_two_frames() {
    let b = dir(17.0) * 10.0;
    let mut ed = editor_with(&[((0.0, 0.0), (b.x, b.y))]);
    ed.set_mode(Mode::Polyline);
    ed.tool.ortho = true;
    let v = views(&ed, b).remove(1);
    feed(&mut ed, &v, b, true);
    let mut last: Option<f64> = None;
    let mut changes = 0;
    for i in 0..200 {
        // the pointer shakes around the bisector of the 0 and 17 degree axes
        let a = 8.5 + 1.5 * (f64::from(i) * 0.7).sin();
        feed(&mut ed, &v, b + dir(a) * 3.0, false);
        let d = ed.wall_snapped() - b;
        let ang = d.y.atan2(d.x).to_degrees().round();
        if last.is_some_and(|l| l != ang) {
            changes += 1;
        }
        last = Some(ang);
    }
    assert_eq!(changes, 0, "the answer stayed on {last:?}");
}

/// Default drawing: the 15 degree pull, and right angles pulling from further away.
#[test]
fn the_default_pull_snaps_to_steps_and_axes_at_every_zoom() {
    let mut ed = editor_with(&[]);
    ed.set_mode(Mode::Polyline);
    let n = views(&ed, v2(1.0, 1.0)).len();
    for vi in 0..n {
        let v = views(&ed, v2(1.0, 1.0)).remove(vi);
        let o = v2(1.0, 1.0);
        ed.set_mode(Mode::Select);
        ed.set_mode(Mode::Polyline);
        feed(&mut ed, &v, o, true);
        let fresh = |ed: &mut Editor| ed.tool.snap_state.held = None;
        let r = ed.tool.radius;
        let across = (0.5 * r).min(0.2);
        // near the 30 degree ray (a step of 15): pulled onto it
        let near = o + dir(30.0) * 4.0 + dir(120.0) * across;
        fresh(&mut ed);
        feed(&mut ed, &v, near, false);
        assert_eq!(
            ed.tool.snap().map(|s| s.kind),
            Some(SnapKind::Angle(30)),
            "{}",
            v.name
        );
        assert!(
            cross(ed.wall_snapped() - o, dir(30.0)).abs() < 1e-9,
            "{}",
            v.name
        );
        // no gap between the steps: 40 and 8 degrees off the axis go to a step or the axis, at any zoom
        for (deg, want) in [
            (40.0, SnapKind::Angle(45)),
            (8.0, SnapKind::Angle(0)),
            (37.0, SnapKind::Angle(30)),
            (53.0, SnapKind::Angle(60)),
        ] {
            fresh(&mut ed);
            feed(&mut ed, &v, o + dir(deg) * 4.0, false);
            assert_eq!(
                ed.tool.snap().map(|s| s.kind),
                Some(want),
                "{}: {deg}",
                v.name
            );
            let d = ed.wall_snapped() - o;
            let Some(SnapKind::Angle(a)) = ed.tool.snap().map(|s| s.kind) else {
                unreachable!()
            };
            assert!(
                cross(d, dir(f64::from(a))).abs() < 1e-9,
                "{}: {deg} lands on the ray",
                v.name
            );
        }
        // Shift: no pull
        ed.tool.ortho_flip = true;
        fresh(&mut ed);
        feed(&mut ed, &v, near, false);
        assert!(
            (ed.wall_snapped() - near).len() < 1e-9,
            "{}: Shift frees the pull",
            v.name
        );
        ed.tool.ortho_flip = false;
    }
}

fn grab(ed: &mut Editor, id: i64, role: crate::grips::Role) -> crate::grips::Grip {
    ed.selection = vec![Sel::Wall(id)];
    let g = crate::grips::visible(ed)
        .into_iter()
        .find(|g| g.kind == crate::grips::Kind::Wall && g.id == id && g.role == role)
        .unwrap_or_else(|| panic!("no {role:?} grip"));
    ed.handle(Event::Press(g.pos));
    assert!(ed.grip.active.is_some(), "the press takes the grip");
    g
}

fn wall_ends(ed: &Editor, id: i64) -> (V2, V2) {
    let w = ed.walls.iter().find(|w| w.id == id).expect("wall");
    (w.a, w.b)
}

/// Pulling a wall's end by a few centimetres across keeps the wall's own direction.
#[test]
fn a_pulled_wall_end_keeps_its_direction() {
    let b = dir(23.0) * 6.0;
    for across in [0.004, 0.04, -0.08] {
        let mut ed = editor_with(&[((0.0, 0.0), (b.x, b.y))]);
        let id = ed.walls[0].id;
        let u0 = ed.undo_len();
        let g = grab(&mut ed, id, crate::grips::Role::End(1));
        let to = g.pos + dir(23.0) * 0.5 + dir(113.0) * across;
        ed.handle(Event::Move(to));
        ed.handle(Event::Release(to));
        let (a, nb) = wall_ends(&ed, id);
        let d = nb - a;
        assert!(
            cross(d, dir(23.0)).abs() < 1e-9,
            "across {across}: the wall turned, {d:?}"
        );
        assert!(
            (d.len() - 6.5).abs() < 0.01,
            "the wall grew along its line: {}",
            d.len()
        );
        assert_eq!(ed.undo_len(), u0 + 1, "one undo step per drag");
    }
}

/// A corner end pulled by its grip takes the wall across with it, in one undo step.
#[test]
fn a_corner_end_pulled_along_its_line_keeps_the_corner() {
    let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0))]);
    let id = ed.walls[0].id;
    let other = ed.walls[1].id;
    let u0 = ed.undo_len();
    let g = grab(&mut ed, id, crate::grips::Role::End(1));
    let to = g.pos + v2(0.5, 0.0);
    ed.handle(Event::Move(to));
    // the preview draws the neighbour where it is going, without writing it
    let shown = ed.grip.active.as_ref().expect("dragging").preview.clone();
    assert!(shown.len() == 2 && (shown[1][0] - to).len() < 1e-6, "{shown:?}");
    assert!((wall_ends(&ed, other).0 - g.pos).len() < 1e-9, "written during the drag");
    ed.handle(Event::Release(to));
    let (end, start) = (wall_ends(&ed, id).1, wall_ends(&ed, other).0);
    assert!((end - to).len() < 1e-6 && (start - end).len() < 1e-9, "{end:?} {start:?}");
    assert_eq!(ed.undo_len(), u0 + 1, "one undo step");
}

/// A pinned neighbour stays and the status line says so.
#[test]
fn a_pinned_neighbour_stays_and_the_status_names_it() {
    let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0))]);
    let id = ed.walls[0].id;
    let other = ed.walls[1].id;
    ed.model.pin(&[("wall", other)]).unwrap();
    let g = grab(&mut ed, id, crate::grips::Role::End(1));
    let to = g.pos + v2(0.5, 0.0);
    ed.handle(Event::Move(to));
    ed.handle(Event::Release(to));
    assert!((wall_ends(&ed, id).1 - to).len() < 1e-6);
    assert!((wall_ends(&ed, other).0 - g.pos).len() < 1e-9);
    let want = crate::tr("edit_status.corner.pinned", &[("id", other.to_string().as_str())]);
    assert!(ed.status.as_deref().is_some_and(|s| s.contains(&want)), "{:?}", ed.status);
}

/// A typed length runs along the axis: the wall keeps its direction and the corner follows.
#[test]
fn a_typed_length_lengthens_along_the_axis_and_keeps_the_corner() {
    let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0))]);
    let id = ed.walls[0].id;
    let other = ed.walls[1].id;
    let g = grab(&mut ed, id, crate::grips::Role::End(1));
    let dims = crate::grips::dims(&ed.model, &g, g.pos).unwrap();
    let d = dims.into_iter().find(|d| (d.value - 4.0).abs() < 1e-6).expect("the length dimension");
    let op = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| crate::grips::apply_value(m, &g, &d, 5.5)));
    ed.run_op(op).unwrap();
    let (a, b) = wall_ends(&ed, id);
    assert!((a - v2(0.0, 0.0)).len() < 1e-9 && (b - v2(5.5, 0.0)).len() < 1e-6, "{a:?} {b:?}");
    assert!((wall_ends(&ed, other).0 - b).len() < 1e-9);
}

/// The 3D end grip carries the corner as the plan grip does.
#[test]
fn the_3d_end_grip_keeps_the_corner() {
    use crate::edit3d::grips::{apply, grips_of, Role3};
    let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0))]);
    let id = ed.walls[0].id;
    let other = ed.walls[1].id;
    let target = crate::edit3d::pick::Target { cat: crate::edit3d::pick::Cat::Wall, id, sub: 0 };
    let g = grips_of(&ed.model, crate::scene_origin::SceneOrigin::level(0.0), target)
        .into_iter()
        .find(|g| matches!(&g.role, Role3::Plan(p) if p.role == crate::grips::Role::End(1)))
        .expect("the end grip");
    let to = g.pos + ddc_render::glam::Vec3::new(0.5, 0.0, 0.0);
    ed.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| apply(m, crate::scene_origin::SceneOrigin::level(0.0), &g, to)))).unwrap();
    let (end, start) = (wall_ends(&ed, id).1, wall_ends(&ed, other).0);
    assert!((end - v2(4.5, 0.0)).len() < 1e-6 && (start - end).len() < 1e-9, "{end:?} {start:?}");
}

/// Far from its own direction the end takes the step or the axis; the lock always projects.
#[test]
fn a_pulled_end_takes_steps_and_the_lock_projects() {
    let b = dir(23.0) * 6.0;
    let mut ed = editor_with(&[((0.0, 0.0), (b.x, b.y))]);
    let id = ed.walls[0].id;
    let _ = grab(&mut ed, id, crate::grips::Role::End(1));
    let to = dir(61.0) * 6.0;
    ed.handle(Event::Move(to));
    ed.handle(Event::Release(to));
    let (a, nb) = wall_ends(&ed, id);
    assert!(
        cross(nb - a, dir(60.0)).abs() < 1e-9,
        "15 degree step: {:?}",
        nb - a
    );
    // the lock, from the end of that wall: 48 degrees goes to the wall's own 60
    ed.tool.ortho = true;
    let _ = grab(&mut ed, id, crate::grips::Role::End(1));
    let to = dir(48.0) * 6.0;
    ed.handle(Event::Move(to));
    ed.handle(Event::Release(to));
    let (a, nb) = wall_ends(&ed, id);
    assert!(
        cross(nb - a, dir(60.0)).abs() < 1e-9,
        "locked on its own direction: {:?}",
        nb - a
    );
    // Shift: free
    ed.tool.ortho_flip = true;
    let _ = grab(&mut ed, id, crate::grips::Role::End(1));
    let to = dir(48.0) * 6.0;
    ed.handle(Event::Move(to));
    ed.handle(Event::Release(to));
    let (a, nb) = wall_ends(&ed, id);
    assert!(
        (nb - a - to).len() < 1e-6,
        "Shift: the end goes where the pointer is"
    );
}

/// The pull holds the direction and the snap under the cursor the length: the end stops on the
/// face of a wall across it, on a grid line and on a step of the grid, not beside them.
#[test]
fn a_pulled_wall_end_stops_on_the_wall_face_the_grid_line_and_the_grid() {
    // the face of a wall across the way, met with the cursor 3 cm off the axis
    let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0)), ((6.0, -3.0), (6.0, 3.1))]);
    ed.tool.radius = 0.08;
    let id = ed.walls[0].id;
    let across = &ed.tool.walls[1];
    let n = v2(-1.0, 0.0);
    let face = across.faces().map(|f| (across.a + n * f).x).into_iter().fold(f64::INFINITY, f64::min);
    let g = grab(&mut ed, id, crate::grips::Role::End(1));
    // inside the grip reach (half the radius), not on its edge
    let to = v2(face - 0.03, 0.03);
    ed.handle(Event::Move(to));
    assert!(ed.grip.snaps.first().is_some_and(|s| s.kind == SnapKind::WallFace), "{:?}", ed.grip.snaps);
    ed.handle(Event::Release(to));
    let (_, b) = wall_ends(&ed, id);
    assert!((b.x - face).abs() < 1e-9 && b.y.abs() < 1e-9, "from {:?}: {b:?}, the face is at {face}", g.pos);

    // a grid line
    let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0))]);
    ed.model.add_grid(&ddc_model::GridSpec::line("A", (5.03, -10.0), (5.03, 10.0))).unwrap();
    ed.reload().unwrap();
    ed.tool.layer.sync(&ed.model, ed.level, ed.revision, ed.hosted);
    ed.tool.radius = 0.08;
    let id = ed.walls[0].id;
    grab(&mut ed, id, crate::grips::Role::End(1));
    let to = v2(5.0, 0.03);
    ed.handle(Event::Move(to));
    ed.handle(Event::Release(to));
    let (_, b) = wall_ends(&ed, id);
    assert!((b - v2(5.03, 0.0)).len() < 1e-9, "{b:?}");

    // the grid of the plan
    let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0))]);
    ed.tool.grid_on = true;
    ed.tool.grid = 0.1;
    ed.tool.radius = 0.08;
    let id = ed.walls[0].id;
    grab(&mut ed, id, crate::grips::Role::End(1));
    let to = v2(5.32, 0.03);
    ed.handle(Event::Move(to));
    ed.handle(Event::Release(to));
    let (_, b) = wall_ends(&ed, id);
    assert!((b - v2(5.3, 0.0)).len() < 1e-9, "{b:?}");
}

/// A wall dragged by its middle grip moves along its own axis or across it.
#[test]
fn a_wall_moved_by_its_grip_moves_across_its_axis() {
    let b = dir(23.0) * 6.0;
    let mut ed = editor_with(&[((0.0, 0.0), (b.x, b.y))]);
    let id = ed.walls[0].id;
    let g = grab(&mut ed, id, crate::grips::Role::Move);
    let to = g.pos + dir(113.0) * 1.5 + dir(23.0) * 0.02;
    ed.handle(Event::Move(to));
    ed.handle(Event::Release(to));
    let (a, nb) = wall_ends(&ed, id);
    let moved = a - v2(0.0, 0.0);
    assert!(moved.len() > 1.4, "the wall moved: {moved:?}");
    assert!(
        moved.dot(dir(23.0)).abs() < 1e-9,
        "across the axis exactly: {moved:?}"
    );
    assert!(
        (nb - a - b).len() < 1e-9,
        "the wall keeps its length and direction"
    );
}

/// Closing an outline on its first point wins over every direction aid: the step pull and the
/// strict lock, at every zoom.
#[test]
fn closing_an_outline_on_its_first_point_beats_the_pull() {
    let mut ed = editor_with(&[]);
    ed.set_mode(Mode::Polyline);
    let z = ed.elevation;
    // a turned slab outline, the last point 4 m from the first
    let pts = [v2(0.0, 0.0), v2(3.8, 1.2), v2(5.0, 4.4), v2(1.1, 3.2)];
    for v in views(&ed, v2(2.0, 2.0)) {
        for lock in [false, true] {
            ed.tool.ortho = lock;
            let r = crate::snap_refine::radius_m(crate::snap_refine::snap_px(), v.scale);
            let close = crate::snap_refine::closing_radius(pts[0], pts[1..].iter().copied(), r);
            // the point nearest the first one that still closes, off every ray from the last point
            let at = pts[0] + dir(115.0) * (0.9 * close);
            ed.tool.radius = r;
            ed.tool
                .track_chain(at, crate::wall_tool::Chain::of(&pts, z, true));
            let got = ed.wall_snapped();
            assert!(
                (got - pts[0]).len() < 1e-9,
                "{} lock={lock}: went to {got:?}",
                v.name
            );
        }
    }
}

/// The 3D creation tools take the same aim: a beam or a floor edge lands on the step of the
/// frame, the closing point of a floor outline wins, and Shift or a snap on an object frees it.
#[test]
fn the_3d_creation_tools_use_the_same_aim() {
    use crate::edit3d::create::{Create, Kind};
    use crate::edit3d::plane::WorkPlane as Wp;
    use ddc_render::glam::Vec3;
    let ed = editor_with(&[((0.0, 0.0), (6.0, 2.0))]);
    let wp = Wp::level(ed.level, ed.elevation as f32);
    let z = ed.elevation as f32;
    let at = |p: V2| Vec3::new(p.x as f32, p.y as f32, z);
    let ang = |a: Vec3, b: Vec3| ((b.y - a.y).atan2(b.x - a.x)).to_degrees();
    let frame = 2.0_f64.atan2(6.0).to_degrees();
    for kind in [Kind::Beam, Kind::Floor, Kind::Wall] {
        let mut c = Create::new(kind);
        // a segment starting on the turned wall's end follows the wall's frame: its own direction
        c.pts = vec![at(v2(0.0, 0.0))];
        let near = at(dir(frame + 3.0) * 4.0);
        let got = c.aim(&ed, &wp, near, 0.1, false);
        assert!(
            (f64::from(ang(c.pts[0], got)) - frame).abs() < 1e-3,
            "{kind:?}: {got:?}"
        );
        // an object snap keeps the cursor where it is
        assert_eq!(c.aim(&ed, &wp, near, 0.1, true), near, "{kind:?}");
    }
    // Shift frees it
    let mut ed = ed;
    ed.tool.ortho_flip = true;
    let mut c = Create::new(Kind::Beam);
    c.pts = vec![at(v2(0.0, 0.0))];
    let near = at(dir(frame + 3.0) * 4.0);
    assert_eq!(c.aim(&ed, &wp, near, 0.1, false), near);
    // the closing point of a floor outline wins over the pull
    ed.tool.ortho_flip = false;
    let mut c = Create::new(Kind::Floor);
    c.pts = vec![
        at(v2(0.0, 0.0)),
        at(v2(4.0, 0.7)),
        at(v2(5.0, 4.0)),
        at(v2(1.0, 3.0)),
    ];
    let close = at(dir(100.0) * 0.05);
    assert_eq!(c.aim(&ed, &wp, close, 0.1, false), close);
}

/// The 3D cameras and zoom levels of the pointer tests below: the real `Cam` of the viewport.
fn cams(around: V2, z: f64) -> Vec<(String, crate::edit3d::math::Cam)> {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let mut out = vec![];
    for ortho in [false, true] {
        for distance in [6.0_f32, 22.0, 90.0] {
            let cam = ddc_render::OrbitCamera {
                target: ddc_render::glam::Vec3::new(around.x as f32, around.y as f32, z as f32),
                yaw: -2.2,
                pitch: 0.9,
                distance,
                ortho,
                ..Default::default()
            };
            out.push((format!("3d ortho={ortho} distance={distance}"), crate::edit3d::math::Cam::new(&cam, rect)));
        }
    }
    out
}

/// Dragging the end of a wall in a 3D view by a few pixels across keeps the wall's direction,
/// from the pixel of the pointer through the camera ray to the written wall, at every camera.
#[test]
fn a_3d_wall_end_drag_keeps_the_walls_direction() {
    use crate::edit3d::grips::{apply, grips_of, Role3};
    use crate::edit3d::pick::{Cat, Target};
    use ddc_render::glam::Vec3;
    let b = dir(23.0) * 5.0;
    for across_px in [0.0_f32, 2.0, -3.0] {
        let mut ed = editor_with(&[((0.0, 0.0), (b.x, b.y))]);
        let id = ed.walls[0].id;
        let z = ed.elevation;
        let g = grips_of(&ed.model, crate::scene_origin::SceneOrigin::level(z), Target::new(Cat::Wall, id))
            .into_iter()
            .find(|g| matches!(&g.role, Role3::Plan(p) if p.role == crate::grips::Role::End(1)))
            .expect("end grip");
        for (name, cam) in cams(v2(2.0, 1.0), z) {
            let m = f64::from(cam.m_per_px(g.pos));
            let want = g.pos + Vec3::new(dir(113.0).x as f32, dir(113.0).y as f32, 0.0) * (across_px * m as f32);
            let pix = cam.to_screen(want).expect("on screen");
            let ray = cam.ray(pix);
            let p = crate::edit3d::grip_to(&g, &ray, None, false, 0.0, false).expect("on the plane");
            let mut hold = crate::angle_aid::Aim::default();
            let at = crate::edit3d::aim_grip(&ed, &g, p, m * 8.0, &mut hold, None, 0.0);
            apply(&mut ed.model, crate::scene_origin::SceneOrigin::level(z), &g, at).unwrap();
            let w = crate::edit3d::grips::wall_spec(&ed.model, id).unwrap();
            let d = v2(w.b.0 - w.a.0, w.b.1 - w.a.1);
            assert!(cross(d, dir(23.0)).abs() < 1e-4 * d.len(), "{name} across {across_px} px: turned to {d:?}");
        }
    }
}

/// A beam created in 3D takes the step of the frame of the wall it starts on, from the pointer
/// pixel through the camera ray onto the work plane.
#[test]
fn a_3d_beam_creation_takes_the_aim() {
    use crate::edit3d::create::{Create, Kind};
    use crate::edit3d::plane::WorkPlane as Wp;
    use ddc_render::glam::Vec3;
    let ed = editor_with(&[((0.0, 0.0), (6.0, 2.0))]);
    let z = ed.elevation;
    let wp = Wp::level(ed.level, z as f32);
    let frame = 2.0_f64.atan2(6.0).to_degrees();
    for (name, cam) in cams(v2(2.0, 1.0), z) {
        let m = f64::from(cam.m_per_px(Vec3::new(2.0, 1.0, z as f32)));
        let mut c = Create::new(Kind::Beam);
        c.pts = vec![Vec3::new(0.0, 0.0, z as f32)];
        for off in [-4.0, 0.0, 3.0] {
            let aimed = Vec3::new(dir(frame + off).x as f32, dir(frame + off).y as f32, z as f32) * 4.0;
            let ray = cam.ray(cam.to_screen(aimed).expect("on screen"));
            let hit = wp.hit(&ray).expect("on the plane");
            let got = c.aim(&ed, &wp, hit, m * 8.0, false);
            let a = f64::from((got.y - c.pts[0].y).atan2(got.x - c.pts[0].x)).to_degrees();
            assert!((a - frame).abs() < 1e-3, "{name}: {off} off went {a}, wanted {frame}");
        }
    }
}

/// A floor outline in 3D closes on its first point even where the pull would move the cursor
/// off it: the pointer pixel through the camera ray, then the aim.
#[test]
fn a_3d_floor_outline_closes_on_its_first_point_despite_the_pull() {
    use crate::edit3d::create::{Create, Kind};
    use crate::edit3d::plane::WorkPlane as Wp;
    use ddc_render::glam::Vec3;
    let ed = editor_with(&[]);
    let z = ed.elevation;
    let wp = Wp::level(ed.level, z as f32);
    let at = |p: V2| Vec3::new(p.x as f32, p.y as f32, z as f32);
    for (name, cam) in cams(v2(2.0, 2.0), z) {
        let mut c = Create::new(Kind::Floor);
        c.pts = vec![at(v2(0.0, 0.0)), at(v2(4.0, 0.7)), at(v2(5.0, 4.0)), at(v2(1.0, 3.0))];
        let m = f64::from(cam.m_per_px(c.pts[0]));
        let r = m * 8.0;
        let close = crate::snap_refine::closing_radius(v2(0.0, 0.0), [v2(4.0, 0.7), v2(5.0, 4.0), v2(1.0, 3.0)].into_iter(), r);
        let cursor = at(dir(100.0) * (0.5 * close));
        let ray = cam.ray(cam.to_screen(cursor).expect("on screen"));
        let hit = wp.hit(&ray).expect("on the plane");
        let got = c.aim(&ed, &wp, hit, r, false);
        assert_eq!(got, hit, "{name}: the pull moved the closing point");
    }
}

/// A wall end dragged well beside its line, but by a small angle, does not tilt the wall; with
/// the ortho switch off, Shift locks it at any angle.
#[test]
fn a_wall_end_stays_on_its_line_unless_the_cursor_is_clearly_off() {
    for (deg, shift) in [(9.0, false), (-13.0, false), (35.0, true)] {
        let mut ed = editor_with(&[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        let _ = grab(&mut ed, id, crate::grips::Role::End(1));
        ed.tool.ortho_flip = shift;
        let to = dir(deg) * 6.0;
        ed.handle(Event::Move(to));
        ed.handle(Event::Release(to));
        let (a, b) = wall_ends(&ed, id);
        assert!(
            cross(b - a, v2(1.0, 0.0)).abs() < 1e-9 && b.x > 4.5,
            "{deg} deg, Shift {shift}: the wall turned, {a:?} {b:?}"
        );
    }
}

/// Two rooms in one closed plan: the partition dragged sideways and a corner end dragged out
/// keep the walls joined and every room with an area.
#[test]
fn dragged_walls_keep_the_rooms_of_a_closed_plan() {
    let mut ed = editor_with(&[
        ((0.0, 0.0), (8.0, 0.0)),
        ((8.0, 0.0), (8.0, 4.0)),
        ((8.0, 4.0), (0.0, 4.0)),
        ((0.0, 4.0), (0.0, 0.0)),
        ((4.0, 0.0), (4.0, 4.0)),
    ]);
    let rooms: Vec<i64> = [2.0, 6.0]
        .iter()
        .map(|&x| {
            let spec = ddc_model::RoomSpec {
                level: ed.level,
                name: "R".into(),
                number: format!("{x}"),
                point: (x, 2.0),
                height: 3.0,
            };
            ed.model.add_room(&spec).unwrap()
        })
        .collect();
    ed.reload().unwrap();
    let area = |ed: &Editor, id| ed.model.room_quantities(id).unwrap().map_or(0.0, |q| q.area);
    let before: Vec<f64> = rooms.iter().map(|&r| area(&ed, r)).collect();
    let (right, partition) = (ed.walls[1].id, ed.walls[4].id);
    for (wall, role, by) in [
        (partition, crate::grips::Role::Move, v2(1.0, 0.0)),
        (right, crate::grips::Role::End(1), v2(0.2, 1.0)),
    ] {
        let u0 = ed.undo_len();
        let g = grab(&mut ed, wall, role);
        ed.handle(Event::Move(g.pos + by));
        ed.handle(Event::Release(g.pos + by));
        assert_eq!(ed.undo_len(), u0 + 1, "one undo step per drag");
    }
    let after: Vec<f64> = rooms.iter().map(|&r| area(&ed, r)).collect();
    assert!(after[0] > before[0] && after[1] > 1.0, "{before:?} {after:?}");
    for w in &ed.walls {
        for e in [w.a, w.b] {
            let joined = ed.walls.iter().any(|o| {
                let d = o.b - o.a;
                let t = ((e - o.a).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                o.id != w.id && (e - (o.a + d * t)).len() < 1e-6
            });
            assert!(joined, "wall {} hangs free at {e:?}", w.id);
        }
    }
}
