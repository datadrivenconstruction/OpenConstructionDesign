// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An imported mesh turned by the assistant and by the Rotate tool ends the same: the call is a
//! draft, its Apply one undo step, and the model equals a twin turned by hand.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::bodies::BodyKind;
use ddc_app::editor::{Editor, Sel};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3};
use serde_json::json;

/// A 2 m box mesh at x 4..6; the id is the same in every fixture.
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut positions = vec![];
    for z in [0.0, 2.0] {
        for (x, y) in [(4.0, 0.0), (6.0, 0.0), (6.0, 2.0), (4.0, 2.0)] {
            positions.push(v3(x, y, z));
        }
    }
    let triangles = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    let face_of = vec![0; triangles.len()];
    let mesh = Mesh { positions, triangles, face_of };
    let id = ed.model.add_mesh(Some(ed.level), "generic", "Box", &mesh).unwrap();
    ed.reload().unwrap();
    (ed, id)
}

#[test]
fn turning_an_imported_mesh_matches_the_rotate_tool() {
    let (mut ed, id) = fixture();
    let before = live_hash(&ed.model);
    let args = json!({"title": "Turn", "target": {"refs": [format!("imported:{id}")]},
        "center": [0.0, 0.0], "angle": 90.0});
    let (mut s, provider) = run(&mut ed, vec![tool("rotate_elements", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let (mut twin, tid) = fixture();
    assert_eq!(id, tid);
    let untouched = live_hash(&twin.model);
    twin.selection = vec![Sel::Body(BodyKind::Mesh, tid)];
    assert!(ddc_app::interact::script::arm(&mut twin, "RO"));
    twin.handle(Event::Click(v2(0.0, 0.0)));
    twin.handle(Event::Click(v2(1.0, 0.0)));
    // the angle typed, as the assistant gives it: a third click turns by atan2, a few ulps away
    for c in "90".chars() {
        twin.handle(Event::Char(c));
    }
    twin.handle(Event::Key(Key::Enter));
    assert_ne!(live_hash(&twin.model), untouched, "the hand path changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "turn");
}
