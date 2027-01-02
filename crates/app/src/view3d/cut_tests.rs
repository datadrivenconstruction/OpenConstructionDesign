// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Control of the 3D cut through the commands: undo, redo and saved views.

use super::boxdrag::sync_undo;
use super::Action;
use crate::editor::Editor;
use crate::shell::EditorApp;
use ddc_render::glam::Vec3;
use ddc_render::Aabb;

fn model() -> Aabb {
    Aabb {
        min: Vec3::ZERO,
        max: Vec3::new(10.0, 6.0, 3.0),
    }
}

fn app() -> EditorApp {
    crate::ai::view_state::forget();
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.scene.bounds = Some(model());
    a.view.nav.deco.base_bounds = Some(model());
    a.view.nav.elevation = Some(a.ed.elevation);
    a.view.keep_camera();
    a
}

fn cut(
    a: &EditorApp,
) -> (
    Option<Aabb>,
    Option<super::section_plane::Cut>,
    Option<(i64, f64)>,
) {
    (
        a.view.section_box,
        a.view.section_plane,
        a.view.nav.level_view,
    )
}

/// `cmd` is one undo step: undo brings back the cut before it and redo the cut after it.
fn undo_round_trip(a: &mut EditorApp, cmd: &str) {
    let before = cut(a);
    let pushes = a.ed.pushes;
    assert!(a.run(cmd), "{cmd}");
    sync_undo(&mut a.view, &mut a.ed);
    let after = cut(a);
    assert_ne!(after, before, "{cmd} changed the cut");
    assert_eq!(a.ed.pushes - pushes, 1, "{cmd}: one undo step");
    a.ed.undo();
    sync_undo(&mut a.view, &mut a.ed);
    assert_eq!(cut(a), before, "{cmd}: undo");
    a.ed.redo();
    sync_undo(&mut a.view, &mut a.ed);
    assert_eq!(cut(a), after, "{cmd}: redo");
}

#[test]
fn every_command_that_changes_the_cut_is_one_undo_step() {
    let mut a = app();
    // box on, fit, plane on, plane off, box off, level view
    undo_round_trip(&mut a, "view.section_box");
    a.view.section_box = Some(model());
    undo_round_trip(&mut a, "view.section_box_fit");
    undo_round_trip(&mut a, "view.section_plane");
    undo_round_trip(&mut a, "view.section_plane");
    undo_round_trip(&mut a, "view.section_box");
    undo_round_trip(&mut a, "view.level_3d");
}

/// Saves the view as it is, changes the cut and opens the saved view again.
fn save_change_restore(a: &mut EditorApp, change: impl FnOnce(&mut EditorApp)) {
    super::saved::apply(a, Action::Save("cut".into()));
    let id = a.ed.model.view3ds().unwrap().last().unwrap().0;
    change(a);
    super::saved::apply(a, Action::Restore(id));
}

#[test]
fn a_saved_section_plane_comes_back_as_a_plane() {
    let mut a = app();
    assert!(a.run("view.section_plane"));
    let face = super::section_plane::active(&a.view).expect("plane on");
    let bx = a.view.section_box;
    save_change_restore(&mut a, |a| {
        a.view.section_box = None;
        a.view.section_plane = None;
    });
    assert_eq!(super::section_plane::active(&a.view), Some(face));
    assert_eq!(a.view.section_box, bx);
    // a saved box stays a box, whatever was on the view before
    a.view.section_plane = None;
    let boxed = Aabb {
        min: Vec3::splat(1.0),
        max: Vec3::splat(2.0),
    };
    a.view.section_box = Some(boxed);
    save_change_restore(&mut a, |a| {
        assert!(a.run("view.section_plane"));
    });
    assert_eq!(super::section_plane::active(&a.view), None);
    assert_eq!(a.view.section_box, Some(boxed));
}

#[test]
fn flip_cuts_the_other_side_and_is_one_undo_step() {
    let mut a = app();
    assert!(a.run("view.section_plane"));
    sync_undo(&mut a.view, &mut a.ed);
    let face = super::section_plane::active(&a.view).expect("plane on");
    let at = face.value(&a.view.section_box.unwrap());
    undo_round_trip(&mut a, "view.section_flip");
    let other = super::section_plane::active(&a.view).expect("still a plane");
    assert_eq!((other.axis, other.hi), (face.axis, !face.hi));
    assert_eq!(
        other.value(&a.view.section_box.unwrap()),
        at,
        "the plane stays"
    );
}

