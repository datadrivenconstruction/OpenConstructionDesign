// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_views` against the view commands: the compass elevations and "Duplicate sheet" with
//! and without its views. Each call is a draft, its Apply one undo step, and the model ends where
//! the command leaves a twin; a call that cannot apply comes back coded, the model untouched.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use ddc_app::sheet_view;
use serde_json::{json, Value as J};

/// `walls()` with a plan sheet B-101 of the level.
fn with_sheet() -> Editor {
    let mut ed = walls();
    let tpl = ddc_model::SheetDef::new("B-101", "Plan");
    ed.model.add_plan_sheet_set("Plans", &tpl, &[ed.level], 100.0, (176.4, 172.3)).unwrap();
    ed.reload().unwrap();
    ed
}

/// `with_sheet()` and a second level whose plan is on no sheet.
fn two_levels() -> Editor {
    let mut ed = with_sheet();
    add_level(&mut ed, "Floor 2", 3.0);
    ed
}

fn empty() -> Editor {
    Editor::new_in_memory().unwrap()
}

/// `walls()` with its compass elevations.
fn with_elevations() -> Editor {
    let mut ed = walls();
    assert_eq!(ed.add_compass(), 4);
    ed
}

fn sheet_of(ed: &Editor) -> i64 {
    ed.model.sheets().unwrap()[0].0
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(fixture: fn() -> Editor, name: &str, args: J, hand: impl Fn(&mut Editor)) {
    let mut ed = fixture();
    let before = live_hash(&ed.model);
    let undo = ed.undo_len();
    let (mut s, provider) = run(&mut ed, vec![tool("create_views", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.undo_len(), undo + 1, "{name}: Apply is one undo step");
    let mut twin = fixture();
    let untouched = live_hash(&twin.model);
    hand(&mut twin);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
    ed.undo();
    assert_eq!(live_hash(&ed.model), before, "{name}: one undo takes it back");
}

#[test]
fn elevations_match_the_compass_command() {
    same_as_hand(walls, "elevations", json!({"title": "Elevations", "action": "elevations"}), |ed| {
        assert_eq!(ed.add_compass(), 4);
    });
}

#[test]
fn a_sheet_copy_matches_duplicate_sheet_with_and_without_views() {
    let sheet = sheet_of(&with_sheet());
    for views in [true, false] {
        let args = json!({"title": "Copy", "action": "duplicate_sheet", "sheet": sheet, "views": views});
        same_as_hand(with_sheet, &format!("duplicate views={views}"), args, |ed| {
            sheet_view::duplicate(ed, sheet, views).unwrap();
        });
    }
    // with one sheet the sheet may be left out; views default to true
    same_as_hand(with_sheet, "duplicate the only sheet", json!({"title": "Copy", "action": "duplicate_sheet"}), |ed| {
        sheet_view::duplicate(ed, sheet, true).unwrap();
    });
}

#[test]
fn plan_sheets_per_level_match_the_sheets_per_level_command() {
    same_as_hand(walls, "level sheets", json!({"title": "Sheets", "action": "level_sheets"}), |ed| {
        assert_eq!(sheet_view::add_level_sheets(ed, false, None).unwrap().len(), 1);
    });
    // only the level without a plan sheet gets one, formatted like the sheet named
    let args = json!({"title": "Sheets", "action": "level_sheets", "sheet": "B-101"});
    same_as_hand(two_levels, "level sheets like B-101", args, |ed| {
        let b101 = sheet_of(ed);
        assert_eq!(sheet_view::add_level_sheets(ed, false, Some(b101)).unwrap().len(), 1);
    });
}

#[test]
fn a_drafting_view_matches_the_new_drafting_view_command() {
    same_as_hand(walls, "drafting", json!({"title": "Detail", "action": "drafting"}), |ed| {
        ddc_app::drafting_view::create(ed).expect("a drafting view");
    });
    // a second one is numbered on, as the command numbers it
    let one = || {
        let mut ed = walls();
        ddc_app::drafting_view::create(&mut ed).expect("a drafting view");
        ed
    };
    same_as_hand(one, "second drafting", json!({"title": "Detail", "action": "drafting"}), |ed| {
        ddc_app::drafting_view::create(ed).expect("a drafting view");
    });
}

#[test]
fn the_sheet_list_matches_place_sheet_list() {
    let sheet = sheet_of(&with_sheet());
    for args in [json!({"title": "List", "action": "sheet_list", "sheet": "B-101"}), json!({"title": "List", "action": "sheet_list"})] {
        same_as_hand(with_sheet, "sheet list", args, |ed| {
            let at = sheet_view::sheet_list_spot(ed, sheet);
            let list = sheet_view::Payload::Schedule(ddc_io::sheets::SHEET_LIST.to_string());
            sheet_view::place(ed, sheet, &list, at, 0.0).unwrap();
        });
    }
}

fn code_of(text: &str) -> ErrorCode {
    registry::error_of(&ToolOutcome::error(text)).expect("an error").code
}

fn path_of(text: &str) -> Option<String> {
    registry::error_of(&ToolOutcome::error(text)).and_then(|e| e.path)
}

#[test]
fn calls_that_cannot_apply_are_coded_and_leave_the_model_alone() {
    let cases: Vec<(fn() -> Editor, J, ErrorCode, Option<&str>)> = vec![
        (with_elevations, json!({"action": "elevations"}), ErrorCode::NoEffect, None),
        (empty, json!({"action": "elevations"}), ErrorCode::NoEffect, None),
        (with_sheet, json!({"action": "elevations", "sheet": "B-101"}), ErrorCode::InvalidArgs, Some("args.sheet")),
        (with_sheet, json!({"action": "duplicate_sheet", "sheet": "Z-999"}), ErrorCode::InvalidArgs, Some("args.sheet")),
        (walls, json!({"action": "duplicate_sheet"}), ErrorCode::InvalidArgs, Some("args.sheet")),
        (with_sheet, json!({"action": "print"}), ErrorCode::InvalidArgs, Some("args.action")),
        (with_sheet, json!({"action": "level_sheets"}), ErrorCode::NoEffect, None),
        (walls, json!({"action": "drafting", "views": true}), ErrorCode::InvalidArgs, Some("args.views")),
        (walls, json!({"action": "sheet_list"}), ErrorCode::InvalidArgs, Some("args.sheet")),
        (with_sheet, json!({"action": "sheet_list", "sheet": "Z-999"}), ErrorCode::InvalidArgs, Some("args.sheet")),
        (with_sheet, json!({"action": "sheet_list", "views": true}), ErrorCode::InvalidArgs, Some("args.views")),
        (walls, json!({"action": "drafting", "name": " "}), ErrorCode::InvalidArgs, Some("args.name")),
        (with_sheet, json!({"action": "duplicate_sheet", "name": "Copy"}), ErrorCode::InvalidArgs, Some("args.name")),
        (walls, json!({"action": "level_sheets", "views": false}), ErrorCode::InvalidArgs, Some("args.views")),
        (two_levels, json!({"action": "level_sheets", "sheet": "Z-999"}), ErrorCode::InvalidArgs, Some("args.sheet")),
    ];
    for (fixture, extra, code, path) in cases {
        let mut ed = fixture();
        let before = live_hash(&ed.model);
        let mut args = json!({"title": "Views"});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        let (s, provider) = run(&mut ed, vec![tool("create_views", args.clone())]);
        let results = tool_results(&provider);
        assert_eq!(results.len(), 1, "{args}: {results:?}");
        assert!(results[0].1, "{args}: {results:?}");
        assert_eq!(code_of(&results[0].0), code, "{args}: {}", results[0].0);
        if path.is_some() {
            assert_eq!(path_of(&results[0].0).as_deref(), path, "{args}: {}", results[0].0);
        }
        assert!(s.plan().is_none_or(|p| p.items.is_empty()), "{args}: no item stays");
        assert_eq!(live_hash(&ed.model), before, "{args}");
    }
}

#[test]
fn an_assembly_sheet_by_the_assistant_matches_the_palette_command() {
    let id: i64 = walls().model.sql().query_row("SELECT min(id) FROM wall", [], |r| r.get(0)).unwrap();
    let args = json!({"title": "Assembly sheet", "action": "assembly", "elements": [format!("wall:{id}")]});
    same_as_hand(walls, "assembly", args, |ed| {
        sheet_view::assembly_make(ed, &[("wall".to_string(), id)], None, None).unwrap();
    });
}

#[test]
fn an_assembly_sheet_for_nothing_the_model_can_draw_is_refused_untouched() {
    let mut ed = walls();
    let before = live_hash(&ed.model);
    let (_, provider) = run(&mut ed, vec![tool("create_views", json!({"title": "Assembly", "action": "assembly", "elements": ["wall:99999"]}))]);
    let results = tool_results(&provider);
    assert!(results[0].1, "{}", results[0].0);
    assert_eq!(live_hash(&ed.model), before);
}
