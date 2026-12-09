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
    let ok = json!({"name": "V", "target": [0.0, 0.0, 0.0]});
    let with = |t: &str, k: &str, v: serde_json::Value| {
        let mut a = ok.clone();
        a[k] = v;
        a["title"] = json!(t);
        tool("save_view3d", a)
    };
    let (_, provider) = run(
        &mut ed,
        vec![
            tool("save_view3d", json!({"title": "A", "name": "V"})),
            with("B", "pitch", json!(95.0)),
            with("C", "style", json!("glossy")),
            with("D", "section_box", json!([0.0, 0.0, 0.0, 5.0, -1.0, 3.0])),
            with("E", "distance", json!(0.0)),
            tool("save_view3d", json!({"title": "F", "name": "Nope", "delete": true})),
        ],
    );
    let r = tool_results(&provider);
    assert_eq!(r.len(), 6, "{r:?}");
    assert!(r.iter().all(|x| x.1), "{r:?}");
    let t = |i: usize| r[i].0.as_str();
    assert!(t(0).contains("target"), "{}", t(0));
    assert!(t(1).contains("pitch") && t(2).contains("xray"), "{} {}", t(1), t(2));
    assert!(t(3).contains("section_box") && t(4).contains("distance"), "{} {}", t(3), t(4));
    assert!(t(5).contains("Nope") && t(5).contains("Kept"), "{}", t(5));
    assert!(saved(&ed).len() == 1, "nothing was added");
}
