// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A stacked wall changed by the assistant and by hand ends the same: the wall editor's Stack
//! list, the wall height and Delete on the selection. Stacked types are model data (tiers of
//! wall types and heights); a wall takes one or none.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::edit_bind::WallPanel;
use ddc_app::editor::{Editor, Sel};
use serde_json::{json, Value as J};

const STACK: &str = "Plinth+wall";

/// A wall and a stacked type; `stacked` assigns it to the wall.
fn fixture(stacked: bool) -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let w = add_wall(&mut ed, level, (0.0, 0.0), (6.0, 0.0));
    let t = ed.types[0].id;
    let st = ed.model.add_stack_type(STACK, &[(t, Some(0.6), 0.05), (t, None, 0.0)]).unwrap();
    if stacked {
        ed.model.set_wall_stack(w, Some(st)).unwrap();
    }
    ed.reload().unwrap();
    (ed, w, st)
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(stacked: bool, name: &str, args: impl Fn(i64) -> J, hand: impl Fn(&mut Editor, i64, i64)) {
    let (mut ed, w, _) = fixture(stacked);
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args(w))]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tw, st) = fixture(stacked);
    assert_eq!(w, tw);
    let untouched = live_hash(&twin.model);
    hand(&mut twin, tw, st);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
}

fn set_args(w: i64, field: &str, v: J) -> J {
    json!({"title": "Stack", "target": {"refs": [format!("wall:{w}")]}, "set": {field: v}})
}

fn panel_stack(ed: &mut Editor, w: i64, st: Option<i64>) {
    let mut p = WallPanel::for_wall(ed, w).expect("the wall editor");
    p.edit.stack_id = st;
    assert_eq!(p.flush(ed), Ok(1));
}

#[test]
fn a_stacked_type_given_by_the_ai_matches_the_wall_editor_list() {
    same_as_hand(false, "update_elements", |w| set_args(w, "stack", json!(STACK)), |ed, w, st| {
        panel_stack(ed, w, Some(st));
    });
}

#[test]
fn a_stacked_type_taken_off_by_the_ai_matches_the_wall_editor_list() {
    same_as_hand(true, "update_elements", |w| set_args(w, "stack", json!("none")), |ed, w, _| {
        panel_stack(ed, w, None);
    });
}

#[test]
fn a_stacked_wall_height_set_by_the_ai_matches_the_height_by_hand() {
    // the variable tier takes up the change; the fixed plinth keeps its 0.6 m
    same_as_hand(true, "update_elements", |w| set_args(w, "height", json!(4.2)), |ed, w, _| {
        ed.edit_wall(w, None, None, Some(4.2));
    });
}

#[test]
fn deleting_a_stacked_wall_matches_delete_on_the_selection() {
    let args = |w: i64| json!({"title": "Delete", "target": {"refs": [format!("wall:{w}")]}});
    same_as_hand(true, "delete_elements", args, |ed, w, _| {
        ed.selection = vec![Sel::Wall(w)];
        assert!(ddc_app::elem::delete_selection(ed));
    });
}

#[test]
fn a_stacked_type_the_model_lacks_is_refused_by_name() {
    let (mut ed, w, _) = fixture(false);
    let (_, provider) = run(&mut ed, vec![tool("update_elements", set_args(w, "stack", json!("Nope")))]);
    let r = tool_results(&provider);
    assert!(r[0].1 && r[0].0.contains(STACK), "the refusal names the types there are: {r:?}");
}
