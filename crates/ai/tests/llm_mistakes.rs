// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The usual slips of a language model, one at a time, in every field of every command's schema:
//! a number or a switch as text, a wrong word, a missing or an extra field, a very long list.
//! The refusal names the field, stays JSON, and a mended call it offers is the call meant.

use ddc_ai::mcp::tools as mcp_tools;
use ddc_ai::registry;
use ddc_ai::schema::Schema;
use serde_json::{json, Map, Value as J};

const EXTRA: &str = "qzx_unexpected_field";
const WRONG_WORD: &str = "qzxqzxqzxqzxqzxqzx";
const MANY: usize = 10_000;
/// A call longer than this may be described instead of sent back.
const SHORT_CALL: usize = 1_000;

#[derive(Clone, Copy)]
enum Step {
    Field(&'static str),
    Item,
}

fn bare(mut s: &Schema) -> &Schema {
    while let Schema::Opt(i) | Schema::Desc(_, i) = s {
        s = i;
    }
    s
}

fn is_optional(s: &Schema) -> bool {
    match s {
        Schema::Opt(_) => true,
        Schema::Desc(_, inner) => is_optional(inner),
        _ => false,
    }
}

/// The smallest call the schema accepts, plus whatever lies on `path`.
fn build(s: &Schema, path: &[Step]) -> J {
    match s {
        Schema::Any => json!(1),
        Schema::Str | Schema::StrMax(_) => json!("a"),
        Schema::Num | Schema::Geo => json!(1.5),
        Schema::Int { min, max } => {
            json!(1i64.max(min.unwrap_or(i64::MIN)).min(max.unwrap_or(i64::MAX)))
        }
        Schema::Bool => json!(true),
        Schema::Enum(values) => json!(values.first().copied().unwrap_or("")),
        Schema::Arr { item, min, .. } => {
            let rest = match path.first() {
                Some(Step::Item) => &path[1..],
                _ => &[],
            };
            let mut list = vec![build(item, &[]); min.unwrap_or(1).max(1)];
            list[0] = build(item, rest);
            J::Array(list)
        }
        Schema::Obj(fields) => {
            let mut m = Map::new();
            for (name, f) in fields {
                let rest = match path.first() {
                    Some(Step::Field(n)) if n == name => Some(&path[1..]),
                    _ => None,
                };
                if rest.is_some() || !is_optional(f) {
                    m.insert((*name).to_string(), build(f, rest.unwrap_or(&[])));
                }
            }
            J::Object(m)
        }
        Schema::Map => json!({}),
        Schema::Shown(_) => json!({}),
        Schema::OneOf(options) => options.first().map_or(J::Null, |o| build(o, &[])),
        Schema::Opt(inner) | Schema::Desc(_, inner) => build(inner, path),
    }
}

/// Every node the validator walks field by field; free content and alternatives are left out.
fn nodes<'a>(s: &'a Schema, at: &mut Vec<Step>, out: &mut Vec<(Vec<Step>, &'a Schema)>) {
    let s = bare(s);
    out.push((at.clone(), s));
    match s {
        Schema::Obj(fields) => {
            for (name, f) in fields {
                at.push(Step::Field(*name));
                nodes(f, at, out);
                at.pop();
            }
        }
        Schema::Arr { item, .. } => {
            at.push(Step::Item);
            nodes(item, at, out);
            at.pop();
        }
        _ => {}
    }
}

fn path_text(path: &[Step]) -> String {
    path.iter().fold("args".to_string(), |s, step| match step {
        Step::Field(n) => format!("{s}.{n}"),
        Step::Item => format!("{s}[0]"),
    })
}

fn at_mut<'a>(v: &'a mut J, path: &[Step]) -> &'a mut J {
    path.iter().fold(v, |v, step| match step {
        Step::Field(n) => &mut v[*n],
        Step::Item => &mut v[0],
    })
}

/// Each command with its schema and every node of it.
fn each(mut f: impl FnMut(&str, &Schema, &[Step], &Schema, &mut Vec<String>)) {
    let mut bad = Vec::new();
    for c in registry::commands() {
        let id = c.id();
        let root = (mcp_tools::find(id).expect(id).input)();
        let mut all = Vec::new();
        nodes(&root, &mut Vec::new(), &mut all);
        for (path, node) in &all {
            f(id, &root, path, node, &mut bad);
        }
    }
    let shown: Vec<&String> = bad.iter().take(20).collect();
    assert!(bad.is_empty(), "{} faults, first: {shown:#?}", bad.len());
}

