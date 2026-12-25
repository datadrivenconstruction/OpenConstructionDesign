// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Small schema builder: one definition yields both the JSON schema shown to the model
//! and the validator run on its arguments.

use serde_json::{json, Map, Value as J};
use std::borrow::Cow;

/// Defaults for values the model fills in: nothing honest comes near them, and bulk
/// edits go through frozen sets rather than long lists.
const MAX_STR_CHARS: usize = crate::limits::SCHEMA_STR.us();
const MAX_ITEMS: usize = crate::limits::SCHEMA_ITEMS.us();
const MAX_MAP_KEYS: usize = crate::limits::SCHEMA_KEYS.us();
/// Largest number of a field without its own range: model coordinates fit, a slip of units does not.
pub(crate) const MAX_NUM: i64 = crate::limits::SCHEMA_NUM.n() as i64;
/// Largest map coordinate in metres: eastings may carry their zone number in front.
pub(crate) const MAX_GEO: i64 = crate::limits::SCHEMA_GEO.n() as i64;
/// Largest count in a free-form object.
const MAX_COUNT: i64 = crate::limits::SCHEMA_COUNT.n() as i64;
const MAX_FIELD_NAME_SHOWN: usize = crate::limits::SCHEMA_FIELD_SHOWN.us();

fn check_str(v: &J, path: &str, max: usize) -> Result<(), String> {
    let Some(s) = v.as_str() else {
        return Err(format!("{path}: expected string"));
    };
    if s.len() > max && s.chars().count() > max {
        return Err(format!("{path}: at most {max} characters"));
    }
    Ok(())
}

/// Names of lengths and coordinates in free-form content; other numbers there (a modulus in Pa,
/// a price) have no common bound.
const LENGTH_KEYS: &[&str] = &[
    "a", "at", "axis", "b", "base", "c", "center", "depth", "diameter", "dx", "dy", "dz", "elevation", "from",
    "height", "holes", "length", "origin", "outer", "outline", "overhang", "path", "pitch", "points", "position",
    "r", "radius", "ring", "rings", "rise", "size", "spacing", "span", "step", "thickness", "to", "top", "width",
    "x", "y", "z",
];

/// 1e300 as it was sent, not as 300 digits.
fn short(n: f64) -> String {
    if n.abs() < 1e15 {
        n.to_string()
    } else {
        format!("{n:e}")
    }
}

fn is_count_key(k: &str) -> bool {
    ["count", "copies", "rows", "cols", "columns", "repeat"].iter().any(|w| k == *w || k.strip_suffix(w).is_some_and(|p| p.ends_with('_')))
}

/// Sizes and counts inside content the schema leaves free. The key of a list holds for its items;
/// `most` is the bound of a length there. Survey points under `terrain` are map coordinates, the
/// third value of a point is a height.
fn check_free(v: &J, key: &str, path: &str, most: i64) -> Result<(), String> {
    match v {
        J::Number(n) => {
            let n = n.as_f64().unwrap_or(f64::INFINITY);
            if is_count_key(key) && n > MAX_COUNT as f64 {
                return Err(format!("{path}: {} is out of range; use 0 to {MAX_COUNT}", short(n)));
            }
            let length = LENGTH_KEYS.contains(&key) || key.ends_with("_spacing") || key.ends_with("_offset");
            let most = if key == "z" { MAX_NUM } else { most };
            if length && n.abs() > most as f64 {
                return Err(format!("{path}: {} is out of range; use -{most} to {most}", short(n)));
            }
            Ok(())
        }
        J::Array(a) => a.iter().enumerate().try_for_each(|(i, x)| match x {
            J::Number(_) if i >= 2 => check_free(x, key, &format!("{path}[{i}]"), MAX_NUM),
            J::Number(_) | J::Array(_) | J::Object(_) => check_free(x, key, &format!("{path}[{i}]"), most),
            _ => Ok(()),
        }),
        J::Object(o) => o.iter().try_for_each(|(k, x)| match x {
            J::Number(_) | J::Array(_) | J::Object(_) => {
                let shown: String = k.chars().filter(|c| !c.is_control()).take(MAX_FIELD_NAME_SHOWN).collect();
                check_free(x, k, &format!("{path}.{shown}"), if k == "terrain" { MAX_GEO } else { most })
            }
            _ => Ok(()),
        }),
        _ => Ok(()),
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// The valid name nearest to a mistyped one, if any is near enough to be the same word.
pub fn closest_name<'a>(key: &str, names: &[&'a str]) -> Option<&'a str> {
    let key = key.trim().to_lowercase();
    names
        .iter()
        .map(|n| (edit_distance(&key, &n.to_lowercase()), *n))
        .min_by_key(|(d, n)| (*d, n.len()))
        .filter(|(d, n)| *d <= (n.chars().count() / 3).max(2))
        .map(|(_, n)| n)
}

