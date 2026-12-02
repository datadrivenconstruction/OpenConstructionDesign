// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant looks at a drawing sheet as it prints: `render_sheet` finds the sheet by number
//! or name, says which sheets exist when it cannot, and renders offscreen (no GPU: says so).

use crate::e2e_ai_common;

use ddc_model::SheetDef;
use e2e_ai_common::*;
use serde_json::json;

fn call(args: serde_json::Value) -> (String, bool) {
    let mut ed = ddc_app::editor::Editor::new_in_memory().unwrap();
    ed.model
        .add_sheet(&SheetDef::new("A-101", "Ground floor"))
        .unwrap();
    ed.model
        .add_sheet(&SheetDef::new("A-102", "Sections"))
        .unwrap();
    ed.reload().unwrap();
    let (_s, provider) = run(&mut ed, vec![tool("render_sheet", args)]);
    tool_results(&provider).remove(0)
}

#[test]
fn an_unknown_sheet_names_the_sheets_there_are() {
    let (text, err) = call(json!({"sheet": "B-9"}));
    assert!(err, "{text}");
    assert!(text.contains("A-101") && text.contains("A-102"), "{text}");
}

#[test]
fn a_known_sheet_is_found_and_only_the_picture_may_be_unavailable() {
    let (text, err) = call(json!({"sheet": "a-102"}));
    if err {
        assert!(
            text.contains("offscreen") || text.contains("graphics") || text.contains("GPU"),
            "{text}"
        );
    } else {
        assert!(text.contains("A-102"), "{text}");
    }
}

#[test]
fn several_sheets_need_a_name() {
    let (text, err) = call(json!({}));
    assert!(err && text.contains("name the sheet"), "{text}");
}
