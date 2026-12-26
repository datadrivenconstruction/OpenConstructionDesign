// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Turns a schema refusal into a call that passes. Every fault of the call is mended in turn, so
//! one refusal names all of them; the mended call is offered only when the schema takes it, and
//! only when it is short enough to be worth its tokens.

use crate::contract_fixed as fixed;
use crate::schema::{closest_name, Schema};
use serde_json::{Number, Value as J};

/// Longest ready call a refusal carries; a longer one is described by the hint alone.
pub const SUGGEST_MAX: usize = crate::limits::SUGGEST_ARGS.us();
/// Words of a list a hint shows.
pub const WORDS_SHOWN: usize = 16;
/// Faults mended in one call.
const ROUNDS: usize = 8;

/// Advice for the next call: what to change, and the call with it changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Repair {
    pub hint: String,
    pub args: Option<J>,
}

/// Up to `WORDS_SHOWN` words of a list; the rest are counted.
pub fn words<S: AsRef<str>>(list: &[S]) -> String {
    let shown: Vec<&str> = list.iter().take(WORDS_SHOWN).map(AsRef::as_ref).collect();
    match list.len().saturating_sub(WORDS_SHOWN) {
        0 => shown.join(", "),
        n => format!("{}, +{n} more", shown.join(", ")),
    }
}

/// The call when it is short enough to send back.
pub fn sendable(args: J) -> Option<J> {
    (args.to_string().len() <= SUGGEST_MAX).then_some(args)
}

/// `args.items[2].cat` as the JSON pointer `/items/2/cat`.
fn pointer(path: &str) -> Option<String> {
    let rest = path.strip_prefix("args")?.replace('[', "/").replace(']', "").replace('.', "/");
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

fn bare(mut s: &Schema) -> &Schema {
    while let Schema::Opt(i) | Schema::Desc(_, i) | Schema::Shown(i) = s {
        s = i;
    }
    s
}

/// The schema of the value a pointer names.
fn node<'a>(root: &'a Schema, ptr: &str) -> Option<&'a Schema> {
    let mut at = bare(root);
    for key in ptr.split('/').skip(1) {
        at = bare(match at {
            Schema::Obj(fields) => &fields.iter().find(|f| f.0 == key)?.1,
            Schema::Arr { item, .. } => item,
            _ => return None,
        });
    }
    Some(at)
}

/// `v` read as the JSON kind the schema wants, when it plainly says that value.
fn coerce(v: &J, want: &str) -> Option<J> {
    let text = v.as_str().map(str::trim);
    match want {
        "number" => {
            let x: f64 = text?.parse().ok()?; // num-lint: JSON number text from the model, invariant dot form
            Number::from_f64(x).map(J::Number)
        }
        "integer" => match text {
            Some(t) => t.parse::<i64>().ok().map(J::from), // num-lint: JSON number text from the model, invariant dot form
            None => v.as_f64().filter(|x| x.fract() == 0.0 && x.abs() < 1e15).map(|x| J::from(x as i64)),
        },
        "boolean" => match text?.to_ascii_lowercase().as_str() {
            "true" | "yes" => Some(J::Bool(true)),
            "false" | "no" => Some(J::Bool(false)),
            _ => None,
        },
        "string" => v.as_number().map(|n| J::from(n.to_string())),
        "object" => serde_json::from_str::<J>(text?).ok().filter(J::is_object),
        "array" => match text.and_then(|t| serde_json::from_str::<J>(t).ok()) {
            Some(list) if list.is_array() => Some(list),
            _ if v.is_null() => None,
            _ => Some(J::Array(vec![v.clone()])),
        },
        _ => None,
    }
}

fn advice(hint: String, args: Option<J>) -> Option<Repair> {
    Some(Repair { hint, args })
}

/// What a list or object looks like, so a missing one is not asked for by its kind alone.
fn shape(s: &Schema, depth: usize) -> String {
    match bare(s) {
        Schema::Num | Schema::Geo | Schema::Int { .. } => "number".into(),
        Schema::Str | Schema::StrMax(_) => "\"text\"".into(),
        Schema::Bool => "true".into(),
        Schema::Arr { item, .. } if depth < 2 => match bare(item) {
            Schema::Num | Schema::Geo => "[number, number]".into(),
            _ => format!("[{}]", shape(item, depth + 1)),
        },
        Schema::Obj(fields) if depth < 2 => {
            let needed = |f: &&(&str, Schema)| !matches!(f.1, Schema::Opt(_));
            let mut shown: Vec<_> = fields.iter().filter(needed).collect();
            if shown.is_empty() {
                shown = fields.iter().take(4).collect();
            }
            let parts: Vec<String> = shown.iter().map(|f| format!("\"{}\": {}", f.0, shape(&f.1, depth + 1))).collect();
            format!("{{{}}}", parts.join(", "))
        }
        _ => "{...}".into(),
    }
}

