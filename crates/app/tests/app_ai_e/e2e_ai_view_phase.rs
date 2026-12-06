// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The phase and phase filter of a view through the assistant: `set_view_phase` writes what the
//! phase window writes, Apply is one undo step, and an unknown view or phase is refused by name.

use crate::e2e_ai_common::*;
use ddc_model::{PhaseFilter, ViewKey, ViewPhase};
use serde_json::json;

#[test]
fn the_tool_sets_what_the_phase_window_sets_in_one_undo_step() {
    let mut ed = walls();
    let level = ed.level;
    let phases = ed.model.phases().unwrap();
    let first = phases[0].id;
    let before = ed.model.view_phase(ViewKey::Plan(level)).unwrap();
    assert_eq!(before.filter, PhaseFilter::Off);
    // by hand, as the window does
    let want = ViewPhase { phase: first, filter: PhaseFilter::Demolition };
    ed.model.set_view_phase(ViewKey::Plan(level), want).unwrap();
    let by_hand = ed.model.view_phase(ViewKey::Plan(level)).unwrap();
    ed.model.set_view_phase(ViewKey::Plan(level), before).unwrap();
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "set_view_phase",
            json!({"title": "Demolition view", "view": format!("level:{level}"),
                   "phase": phases[0].name, "filter": "demolition"}),
        )],
    );
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    assert_eq!(ed.model.view_phase(ViewKey::Plan(level)).unwrap(), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.model.view_phase(ViewKey::Plan(level)).unwrap(), by_hand);
    ed.undo();
    assert_eq!(ed.model.view_phase(ViewKey::Plan(level)).unwrap(), before, "one undo step");
}

#[test]
fn a_filter_alone_keeps_the_phase_and_3d_is_a_view() {
    let mut ed = walls();
    let (mut s, provider) = run(
        &mut ed,
        vec![tool("set_view_phase", json!({"title": "3D new only", "view": "3d", "filter": "new"}))],
    );
    assert!(tool_results(&provider).iter().all(|r| !r.1));
    let before = ed.model.view_phase(ViewKey::ThreeD).unwrap();
    apply_and_check(&mut s, &mut ed);
    let now = ed.model.view_phase(ViewKey::ThreeD).unwrap();
    assert_eq!((now.phase, now.filter), (before.phase, PhaseFilter::NewOnly));
}

#[test]
fn an_unknown_view_or_phase_or_no_change_is_an_error_and_changes_nothing() {
    let mut ed = walls();
    let level = ed.level;
    let (_, provider) = run(
        &mut ed,
        vec![
            tool("set_view_phase", json!({"title": "a", "view": "level:9999", "filter": "all"})),
            tool("set_view_phase", json!({"title": "b", "view": "Nowhere", "filter": "all"})),
            tool("set_view_phase", json!({"title": "c", "view": format!("level:{level}"), "phase": "No such phase"})),
            tool("set_view_phase", json!({"title": "d", "view": format!("level:{level}")})),
            tool("set_view_phase", json!({"title": "e", "view": format!("level:{level}"), "filter": "off"})),
            tool("set_view_phase", json!({"title": "f", "view": "section:9999", "filter": "all"})),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 6, "{results:?}");
    assert!(results.iter().all(|r| r.1), "{results:?}");
    let text = format!("{results:?}");
    assert!(text.contains("No such phase") && text.contains("Nowhere"), "{text}");
    assert_eq!(ed.model.view_phase(ViewKey::Plan(level)).unwrap().filter, PhaseFilter::Off);
}
