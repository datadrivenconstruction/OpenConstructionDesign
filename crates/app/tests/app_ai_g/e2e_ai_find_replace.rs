// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Find and replace through the assistant ends where Replace all of the dialog ends: a draft
//! until Apply, one undo step, the same options; a call that changes nothing is coded.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_ai::registry::{self, ErrorCode};
use ddc_ai::ToolOutcome;
use ddc_app::editor::{Editor, OpFn};
use ddc_model::{AnnoShape, AnnoView, FindOpts, TextNote};
use serde_json::{json, Value as J};
use std::sync::Arc;

/// `walls()` with notes on two levels: "Draft note" and "Draft" below, "draft" above.
fn noted() -> Editor {
    let mut ed = walls();
    let (ground, upper) = (ed.level, add_level(&mut ed, "Upper", 3.0));
    for (level, at, text) in [(ground, (1.0, 3.0), "Draft note"), (ground, (4.0, 3.0), "Draft"), (upper, (1.0, 3.0), "draft")] {
        let note = AnnoShape::Text(TextNote::new(at, text));
        ed.model.add_anno(AnnoView::Plan(level), &note, None, None).unwrap();
    }
    ed.reload().unwrap();
    ed
}

/// Replace all as the dialog runs it: the model call in one op.
fn replace_all(ed: &mut Editor, opts: FindOpts, with: &str) {
    let with = with.to_string();
    ed.run_op(OpFn(Arc::new(move |m| m.replace_text(&opts, &with, None).map(|_| ())))).unwrap();
}

fn same_as_dialog(name: &str, args: J, opts: FindOpts, with: &str) {
    let mut ed = noted();
    let before = live_hash(&ed.model);
    let undo = ed.undo_len();
    let (mut s, provider) = run(&mut ed, vec![tool("replace_text", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.undo_len(), undo + 1, "{name}: Apply is one undo step");
    let mut twin = noted();
    let untouched = live_hash(&twin.model);
    replace_all(&mut twin, opts, with);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the dialog changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
    ed.undo();
    assert_eq!(live_hash(&ed.model), before, "{name}: one undo takes it back");
}

fn find(query: &str) -> FindOpts {
    FindOpts { query: query.into(), ..Default::default() }
}

#[test]
fn replace_all_matches_the_find_and_replace_dialog() {
    let args = json!({"title": "Final", "find": "draft", "with": "Final"});
    same_as_dialog("everywhere", args, find("draft"), "Final");
    let args = json!({"title": "Final", "find": "Draft", "with": "Final", "match_case": true, "whole_word": true});
    let opts = FindOpts { match_case: true, whole_word: true, ..find("Draft") };
    same_as_dialog("case and whole word", args, opts, "Final");
    let ed = noted();
    let upper = ed.levels().into_iter().find(|l| l.1 == "Upper").unwrap().0;
    let args = json!({"title": "Final", "find": "draft", "with": "Final", "level": "Upper", "category": "annotation"});
    let opts = FindOpts { level: Some(upper), category: Some("annotation".into()), ..find("draft") };
    same_as_dialog("one level", args, opts, "Final");
}

fn code_of(text: &str) -> ErrorCode {
    registry::error_of(&ToolOutcome::error(text)).expect("an error").code
}

fn path_of(text: &str) -> Option<String> {
    registry::error_of(&ToolOutcome::error(text)).and_then(|e| e.path)
}

#[test]
fn a_replace_that_cannot_apply_is_coded_and_leaves_the_model_alone() {
    let cases: Vec<(J, ErrorCode, Option<&str>)> = vec![
        (json!({"with": "x"}), ErrorCode::InvalidArgs, Some("args.find")),
        (json!({"find": "Draft"}), ErrorCode::InvalidArgs, Some("args.with")),
        (json!({"find": "Nowhere", "with": "x"}), ErrorCode::NoEffect, None),
        (json!({"find": "Draft", "with": "x", "category": "spaceship"}), ErrorCode::InvalidArgs, Some("args.category")),
        (json!({"find": "Draft", "with": "x", "level": "Basement"}), ErrorCode::InvalidArgs, Some("args.level")),
        (json!({"find": "Draft", "with": "x", "match_case": "yes"}), ErrorCode::InvalidArgs, Some("args.match_case")),
    ];
    for (extra, code, path) in cases {
        let mut ed = noted();
        let before = live_hash(&ed.model);
        let mut args = json!({"title": "Replace"});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        let (s, provider) = run(&mut ed, vec![tool("replace_text", args.clone())]);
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
