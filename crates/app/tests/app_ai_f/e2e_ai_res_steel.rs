// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connections still in the plan are checked by the references `connect_members` returned.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use serde_json::{json, Value as J};

#[test]
fn res_steel_planned_connection_is_checked_by_its_reference() {
    let create = |cat: &str, item: J| tool("create_elements", json!({"title": cat, "cat": cat, "items": [item]}));
    let check = |id: J| tool("check_connections", json!({"ids": [id]}));
    let section = |name: &str| create("member_type", json!({"name": name, "fields": {"material": "S355"}}));
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, p) = run(&mut ed, vec![
        section("HEB 200"),
        section("IPE 300"),
        create("column", json!({"at": [0, 0], "type": "HEB 200", "top_offset": 3.0})),
        create("beam", json!({"a": [0, 0, 2.5], "b": [0, 5, 2.5], "type": "IPE 300"})),
        tool("connect_members", json!({"title": "Joint", "type": "rigid_end_plate", "members": ["column:n3", "beam:n4"]})),
        check(json!("steel_conn:n5")),
        // the column's slot is not a connection, nor is one that was never made
        check(json!("steel_conn:n3")),
        check(json!("steel_conn:n99")),
        check(json!("joint")),
    ]);
    let r = tool_results(&p);
    assert!(r[..5].iter().all(|x| !x.1) && r[4].0.contains("steel_conn:n5"), "{:?}", &r[..5]);
    assert!(!r[5].1 && r[5].0.contains("rigid_end_plate"), "{:?}", r[5]);
    for x in &r[6..8] {
        assert!(x.1 && x.0.contains("no such connection in this plan"), "{x:?}");
    }
    assert!(r[8].1 && r[8].0.contains("steel_conn:ID"), "{:?}", r[8]);
}
