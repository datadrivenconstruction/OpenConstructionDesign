// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A mass edited by the assistant and by hand ends the same: move, copy and delete go through
//! the ribbon tools on one twin and the modify calls on the other; a turn is refused by both.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::{Editor, Sel};
use ddc_app::wall_tool::Event;
use ddc_geom::v2;
use ddc_model::{Form, MassSpec};
use serde_json::{json, Value as J};

fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let form = Form::Cuboid { lo: (0.0, 0.0, 0.0), hi: (6.0, 4.0, 3.0) };
    let spec = MassSpec { level, name: "Box".into(), void: false, inplace: false, form };
    let id = ed.model.add_mass(&spec).unwrap();
    (ed, id)
}

fn target(id: i64) -> J {
    json!({"refs": [format!("mass:{id}")]})
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(name: &str, args: impl Fn(i64) -> J, hand: impl Fn(&mut Editor, i64)) {
    let (mut ed, id) = fixture();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args(id))]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tid) = fixture();
    assert_eq!(id, tid);
    let untouched = live_hash(&twin.model);
    hand(&mut twin, tid);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
}

fn drag(ed: &mut Editor, id: i64, tool: &str) {
    ed.selection = vec![Sel::Mass(id)];
    assert!(ddc_app::interact::script::arm(ed, tool), "{tool}");
    ed.handle(Event::Click(v2(1.0, 1.0)));
    ed.handle(Event::Click(v2(1.0, 9.0)));
}

#[test]
fn moving_a_mass_matches_the_move_tool() {
    let args = |id| json!({"title": "Move", "target": target(id), "by": [0.0, 8.0]});
    same_as_hand("move_elements", args, |ed, id| drag(ed, id, "MV"));
}

#[test]
fn copying_a_mass_matches_the_copy_tool() {
    let args = |id| json!({"title": "Copy", "target": target(id), "offsets": [[0.0, 8.0]]});
    same_as_hand("copy_elements", args, |ed, id| drag(ed, id, "CO"));
}

#[test]
fn deleting_a_mass_matches_delete_on_the_selection() {
    let args = |id| json!({"title": "Delete", "target": target(id)});
    same_as_hand("delete_elements", args, |ed, id| {
        ed.selection = vec![Sel::Mass(id)];
        assert!(ddc_app::elem::delete_selection(ed));
    });
}

/// The form history has no turned step: the hand refuses a turn, so the assistant does too.
#[test]
fn a_mass_does_not_turn_for_either() {
    let (mut ed, id) = fixture();
    let before = live_hash(&ed.model);
    let args = json!({"title": "Turn", "target": target(id), "center": [0.0, 0.0], "angle": 90.0});
    let (_s, provider) = run(&mut ed, vec![tool("rotate_elements", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(results[0].1, "a turned mass must be refused: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before);
}
