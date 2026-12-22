// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A building step is looked at without a window: the next model request carries what the step
//! built (box, counts, findings) and, for a model without images, why there is no picture.

use crate::e2e_ai_common::*;
use serde_json::json;

#[test]
fn the_turn_after_a_build_step_carries_its_look() {
    let mut ed = walls();
    let args = json!({"title": "Two walls", "cat": "wall",
        "items": [{"a": [50, 50], "b": [56, 50]}, {"a": [56, 50], "b": [56, 54]}]});
    let (_s, p) = run(&mut ed, vec![tool("create_elements", args)]);
    let results = tool_results(&p);
    let (text, is_error) = results.first().expect("the step's result went back to the model");
    assert!(!is_error, "{text}");
    let v = parsed(text);
    let seen = &v["seen"];
    assert_eq!(seen["changed"]["wall"], 2, "{text}");
    let size = &seen["box_m"]["size"];
    assert!((size[0].as_f64().unwrap() - 6.0).abs() < 0.5 && (size[1].as_f64().unwrap() - 4.0).abs() < 0.5, "{size}");
    assert!(seen["findings_by_rule"].is_object(), "{text}");
    assert!(seen["picture"].as_str().is_some_and(|w| w.starts_with("none: ")), "{text}");
}
