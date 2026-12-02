// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Phrases of `achieved` that tests fix word for word, and those tests.
//! The idea follows pascalorg/editor `packages/core/src/agent-operations/achieved.ts`
//! (MIT License, Copyright (c) Pascal).

pub(super) fn count(asked: usize, made: usize) -> String {
    format!("asked for {asked} elements, the model holds {made}")
}

pub(super) fn absent() -> String {
    "not in the model".to_string()
}

pub(super) fn differs(asked: &str, held: &str) -> String {
    format!("asked {asked}, the model holds {held}")
}

#[cfg(test)]
mod tests {
    use crate::ai::achieved::{check_items, flag};
    use ddc_ai::refusal::RefusalCode;
    use serde_json::{json, Map, Value as J};

    fn row(v: J) -> Option<Map<String, J>> {
        v.as_object().cloned()
    }

    #[test]
    fn a_step_that_holds_what_was_asked_is_not_flagged() {
        let items = [
            json!({"height": 3.0, "name": "A"}),
            json!({"height": 2700.0}),
        ];
        let rows = [
            row(json!({"height": 3.0, "name": "A"})),
            row(json!({"height": 2.7})),
        ];
        assert_eq!(
            check_items(&items, &rows),
            None,
            "metres and millimetres both read as asked"
        );
    }

    #[test]
    fn a_step_whose_result_differs_from_the_intent_is_flagged() {
        let items = [json!({"height": 3.0}), json!({"name": "Lobby"}), json!({})];
        let rows = [
            row(json!({"height": 2.5})),
            row(json!({"name": "Room 2"})),
            None,
        ];
        let r = check_items(&items, &rows).expect("flagged");
        assert_eq!(r.code, RefusalCode::NoEffect);
        assert_eq!((r.arg_of("n"), r.arg_of("of")), (Some("2"), Some("3")));
        let d = r.detail.clone().unwrap();
        for want in [
            "asked for 3 elements, the model holds 2",
            "args.items[0].height: asked 3, the model holds 2.5",
            "args.items[1].name",
            "args.items[2]: not in the model",
        ] {
            assert!(d.contains(want), "{want} in {d}");
        }
        let out: J = serde_json::from_str(&flag(r#"{"untrusted":"data","item":1}"#, &r)).unwrap();
        assert_eq!(
            (out["achieved"].clone(), out["code"].clone()),
            (json!(false), json!("no_effect"))
        );
        assert_eq!(out["field"], "args.items");
        assert!(out["hint"].as_str().unwrap().contains("update_elements"));
        assert_eq!(out["refused"]["code"], "no_effect");
    }
}
