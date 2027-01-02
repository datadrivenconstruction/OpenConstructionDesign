// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Saved 3D views through the assistant: the same model calls as the 3D view's Save, Overwrite and
//! Delete, a draft until Apply, one undo step, and every bad argument refused by name.

use crate::e2e_ai_common::*;
use ddc_app::view3d::saved::spec_of;
use ddc_app::view3d::Nav;
use ddc_model::{CategoryRule, View3dSpec};
use ddc_render::glam::Vec3;
use ddc_render::{OrbitCamera, VisualStyle};
use serde_json::json;

fn saved(ed: &ddc_app::editor::Editor) -> Vec<View3dSpec> {
    ed.model.view3ds().unwrap().into_iter().map(|v| v.1).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn a_saved_view_is_what_the_3d_view_saves_for_the_same_camera() {
    let mut ed = walls();
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "save_view3d",
            json!({"title": "Corner", "name": "Corner", "target": [5.0, 3.0, 1.5], "distance": 14.0,
                   "yaw": -125.0, "pitch": 30.0, "ortho": true, "style": "xray",
                   "section_box": [0.0, 0.0, 0.0, 10.0, 6.0, 3.0], "caps": true}),
        )],
    );
    assert!(tool_results(&provider).iter().all(|r| !r.1), "{:?}", tool_results(&provider));
    assert!(saved(&ed).is_empty(), "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let mut cam = OrbitCamera::default();
    cam.target = Vec3::new(5.0, 3.0, 1.5);
    cam.yaw = (-125f32).to_radians();
    cam.pitch = 30f32.to_radians();
    cam.distance = 14.0;
    cam.ortho = true;
    let mut nav = Nav::default();
    nav.caps = true;
    nav.style = VisualStyle::XRay;
    let section = ddc_render::Aabb { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(10.0, 6.0, 3.0) };
    let by_hand = spec_of("Corner", &cam, Some(section), &nav, [], 0.0);

    let got = saved(&ed);
    assert_eq!(got.len(), 1, "{got:?}");
    let (g, h) = (&got[0], &by_hand);
    assert_eq!((&g.name, &g.style, g.caps, g.section_box), (&h.name, &h.style, h.caps, h.section_box));
    assert_eq!(g.camera.ortho, h.camera.ortho);
    assert!(close(g.camera.yaw, h.camera.yaw) && close(g.camera.pitch, h.camera.pitch), "{g:?} {h:?}");
    assert!(close(g.camera.distance, h.camera.distance) && close(g.camera.fov_y, h.camera.fov_y), "{g:?} {h:?}");
    assert!((0..3).all(|k| close(g.camera.target[k], h.camera.target[k])), "{g:?} {h:?}");
    assert_eq!((g.hidden.len(), g.categories.len(), g.level), (0, 0, None));
    ed.undo();
    assert!(saved(&ed).is_empty(), "one undo step takes the view back");
}

#[test]
fn a_name_already_saved_is_replaced_and_keeps_what_the_hand_set() {
    let mut ed = walls();
    let old = View3dSpec {
        name: "North".into(),
        hidden: vec![("wall".into(), 1)],
        categories: vec![CategoryRule { category: "wall".into(), visible: true, transparency: 40 }],
        style: "wireframe".into(),
        ..Default::default()
    };
    ed.model.add_view3d(&old).unwrap();
    let (mut s, provider) = run(
        &mut ed,
        vec![tool("save_view3d", json!({"title": "North again", "name": "North", "target": [1.0, 2.0, 3.0], "style": "consistent"}))],
    );
    assert!(tool_results(&provider).iter().all(|r| !r.1), "{:?}", tool_results(&provider));
    apply_and_check(&mut s, &mut ed);
    let got = saved(&ed);
    assert_eq!(got.len(), 1, "replaced, not added: {got:?}");
    assert_eq!((got[0].style.as_str(), got[0].camera.target), ("consistent", [1.0, 2.0, 3.0]));
    assert_eq!((&got[0].hidden, &got[0].categories), (&old.hidden, &old.categories));
    ed.undo();
    assert_eq!(saved(&ed), vec![old], "undo restores the saved view as it was");
}