/// "; did you mean x" for the nearest valid name, else the valid names (the caller's text is
/// only compared, never echoed).
fn closest_hint(key: &str, names: &[&str]) -> String {
    match closest_name(key, names) {
        Some(n) => format!("; did you mean {n}"),
        _ if names.is_empty() => "; this takes no fields".to_string(),
        _ => {
            let shown: Vec<&str> = names.iter().copied().take(12).collect();
            let more = if names.len() > shown.len() { ", ..." } else { "" };
            format!("; valid: {}{more}", shown.join(", "))
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Schema {
    Any,
    Str,
    StrMax(usize),
    Num,
    /// A map coordinate in metres. In a list the third value is a height, bounded as [`Schema::Num`].
    Geo,
    Int {
        min: Option<i64>,
        max: Option<i64>,
    },
    Bool,
    Enum(Vec<&'static str>),
    Arr {
        item: Box<Schema>,
        min: Option<usize>,
        max: Option<usize>,
    },
    Obj(Vec<(&'static str, Schema)>),
    /// A free-form object: field names are only known at run time.
    Map,
    OneOf(Vec<Schema>),
    Opt(Box<Schema>),
    Desc(Cow<'static, str>, Box<Schema>),
    /// Shown to the model in full but checked only as an object: the tool's own reader
    /// lists every problem at once, with suggestions, where this check stops at the first.
    Shown(Box<Schema>),
}

pub fn shown(inner: Schema) -> Schema {
    Schema::Shown(Box::new(inner))
}

pub fn any() -> Schema {
    Schema::Any
}

pub fn str_() -> Schema {
    Schema::Str
}

pub fn str_max(max_chars: usize) -> Schema {
    Schema::StrMax(max_chars)
}

pub fn num() -> Schema {
    Schema::Num
}

pub fn geo() -> Schema {
    Schema::Geo
}

pub fn int() -> Schema {
    Schema::Int {
        min: None,
        max: None,
    }
}

pub fn int_range(min: i64, max: i64) -> Schema {
    Schema::Int {
        min: Some(min),
        max: Some(max),
    }
}

pub fn bool_() -> Schema {
    Schema::Bool
}

pub fn enum_(values: &[&'static str]) -> Schema {
    Schema::Enum(values.to_vec())
}

pub fn arr(item: Schema) -> Schema {
    Schema::Arr {
        item: Box::new(item),
        min: None,
        max: None,
    }
}

pub fn arr_max(item: Schema, max: usize) -> Schema {
    Schema::Arr {
        item: Box::new(item),
        min: None,
        max: Some(max),
    }
}

/// Exactly two values: a point [x, y], a range [low, high], a shift [dx, dy].
pub fn pair(item: Schema) -> Schema {
    Schema::Arr {
        item: Box::new(item),
        min: Some(2),
        max: Some(2),
    }
}

/// Closed: an unknown field is an error, which is how a model learns it misspelled one.
pub fn obj(fields: Vec<(&'static str, Schema)>) -> Schema {
    Schema::Obj(fields)
}

pub fn map() -> Schema {
    Schema::Map
}

pub fn one_of(options: Vec<Schema>) -> Schema {
    Schema::OneOf(options)
}

pub fn opt(inner: Schema) -> Schema {
    Schema::Opt(Box::new(inner))
}

/// Text may be built at run time, e.g. from the ranges the reader checks.
pub fn desc(text: impl Into<Cow<'static, str>>, inner: Schema) -> Schema {
    Schema::Desc(text.into(), Box::new(inner))
}

impl Schema {
    /// The bound of a number without its own range.
    pub(crate) fn most(&self) -> Option<i64> {
        match self {
            Schema::Num => Some(MAX_NUM),
            Schema::Geo => Some(MAX_GEO),
            _ => None,
        }
    }

    fn is_optional(&self) -> bool {
        match self {
            Schema::Opt(_) => true,
            Schema::Desc(_, inner) => inner.is_optional(),
            _ => false,
        }
    }

    pub fn to_json(&self) -> J {
        match self {
            Schema::Any => json!({}),
            Schema::Str => json!({ "type": "string" }),
            Schema::StrMax(max) => json!({ "type": "string", "maxLength": max }),
            Schema::Num | Schema::Geo => json!({ "type": "number" }),
            Schema::Int { min, max } => {
                let mut v = json!({ "type": "integer" });
                if let Some(m) = min {
                    v["minimum"] = json!(m);
                }
                if let Some(m) = max {
                    v["maximum"] = json!(m);
                }
                v
            }
            Schema::Bool => json!({ "type": "boolean" }),
            Schema::Enum(values) => json!({ "type": "string", "enum": values }),
            // the least count is checked, not shown: a point reads as [x, y] in its description
            Schema::Arr { item, max, .. } => {
                let mut v = json!({ "type": "array", "items": item.to_json() });
                if let Some(m) = max {
                    v["maxItems"] = json!(m);
                }
                v
            }
            Schema::Obj(fields) => {
                let mut props = Map::new();
                let mut required = Vec::new();
                for (name, s) in fields {
                    props.insert((*name).to_string(), s.to_json());
                    if !s.is_optional() {
                        required.push(*name);
                    }
                }
                json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
            }
            Schema::Map => json!({ "type": "object" }),
            Schema::OneOf(options) => {
                json!({ "oneOf": options.iter().map(Schema::to_json).collect::<Vec<J>>() })
            }
            Schema::Opt(inner) | Schema::Shown(inner) => inner.to_json(),
            Schema::Desc(text, inner) => {
                let mut v = inner.to_json();
                v["description"] = json!(text);
                v
            }
        }
    }

    /// The schema of one argument of an object.
    pub(crate) fn field(&self, name: &str) -> Option<&Schema> {
        match self {
            Schema::Obj(fields) => fields.iter().find(|f| f.0 == name).map(|f| &f.1),
            _ => None,
        }
    }

    /// What a value of this shape is, in words, with its description (where units are stated).
    pub(crate) fn expects(&self) -> String {
        match self {
            Schema::Any => "any value".into(),
            Schema::Str | Schema::StrMax(_) => "a string".into(),
            Schema::Num | Schema::Geo => "a number".into(),
            Schema::Int { .. } => "a whole number".into(),
            Schema::Bool => "true or false".into(),
            Schema::Enum(values) => format!("one of {}", values.join(", ")),
            Schema::Arr { item, .. } => format!("a list, each item {}", item.expects()),
            Schema::Obj(fields) => {
                let names: Vec<&str> = fields.iter().map(|f| f.0).collect();
                format!("an object with {}", names.join(", "))
            }
            Schema::Map | Schema::Shown(_) => "an object".into(),
            Schema::OneOf(options) => options.iter().map(Schema::expects).collect::<Vec<_>>().join(", or "),
            Schema::Opt(inner) => inner.expects(),
            Schema::Desc(text, inner) => {
                // enough for the unit and an example, never a whole manual
                let short: String = text.chars().take(160).collect();
                format!("{} ({short})", inner.expects())
            }
        }
    }

    /// The smallest arguments of this shape, filled with example values: what an error shows.
    pub fn sample(&self, name: &str) -> J {
        match self {
            Schema::Obj(fields) => {
                J::Object(fields.iter().filter(|f| !f.1.is_optional()).map(|f| (f.0.to_string(), f.1.sample(f.0))).collect())
            }
            Schema::Opt(inner) | Schema::Shown(inner) | Schema::Desc(_, inner) => inner.sample(name),
            Schema::OneOf(options) => match (name, options.iter().find(|o| matches!(o, Schema::Obj(f) if f.iter().any(|f| f.0 == "refs")))) {
                ("target", Some(_)) => json!({"refs": ["wall:12"]}),
                _ => options.first().map_or(J::Null, |o| o.sample(name)),
            },
            Schema::Arr { item, min, .. } => {
                let one = match (name, &**item) {
                    ("items", Schema::Map) => json!({"a": [0, 0], "b": [4, 0]}),
                    ("a" | "b" | "at" | "point", _) => return json!([0, 0]),
                    _ => item.sample(name),
                };
                J::Array(vec![one; min.unwrap_or(1).max(1)])
            }
            Schema::Map => match name {
                "set" => json!({"height": 2.8}),
                _ => json!({}),
            },
            Schema::Enum(values) => json!(values.first()),
            Schema::Int { min, .. } => json!(min.unwrap_or(1).max(1)),
            Schema::Num | Schema::Geo => json!(1.0),
            Schema::Bool => json!(true),
            Schema::Any | Schema::Str | Schema::StrMax(_) => json!(match name {
                "cat" | "category" => "wall",
                "filter" => "door:*",
                "ref" | "refs" => "wall:12",
                "wall" => "wall:12",
                "level" => "Level 1",
                "title" => "What this changes",
                "why" => "Why",
                _ => name,
            }),
        }
    }

    /// The error text goes back to the model, so it names the exact field.
    pub fn validate(&self, v: &J) -> Result<(), String> {
        self.check(v, "args")
    }

    fn check(&self, v: &J, path: &str) -> Result<(), String> {
        let mismatch = |want: &str| Err(format!("{path}: expected {want}"));
        match self {
            Schema::Any => check_free(v, "", path, MAX_NUM),
            Schema::Str => check_str(v, path, MAX_STR_CHARS),
            Schema::StrMax(max) => check_str(v, path, *max),
            Schema::Num | Schema::Geo => match v.as_f64() {
                Some(n) if n.is_finite() && n.abs() > self.most().unwrap_or(MAX_NUM) as f64 => {
                    Err(format!("{path}: {} is out of range", short(n)))
                }
                Some(n) if n.is_finite() => Ok(()),
                _ => mismatch("number"),
            },
            Schema::Int { min, max } => {
                let Some(n) = v.as_i64() else {
                    return mismatch("integer");
                };
                if min.map_or(false, |m| n < m) || max.map_or(false, |m| n > m) {
                    return Err(format!("{path}: {n} is out of range"));
                }
                Ok(())
            }
            Schema::Bool => {
                if v.is_boolean() {
                    Ok(())
                } else {
                    mismatch("boolean")
                }
            }
            // a whole number names its text: scale 100 is the value "100"
            Schema::Enum(values) => match v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())) {
                Some(s) if values.iter().any(|x| *x == s) => Ok(()),
                _ => Err(format!("{path}: expected one of {}", values.join(", "))),
            },
            Schema::Arr { item, min, max } => {
                let Some(items) = v.as_array() else {
                    return mismatch("array");
                };
                if let Some(n) = min.filter(|n| items.len() < *n) {
                    return Err(format!("{path}: at least {n} items, got {}", items.len()));
                }
                let m = max.unwrap_or(MAX_ITEMS);
                if items.len() > m {
                    return Err(format!("{path}: at most {m} items, got {}", items.len()));
                }
                for (i, x) in items.iter().enumerate() {
                    let item = if i >= 2 && **item == Schema::Geo { &Schema::Num } else { &**item };
                    item.check(x, &format!("{path}[{i}]"))?;
                }
                Ok(())
            }
            Schema::Obj(fields) => {
                let Some(o) = v.as_object() else {
                    return mismatch("object");
                };
                for k in o.keys() {
                    if !fields.iter().any(|(name, _)| name == k) {
                        // the name is the caller's text: bounded, no control characters
                        let shown: String = k
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(MAX_FIELD_NAME_SHOWN)
                            .collect();
                        let names: Vec<&str> = fields.iter().map(|(n, _)| *n).collect();
                        return Err(format!("{path}: unknown field {shown}{}", closest_hint(k, &names)));
                    }
                }
                for (name, s) in fields {
                    let sub = format!("{path}.{name}");
                    match o.get(*name) {
                        // Models often spell an absent optional field as null.
                        None | Some(J::Null) if s.is_optional() => {}
                        None => return Err(format!("{sub}: required")),
                        Some(x) => s.check(x, &sub)?,
                    }
                }
                Ok(())
            }
            Schema::Shown(_) if v.is_object() => check_free(v, "", path, MAX_NUM),
            Schema::Shown(_) => mismatch("object"),
            Schema::Map => match v.as_object() {
                Some(o) if o.len() > MAX_MAP_KEYS => Err(format!(
                    "{path}: at most {MAX_MAP_KEYS} fields, got {}",
                    o.len()
                )),
                Some(_) => check_free(v, "", path, MAX_NUM),
                None => mismatch("object"),
            },
            Schema::OneOf(options) => {
                let results: Vec<Result<(), String>> =
                    options.iter().map(|o| o.check(v, path)).collect();
                match results.iter().filter(|r| r.is_ok()).count() {
                    1 => Ok(()),
                    0 => {
                        let why: Vec<String> =
                            results.into_iter().filter_map(Result::err).collect();
                        Err(format!(
                            "{path}: matches no allowed form ({})",
                            why.join("; ")
                        ))
                    }
                    _ => Err(format!("{path}: matches several forms, use exactly one")),
                }
            }
            Schema::Opt(inner) | Schema::Desc(_, inner) => inner.check(v, path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Schema {
        obj(vec![
            ("name", str_()),
            ("limit", opt(int_range(1, 200))),
            ("mode", enum_(&["a", "b"])),
            ("items", opt(arr_max(num(), 2))),
            ("set", opt(map())),
        ])
    }

    #[test]
    fn accepts_valid_and_null_optional() {
        let s = sample();
        assert_eq!(s.validate(&json!({ "name": "x", "mode": "a" })), Ok(()));
        assert_eq!(s.validate(&json!({ "name": "x", "mode": "b", "limit": 200, "items": [1, 2.5], "set": { "any": 1 } })), Ok(()));
        assert_eq!(
            s.validate(&json!({ "name": "x", "mode": "a", "limit": null })),
            Ok(())
        );
    }

    #[test]
    fn an_unknown_field_name_is_echoed_short_and_clean() {
        let mut m = Map::new();
        m.insert(format!("bad\n{}", "k".repeat(100_000)), json!(1));
        let err = sample().validate(&J::Object(m)).unwrap_err();
        assert!(err.len() < 200, "{} bytes", err.len());
        assert!(!err.contains('\n'));
    }

    #[test]
    fn a_whole_number_passes_for_its_text_in_an_enum() {
        let s = obj(vec![("scale", enum_(&["50", "100"]))]);
        assert_eq!(s.validate(&json!({ "scale": 100 })), Ok(()));
        assert_eq!(s.validate(&json!({ "scale": "100" })), Ok(()));
        for bad in [json!(150), json!(100.5), json!(true)] {
            assert_eq!(s.validate(&json!({ "scale": bad })).unwrap_err(), "args.scale: expected one of 50, 100");
        }
    }

    #[test]
    fn free_content_refuses_a_size_or_count_past_its_range_and_names_the_range() {
        let s = obj(vec![("x", opt(num())), ("e", opt(map())), ("any", opt(any()))]);
        let err = |v: J| s.validate(&v).unwrap_err();
        assert!(err(json!({ "x": 1e12 })).ends_with("is out of range"));
        let e = err(json!({ "e": { "items": [{ "kind": "wall", "a": [0, 0], "b": [1e12, 0] }] } }));
        assert_eq!(e, "args.e.items[0].b[0]: 1000000000000 is out of range; use -10000000 to 10000000");
        let e = err(json!({ "any": [{ "post_count": 1_000_000 }] }));
        assert_eq!(e, "args.any[0].post_count: 1000000 is out of range; use 0 to 10000");
        // a map easting, a modulus in Pa and a big count within the bound are honest values
        let ok = json!({ "x": 5_400_000.5, "e": { "modulus": 2.1e11, "rows": 1000, "at": [4e6, 5e6] } });
        assert_eq!(s.validate(&ok), Ok(()));
    }

    /// EPSG:4647 and the Gauss-Krueger zones put the zone number in front of the easting.
    #[test]
    fn map_coordinates_take_a_zone_in_front_and_model_coordinates_do_not() {
        let s = obj(vec![("e", opt(geo())), ("pts", opt(arr(arr_max(geo(), 3)))), ("x", opt(num())), ("spec", opt(map()))]);
        for e in [32_691_000.0, 38_500_000.0] {
            assert_eq!(s.validate(&json!({ "e": e, "pts": [[e, 5_335_000.0, 520.0]] })), Ok(()));
            assert_eq!(s.validate(&json!({ "spec": { "site": { "terrain": { "points": [[e, 5_335_000.0, 520.0]] } } } })), Ok(()));
            assert!(s.validate(&json!({ "x": e })).unwrap_err().ends_with("is out of range"));
            assert!(s.validate(&json!({ "pts": [[0.0, 0.0, e]] })).unwrap_err().starts_with("args.pts[0][2]: "));
            assert!(s.validate(&json!({ "spec": { "points": [[e, 0.0]] } })).is_err());
            assert!(s.validate(&json!({ "spec": { "terrain": { "points": [[0.0, 0.0, e]] } } })).is_err());
            assert!(s.validate(&json!({ "spec": { "terrain": { "z": e } } })).is_err());
        }
        assert!(s.validate(&json!({ "e": 1.1e8 })).is_err());
    }

    #[test]
    fn errors_name_the_field() {
        let s = sample();
        let err = |v: J| s.validate(&v).unwrap_err();
        assert_eq!(err(json!({ "mode": "a" })), "args.name: required");
        assert_eq!(
            err(json!({ "name": null, "mode": "a" })),
            "args.name: expected string"
        );
        assert_eq!(
            err(json!({ "name": 1, "mode": "a" })),
            "args.name: expected string"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "z" })),
            "args.mode: expected one of a, b"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "a", "limit": 0 })),
            "args.limit: 0 is out of range"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "a", "limit": 1.5 })),
            "args.limit: expected integer"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "a", "items": [1, 2, 3] })),
            "args.items: at most 2 items, got 3"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "a", "items": ["q"] })),
            "args.items[0]: expected number"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "a", "extra": 1 })),
            "args: unknown field extra; valid: name, limit, mode, items, set"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "a", "limt": 5 })),
            "args: unknown field limt; did you mean limit"
        );
        assert_eq!(
            err(json!({ "name": "x", "mode": "a", "Items": [] })),
            "args: unknown field Items; did you mean items"
        );
        assert_eq!(err(json!("nope")), "args: expected object");
    }

    #[test]
    fn one_of_requires_exactly_one() {
        let s = one_of(vec![
            obj(vec![("a", str_())]),
            obj(vec![("b", str_())]),
            int(),
        ]);
        assert_eq!(s.validate(&json!({ "a": "x" })), Ok(()));
        assert_eq!(s.validate(&json!(5)), Ok(()));
        assert!(s
            .validate(&json!({ "a": "x", "b": "y" }))
            .unwrap_err()
            .contains("no allowed form"));
        let both = one_of(vec![int(), num()]);
        assert!(both.validate(&json!(5)).unwrap_err().contains("several"));
    }

    #[test]
    fn sizes_are_bounded_even_without_an_explicit_limit() {
        assert_eq!(str_max(3).validate(&json!("\u{044f}\u{0433}\u{0434}")), Ok(()));
        assert_eq!(
            str_max(3).validate(&json!("\u{044f}\u{0433}\u{043e}\u{0434}")).unwrap_err(),
            "args: at most 3 characters"
        );
        assert_eq!(str_max(3).to_json()["maxLength"], 3);
        assert!(str_()
            .validate(&json!("x".repeat(MAX_STR_CHARS + 1)))
            .is_err());
        assert!(arr(int())
            .validate(&J::Array(vec![json!(1); MAX_ITEMS + 1]))
            .is_err());
        assert_eq!(
            arr(int()).validate(&J::Array(vec![json!(1); MAX_ITEMS])),
            Ok(())
        );
        let big: Map<String, J> = (0..=MAX_MAP_KEYS)
            .map(|i| (i.to_string(), json!(1)))
            .collect();
        assert!(map().validate(&J::Object(big)).is_err());
    }

    #[test]
    fn json_schema_shape() {
        let v = sample().to_json();
        assert_eq!(v["type"], "object");
        assert_eq!(v["additionalProperties"], false);
        assert_eq!(v["required"], json!(["name", "mode"]));
        assert_eq!(v["properties"]["limit"]["maximum"], 200);
        assert_eq!(v["properties"]["items"]["maxItems"], 2);
        assert_eq!(desc("d", opt(str_())).to_json()["description"], "d");
        assert!(
            obj(vec![("x", desc("d", opt(str_())))]).to_json()["required"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
