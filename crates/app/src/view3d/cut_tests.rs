// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Control of the 3D cut through the commands: undo, redo and saved views.

use super::boxdrag::sync_undo;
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
