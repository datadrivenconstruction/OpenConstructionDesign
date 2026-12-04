// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant builds only through the editor tools: every tool that runs the generator is on
//! the generator list, and the list is off for an AI request unless the person turned it on.

use ddc_ai::catalog;
use ddc_ai::mcp::McpCall;
use ddc_ai::toolset::{self, GENERATOR_TOOLS};
use std::sync::mpsc;

#[test]
fn every_generator_tool_is_on_the_list_the_gate_reads() {
    for s in catalog::catalog() {
        let runs_it = s.name.contains("generat") || s.name.ends_with("_project");
        assert!(!runs_it || GENERATOR_TOOLS.contains(&s.name), "{} reaches the generator but is not gated", s.name);
    }
    for n in GENERATOR_TOOLS {
        assert!(catalog::find(n).is_some(), "{n} is gated but not in the catalog");
    }
}

#[test]
fn with_the_setting_off_no_generator_tool_is_on_and_the_editor_tools_are() {
    let _off = toolset::generator_tools_scope(false);
    for n in GENERATOR_TOOLS {
        assert!(!toolset::tool_on(n), "{n} is on without the setting");
    }
    for n in ["create_elements", "update_elements", "author_scene", "run_script", "query_elements"] {
        assert!(toolset::tool_on(n), "{n} must stay on");
    }
}

#[test]
fn a_call_from_the_wire_is_an_agent_and_only_the_persons_panel_is_not() {
    let (tx, _rx) = mpsc::channel();
    assert!(!McpCall::new("agent", "run_generator", serde_json::json!({}), tx.clone()).person);
    assert!(McpCall::by_person("rules", "lock", serde_json::json!({}), tx).person);
}