#[test]
fn section_on_a_face_is_undone_saved_and_restored() {
    let mut a = app();
    assert!(a.run("view.section_face"));
    assert!(a.view.face_pick, "waits for the click");
    let out = Vec3::new(30f32.to_radians().cos(), 30f32.to_radians().sin(), 0.0);
    let point = Vec3::new(5.0, 3.0, 1.0);
    assert!(super::free_plane::on_face(&mut a.view, point, out));
    sync_undo(&mut a.view, &mut a.ed);
    let cut = a.view.clip();
    assert!(cut.keeps(point - out * 0.01) && !cut.keeps(point + out * 0.01));
    let p = a.view.free;
    a.ed.undo();
    sync_undo(&mut a.view, &mut a.ed);
    assert_eq!(a.view.free, None, "undo");
    a.ed.redo();
    sync_undo(&mut a.view, &mut a.ed);
    assert_eq!(a.view.free, p, "redo");
    save_change_restore(&mut a, |a| {
        assert!(a.run("view.section_face"));
        assert_eq!(a.view.free, None, "the command again removes the plane");
    });
    let back = a.view.clip().plane.expect("the saved view keeps the plane");
    let was = cut.plane.unwrap();
    assert!((back.n - was.n).length() < 1e-5 && (back.d - was.d).abs() < 1e-4);
}

/// The fill a cut switched on goes with it; a fill changed by hand afterwards is not undone.
#[test]
fn undo_of_a_cut_takes_the_fill_it_switched_on() {
    for cmd in ["view.section_plane", "view.level_3d"] {
        let mut a = app();
        a.view.nav.caps = false;
        assert!(a.run(cmd));
        sync_undo(&mut a.view, &mut a.ed);
        assert!(a.view.nav.caps, "{cmd} fills the cut");
        a.ed.undo();
        sync_undo(&mut a.view, &mut a.ed);
        assert!(!a.view.nav.caps, "{cmd}: undo");
        a.ed.redo();
        sync_undo(&mut a.view, &mut a.ed);
        assert!(a.view.nav.caps, "{cmd}: redo");
    }
    let mut a = app();
    a.view.nav.caps = false;
    assert!(a.run("view.section_box"));
    sync_undo(&mut a.view, &mut a.ed);
    a.view.nav.caps = true;
    a.ed.undo();
    sync_undo(&mut a.view, &mut a.ed);
    assert!(a.view.section_box.is_none() && a.view.nav.caps, "the box had nothing to do with the fill");
}

#[test]
fn set_cut_sets_plane_box_flip_and_fill_in_one_step() {
    let mut a = app();
    let pushes = a.ed.pushes;
    let h = ddc_render::HalfSpace { n: Vec3::X, d: 4.0 };
    super::free_plane::set_cut(&mut a.view, Some(h), Some(model()), true, false);
    sync_undo(&mut a.view, &mut a.ed);
    assert_eq!(a.ed.pushes - pushes, 1);
    let cut = a.view.clip();
    assert!(cut.keeps(Vec3::new(6.0, 1.0, 1.0)) && !cut.keeps(Vec3::new(2.0, 1.0, 1.0)));
    assert!(!a.view.nav.caps);
}

#[test]
fn a_change_of_the_cut_keeps_the_redo_of_the_person() {
    let mut a = app();
    let before = a.ed.tool.units;
    assert!(a.ed.set_project_units(crate::units::Units::Imperial));
    let picked = a.ed.tool.units;
    a.ed.undo();
    assert_eq!(a.ed.tool.units, before);
    assert!(a.run("view.section_box"));
    sync_undo(&mut a.view, &mut a.ed);
    assert!(a.ed.can_redo(), "a view change costs no redo");
    a.ed.redo();
    assert_eq!(a.ed.tool.units, picked);
}

#[test]
fn plane_off_brings_back_the_turn_of_the_box() {
    let mut a = app();
    assert!(a.run("view.section_box"));
    a.view.turn = 0.3;
    let bx = a.view.section_box;
    assert!(a.run("view.section_plane"));
    assert_eq!(a.view.turn, 0.0);
    assert!(a.run("view.section_plane"));
    assert_eq!((a.view.section_box, a.view.turn), (bx, 0.3));
}

#[test]
fn zoom_to_fit_frames_the_kept_side() {
    let cut = ddc_render::Clip {
        bx: None,
        turn: 0.0,
        plane: Some(ddc_render::HalfSpace { n: Vec3::X, d: 2.0 }),
    };
    let e = super::Nav::extents(Some(model()), cut).unwrap();
    assert!(
        (e.max.x - 2.0).abs() < 1e-3 && (e.max.y - model().max.y).abs() < 1e-3,
        "{e:?}"
    );
    assert!((e.min - model().min).length() < 1e-3, "{e:?}");
}

/// Switched on with nothing selected the box cuts nothing, which the panel has to say.
#[test]
fn a_box_around_the_whole_model_is_told_apart_from_a_cut() {
    let mut a = app();
    assert!(a.run("view.section_box"));
    let b = a.view.section_box.unwrap();
    assert!(super::boxdrag::cuts_nothing(&b, a.scene.bounds));
    let mut in_model = b;
    in_model.max.z = 1.0;
    assert!(!super::boxdrag::cuts_nothing(&in_model, a.scene.bounds));
}