/// One fault: what to say, and the call without it when the mend is certain. `guessed` is set
/// when the call holds a word picked only to find the faults after it.
fn mend(schema: &Schema, args: &J, err: &str, guessed: &mut bool) -> Option<Repair> {
    let (path, what) = err.split_once(": ")?;
    let ptr = pointer(path)?;
    let field = path.strip_prefix("args.").unwrap_or(path);
    let given = args.pointer(&ptr);
    let spec = node(schema, &ptr);
    let set = |v: J| {
        let mut call = args.clone();
        *call.pointer_mut(&ptr)? = v;
        Some(call)
    };

    if let Some(Schema::Enum(list)) = spec {
        let all = words(list);
        if what == "required" {
            let (up, key) = ptr.rsplit_once('/')?;
            let mut call = args.clone();
            let first = J::from(*list.first()?);
            *guessed |= list.len() > 1;
            call.pointer_mut(up)?.as_object_mut()?.insert(key.to_string(), first);
            return advice(format!("{}: {all}", fixed::missing(field)), Some(call));
        }
        return match given.and_then(J::as_str).and_then(|g| closest_name(g, list)) {
            Some(w) => advice(format!("{field}: use {w}; valid: {all}"), set(J::from(w))),
            None => advice(format!("{field}: valid: {all}"), None),
        };
    }
    if what == "required" {
        let kind = match spec {
            Some(Schema::Num | Schema::Geo) => " (number)",
            Some(Schema::Int { .. }) => " (integer)",
            Some(Schema::Arr { .. }) => " (list)",
            Some(Schema::Obj(_) | Schema::Map) => " (object)",
            _ => "",
        };
        let like = match spec.map(bare) {
            Some(s @ (Schema::Arr { .. } | Schema::Obj(_))) => format!(", like {}", shape(s, 0)),
            _ => String::new(),
        };
        return advice(format!("{}{kind}{like}", fixed::missing(field)), None);
    }
    if let Some(rest) = what.strip_prefix("unknown field ") {
        let (bad, note) = rest.split_once("; ").unwrap_or((rest, ""));
        let Some(good) = note.strip_prefix("did you mean ") else {
            return advice(format!("{field}: drop {bad}; {note}"), None);
        };
        let mut call = args.clone();
        let moved = call.pointer_mut(&ptr).and_then(J::as_object_mut).and_then(|o| {
            if o.contains_key(good) {
                return None;
            }
            let v = o.remove(bad)?;
            o.insert(good.to_string(), v);
            Some(())
        });
        return advice(fixed::rename(bad, good), moved.map(|_| call));
    }
    if let (Some(Schema::Int { min, max }), true) = (spec, what.ends_with("out of range")) {
        let n = given.and_then(J::as_i64)?;
        let best = n.max(min.unwrap_or(i64::MIN)).min(max.unwrap_or(i64::MAX));
        let side = |v: &Option<i64>| v.map_or_else(|| "any".to_string(), |x| x.to_string());
        return advice(format!("{field}: {}..{}", side(min), side(max)), set(J::from(best)));
    }
    if let (Some(most), true) = (spec.and_then(Schema::most), what.ends_with("out of range")) {
        // the third value of a map point is a height
        let most = if ptr.ends_with("/2") { crate::schema::MAX_NUM } else { most };
        return advice(format!("{field}: -{most}..{most}"), None);
    }
    if let Some(want) = what.strip_prefix("expected ") {
        let v = given.and_then(|g| coerce(g, want));
        let hint = match &v {
            Some(v) if v.to_string().len() <= 40 => format!("{field}: send {v} ({want})"),
            _ => format!("{field}: send JSON {want}"),
        };
        return advice(hint, v.and_then(set));
    }
    advice(format!("{field}: {what}"), None)
}

