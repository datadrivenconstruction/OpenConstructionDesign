// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The stair editor: the bar over a selected stair and the assistant's `elem_set` write the same
//! values (run, riser count, going, width, railings) and land on the same stair; each change
//! through the bar is one undo step, and the code checks follow every change.

use crate::e2e_ai_common::*;
use ddc_app::click_edit as ce;
use ddc_app::editor::{Editor, Sel};
use ddc_app::elem::api;
use serde_json::json;

const NAMES: [&str; 6] = ["stair_shape", "risers", "tread", "width", "landing", "railings"];

fn own(ed: &Editor, id: i64, name: &str) -> Option<String> {
    api::own_value(&ed.model, "stair", id, name).and_then(|r| r.value)
}

fn state(ed: &Editor, id: i64) -> Vec<Option<String>> {
    NAMES.iter().map(|n| own(ed, id, n)).collect()
}

/// The edits of the stair editor, in the words of the element API.
const EDITS: [(&str, &str); 5] = [
    ("stair_shape", "l"),
    ("risers", "18"),
    ("tread", "0.28"),
    ("width", "1"),
    ("railings", "both"),
];

fn stair(ed: &mut Editor, top: i64, at: (f64, f64)) -> i64 {
    let s = ddc_model::StairSpec::straight(ed.level, top, at, 0.0);
    let id = ed.model.add_stair(&s).unwrap();
    ed.reload().unwrap();
    id
}

fn sel(id: i64) -> Sel {
    Sel::Ext(ddc_app::editor::structx::STAIR_CODE, id)
}

#[test]
fn the_bar_and_the_assistant_edit_a_stair_alike_and_one_undo_takes_each_back() {
    let mut ed = Editor::new_in_memory().unwrap();
    let top = add_level(&mut ed, "Level 2", 3.0);
    let a = stair(&mut ed, top, (0.0, 0.0));
    let b = stair(&mut ed, top, (0.0, 6.0));
    let start_a = state(&ed, a);

    ed.selection = vec![sel(a)];
    let items = ce::items(&ed.selection);
    assert_eq!(items, vec![("stair", a)]);
    for (name, value) in EDITS {
        let before = state(&ed, a);
        let n = ed.undo_len();
        let steps = ce::set_steps(&ed.model, &items, name, value);
        ce::run(&mut ed, steps).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(ed.undo_len(), n + 1, "{name}: one undo step");
        let after = state(&ed, a);
        assert_ne!(after, before, "{name}: the bar changed nothing");
        ed.undo();
        assert_eq!(state(&ed, a), before, "{name}: one undo takes it back");
        ed.redo();
        assert_eq!(state(&ed, a), after, "{name}: redo brings it back");
    }
    assert_eq!(own(&ed, a, "risers").as_deref(), Some("18"));
    assert_eq!(own(&ed, a, "railings").as_deref(), Some("both"));

    let calls = EDITS
        .iter()
        .map(|(name, value)| tool("elem_set", json!({"title": "Stair", "ref": format!("stair:{b}"), "name": name, "value": value})))
        .collect();
    let (mut s, provider) = run(&mut ed, calls);
    for (i, (text, err)) in tool_results(&provider).iter().enumerate() {
        assert!(!err, "{}: {text}", EDITS[i].0);
    }
    apply_and_check(&mut s, &mut ed);
    assert_eq!(state(&ed, b), state(&ed, a), "the assistant's stair is the bar's stair");
    assert_ne!(state(&ed, a), start_a);
}

#[test]
fn the_bar_lists_run_and_railings_and_its_checks_follow_each_change() {
    let mut ed = Editor::new_in_memory().unwrap();
    let top = add_level(&mut ed, "Level 2", 3.0);
    let a = stair(&mut ed, top, (0.0, 0.0));
    let items = vec![("stair", a)];
    let picks = ce::picks(&ed.model, &items);
    let names: Vec<&str> = picks.iter().map(|p| p.name).collect();
    assert_eq!(names, ["stair_shape", "railings"]);
    assert_eq!(picks[0].current, Some(0), "straight");
    assert_eq!(picks[1].current, Some(0), "no railing yet");
    let fields: Vec<&str> = ce::fields(&ed.model, &items).iter().map(|f| f.name).collect();
    assert!(fields.contains(&"risers") && fields.contains(&"width"), "{fields:?}");

    let (risers, treads, run, checks) = ce::stair_checks(&ed.model, &items).expect("one stair has checks");
    assert_eq!((risers, treads), (17, 16));
    assert!(run > 4.0, "{run}");
    assert!(checks.iter().all(|c| c.ok), "{checks:?}");

    // 14 risers over 3 m are 214 mm high: the riser check warns, the stair still stands
    let steps = ce::set_steps(&ed.model, &items, "risers", "14");
    ce::run(&mut ed, steps).unwrap();
    let (_, _, _, checks) = ce::stair_checks(&ed.model, &items).unwrap();
    let riser = checks.iter().find(|c| c.key == "stair.check.riser").unwrap();
    assert!(!riser.ok && (riser.value - 3.0 / 14.0).abs() < 1e-6, "{riser:?}");
    let steps = ce::set_steps(&ed.model, &items, "width", "0.8");
    ce::run(&mut ed, steps).unwrap();
    let (_, _, _, checks) = ce::stair_checks(&ed.model, &items).unwrap();
    assert!(!checks.iter().find(|c| c.key == "stair.check.width").unwrap().ok);
    // an L stair adds the landing check
    let steps = ce::set_steps(&ed.model, &items, "stair_shape", "l");
    ce::run(&mut ed, steps).unwrap();
    let (_, _, _, checks) = ce::stair_checks(&ed.model, &items).unwrap();
    assert!(checks.iter().any(|c| c.key == "stair.check.landing"), "{checks:?}");
    // two stairs: no one stair to check
    let b = stair(&mut ed, top, (0.0, 6.0));
    assert!(ce::stair_checks(&ed.model, &[("stair", a), ("stair", b)]).is_none());
}
