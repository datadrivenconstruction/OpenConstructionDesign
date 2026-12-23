// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A view's settings through the assistant, by the same commands the hand uses: a category
//! hidden in one view and a crop region are drafts until Apply, Apply is one undo step, and an
//! unknown view or category is refused by name.

use crate::e2e_ai_common::*;
use ddc_model::ViewKey;
use serde_json::json;

#[test]
fn hiding_a_category_and_cropping_a_plan_go_through_the_hands_commands() {
    let mut ed = walls();
    let l = ed.level;
    let name: String = ed.model.sql().query_row("SELECT name FROM level WHERE id=?1", [l], |r| r.get(0)).unwrap();
    let (mut s, provider) = run(
        &mut ed,
        vec![
            tool("set_view_visibility", json!({"title": "No walls", "view": name, "category": "wall", "visible": false})),
            tool("set_view_crop", json!({"title": "Corner", "view": format!("level:{l}"), "crop": [6.0, 4.0, 0.0, 0.0]})),
        ],
    );
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let shown = |ed: &ddc_app::editor::Editor| {
        ed.model.view_gfx(ViewKey::Plan(l)).unwrap().effective.categories.get("wall").map_or(true, |g| g.visible)
    };
    assert!(shown(&ed) && ed.model.view_crop(ViewKey::Plan(l)).unwrap().is_none(), "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert!(!shown(&ed), "walls hidden in that plan");
    assert_eq!(ed.model.view_crop(ViewKey::Plan(l)).unwrap(), Some([0.0, 0.0, 6.0, 4.0]));
    assert!(ed.model.view_gfx(ViewKey::ThreeD).unwrap().effective.categories.get("wall").map_or(true, |g| g.visible));
    ed.undo();
    assert!(shown(&ed) && ed.model.view_crop(ViewKey::Plan(l)).unwrap().is_none(), "one undo step takes both back");
}

#[test]
fn an_unknown_view_or_category_is_refused_by_name() {
    let mut ed = walls();
    let plan = format!("level:{}", ed.level);
    let (_, provider) = run(
        &mut ed,
        vec![
            tool("set_view_visibility", json!({"title": "A", "view": "Roof 9", "category": "wall", "visible": false})),
            tool("set_view_visibility", json!({"title": "B", "view": "3d", "category": "plumbing", "visible": false})),
            tool("set_view_visibility", json!({"title": "C", "view": "3d", "category": "wall", "visible": true})),
            tool("set_view_crop", json!({"title": "D", "view": "3d", "crop": [0.0, 0.0, 5.0, 5.0]})),
            tool("set_view_crop", json!({"title": "E", "view": "level:999", "clear": true})),
            tool("set_view_crop", json!({"title": "F", "view": "3d", "crop": [0.0, 0.0, 0.05, 5.0]})),
            tool("set_view_crop", json!({"title": "G", "view": plan, "far": 3.0})),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 7, "{results:?}");
    assert!(results.iter().all(|r| r.1), "{results:?}");
    let text = |i: usize| results[i].0.as_str();
    assert!(text(0).contains("no view") && text(0).contains("Roof 9") && text(0).contains("3d"), "{}", text(0));
    assert!(text(1).contains("no category") && text(1).contains("mep_run"), "{}", text(1));
    assert!(text(4).contains("no view"), "{}", text(4));
    assert!(text(6).contains("far clip"), "{}", text(6));
    assert!(ed.model.view_crop(ViewKey::Plan(ed.level)).unwrap().is_none());
}

#[test]
fn a_sections_far_clip_depth_is_a_draft_until_apply_and_one_undo_step() {
    let mut ed = walls();
    let spec = ddc_model::SectionSpec {
        kind: ddc_model::ViewKind::Section,
        name: "A".into(),
        a: (0.0, -1.0),
        b: (6.0, -1.0),
        depth: 8.0,
        far_clip: false,
        steps: vec![],
    };
    let id = ed.add_view(&spec).unwrap();
    let (mut s, provider) =
        run(&mut ed, vec![tool("set_view_crop", json!({"title": "Near", "view": format!("view:{id}"), "far": 2.5}))]);
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    assert!(!ed.model.view_def(id).unwrap().far_clip, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let v = ed.model.view_def(id).unwrap();
    assert_eq!((v.far_clip, v.depth), (true, 2.5));
    assert_eq!(ed.view_spec(id).map(|s| s.far_clip), Some(true), "the open section reads it");
    ed.undo();
    assert!(!ed.model.view_def(id).unwrap().far_clip, "one undo step");
}
