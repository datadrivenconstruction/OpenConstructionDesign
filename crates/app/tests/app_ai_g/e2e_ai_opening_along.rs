// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A door or window moved along its wall by the assistant and by the Properties row ends the
//! same: the opening and the component that fills it.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::Editor;
use ddc_app::geom_props;
use ddc_model::{OpeningSpec, Swing};
use serde_json::{json, Value as J};

/// A wall with one door or window filled with a component.
fn fixture(kind: &str) -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let wall = add_wall(&mut ed, level, (0.0, 0.0), (8.0, 0.0));
    let (sill, height) = if kind == "door" { (0.0, 2.1) } else { (0.9, 1.2) };
    let spec = OpeningSpec { along: 1.0, width: 0.9, sill, height, kind: kind.into() };
    let (id, _) = ed.model.add_opening_typed(wall, &spec, Swing::default(), None).unwrap();
    ed.reload().unwrap();
    (ed, id)
}

/// The call is a draft, its Apply one undo step, and the model ends where the panel row leaves
/// a twin.
fn same_as_panel(kind: &str, along: f64) {
    let (mut ed, id) = fixture(kind);
    let before = live_hash(&ed.model);
    let args: J = json!({"title": "Move", "target": {"refs": [format!("{kind}:{id}")]}, "set": {"along": along}});
    let (mut s, provider) = run(&mut ed, vec![tool("update_elements", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{kind}: {results:?}");
    assert!(!results[0].1, "{kind}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{kind}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let (mut twin, tid) = fixture(kind);
    assert_eq!(id, tid);
    let untouched = live_hash(&twin.model);
    let row = geom_props::rows().into_iter().find(|r| r.kind == "opening" && r.key == "geom.along").unwrap();
    geom_props::commit(&mut twin, &row, tid, along);
    assert_ne!(live_hash(&twin.model), untouched, "{kind}: the panel row changed nothing: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), kind);
}

#[test]
fn a_door_moved_along_its_wall_matches_the_along_row() {
    same_as_panel("door", 4.5);
}

#[test]
fn a_window_moved_along_its_wall_matches_the_along_row() {
    same_as_panel("window", 3.25);
}