#[test]
fn delete_removes_the_named_view_in_one_undo_step() {
    let mut ed = walls();
    for n in ["A", "B"] {
        ed.model.add_view3d(&View3dSpec { name: n.into(), style: "shaded".into(), ..Default::default() }).unwrap();
    }
    let (mut s, provider) = run(&mut ed, vec![tool("save_view3d", json!({"title": "Drop B", "name": "B", "delete": true}))]);
    assert!(tool_results(&provider).iter().all(|r| !r.1), "{:?}", tool_results(&provider));
    apply_and_check(&mut s, &mut ed);
    assert_eq!(saved(&ed).iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["A"]);
    ed.undo();
    assert_eq!(saved(&ed).len(), 2);
}

#[test]
fn bad_arguments_are_refused_by_name() {
    let mut ed = walls();
    ed.model.add_view3d(&View3dSpec { name: "Kept".into(), style: "shaded".into(), ..Default::default() }).unwrap();
    let ok = json!({"title": "T", "name": "V", "target": [0.0, 0.0, 0.0]});
    let with = |k: &str, v: serde_json::Value| {
        let mut a = ok.clone();
        a[k] = v;
        a
    };
    let cases = [
        (json!({"title": "T", "name": "V"}), "target"),
        (with("pitch", json!(95.0)), "pitch"),
        (with("style", json!("glossy")), "xray"),
        (with("section_box", json!([0.0, 0.0, 0.0, 5.0, -1.0, 3.0])), "section_box"),
        (with("distance", json!(0.0)), "distance"),
        (json!({"title": "T", "name": "Nope", "delete": true}), "Kept"),
    ];
    for (args, needle) in cases {
        let (_, provider) = run(&mut ed, vec![tool("save_view3d", args.clone())]);
        let r = tool_results(&provider);
        assert_eq!(r.len(), 1, "{args}: {r:?}");
        assert!(r[0].1 && r[0].0.contains(needle), "{args}: {}", r[0].0);
    }
    assert!(saved(&ed).len() == 1, "nothing was added");
}

#[test]
fn overwriting_a_view_keeps_its_plane_and_turn() {
    let mut ed = walls();
    let section_box = Some(([0.0, 0.0, 0.0], [10.0, 6.0, 3.0]));
    let cut = Some(ddc_model::View3dCut { normal: [1.0, 0.0, 0.0], at: [4.0, 0.0, 0.0], offset: 0.5 });
    let old = View3dSpec {
        name: "Cut".into(),
        section_box,
        plane: Some((2, true)),
        turn: 0.3,
        cut,
        focus: Some(ddc_model::View3dFocus { categories: vec!["mep".into()], storey: Some(1), before: Some(Default::default()) }),
        ..Default::default()
    };
    ed.model.add_view3d(&old).unwrap();
    let call = |bx: [f64; 6]| {
        tool("save_view3d", json!({"title": "Cut again", "name": "Cut", "target": [1.0, 2.0, 3.0], "section_box": bx}))
    };
    let (mut s, _) = run(&mut ed, vec![call([0.0, 0.0, 0.0, 10.0, 6.0, 3.0])]);
    apply_and_check(&mut s, &mut ed);
    let got = &saved(&ed)[0];
    assert_eq!((got.plane, got.turn, got.cut), (Some((2, true)), 0.3, cut));
    assert_eq!(got.focus, old.focus);
    let (mut s, _) = run(&mut ed, vec![call([0.0, 0.0, 0.0, 8.0, 6.0, 3.0])]);
    apply_and_check(&mut s, &mut ed);
    let got = &saved(&ed)[0];
    assert_eq!((got.plane, got.turn, got.cut), (None, 0.3, cut), "a new box is no plane any more");
    let left = ddc_model::View3dFocus { categories: vec!["mep".into()], ..Default::default() };
    assert_eq!(got.focus, Some(left), "nor the box of a storey");
}
