// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family name that is not exact is answered with the names there are.

use crate::e2e_ai_common::*;
use serde_json::{json, Value as J};

fn one(call: (&str, J)) -> (String, bool) {
    let mut ed = walls();
    let (_s, p) = run(&mut ed, vec![tool(call.0, call.1)]);
    tool_results(&p)[0].clone()
}

#[test]
fn res_family_type_of_a_near_name_says_what_there_is() {
    let call = |family: &str| one(("create_type", json!({"title": "Type", "cat": "comp", "name": "X", "fields": {"family": family}})));
    for family in ["Sprinkler", "sprinkler "] {
        let r = call(family);
        assert!(r.1 && r.0.contains("Sprinkler Head"), "{r:?}");
    }
    let none = call("Zqxwvk");
    assert!(none.1 && none.0.contains("no library family"), "{none:?}");
    let good = call("sprinkler head");
    assert!(!good.1, "{good:?}");
}

#[test]
fn res_family_fixture_text_of_the_chat_names_the_sprinkler() {
    let s = ddc_ai::catalog::find("place_fixtures").unwrap();
    assert!(ddc_ai::toolset::wire(s).description.contains("Sprinkler Head"));
}
