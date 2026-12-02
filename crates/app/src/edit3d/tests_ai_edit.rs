// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Elements an assistant draft created are edited in 3D like any other: select, Delete, move,
//! rotate, copy, hide and isolate go through the 3D view's own paths, undo restores the model
//! and the 3D scene follows.

use super::pick::{Cat, Target};
use super::xform::Xform;
use super::*;
use crate::ai::headless::{run, Request};
use ddc_ai::fake::{Script, ScriptedProvider};
use serde_json::json;
use std::collections::HashSet;

/// A fresh 3D app whose two walls were drawn by an applied assistant draft.
fn ai_app() -> (EditorApp, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let script = vec![
        vec![Script::Tool {
            name: "create_elements".into(),
            args: json!({"title": "Walls", "cat": "wall",
                "items": [{"a": [0, 0], "b": [5, 0]}, {"a": [0, 4], "b": [5, 4]}]}),
        }],
        vec![Script::Text("done".into())],
    ];
    let req = Request {
        prompt: "two walls".into(),
        provider: ScriptedProvider::new(script),
        profile: ddc_ai::fake::profile(),
        budget: None,
        apply: true,
        allow_large: false,
        turn_timeout: std::time::Duration::from_secs(120),
        max_tokens: None,
        max_time_s: None,
        unlimited: false,
        auto_continue: 0,
        apply_partial: false,
    };
    let r = run(&mut ed, &req);
    assert!(r.applied.is_some(), "{r:?}");
    let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    let [w0, w1] = ids[..] else { panic!("{ids:?}") };
    let mut a = EditorApp::new(ed, None, "test".into());
    a.view3d = true;
    (a, w0, w1)
}

/// Rebuilds the 3D scene the way a frame does and returns the shown elements.
fn shown(a: &mut EditorApp) -> HashSet<u32> {
    let t = crate::ui_kit::light();
    a.prepare_3d(None, &t);
    a.scene.meshes.iter().map(|m| m.element).collect()
}

/// Smallest x and y of the element's meshes in the 3D scene.
fn min_xy(a: &mut EditorApp, w: i64) -> (f32, f32) {
    shown(a);
    let e = a.ed.element_of(Sel::Wall(w)).expect("element of the wall");
    let ps = a
        .scene
        .meshes
        .iter()
        .filter(|m| m.element == e)
        .flat_map(|m| m.positions.iter());
    ps.fold((f32::MAX, f32::MAX), |(x, y), p| (x.min(p[0]), y.min(p[1])))
}

fn walls(a: &EditorApp) -> Vec<(i64, [f64; 4])> {
    a.ed.walls
        .iter()
        .map(|w| (w.id, [w.a.x, w.a.y, w.b.x, w.b.y]))
        .collect()
}

fn key(a: &mut EditorApp, key: egui::Key) {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        ..Default::default()
    };
    let _ = ctx.run(input, |c| pre_input(a, c));
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Delete,
    Move,
    Rotate,
    Copy,
    Hide,
    Isolate,
}

#[test]
fn ai_created_elements_edit_in_3d_and_undo() {
    for op in [
        Op::Delete,
        Op::Move,
        Op::Rotate,
        Op::Copy,
        Op::Hide,
        Op::Isolate,
    ] {
        let (mut a, w0, w1) = ai_app();
        let e0 = a.ed.element_of(Sel::Wall(w0)).unwrap();
        let e1 = a.ed.element_of(Sel::Wall(w1)).unwrap();
        let scene0 = shown(&mut a);
        assert!(
            scene0.contains(&e0) && scene0.contains(&e1),
            "{op:?}: both walls in 3D"
        );
        let model0 = walls(&a);
        let at0 = min_xy(&mut a, w0);

        // select: the 3D pick sets the editor selection
        a.view
            .e3
            .set_sel(&mut a.ed, vec![Target::new(Cat::Wall, w0)]);
        assert_eq!(a.ed.selection, vec![Sel::Wall(w0)], "{op:?}");

        let model_edit = match op {
            Op::Delete => {
                key(&mut a, egui::Key::Delete);
                assert!(
                    !a.ed.walls.iter().any(|w| w.id == w0),
                    "{op:?}: {:?}",
                    a.ed.status
                );
                assert!(!shown(&mut a).contains(&e0), "{op:?}: 3D still shows it");
                true
            }
            Op::Move => {
                a.view
                    .e3
                    .commit_xform(&mut a.ed, Xform::Move(Vec3::X * 2.0), false);
                let w = a.ed.walls.iter().find(|w| w.id == w0).unwrap();
                assert!((w.a.x - 2.0).abs() < 1e-6, "{op:?}: {:?}", a.ed.status);
                let at = min_xy(&mut a, w0);
                assert!(
                    (at.0 - at0.0 - 2.0).abs() < 1e-3,
                    "{op:?}: 3D {at0:?} -> {at:?}"
                );
                true
            }
            Op::Rotate => {
                let x = Xform::Rotate {
                    pivot: Vec3::ZERO,
                    axis: Vec3::Z,
                    angle: std::f32::consts::FRAC_PI_2,
                };
                a.view.e3.commit_xform(&mut a.ed, x, false);
                let w = a.ed.walls.iter().find(|w| w.id == w0).unwrap();
                assert!(
                    w.b.x.abs() < 1e-4 && (w.b.y - 5.0).abs() < 1e-4,
                    "{op:?}: {:?}",
                    w.b
                );
                let at = min_xy(&mut a, w0);
                assert!(at.0 < at0.0 - 0.01, "{op:?}: 3D {at0:?} -> {at:?}");
                true
            }
            Op::Copy => {
                a.view
                    .e3
                    .commit_xform(&mut a.ed, Xform::Move(Vec3::Y * 8.0), true);
                assert_eq!(a.ed.walls.len(), 3, "{op:?}: {:?}", a.ed.status);
                assert_eq!(
                    shown(&mut a).len(),
                    scene0.len() + 1,
                    "{op:?}: the copy in 3D"
                );
                true
            }
            Op::Hide => {
                assert!(a.run("mod.hide"));
                let s = shown(&mut a);
                assert!(!s.contains(&e0) && s.contains(&e1), "{op:?}");
                false
            }
            Op::Isolate => {
                assert!(a.run("mod.isolate"));
                let s = shown(&mut a);
                assert!(s.contains(&e0) && !s.contains(&e1), "{op:?}");
                false
            }
        };
        if model_edit {
            assert_ne!(walls(&a), model0, "{op:?}");
            a.ed.undo();
        } else {
            assert_eq!(walls(&a), model0, "{op:?}: a view change leaves the model");
            assert!(a.run("mod.reveal"));
        }
        assert_eq!(walls(&a), model0, "{op:?}: undo restores the model");
        let e0 = a.ed.element_of(Sel::Wall(w0)).unwrap();
        let s = shown(&mut a);
        assert!(
            s.contains(&e0) && s.contains(&e1) && s.len() == scene0.len(),
            "{op:?}: 3D restored"
        );
        assert_eq!(min_xy(&mut a, w0), at0, "{op:?}: 3D geometry restored");
    }
}
