// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The refusal contract of a tool failure: `{code, reason, field, hint, suggested_args}`, so the
//! model retries with a corrected call instead of guessing from free text.
//! The idea follows pascalorg/editor `packages/core/src/agent-tools/refusal.ts`
//! (MIT License, Copyright (c) Pascal): a refusal is information for the model, not a crash.

use crate::schema::{closest_name, Schema};
use serde_json::Value as J;

/// What a schema failure asks the model to change, and the arguments with that change made.
#[derive(Clone, Debug, PartialEq)]
pub struct Repair {
    pub hint: String,
    pub args: Option<J>,
}

#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Key(String),
    At(usize),
}

/// `args.items[2].cat` as segments below `args`.
fn segments(path: &str) -> Option<Vec<Seg>> {
    let rest = path.strip_prefix("args")?;
    let mut out = Vec::new();
    for part in rest.split('.').filter(|p| !p.is_empty()) {
        let mut it = part.split('[');
        let key = it.next().unwrap_or_default();
        if !key.is_empty() {
            out.push(Seg::Key(key.to_string()));
        }
        for idx in it {
            out.push(Seg::At(idx.trim_end_matches(']').parse().ok()?));
        }
    }
    Some(out)
}

fn inner(s: &Schema) -> &Schema {
    match s {
        Schema::Opt(i) | Schema::Desc(_, i) | Schema::Shown(i) => inner(i),
        other => other,
    }
}

fn schema_at<'a>(s: &'a Schema, segs: &[Seg]) -> Option<&'a Schema> {
    let Some((first, rest)) = segs.split_first() else {
        return Some(inner(s));
    };
    match (inner(s), first) {
        (Schema::Obj(fields), Seg::Key(k)) => {
            schema_at(&fields.iter().find(|(n, _)| *n == k.as_str())?.1, rest)
        }
        (Schema::Arr { item, .. }, Seg::At(_)) => schema_at(item, rest),
        _ => None,
    }
}

fn slot<'a>(v: &'a mut J, segs: &[Seg]) -> Option<&'a mut J> {
    segs.iter().try_fold(v, |v, s| match s {
        Seg::Key(k) => v.as_object_mut()?.get_mut(k),
        Seg::At(i) => v.as_array_mut()?.get_mut(*i),
    })
}

fn value_at<'a>(v: &'a J, segs: &[Seg]) -> Option<&'a J> {
    segs.iter().try_fold(v, |v, s| match s {
        Seg::Key(k) => v.get(k),
        Seg::At(i) => v.get(*i),
    })
}

/// The hint and corrected arguments for a validator message `"<path>: <what>"`.
pub fn repair(schema: &Schema, args: &J, err: &str) -> Option<Repair> {
    let (path, what) = err.split_once(": ")?;
    let segs = segments(path)?;
    let field = path.strip_prefix("args.").unwrap_or(path);
    let set = |segs: &[Seg], value: J| {
        let mut fixed = args.clone();
        *slot(&mut fixed, segs)? = value;
        Some(fixed)
    };
    if let Some(list) = what.strip_prefix("expected one of ") {
        let Schema::Enum(values) = schema_at(schema, &segs)? else {
            return None;
        };
        let given = value_at(args, &segs)
            .and_then(J::as_str)
            .unwrap_or_default();
        let pick = closest_name(given, values).or_else(|| values.first().copied())?;
        return Some(Repair {
            hint: format!("set {field} to one of: {list} (got: {}, nearest: {pick})", given.chars().take(60).collect::<String>()),
            args: set(&segs, J::from(pick)),
        });
    }
    if let Some(rest) = what.strip_prefix("unknown field ") {
        let (bad, tail) = rest.split_once(';').unwrap_or((rest, ""));
        let Some(good) = tail.trim().strip_prefix("did you mean ") else {
            return Some(Repair {
                hint: format!("remove field {bad} from {field}{tail}"),
                args: None,
            });
        };
        let mut fixed = args.clone();
        let renamed = match slot(&mut fixed, &segs).and_then(J::as_object_mut) {
            Some(o) => o
                .remove(bad)
                .map(|v| o.insert(good.to_string(), v))
                .is_some(),
            None => false,
        };
        let fixed = renamed.then_some(fixed);
        return Some(Repair {
            hint: format!("rename field {bad} to {good}"),
            args: fixed,
        });
    }
    if what == "required" {
        let pick = match schema_at(schema, &segs) {
            Some(Schema::Enum(values)) => values.first().map(|v| J::from(*v)),
            _ => None,
        };
        let (parent, last) = segs.split_at(segs.len().saturating_sub(1));
        let fixed = pick.and_then(|p| {
            let mut fixed = args.clone();
            let Some(Seg::Key(k)) = last.first() else {
                return None;
            };
            slot(&mut fixed, parent)?
                .as_object_mut()?
                .insert(k.clone(), p);
            Some(fixed)
        });
        return Some(Repair {
            hint: format!("add the required field {field}"),
            args: fixed,
        });
    }
    if what == "expected number" {
        let n = value_at(args, &segs)
            .and_then(J::as_str)
            .and_then(|s| s.trim().parse::<f64>().ok()) // num-lint: JSON number text from the model, invariant dot form
            .and_then(serde_json::Number::from_f64);
        return Some(Repair {
            hint: format!("give {field} as a JSON number"),
            args: n.and_then(|n| set(&segs, J::Number(n))),
        });
    }
    Some(Repair {
        hint: format!("fix {field}: {what}"),
        args: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{arr, enum_, num, obj, opt, str_};
    use serde_json::json;

    fn schema() -> Schema {
        obj(vec![
            ("cat", enum_(&["wall", "door", "window"])),
            (
                "items",
                arr(obj(vec![("height", opt(num())), ("name", opt(str_()))])),
            ),
        ])
    }

    fn check(args: J) -> (String, Repair) {
        let err = schema().validate(&args).unwrap_err();
        let r = repair(&schema(), &args, &err).expect("a repair");
        if let Some(fixed) = &r.args {
            assert_eq!(
                schema().validate(fixed),
                Ok(()),
                "the suggestion passes: {fixed}"
            );
        }
        (err, r)
    }

    #[test]
    fn a_bad_enum_suggests_the_nearest_value() {
        let (_, r) = check(json!({"cat": "wal", "items": []}));
        assert!(
            r.hint.contains("cat") && r.hint.contains("wall"),
            "{}",
            r.hint
        );
        assert_eq!(r.args, Some(json!({"cat": "wall", "items": []})));
    }

    #[test]
    fn a_misspelled_field_is_renamed_in_place() {
        let (_, r) = check(json!({"cat": "door", "items": [{"heigth": 2.1}]}));
        assert_eq!(r.hint, "rename field heigth to height");
        assert_eq!(
            r.args,
            Some(json!({"cat": "door", "items": [{"height": 2.1}]}))
        );
    }

    #[test]
    fn a_number_in_a_string_and_a_missing_field() {
        let (_, r) = check(json!({"cat": "door", "items": [{"height": "2.1"}]}));
        assert_eq!(
            r.args,
            Some(json!({"cat": "door", "items": [{"height": 2.1}]}))
        );
        let (_, r) = check(json!({"items": []}));
        assert_eq!(r.args, Some(json!({"items": [], "cat": "wall"})));
        assert!(r.hint.contains("required field cat"), "{}", r.hint);
    }
}