/// The reply of a refused call: fenced JSON that names `field`.
fn reply_of(id: &str, args: &J, field: &str, bad: &mut Vec<String>) -> Option<registry::CmdError> {
    let cmd = registry::find(id).expect(id);
    let Err(e) = cmd.validate(args) else {
        bad.push(format!("{id}: {field} was accepted: {args}"));
        return None;
    };
    let text = e.to_text();
    match serde_json::from_str::<J>(&text) {
        Ok(v) if text.starts_with(mcp_tools::FENCE) && v["field"] == field => {}
        _ => bad.push(format!("{id}: the reply for {field} is not fenced JSON naming it: {text}")),
    }
    Some(e)
}

#[test]
fn the_smallest_call_and_the_call_with_any_one_field_are_accepted() {
    each(|id, root, path, _, bad| {
        let args = build(root, path);
        if let Err(e) = registry::find(id).expect(id).validate(&args) {
            bad.push(format!("{id}: {}: {} {args}", path_text(path), e.message));
        }
    });
}

#[test]
fn a_value_of_the_wrong_kind_is_named_and_mended_to_the_call_meant() {
    each(|id, root, path, node, bad| {
        let meant = build(root, path);
        let mut args = meant.clone();
        let slot = at_mut(&mut args, path);
        let word = matches!(node, Schema::Enum(_));
        let wrong = match node {
            Schema::Num | Schema::Geo | Schema::Int { .. } | Schema::Bool => J::String(slot.to_string()),
            Schema::Enum(_) => json!(WRONG_WORD),
            _ => return,
        };
        *slot = wrong;
        let field = path_text(path);
        let Some(e) = reply_of(id, &args, &field, bad) else { return };
        let hint = e.hint.clone().unwrap_or_default();
        if !hint.contains(field.trim_start_matches("args.")) {
            bad.push(format!("{id}: the hint does not name {field}: {hint}"));
        }
        if let Schema::Enum(values) = node {
            if !values.first().is_some_and(|v| hint.contains(*v)) {
                bad.push(format!("{id}: no valid word for {field}: {hint}"));
            }
        }
        if !word && meant.to_string().len() <= SHORT_CALL && e.suggested.as_ref() != Some(&meant) {
            bad.push(format!("{id}: {field}: offered {:?}, meant {meant}", e.suggested));
        }
    });
}

#[test]
fn a_missing_field_and_an_extra_field_are_named() {
    each(|id, root, path, node, bad| {
        let Schema::Obj(fields) = node else { return };
        let field = path_text(path);
        let mut args = build(root, path);
        if let Some(o) = at_mut(&mut args, path).as_object_mut() {
            o.insert(EXTRA.to_string(), json!(1));
        }
        if let Some(e) = reply_of(id, &args, &field, bad) {
            if !e.message.contains(EXTRA) {
                bad.push(format!("{id}: {field}: the extra field is not named: {}", e.message));
            }
        }
        for (name, f) in fields.iter().filter(|(_, f)| !is_optional(f)) {
            let mut args = build(root, path);
            if let Some(o) = at_mut(&mut args, path).as_object_mut() {
                o.remove(*name);
            }
            let sub = format!("{field}.{name}");
            let Some(e) = reply_of(id, &args, &sub, bad) else { continue };
            let hint = e.hint.clone().unwrap_or_default();
            if !hint.contains(sub.trim_start_matches("args.")) {
                bad.push(format!("{id}: the hint does not name the missing {sub} ({:?}): {hint}", bare(f)));
            }
        }
    });
}

#[test]
fn ten_thousand_items_are_taken_or_refused_briefly() {
    each(|id, root, path, node, bad| {
        let Schema::Arr { item, .. } = node else { return };
        let mut args = build(root, path);
        *at_mut(&mut args, path) = J::Array(vec![build(item, &[]); MANY]);
        let Err(e) = registry::find(id).expect(id).validate(&args) else { return };
        let text = e.to_text();
        let field = path_text(path);
        if !e.message.starts_with(&field) || text.len() > 4_000 || serde_json::from_str::<J>(&text).is_err() {
            bad.push(format!("{id}: {field}: {} bytes: {}", text.len(), e.message));
        }
    });
}