/// What to change in a call the schema refused with `err` (`<path>: <what>`).
pub fn repair(schema: &Schema, args: &J, err: &str) -> Option<Repair> {
    // the example of a right call is for the reader: it is no part of the fault
    let err = err.split_once("; call shape: ").map_or(err, |(fault, _)| fault);
    let mut guessed = false;
    let mut step = mend(schema, args, err, &mut guessed)?;
    let mut hints = vec![step.hint.clone()];
    for _ in 0..ROUNDS {
        let Some(call) = step.args.take() else { break };
        let Err(next) = schema.validate(&call) else {
            return advice(hints.join("; "), sendable(call).filter(|_| !guessed));
        };
        let Some(s) = mend(schema, &call, &next, &mut guessed) else { break };
        step = s;
        if !hints.contains(&step.hint) {
            hints.push(step.hint.clone());
        }
    }
    advice(hints.join("; "), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_past_the_common_range_is_answered_with_the_range() {
        let s = crate::schema::obj(vec![("x", crate::schema::num())]);
        let bad = serde_json::json!({ "x": 1e12 });
        let hint = repair(&s, &bad, &s.validate(&bad).unwrap_err()).unwrap().hint;
        assert_eq!(hint, "x: -10000000..10000000");
        let s = crate::schema::obj(vec![("e", crate::schema::geo())]);
        let bad = serde_json::json!({ "e": 1e12 });
        let hint = repair(&s, &bad, &s.validate(&bad).unwrap_err()).unwrap().hint;
        assert_eq!(hint, "e: -100000000..100000000");
    }
    use crate::schema::{arr, bool_, enum_, int_range, num, obj, opt, str_};
    use serde_json::json;

    fn node_call() -> Schema {
        obj(vec![
            ("title", str_()),
            ("kind", enum_(&["pinned", "foot_plate", "beam_splice"])),
            ("rows", opt(int_range(1, 8))),
            ("stiffeners", opt(bool_())),
            ("members", opt(arr(str_()))),
            ("spans", opt(arr(obj(vec![("length", num())])))),
        ])
    }

    fn mended(args: J) -> Repair {
        let err = node_call().validate(&args).unwrap_err();
        repair(&node_call(), &args, &err).expect("advice")
    }

    #[test]
    fn all_faults_of_a_call_are_mended_at_once() {
        let r = mended(json!({"title": "N", "kind": "foot_plat", "rows": 40, "stiffeners": "true",
            "members": "column:3", "spans": [{"lenght": "6.5"}]}));
        assert_eq!(
            r.args,
            Some(json!({"title": "N", "kind": "foot_plate", "rows": 8, "stiffeners": true,
                "members": ["column:3"], "spans": [{"length": 6.5}]})),
            "{}",
            r.hint
        );
        for want in ["foot_plate", "rows: 1..8", "lenght", "spans[0].length"] {
            assert!(r.hint.contains(want), "{want} in {}", r.hint);
        }
    }

    #[test]
    fn a_word_near_nothing_lists_the_valid_ones_and_guesses_none() {
        let r = mended(json!({"title": "N", "kind": "glued together"}));
        assert_eq!(r.hint, "kind: valid: pinned, foot_plate, beam_splice");
        assert_eq!(r.args, None);
    }

    #[test]
    fn a_call_that_still_fails_is_not_offered_and_names_both_faults() {
        let r = mended(json!({"title": "N", "kind": "pined", "spans": [{}]}));
        assert_eq!(r.args, None);
        assert!(r.hint.contains("spans[0].length (number)") && r.hint.contains("use pinned"), "{}", r.hint);
    }

    #[test]
    fn a_long_call_is_described_not_repeated() {
        let spans: Vec<J> = (0..200).map(|i| json!({"length": i})).collect();
        let r = mended(json!({"title": "N", "kind": "pined", "spans": spans}));
        assert_eq!(r.args, None);
        assert!(r.hint.contains("use pinned") && r.hint.len() < 200, "{}", r.hint);
    }

    #[test]
    fn the_call_shape_behind_a_fault_is_no_part_of_the_field_name() {
        let s = crate::schema::obj(vec![("items", crate::schema::num())]);
        let bad = serde_json::json!({ "itmes": 1 });
        let err = format!("{}; call shape: {{\"items\":1}}", s.validate(&bad).unwrap_err());
        let r = repair(&s, &bad, &err).unwrap();
        assert_eq!(r.hint, "rename field itmes to items");
        assert_eq!(r.args, Some(serde_json::json!({ "items": 1 })));
    }

    #[test]
    fn a_rename_never_overwrites_a_field_that_is_there() {
        let r = mended(json!({"title": "N", "kind": "pinned", "memberz": ["beam:1"], "members": ["beam:2"]}));
        assert_eq!(r.args, None, "{}", r.hint);
        assert!(r.hint.contains("memberz"), "{}", r.hint);
    }
}
