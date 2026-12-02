// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The windows run the generator themselves; the chat and outside agents are refused.
use super::*;
use ddc_ai::registry::Caller;
use serde_json::json;

fn run(tag: &str) -> PureRun {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    PureRun::of_editor(&ed, tag)
}

fn house() -> J {
    json!({"spec": {"typology": "house", "floors": 2}, "title": "House", "why": "Quick generator"})
}

#[test]
fn a_window_drafts_a_project_and_the_rules_window_changes_it() {
    let mut r = run("menu_draft");
    let o = r.core.menu_outcome("rules", "generate_project", &house());
    assert!(!o.is_error, "{}", o.text);
    assert!(o.text.contains("pending_user"), "{}", o.text);
    assert_eq!(r.items(), 0, "the chat's own plan is untouched");
    for (name, args) in [
        ("lock", json!({"targets": [{"rule": "grid.span"}], "project": "P1"})),
        ("unlock", json!({"targets": [{"rule": "grid.span"}], "project": "P1"})),
        ("set_rule", json!({"rules": {"massing.floor_height": 3.3}, "project": "P1", "why": "Rules window"})),
        ("lock", json!({"targets": [{"storey": 0, "keep": "geometry"}], "project": "P1"})),
    ] {
        let o = r.core.menu_outcome("rules", name, &args);
        assert!(!o.is_error, "{name}: {}", o.text);
    }
}

#[test]
fn a_window_call_with_bad_arguments_or_an_ai_tool_is_refused() {
    let mut r = run("menu_bad");
    assert!(r.core.menu_outcome("rules", "generate_project", &json!({"spec": 3})).is_error);
    // the menu route is for the generator only
    assert!(r.core.menu_outcome("rules", "delete_elements", &json!({})).is_error);
}

#[test]
fn the_chat_and_outside_agents_are_refused_every_generator_command() {
    let mut r = run("menu_refused");
    for t in ddc_ai::toolset::GENERATOR_TOOLS {
        let o = r.call(t, &house());
        assert!(o.is_error && o.text.contains("unknown tool"), "chat {t}: {}", o.text);
        // an agent that calls itself like the window is still an agent
        for actor in ["mcp:agent", "mcp:rules"] {
            let o = r.core.agent_outcome(t, &house(), actor, Caller::Agent);
            assert!(o.is_error && o.text.contains("unknown tool"), "{actor} {t}: {}", o.text);
        }
    }
    assert_eq!(r.items(), 0);
}
