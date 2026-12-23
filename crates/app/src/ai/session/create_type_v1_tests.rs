// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_type` calls of version 1 (no `layers` list) do what they always did. Nothing here uses
//! what version 2 added, so the file also compiles and passes on the code before it.
use super::*;
use crate::ai::lower::lower_op;
use crate::ai::plan::PlanOp;
use serde_json::json;

/// What each version 1 call plans: the type, or the refusal.
fn planned(r: &mut PureRun, args: &J) -> Result<String, String> {
    let before = r.core_mut().plan.items.len();
    let o = r.call("create_type", args);
    let items = &r.core_mut().plan.items;
    if o.is_error {
        assert_eq!(items.len(), before, "a refused call leaves nothing");
        return Err(o.text);
    }
    assert_eq!(items.len(), before + 1);
    match &items[before].op {
        PlanOp::NewType(t) => {
            let sent = lower_op(&items[before].op, None);
            Ok(format!(
                "{} {} {:?} {:?} {} | {:?}",
                t.cat, t.name, t.layers, t.shape, t.material, sent
            ))
        }
        _ => panic!("not the plain op"),
    }
}

#[test]
fn version_1_calls_of_create_type_plan_what_they_always_did() {
    let ed = crate::editor::Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "create_type_v1");
    let two =
        json!([{"material": "Brick", "thickness": 0.2}, {"material": "Wool", "thickness": 0.1}]);
    let odd = json!([{"material": "Brick", "thickness": 0.2, "function": "nope"}]);
    let named = json!([{"material": "Brick", "thickness": 0.2, "function": "insulation"}]);
    let calls = [
        json!({"title": "t", "cat": "wall", "name": "A", "fields": {"layers": two}}),
        json!({"title": "t", "cat": "wall", "name": "B"}),
        json!({"title": "t", "cat": "wall", "name": "C", "fields": {"thickness": 0.3, "material": "Brick"}}),
        json!({"title": "t", "cat": "wall", "name": "D", "fields": {"layers": odd}}),
        json!({"title": "t", "cat": "wall", "name": "E", "fields": {"layers": named}}),
        json!({"title": "t", "cat": "floor", "name": "F", "fields": {"layers": two}}),
        json!({"title": "t", "cat": "column", "name": "G", "fields": {"shape": "rect 0.4 0.4", "material": "concrete"}}),
    ];
    for c in &calls {
        let got = planned(&mut r, c).unwrap_or_else(|e| panic!("{c}: {e}"));
        println!("V1 {got}");
        assert!(!got.contains("layer_roles"), "{got}");
    }
    for c in [
        json!({"title": "t", "cat": "wall", "name": "H", "fields": {"layers": [{"thickness": 0.2}]}}),
        json!({"title": "t", "cat": "nothing", "name": "I"}),
    ] {
        println!("V1 {:?}", planned(&mut r, &c).unwrap_err());
    }
}
