// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `stamp_template`: the assistant and the editor window save and select an own title block
//! through one function, so both leave the same model and refuse with the same words.

use crate::e2e_ai_common;

use ddc_ai::fake::Script;
use ddc_app::editor::Editor;
use ddc_app::sheet_view::{apply_stamp, stamp_starter};
use ddc_io::sheets::{templates, SheetScope, StampEdit, StampTemplate, STAMP_TEMPLATE_FIELD};
use ddc_model::SheetDef;
use e2e_ai_common::*;
use serde_json::json;

fn two_sheets() -> Editor {
    let mut ed = walls();
    for n in ["A-101", "A-102"] {
        ed.model.add_sheet(&SheetDef::new(n, "Plan")).unwrap();
    }
    ed.reload().unwrap();
    ed
}

/// Templates and every sheet: what the stamp edit may change.
fn state(ed: &Editor) -> (Vec<StampTemplate>, Vec<SheetDef>) {
    let sheets = ed
        .model
        .sheets()
        .unwrap()
        .into_iter()
        .map(|s| s.1)
        .collect();
    (templates(&ed.model).unwrap(), sheets)
}

fn edit(t: StampTemplate) -> StampEdit {
    StampEdit {
        name: "Office".into(),
        template: Some(t),
        select: Some(SheetScope::All),
        ..Default::default()
    }
}

fn call(t: &StampTemplate) -> Script {
    tool(
        "stamp_template",
        json!({"title": "Office stamp", "name": "Office", "template": t.to_json(), "select": "all"}),
    )
}

#[test]
fn the_assistant_and_the_editor_window_save_the_same_stamp() {
    let t = stamp_starter("Office");
    let mut by_hand = two_sheets();
    apply_stamp(&mut by_hand, edit(t.clone()), false).unwrap();
    let mut by_ai = two_sheets();
    let (mut s, p) = run(&mut by_ai, vec![call(&t)]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    assert!(
        templates(&by_ai.model).unwrap().is_empty(),
        "nothing before Apply"
    );
    apply_and_check(&mut s, &mut by_ai);
    assert_eq!(state(&by_ai), state(&by_hand));
    let (saved, sheets) = state(&by_hand);
    assert_eq!(saved.len(), 1);
    assert!(sheets
        .iter()
        .all(|d| d.fields[STAMP_TEMPLATE_FIELD] == "Office"));
    // one undo takes the window's edit back whole
    by_hand.undo();
    assert!(templates(&by_hand.model).unwrap().is_empty());
    assert!(state(&by_hand)
        .1
        .iter()
        .all(|d| !d.fields.contains_key(STAMP_TEMPLATE_FIELD)));
}

#[test]
fn both_refuse_overlapping_cells_with_the_same_words() {
    let mut t = stamp_starter("Office");
    let mut twin = t.cells[0].clone();
    twin.x += 1.0;
    t.cells.push(twin);
    let mut by_hand = two_sheets();
    let words = apply_stamp(&mut by_hand, edit(t.clone()), false).unwrap_err();
    assert!(words.contains("overlaps cell 1"), "{words}");
    let mut by_ai = two_sheets();
    let (_s, p) = run(&mut by_ai, vec![call(&t)]);
    let results = tool_results(&p);
    let refusal = results.iter().find(|r| r.1).expect("the tool refuses");
    // the reply may carry the words JSON-escaped
    let plain = |s: &str| s.replace(['"', '\\'], "");
    for line in words.lines() {
        assert!(
            plain(&refusal.0).contains(&plain(line)),
            "{line} not in {}",
            refusal.0
        );
    }
    assert_eq!(state(&by_ai), state(&by_hand), "neither wrote anything");
    assert!(templates(&by_ai.model).unwrap().is_empty());
}