/// Off to see the whole model and on again: the box a person pulled is not made anew.
#[test]
fn the_section_box_comes_back_as_it_was_pulled() {
    let mut a = app();
    assert!(a.run("view.section_box"));
    let mut pulled = a.view.section_box.unwrap();
    pulled.max.z = 1.2;
    (a.view.section_box, a.view.turn) = (Some(pulled), 0.3);
    assert!(a.run("view.section_box"));
    assert_eq!((a.view.section_box, a.view.turn), (None, 0.0), "off");
    // another storey became the active one meanwhile: the box stays where it was in the model
    let z = a.view.nav.elevation.unwrap();
    a.view.rebase(z + 1.0);
    assert!(a.run("view.section_box"));
    let b = a.view.section_box.expect("on again");
    assert!((b.max.z - 0.2).abs() < 1e-4 && (b.min.z - (pulled.min.z - 1.0)).abs() < 1e-4, "{b:?}");
    assert_eq!((b.min.x, b.max.y, a.view.turn), (pulled.min.x, pulled.max.y, 0.3));
    // another project knows nothing of it
    assert!(a.run("view.section_box"));
    a.view.forget_element_state();
    assert!(a.run("view.section_box"));
    assert!(super::boxdrag::cuts_nothing(&a.view.section_box.unwrap(), a.scene.bounds));
}

/// A box that held everything grows with the model instead of cutting what was built since.
#[test]
fn a_box_round_everything_is_made_anew() {
    let mut a = app();
    assert!(a.run("view.section_box") && a.run("view.section_box"));
    a.scene.bounds = Some(Aabb { min: Vec3::ZERO, max: Vec3::new(20.0, 6.0, 3.0) });
    assert!(a.run("view.section_box"));
    assert!(a.view.section_box.unwrap().max.x > 20.0);
}

/// A saved view opened in between has a cut of its own: the box of the view before stays there.
#[test]
fn an_opened_view_does_not_bring_back_the_box_of_another() {
    let mut a = app();
    assert!(a.run("view.section_box"));
    a.view.section_box.as_mut().unwrap().max.x = 5.0;
    save_change_restore(&mut a, |a| assert!(a.run("view.section_box")));
    a.view.section_box = None;
    assert!(a.run("view.section_box"));
    assert!(a.view.section_box.unwrap().max.x > 10.0, "{:?}", a.view.section_box);
}

/// With nothing built no box comes, a turned one neither.
#[test]
fn an_empty_model_brings_back_no_turned_box() {
    let mut a = app();
    assert!(a.run("view.section_box"));
    a.view.turn = 0.3;
    assert!(a.run("view.section_box"));
    a.scene.bounds = None;
    assert!(a.run("view.section_box"));
    assert_eq!((a.view.section_box, a.view.turn), (None, 0.0));
}

/// The box switched on after a level view is a box of its own, not that level's cut.
#[test]
fn a_box_after_a_level_view_is_no_level_view() {
    let mut a = app();
    assert!(a.run("view.level_3d"));
    assert!(a.view.nav.level_view.is_some());
    assert!(a.run("view.section_box"));
    assert_eq!(cut(&a), (None, None, None), "off");
    assert!(a.run("view.section_box"));
    let b = a.view.section_box.expect("on again");
    assert!((b.max.z - b.min.z - 3.6).abs() < 1e-4, "{b:?}");
    assert_eq!(a.view.nav.level_view, None);
}

#[test]
fn a_saved_view_is_in_the_model_when_the_scene_has_its_own_zero() {
    let mut a = app();
    a.ed.plan_origin = crate::scene_origin::SceneOrigin { x: 500_000.0, y: 5_500_000.0, z: 0.0 };
    a.view.camera.target = Vec3::new(1.25, 2.5, 0.5);
    a.view.section_box = Some(Aabb { min: Vec3::ZERO, max: Vec3::new(4.0, 3.0, 2.0) });
    super::saved::apply(&mut a, Action::Save("far".into()));
    let (id, s) = a.ed.model.view3ds().unwrap().pop().unwrap();
    assert_eq!((s.camera.target[0], s.camera.target[1]), (500_001.25, 5_500_002.5));
    let (lo, hi) = s.section_box.unwrap();
    assert_eq!((lo[0], lo[1], hi[0], hi[1]), (500_000.0, 5_500_000.0, 500_004.0, 5_500_003.0));
    a.view.camera.target = Vec3::ZERO;
    a.view.section_box = None;
    super::saved::apply(&mut a, Action::Restore(id));
    assert_eq!(a.view.camera.target, Vec3::new(1.25, 2.5, 0.5));
    assert_eq!(a.view.section_box.map(|b| b.max), Some(Vec3::new(4.0, 3.0, 2.0)));
}
