// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! After a write step, what the model now holds is read back and compared with what the call
//! asked for (how many, which names, which sizes); a difference answers as a refusal, so a reply
//! never claims what the model does not contain.
//! The idea follows pascalorg/editor `packages/core/src/agent-operations/achieved.ts`
//! (MIT License, Copyright (c) Pascal).

use ddc_ai::refusal::{self, Refusal, RefusalCode};
use ddc_model::Model;
use serde_json::{Map, Value as J};

/// Arguments read back from the element's own row: sizes, then names.
const SIZES: [&str; 5] = ["height", "width", "sill", "base_offset", "along"];
const NAMES: [&str; 2] = ["name", "number"];
/// An argument may be in metres or in project units (mm, ft, in); any of them that matches counts.
const SCALES: [f64; 4] = [1.0, 0.001, crate::units::FOOT, crate::units::INCH];
const TOL: f64 = 1e-6;
/// Differences named in the detail; the rest are counted.
const SHOWN: usize = 6;

/// The element table a create category writes, for the tables whose columns carry its arguments.
pub fn table_of(cat: &str) -> Option<&'static str> {
    Some(match cat {
        "wall" => "wall",
        "door" | "window" => "opening",
        "floor" => "slab",
        "room" => "room",
        "column" => "col",
        "beam" => "beam",
        _ => return None,
    })
}

/// One row as column name to value.
pub fn read_row(m: &Model, table: &str, id: i64) -> Option<Map<String, J>> {
    use rusqlite::types::ValueRef;
    let mut st = m
        .sql()
        .prepare(&format!("SELECT * FROM {table} WHERE id=?1"))
        .ok()?;
    let names: Vec<String> = st.column_names().map(str::to_string).collect();
    st.query_row([id], |r| {
        let mut o = Map::new();
        for (i, n) in names.iter().enumerate() {
            let v = match r.get_ref(i)? {
                ValueRef::Integer(x) => J::from(x),
                ValueRef::Real(x) => J::from(x),
                ValueRef::Text(t) => J::from(String::from_utf8_lossy(t).into_owned()),
                _ => J::Null,
            };
            o.insert(n.clone(), v);
        }
        Ok(o)
    })
    .ok()
}

fn same_size(asked: f64, got: f64) -> bool {
    SCALES
        .iter()
        .any(|k| (asked * k - got).abs() <= TOL.max(got.abs() * TOL))
}

/// Compares the `items` of a create call with the rows its elements have now (`rows[i]` for
/// `items[i]`, `None` when the element is not in the model).
pub fn check_items(items: &[J], rows: &[Option<Map<String, J>>]) -> Option<Refusal> {
    let mut diffs: Vec<(String, String)> = Vec::new();
    let made = rows.iter().filter(|r| r.is_some()).count();
    if made != items.len() {
        diffs.push((
            "args.items".to_string(),
            format!("asked for {} elements, the model holds {made}", items.len()),
        ));
    }
    for (i, (item, row)) in items.iter().zip(rows).enumerate() {
        let Some(row) = row else {
            diffs.push((format!("args.items[{i}]"), "not in the model".to_string()));
            continue;
        };
        for k in SIZES {
            let (Some(a), Some(g)) = (item[k].as_f64(), row.get(k).and_then(J::as_f64)) else {
                continue;
            };
            if !same_size(a, g) {
                diffs.push((
                    format!("args.items[{i}].{k}"),
                    format!("asked {a}, the model holds {g} m"),
                ));
            }
        }
        for k in NAMES {
            let (Some(a), Some(g)) = (item[k].as_str(), row.get(k).and_then(J::as_str)) else {
                continue;
            };
            if a.trim() != g.trim() {
                diffs.push((
                    format!("args.items[{i}].{k}"),
                    format!("asked {a:?}, the model holds {g:?}"),
                ));
            }
        }
    }
    let (field, _) = diffs.first()?.clone();
    let mut detail: Vec<String> = diffs
        .iter()
        .take(SHOWN)
        .map(|(f, d)| format!("{f}: {d}"))
        .collect();
    if diffs.len() > SHOWN {
        detail.push(format!("{} more", diffs.len() - SHOWN));
    }
    Some(
        refusal::of(RefusalCode::NoEffect)
            .arg("path", field)
            .arg("n", made.to_string())
            .arg("of", items.len().to_string())
            .detail(format!("not achieved: {}", detail.join("; "))),
    )
}

/// The refusal of a create step whose elements `ids` (one per item) differ from its `args`.
pub fn check_create(m: &Model, args: &J, ids: &[Option<i64>]) -> Option<Refusal> {
    let table = table_of(crate::ai::sets::norm_cat(args["cat"].as_str()?)?)?;
    let items = args["items"].as_array()?;
    let rows: Vec<Option<Map<String, J>>> = ids
        .iter()
        .map(|id| id.and_then(|id| read_row(m, table, id)))
        .collect();
    check_items(items, &rows)
}

/// The reply object with the refusal contract added: the step stands, the model reads what
/// differs, where, and that it should correct it with an edit of the created elements.
pub fn flag(reply: &str, r: &Refusal) -> String {
    let body = reply.trim_end();
    let Some(head) = body.strip_suffix('}') else {
        return reply.to_string();
    };
    let field = r.arg_of("path").unwrap_or("args.items");
    let mut add = format!(",\"achieved\":false,\"code\":\"{}\"", r.code.as_str());
    add.push_str(&format!(
        ",\"reason\":{}",
        J::from(r.detail.clone().unwrap_or_default())
    ));
    add.push_str(&format!(",\"field\":{}", J::from(field)));
    add.push_str(&format!(
        ",\"hint\":{}",
        J::from("the step was written but differs from the request: fix the named elements with update_elements, or undo the item and call again")
    ));
    add.push_str(&format!(",\"refused\":{}", refusal::to_wire(r, "en")));
    format!("{head}{add}}}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
