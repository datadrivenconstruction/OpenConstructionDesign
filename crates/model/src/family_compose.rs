// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Prepares a `define_family` JSON before it is stored, so a model needs one call: `parts` expand
//! from the library (`family_parts`), a `sizes` table becomes the types, trivial slips are
//! repaired (units, missing defaults, type names, letter case of names, a connector pointing
//! into its body) and every remaining problem is listed at once with its path and a fix.
//!
//! ```json
//! {"name": "Spool", "unit": "mm", "category": "pipe_fitting",
//!  "params": [{"name": "DN", "type": "length"}, {"name": "L", "type": "length"}],
//!  "sizes": {"params": ["DN", "L"], "rows": {"DN50": [50, 300], "DN80": [80, 400]}},
//!  "parts": [{"use": "pipe_stub", "name": "Run", "axis": "x", "od": "DN * 1.2", "length": "L"}]}
//! ```
//! Nested definitions in `"families"` are repaired the same way, before their parent; one without
//! a `"unit"` of its own reads bare numbers in the parent's unit. Problems inside one point to
//! `/families/<i>/...`.

use std::collections::HashMap;
use std::fmt;

use ddc_geom::component::define::{self, Rejection};
use ddc_geom::component::expr;
use ddc_geom::component::{name, Category, Hosting, Kind};
use serde_json::{json, Map, Value as J};

use crate::family_def_from_json;
use crate::family_parts;
use crate::family_tables;

/// What is still wrong, where (a JSON pointer into the definition as sent) and how to fix it.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub path: String,
    pub code: String,
    pub msg: String,
    pub fix: Option<String>,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} [{}]: {}", if self.path.is_empty() { "/" } else { self.path.as_str() }, self.code, self.msg)?;
        if let Some(x) = &self.fix {
            write!(f, "; fix: {x}")?;
        }
        Ok(())
    }
}

/// The definition to store (parts expanded, sizes as types, repairs made), what was repaired and
/// what is still wrong.
#[derive(Clone, Debug, Default)]
pub struct Prepared {
    pub def: J,
    pub repairs: Vec<String>,
    pub problems: Vec<Problem>,
    /// Sizes given by name, `(path, formula)`: each must stay above zero.
    sizes: Vec<(String, String)>,
}

impl Prepared {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }

    /// Every problem on its own line, for the model to fix in one call.
    pub fn problems_text(&self) -> String {
        let mut s = format!(
            "family refused: {} problem{}; fix them together in one call:",
            self.problems.len(),
            if self.problems.len() == 1 { "" } else { "s" }
        );
        // a space before each line break: a reply folded onto one line still reads
        for (k, p) in self.problems.iter().take(MAX_LISTED).enumerate() {
            s.push_str(&format!(" \n{}. {p}", k + 1));
        }
        if self.problems.len() > MAX_LISTED {
            s.push_str(&format!(" \nand {} more of the same kinds", self.problems.len() - MAX_LISTED));
        }
        if !self.repairs.is_empty() {
            s.push_str(" \nrepaired already: ");
            s.push_str(&self.repairs.join("; "));
        }
        s
    }
}

/// Problems written out in one answer; the rest are counted.
pub const MAX_LISTED: usize = 30;

/// Rounds of the check: each one finds one problem and sets its item aside.
pub const MAX_ROUNDS: usize = 40;

const LIST_KEYS: [&str; 20] = [
    "params", "refs", "constraints", "forms", "types", "tests", "connectors", "symbols", "lookup", "nests", "families",
    "tables", "groups", "joints", "mates", "tolerances", "stacks", "surfaces", "datums", "frames",
];

pub(crate) fn problem(p: &mut Prepared, path: impl Into<String>, code: &str, msg: impl Into<String>, fix: Option<String>) {
    let x = Problem { path: path.into(), code: code.into(), msg: msg.into(), fix };
    if !p.problems.iter().any(|q| q.path == x.path && q.code == x.code && q.msg == x.msg) {
        p.problems.push(x);
    }
}

/// Canonical unit for a name a model may write.
pub fn unit_alias(u: &str) -> Option<&'static str> {
    Some(match u.trim().to_lowercase().as_str() {
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => "mm",
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => "cm",
        "m" | "meter" | "meters" | "metre" | "metres" => "m",
        "in" | "inch" | "inches" | "\"" => "in",
        "ft" | "foot" | "feet" | "'" => "ft",
        "deg" | "degree" | "degrees" | "°" => "deg",
        "rad" | "radian" | "radians" => "rad",
        "mm2" => "mm2",
        "m2" => "m2",
        "mm3" => "mm3",
        "m3" => "m3",
        _ => return None,
    })
}

/// SI factor and dimension (`l` length, `a` angle, `2` area, `3` volume) of a canonical unit.
pub(crate) fn factor(u: &str) -> Option<(f64, char)> {
    Some(match u {
        "mm" => (1e-3, 'l'),
        "cm" => (1e-2, 'l'),
        "m" => (1.0, 'l'),
        "in" => (0.0254, 'l'),
        "ft" => (0.3048, 'l'),
        "deg" => (std::f64::consts::PI / 180.0, 'a'),
        "rad" => (1.0, 'a'),
        "mm2" => (1e-6, '2'),
        "m2" => (1.0, '2'),
        "mm3" => (1e-9, '3'),
        "m3" => (1.0, '3'),
        _ => return None,
    })
}

fn dim_of(kind: Kind) -> Option<char> {
    match kind {
        Kind::Length => Some('l'),
        Kind::Angle => Some('a'),
        Kind::Area => Some('2'),
        Kind::Volume => Some('3'),
        _ => None,
    }
}

/// A quantity written as text: `"1600mm"`, `"1.6 m"`, `"90°"`, `"12"`.
pub fn qty(s: &str) -> Option<(f64, Option<&'static str>)> {
    let t = s.trim();
    let end = t
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .map_or(t.len(), |(i, _)| i);
    // `e` may only be an exponent: "1e3"; a trailing "e" belongs to no unit we know
    let v: f64 = t[..end].parse().ok()?;
    let rest = t[end..].trim();
    if rest.is_empty() {
        return Some((v, None));
    }
    Some((v, Some(unit_alias(rest)?)))
}

fn convert(v: f64, from: &str, to: &str) -> Option<f64> {
    let (a, da) = factor(from)?;
    let (b, db) = factor(to)?;
    (da == db).then(|| round9(v * a / b))
}

fn round9(v: f64) -> f64 {
    (v * 1e9).round() / 1e9
}

fn num(v: f64) -> J {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

fn kind_alias(t: &str) -> Option<&'static str> {
    Some(match t.trim().to_lowercase().replace([' ', '-', '/'], "_").as_str() {
        "len" | "distance" | "dimension" | "size" | "diameter" | "radius" | "thickness" | "width" | "height" | "depth" => "length",
        "float" | "double" | "real" | "decimal" | "ratio" | "factor" | "numeric" | "num" => "number",
        "integer" | "count" | "int" | "whole" => "int",
        "boolean" | "yes_no" | "yesno" | "switch" | "flag" | "bool" => "bool",
        "string" | "str" | "label" => "text",
        "degrees" | "rotation" => "angle",
        "mat" | "finish" => "material",
        _ => return None,
    })
}

/// Kind a parameter item names, by its word or a synonym.
pub(crate) fn kind_of(q: &J) -> Option<Kind> {
    let t = q.get("type").or_else(|| q.get("kind"))?.as_str()?;
    Kind::parse(t).or_else(|| kind_alias(t).and_then(Kind::parse))
}

/// A category in any letter case, with spaces or hyphens, run together or in the plural.
fn category_spelled(c: &str) -> Option<&'static str> {
    let low = c.trim().to_lowercase().replace([' ', '-'], "_");
    let bare = |s: &str| s.replace('_', "");
    let same = |w: &str| Category::ALL.into_iter().map(Category::name).find(|n| bare(n) == bare(w));
    same(&low).or_else(|| low.strip_suffix('s').and_then(same)).or_else(|| category_alias(&low))
}

fn host_spelled(h: &str) -> Option<&'static str> {
    let low = h.trim().to_lowercase().replace([' ', '-'], "_");
    Some(match low.as_str() {
        "" | "free" | "standalone" | "freestanding" | "free_standing" | "floor_standing" => "none",
        "slab" | "roof" | "roofs" | "roof_hosted" | "roof_mounted" | "roof_based" => "floor",
        _ => {
            let w = ["_hosted", "_mounted", "_based"].into_iter().find_map(|s| low.strip_suffix(s)).unwrap_or(&low);
            Hosting::parse(w).or_else(|| w.strip_suffix('s').and_then(Hosting::parse))?.name()
        }
    })
}

fn category_alias(low: &str) -> Option<&'static str> {
    Some(match low {
        "pipe_accessory" | "pipe_accessories" | "pipe_fittings" | "fitting" | "valve" | "valves" | "pipe" => "pipe_fitting",
        "duct_accessory" | "duct_fittings" | "duct" | "damper" => "duct_fitting",
        "mechanical_equipment" | "mechanical" | "machine" | "pump" | "tank" => "equipment",
        "furnishing" | "chair" | "table" => "furniture",
        "cabinet" | "cabinets" | "millwork" | "joinery" => "casework",
        "sanitary" | "plumbing_fixture" | "plumbing_fixtures" => "plumbing",
        "light" | "lighting_fixture" | "lighting_fixtures" | "luminaire" => "lighting",
        "electrical_equipment" | "electrical_fixture" | "electrical_fixtures" | "panel" => "electrical",
        "structure" | "structural_framing" | "steel" | "column" | "beam" => "structural",
        "air_terminals" | "diffuser" | "grille" => "air_terminal",
        "doors" => "door",
        "windows" => "window",
        "stair" => "stairs",
        "plant" | "plants" | "tree" => "planting",
        "proxy" | "other" | "misc" | "specialty_equipment" => "generic",
        _ => return None,
    })
}

/// Names a slip of letter case or a typo most likely means: same name ignoring case first, then
/// the nearest by edit distance (at most 2).
pub(crate) fn nearest<'a>(name: &str, known: &'a [String]) -> Option<&'a String> {
    let low = name.to_lowercase();
    if let Some(k) = known.iter().find(|k| k.to_lowercase() == low) {
        return Some(k);
    }
    known
        .iter()
        .map(|k| (lev(&low, &k.to_lowercase()), k))
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

fn lev(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != b[j])).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

fn list_mut<'a>(o: &'a mut Map<String, J>, k: &str) -> Option<&'a mut Vec<J>> {
    o.get_mut(k).and_then(|v| v.as_array_mut())
}

fn param_names(o: &Map<String, J>) -> Vec<String> {
    o.get("params")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|p| p["name"].as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Length unit the definition declares for bare numbers (`"unit": "mm"`). Without one no unit
/// is guessed: a missing unit stays a problem.
fn family_unit(o: &mut Map<String, J>, p: &mut Prepared) -> Option<String> {
    let u = o.remove("unit")?;
    match u.as_str().and_then(unit_alias).filter(|u| factor(u).is_some_and(|f| f.1 == 'l')) {
        Some(u) => Some(u.to_string()),
        None => {
            problem(p, "/unit", "unit", format!("unit {u} is not a length unit"), Some("mm, cm, m, in or ft".into()));
            None
        }
    }
}

const NO_UNIT_FIX: &str = "write it with its unit (\"500mm\") or declare \"unit\": \"mm\" for the whole family";

fn repair_header(o: &mut Map<String, J>, p: &mut Prepared) {
    if let Some(c) = o.get("category").and_then(|c| c.as_str()).map(str::to_string) {
        if Category::parse(&c).is_none() {
            match category_spelled(&c) {
                Some(n) => {
                    o.insert("category".into(), json!(n));
                    p.repairs.push(format!("category {c} read as {n}"));
                }
                None => {
                    let all: Vec<&str> = Category::ALL.into_iter().map(Category::name).collect();
                    problem(p, "/category", "schema", format!("unknown category {c}"), Some(all.join(", ")))
                }
            }
        }
    }
    if let Some(h) = o.get("host").and_then(|c| c.as_str()).map(str::to_string) {
        if Hosting::parse(&h).is_none() {
            match host_spelled(&h) {
                Some(n) => {
                    o.insert("host".into(), json!(n));
                    p.repairs.push(format!("host {h} read as {n}"));
                }
                None => problem(p, "/host", "schema", format!("unknown host {h}"), Some("none, wall, floor, ceiling or face; a door or a window says so in `category` and stands on host wall".into())),
            }
        }
    }
}

/// Parameters: type and unit names, defaults and limits written with units, `instance`, `value`.
fn repair_params(o: &mut Map<String, J>, unit: Option<&str>, p: &mut Prepared) {
    let Some(params) = list_mut(o, "params") else { return };
    let mut notes: Vec<String> = vec![];
    for (i, q) in params.iter_mut().enumerate() {
        let Some(m) = q.as_object_mut() else { continue };
        let name = m.get("name").and_then(|n| n.as_str()).unwrap_or("?").to_string();
        let path = format!("/params/{i}");
        if !m.contains_key("type") {
            if let Some(k) = m.remove("kind") {
                m.insert("type".into(), k);
            }
        }
        if !m.contains_key("default") {
            if let Some(v) = m.remove("value") {
                m.insert("default".into(), v);
            }
        }
        if !m.contains_key("formula") {
            if let Some(v) = m.remove("expression").or_else(|| m.remove("expr")) {
                m.insert("formula".into(), v);
            }
        }
        if let Some(b) = m.get("instance").and_then(|b| b.as_bool()) {
            m.remove("instance");
            m.insert("scope".into(), json!(if b { "instance" } else { "type" }));
        }
        // the host wall sets it per instance
        if name == ddc_geom::component::HOST_THICKNESS && m.get("scope").and_then(|s| s.as_str()) != Some("instance") {
            m.insert("scope".into(), json!("instance"));
            notes.push(format!("{name} is set by the host wall: scope instance"));
        }
        let given_unit = m.get("unit").and_then(|u| u.as_str()).map(str::to_string);
        if let Some(u) = &given_unit {
            match unit_alias(u) {
                Some(c) if c != u.as_str() => {
                    m.insert("unit".into(), json!(c));
                }
                Some(_) => {}
                None => problem(p, format!("{path}/unit"), "unit", format!("parameter {name}: unknown unit {u}"), Some("mm, cm, m, in, ft, deg, m2 or m3".into())),
            }
        }
        // the type: as written, a synonym, or what the default and unit show
        let t = m.get("type").and_then(|t| t.as_str()).map(str::to_string);
        let kind = match t.as_deref() {
            Some(t) if Kind::parse(t).is_some() => Kind::parse(t),
            Some(t) => match kind_alias(t) {
                Some(k) => {
                    notes.push(format!("{name} type {t} -> {k}"));
                    m.insert("type".into(), json!(k));
                    Kind::parse(k)
                }
                None => {
                    problem(p, format!("{path}/type"), "schema", format!("parameter {name}: unknown type {t}"), Some("length, angle, area, volume, number, int, bool, material, text".into()));
                    None
                }
            },
            None if m.contains_key("formula") && m.get("unit").is_none() => {
                problem(p, format!("{path}/type"), "schema", format!("parameter {name} has no type"), Some("add \"type\": \"length\" (or number, int, angle ...)".into()));
                None
            }
            None => {
                let k = infer_kind(m);
                notes.push(format!("{name} type {k} (inferred)"));
                m.insert("type".into(), json!(k));
                Kind::parse(k)
            }
        };
        let Some(kind) = kind else { continue };
        if kind == Kind::Bool {
            if let Some(J::String(s)) = m.get("default").cloned() {
                let b = matches!(s.trim().to_lowercase().as_str(), "true" | "yes" | "on" | "1");
                m.insert("default".into(), json!(b));
            }
            continue;
        }
        if kind.is_text() {
            continue;
        }
        let dim = dim_of(kind);
        // unit of the default as written ("1600mm"), if any
        let mut seen_unit: Option<&'static str> = None;
        for key in ["default", "min", "max"] {
            if let Some(J::String(s)) = m.get(key).cloned() {
                if let Some((v, u)) = qty(&s) {
                    if seen_unit.is_none() {
                        seen_unit = u;
                    }
                    let to = m.get("unit").and_then(|u| u.as_str()).and_then(unit_alias).or(u);
                    let v = match (u, to) {
                        (Some(f), Some(t)) => convert(v, f, t),
                        _ => Some(v),
                    };
                    match v {
                        Some(v) => {
                            m.insert(key.into(), num(v));
                        }
                        None => problem(p, format!("{path}/{key}"), "unit", format!("parameter {name}: {s} does not match its unit"), None),
                    }
                }
            }
        }
        // a formula carries its units in its terms; only a written value needs one
        let formula = m.get("formula").and_then(|f| f.as_str()).is_some_and(|f| !f.trim().is_empty());
        if let (Some(d), false) = (dim, formula) {
            if m.get("unit").and_then(|u| u.as_str()).map_or(true, str::is_empty) {
                let u = match (seen_unit.filter(|u| factor(u).is_some_and(|f| f.1 == d)), unit) {
                    (Some(u), _) => u.to_string(),
                    (None, Some(unit)) => match d {
                        'l' => unit.to_string(),
                        'a' => "deg".to_string(),
                        '2' => if unit == "m" { "m2".into() } else { "mm2".into() },
                        _ => if unit == "m" { "m3".into() } else { "mm3".into() },
                    },
                    (None, None) => {
                        problem(p, path.clone(), "unit", format!("parameter {name} is a {}: give its unit", kind.name()), Some(NO_UNIT_FIX.into()));
                        continue;
                    }
                };
                notes.push(format!("{name} unit {u}"));
                m.insert("unit".into(), json!(u));
            }
        }
    }
    if !notes.is_empty() {
        p.repairs.push(format!("parameters: {}", notes.join(", ")));
    }
}

fn infer_kind(m: &Map<String, J>) -> &'static str {
    let unit = m.get("unit").and_then(|u| u.as_str()).and_then(unit_alias);
    let from_default = match m.get("default") {
        Some(J::Bool(_)) => Some("bool"),
        Some(J::String(s)) => match qty(s) {
            Some((_, Some(u))) => factor(u).map(|f| match f.1 {
                'l' => "length",
                'a' => "angle",
                '2' => "area",
                _ => "volume",
            }),
            Some((_, None)) => Some("number"),
            None => Some("text"),
        },
        _ => None,
    };
    match (unit.and_then(factor).map(|f| f.1), from_default) {
        (Some('l'), _) => "length",
        (Some('a'), _) => "angle",
        (Some('2'), _) => "area",
        (Some('3'), _) => "volume",
        (_, Some(k)) => k,
        _ => match m.get("default") {
            Some(J::Number(n)) if n.is_u64() || n.is_i64() => "int",
            _ => "number",
        },
    }
}

/// `sizes` -> `types`: `{"params": [...], "rows": {"Name": [v, ...]}}` or rows `[["Name", v, ...]]`.
fn sizes_to_types(o: &mut Map<String, J>, p: &mut Prepared) {
    let Some(sz) = o.remove("sizes") else { return };
    let known = param_names(o);
    let Some(s) = sz.as_object() else {
        problem(p, "/sizes", "schema", "sizes is {params: [names], rows: {type: [values]}}", None);
        return;
    };
    let cols = s.get("params").or_else(|| s.get("columns")).and_then(|c| c.as_array()).cloned().unwrap_or_default();
    if cols.is_empty() {
        problem(p, "/sizes/params", "schema", "sizes needs params: the parameter of each column", None);
        return;
    }
    let mut names: Vec<String> = vec![];
    for (k, c) in cols.iter().enumerate() {
        let n = c.as_str().unwrap_or_default();
        if known.iter().any(|x| x == n) {
            names.push(n.to_string());
            continue;
        }
        match nearest(n, &known).filter(|x| x.to_lowercase() == n.to_lowercase()) {
            Some(x) => {
                p.repairs.push(format!("sizes column {n} -> {x}"));
                names.push(x.clone());
            }
            None => {
                let fix = nearest(n, &known).map(|x| format!("did you mean {x}?")).or(Some(format!("declare parameter {n} in params")));
                problem(p, format!("/sizes/params/{k}"), "unknown", format!("sizes column {n} is no parameter"), fix);
                names.push(n.to_string());
            }
        }
    }
    let rows: Vec<(String, Vec<J>)> = match s.get("rows") {
        Some(J::Object(r)) => r.iter().map(|(k, v)| (k.clone(), v.as_array().cloned().unwrap_or_default())).collect(),
        Some(J::Array(r)) => r
            .iter()
            .map(|row| {
                let a = row.as_array().cloned().unwrap_or_default();
                let name = a.first().map(|n| n.as_str().map_or_else(|| n.to_string(), str::to_string)).unwrap_or_default();
                (name, a.into_iter().skip(1).collect())
            })
            .collect(),
        _ => {
            problem(p, "/sizes/rows", "schema", "sizes needs rows: {type name: [one value per column]}", None);
            return;
        }
    };
    let mut types = o.get("types").and_then(|t| t.as_array()).cloned().unwrap_or_default();
    let n0 = types.len();
    for (name, vals) in rows {
        if vals.len() != names.len() {
            problem(
                p,
                format!("/sizes/rows/{name}"),
                "schema",
                format!("row {name} has {} values for {} columns", vals.len(), names.len()),
                Some(format!("one value per column: {}", names.join(", "))),
            );
            continue;
        }
        let values: Map<String, J> = names.iter().cloned().zip(vals).collect();
        types.push(json!({"name": name, "values": values}));
    }
    p.repairs.push(format!("sizes: {} types", types.len() - n0));
    o.insert("types".into(), J::Array(types));
}

/// Which `parts` entry made a form or connector, by its index in the prepared definition.
#[derive(Default)]
struct Origins {
    forms: Vec<Option<usize>>,
    connectors: Vec<Option<usize>>,
    uses: Vec<String>,
}

fn expand_parts(o: &mut Map<String, J>, unit: Option<&str>, p: &mut Prepared) -> Origins {
    let mut org = Origins::default();
    let n_forms = o.get("forms").and_then(|f| f.as_array()).map_or(0, |a| a.len());
    let n_conn = o.get("connectors").and_then(|f| f.as_array()).map_or(0, |a| a.len());
    org.forms = vec![None; n_forms];
    org.connectors = vec![None; n_conn];
    let Some(parts) = o.remove("parts") else { return org };
    let Some(parts) = parts.as_array() else {
        problem(p, "/parts", "schema", "parts is a list of {use, name, ...}", None);
        return org;
    };
    let mut forms = o.get("forms").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    let mut conns = o.get("connectors").and_then(|f| f.as_array()).cloned().unwrap_or_default();
    // a group may name a part: its forms go into the group
    let mut made: Vec<(String, Vec<J>)> = vec![];
    for (i, e) in parts.iter().enumerate() {
        let used = e.get("use").or_else(|| e.get("part")).and_then(|u| u.as_str()).unwrap_or_default().to_string();
        org.uses.push(used.clone());
        match family_parts::expand(e, unit) {
            Ok(x) => {
                for (a, b) in x.renamed {
                    p.repairs.push(format!("part {i} argument {a} read as {b}"));
                }
                if let Some(n) = e.get("name").and_then(|n| n.as_str()) {
                    made.push((n.to_string(), x.forms.iter().map(|f| f["name"].clone()).collect()));
                }
                for f in x.forms {
                    forms.push(f);
                    org.forms.push(Some(i));
                }
                for c in x.connectors {
                    conns.push(c);
                    org.connectors.push(Some(i));
                }
            }
            Err(errs) => {
                let sig = family_parts::find(&used).and_then(|d| family_parts::index().into_iter().find(|l| l.starts_with(&format!("{}(", d.name))));
                for (arg, m) in errs {
                    let path = if arg.is_empty() { format!("/parts/{i}") } else { format!("/parts/{i}/{arg}") };
                    problem(p, path, "part", m, sig.clone());
                }
            }
        }
    }
    let in_groups = o.get_mut("groups").and_then(|g| g.as_array_mut()).into_iter().flatten().filter_map(|g| g.get_mut("parts"));
    // the host has one name, whatever it is
    let own = |n: &str| forms.iter().any(|f| f["name"].as_str() == Some(n)) || made.iter().any(|m| m.0 == n);
    let hosts: Vec<&str> = ["wall", "floor", "slab", "ceiling", "roof"].into_iter().filter(|n| !own(n)).collect();
    for c in forms.iter_mut().filter_map(|f| f.get_mut("cuts")) {
        let all: Vec<&mut J> = match c {
            J::Array(a) => a.iter_mut().collect(),
            c => vec![c],
        };
        all.into_iter().filter(|x| x.as_str().is_some_and(|s| hosts.contains(&s))).for_each(|x| *x = J::from("host"));
    }
    let in_cuts = forms.iter_mut().filter_map(|f| f.get_mut("cuts"));
    for l in in_groups.chain(in_cuts) {
        let Some(a) = l.as_array_mut() else { continue };
        *a = std::mem::take(a)
            .into_iter()
            .flat_map(|p| match made.iter().find(|m| p.as_str() == Some(&m.0)) {
                Some(m) => m.1.clone(),
                None => vec![p],
            })
            .collect();
    }
    o.insert("forms".into(), J::Array(forms));
    if !conns.is_empty() {
        o.insert("connectors".into(), J::Array(conns));
    }
    org
}

/// Type and test values: units converted to the parameter's, names in the right case.
fn repair_values(o: &mut Map<String, J>, p: &mut Prepared) {
    let params: Vec<(String, Option<Kind>, Option<&'static str>)> = o
        .get("params")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|q| {
                    let n = q["name"].as_str()?.to_string();
                    let k = q["type"].as_str().and_then(Kind::parse);
                    let u = q["unit"].as_str().and_then(unit_alias);
                    Some((n, k, u))
                })
                .collect()
        })
        .unwrap_or_default();
    let known: Vec<String> = params.iter().map(|x| x.0.clone()).collect();
    let (mut conv, mut renamed) = (0usize, vec![]);
    let mut fix = |vals: &mut Map<String, J>, path: &str, p: &mut Prepared| {
        let keys: Vec<String> = vals.keys().cloned().collect();
        for k in keys {
            let mut key = k.clone();
            if !known.contains(&k) {
                if let Some(x) = nearest(&k, &known).filter(|x| x.to_lowercase() == k.to_lowercase()) {
                    if let Some(v) = vals.remove(&k) {
                        vals.insert(x.clone(), v);
                        renamed.push(format!("{k} -> {x}"));
                        key = x.clone();
                    }
                }
            }
            let Some((_, Some(kind), unit)) = params.iter().find(|x| x.0 == key) else { continue };
            let Some(J::String(s)) = vals.get(&key).cloned() else { continue };
            if *kind == Kind::Bool {
                let b = matches!(s.trim().to_lowercase().as_str(), "true" | "yes" | "on" | "1");
                vals.insert(key, json!(b));
                continue;
            }
            if kind.is_text() {
                continue;
            }
            if let Some((v, u)) = qty(&s) {
                let v = match (u, unit) {
                    (Some(f), Some(t)) => convert(v, f, t),
                    _ => Some(v),
                };
                match v {
                    Some(v) => {
                        vals.insert(key, num(v));
                        conv += 1;
                    }
                    None => problem(p, format!("{path}/{key}"), "unit", format!("{s} does not match the unit of {key}"), None),
                }
            }
        }
    };
    if let Some(types) = list_mut(o, "types") {
        for (i, t) in types.iter_mut().enumerate() {
            if let Some(v) = t.get_mut("values").and_then(|v| v.as_object_mut()) {
                fix(v, &format!("/types/{i}/values"), p);
            }
        }
    }
    if let Some(tests) = list_mut(o, "tests") {
        for (i, t) in tests.iter_mut().enumerate() {
            if let Some(v) = t.as_object_mut() {
                fix(v, &format!("/tests/{i}"), p);
            }
        }
    }
    if conv > 0 {
        p.repairs.push(format!("{conv} values with units converted to their parameter's unit"));
    }
    if !renamed.is_empty() {
        p.repairs.push(format!("value names: {}", renamed.join(", ")));
    }
}

/// A parameter with neither default nor formula takes its value in the first type (or its lower limit).
fn fill_defaults(o: &mut Map<String, J>, p: &mut Prepared) {
    let first: Map<String, J> = o
        .get("types")
        .and_then(|t| t.as_array())
        .and_then(|t| t.first())
        .and_then(|t| t["values"].as_object())
        .cloned()
        .unwrap_or_default();
    let Some(params) = list_mut(o, "params") else { return };
    let mut filled = vec![];
    for q in params.iter_mut() {
        let Some(m) = q.as_object_mut() else { continue };
        let has = |k: &str| m.get(k).is_some_and(|v| !v.is_null());
        if has("default") || has("formula") {
            continue;
        }
        let name = m.get("name").and_then(|n| n.as_str()).unwrap_or_default().to_string();
        let v = first.get(&name).cloned().or_else(|| m.get("min").filter(|v| v.is_number()).cloned());
        if let Some(v) = v {
            m.insert("default".into(), v);
            filled.push(name);
        }
    }
    if !filled.is_empty() {
        p.repairs.push(format!("defaults from the first type: {}", filled.join(", ")));
    }
}

/// Bare non-zero numbers where a length (or angle) goes get the family unit (or `deg`).
/// A formula of a length (or angle) whose terms are added at the top: a term that is a bare number
/// is a length too, `W/2 - 45` -> `W/2 - 45mm`. Numbers in brackets, products and quotients are
/// left alone: `(N - 1) * Step` stays. `None` when nothing changes.
fn unit_terms(s: &str, u: &str) -> Option<String> {
    let mut terms: Vec<(Option<char>, String)> = vec![(None, String::new())];
    let mut depth = 0i32;
    for c in s.chars() {
        let last = terms.last().map(|t| t.1.trim_end().to_string()).unwrap_or_default();
        // a sign after an operand ends a term; one after an operator or a number's `e` does not
        let exponent = last.ends_with(['e', 'E']) && family_parts::bare_number(&last[..last.len() - 1]).is_some();
        let operand = last.ends_with(|x: char| x.is_alphanumeric() || x == '.' || x == ')');
        if depth == 0 && matches!(c, '+' | '-') && operand && !exponent {
            terms.push((Some(c), String::new()));
            continue;
        }
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        if let Some(t) = terms.last_mut() {
            t.1.push(c);
        }
    }
    let mut changed = false;
    let mut out = String::new();
    for (sign, t) in &terms {
        out.extend(sign);
        let bare = t.trim();
        if family_parts::bare_number(bare).is_some_and(|x| x != 0.0) && terms.len() > 1 {
            out.push_str(&t.replacen(bare, &format!("{bare}{u}"), 1));
            changed = true;
        } else {
            out.push_str(t);
        }
    }
    changed.then_some(out)
}

/// A parameter named like a part, or a connector named like one, would make two things of one
/// name: the parameter takes a suffix by its kind (`FinsCount`, `FrameMaterial`, `WidthSize`) in
/// every formula, pattern, size column and type, the connector becomes `<Name>Port`.
fn part_names(o: &mut Map<String, J>, p: &mut Prepared) {
    let forms: Vec<String> = ["forms", "parts"]
        .iter()
        .flat_map(|k| o.get(*k).and_then(J::as_array).into_iter().flatten())
        .filter_map(|f| f.get("name").and_then(J::as_str).map(str::to_string))
        .collect();
    let mut notes = vec![];
    let clash: Vec<(String, String)> = o
        .get("params")
        .and_then(J::as_array)
        .into_iter()
        .flatten()
        .filter_map(|q| {
            let n = q.get("name").and_then(J::as_str).filter(|n| forms.iter().any(|f| f == n))?;
            let suffix = match q.get("type").and_then(J::as_str).unwrap_or("") {
                "material" => "Material",
                "int" | "integer" | "count" => "Count",
                "length" => "Size",
                _ => "Value",
            };
            Some((n.to_string(), format!("{n}{suffix}")))
        })
        .collect();
    /// Renames the identifier `old` in formulas; names of parts and lists of parts stay.
    fn rename(v: &mut J, key: &str, old: &str, new: &str) {
        match v {
            J::String(s) if !matches!(key, "name" | "cuts" | "inside" | "parts" | "members" | "of" | "family") => {
                let mut out = String::new();
                let mut word = String::new();
                for c in s.chars().chain(std::iter::once('\0')) {
                    if name::continues(c) {
                        word.push(c);
                        continue;
                    }
                    out.push_str(if word == old { new } else { &word });
                    word.clear();
                    if c != '\0' {
                        out.push(c);
                    }
                }
                *s = out;
            }
            J::Array(a) => a.iter_mut().for_each(|x| rename(x, key, old, new)),
            J::Object(m) => {
                if key == "values" {
                    if let Some(x) = m.remove(old) {
                        m.insert(new.to_string(), x);
                    }
                }
                m.iter_mut().for_each(|(k, x)| rename(x, k, old, new));
            }
            _ => {}
        }
    }
    for (n, new) in &clash {
        for q in list_mut(o, "params").into_iter().flatten() {
            if q.get("name").and_then(J::as_str) == Some(n.as_str()) {
                q["name"] = J::String(new.clone());
            }
        }
        for (k, v) in o.iter_mut().filter(|(k, _)| !matches!(k.as_str(), "name" | "families")) {
            rename(v, k, n, new);
        }
        notes.push(format!("parameter {n} -> {new} (a part is named {n}): set it as {new}"));
    }
    for c in list_mut(o, "connectors").into_iter().flatten() {
        if let Some(n) = c.get("name").and_then(J::as_str).filter(|n| forms.iter().any(|f| f == n)).map(str::to_string) {
            c["name"] = J::String(format!("{n}Port"));
            notes.push(format!("connector {n} -> {n}Port"));
        }
    }
    if !notes.is_empty() {
        p.repairs.push(format!("names shared with a part: {}", notes.join(", ")));
    }
}

/// A `poly` of plain numbers loses points repeated in place, the closing one too: they mean the
/// same outline, and two points a micrometre apart can cross it.
fn tidy_outlines(o: &mut Map<String, J>, unit: Option<&str>, p: &mut Prepared) {
    // only a closed extrusion: a loft or an open sheet may repeat a point to match counts or close a run
    fn walk(v: &mut J, solid: bool, near: f64, dropped: &mut usize) {
        match v {
            J::Array(a) => a.iter_mut().for_each(|x| walk(x, solid, near, dropped)),
            J::Object(m) if m.get("open") != Some(&J::Bool(true)) => {
                for (k, x) in m.iter_mut() {
                    match x {
                        J::Array(points) if solid && k == "poly" => tidy(points, near, dropped),
                        x => walk(x, solid || k == "extrude", near, dropped),
                    }
                }
            }
            _ => {}
        }
    }
    fn tidy(points: &mut Vec<J>, near: f64, dropped: &mut usize) {
        let at = |q: &J| match q.as_array().map(Vec::as_slice) {
            Some([x, y]) => Some((x.as_f64()?, y.as_f64()?)),
            _ => None,
        };
        let Some(all) = points.iter().map(at).collect::<Option<Vec<_>>>() else { return };
        let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) <= near;
        let mut kept: Vec<usize> = vec![];
        for (i, q) in all.iter().enumerate() {
            if !kept.last().is_some_and(|&k| same(all[k], *q)) {
                kept.push(i);
            }
        }
        if kept.len() > 1 && same(all[kept[0]], all[kept[kept.len() - 1]]) {
            kept.pop();
        }
        // under three points there is no outline to guess: it is refused as written
        if kept.len() >= 3 && kept.len() < all.len() {
            *dropped += all.len() - kept.len();
            *points = kept.into_iter().map(|i| points[i].clone()).collect();
        }
    }
    let near = unit.and_then(factor).map_or(1e-6, |f| 1e-6 / f.0);
    let mut dropped = 0;
    if let Some(forms) = o.get_mut("forms") {
        walk(forms, false, near, &mut dropped);
    }
    if dropped > 0 {
        p.repairs.push(format!("{dropped} outline points repeated in place removed"));
    }
}

fn bare_numbers(o: &mut Map<String, J>, unit: Option<&str>, p: &mut Prepared) {
    /// Adds `u` to each bare non-zero number (`None`: only lists it).
    fn walk(v: &mut J, u: Option<&str>, path: String, out: &mut Vec<(String, String)>) {
        match v {
            J::Number(n) if n.as_f64().is_some_and(|x| x != 0.0) => {
                let s = n.to_string();
                if let Some(u) = u {
                    *v = J::String(format!("{s}{u}"));
                }
                out.push((path, s));
            }
            J::String(s) if family_parts::bare_number(s).is_some_and(|x| x != 0.0) => {
                let t = s.trim().to_string();
                if let Some(u) = u {
                    *s = format!("{t}{u}");
                }
                out.push((path, t));
            }
            J::String(s) if u.is_some() && unit_terms(s, u.unwrap_or_default()).is_some() => {
                let t = s.clone();
                *s = unit_terms(s, u.unwrap_or_default()).unwrap_or(t.clone());
                out.push((path, t));
            }
            J::Array(a) => a.iter_mut().enumerate().for_each(|(i, x)| walk(x, u, format!("{path}/{i}"), out)),
            J::Object(m) => m.iter_mut().for_each(|(k, x)| match (k.as_str(), x) {
                // a side count, the angle of an arc and the count of repeated points are no lengths
                ("ngon", J::Array(a)) => a.iter_mut().take(3).enumerate().for_each(|(i, y)| walk(y, u, format!("{path}/{k}/{i}"), out)),
                ("arc", J::Array(a)) => a.iter_mut().enumerate().for_each(|(i, y)| {
                    walk(y, if i == 0 { u.map(|_| "deg") } else { u }, format!("{path}/{k}/{i}"), out)
                }),
                // the text itself is none
                ("letters", J::Array(a)) => a.iter_mut().enumerate().skip(1).for_each(|(i, y)| walk(y, u, format!("{path}/{k}/{i}"), out)),
                ("each", J::Array(a)) => a.iter_mut().enumerate().skip(2).for_each(|(i, y)| walk(y, u, format!("{path}/{k}/{i}"), out)),
                // the 5th value of these profiles is a plain number (exponent, egg factor)
                ("superellipse" | "egg", J::Array(a)) => {
                    a.iter_mut().take(4).enumerate().for_each(|(i, y)| walk(y, u, format!("{path}/{k}/{i}"), out))
                }
                (_, x) => walk(x, u, format!("{path}/{k}"), out),
            }),
            _ => {}
        }
    }
    let mut out = vec![];
    // kind of each nested parameter, by nested family name: a nest's set value takes its unit
    let nested_kinds: Vec<(String, String, Kind)> = o
        .get("families")
        .and_then(|f| f.as_array())
        .into_iter()
        .flatten()
        .flat_map(|f| {
            let fam = f["name"].as_str().unwrap_or_default().to_string();
            let params = f["params"].as_array().cloned().unwrap_or_default();
            params.into_iter().filter_map(move |q| {
                let k = q["type"].as_str().and_then(Kind::parse)?;
                Some((fam.clone(), q["name"].as_str()?.to_string(), k))
            })
        })
        .collect();
    let slots: [(&str, &[&str], &[&str]); 6] = [
        ("forms", &["extrude", "revolve", "sweep", "blend", "loft", "z", "path", "axis", "round", "shell", "bend", "chamfer", "thick", "helix", "core", "runout", "clear"], &["angle", "twist"]),
        (
            "symbols",
            &["line", "circle", "rect", "poly", "loop", "ellipse", "rrect", "superellipse", "egg", "ngon", "ring", "frame"],
            &[],
        ),
        ("refs", &["at", "free"], &[]),
        ("constraints", &["dim"], &["angle"]),
        ("connectors", &["at", "size", "height"], &[]),
        ("nests", &["at"], &["rot"]),
    ];
    for (list, lens, angles) in slots {
        let Some(items) = list_mut(o, list) else { continue };
        for (i, it) in items.iter_mut().enumerate() {
            let Some(m) = it.as_object_mut() else { continue };
            for (k, v) in m.iter_mut() {
                if let ("arc", J::Array(a)) = (k.as_str(), &mut *v) {
                    // arc [cx, cy, r, a0, a1]: three lengths, two angles
                    for (j, y) in a.iter_mut().enumerate() {
                        walk(y, if j < 3 { unit } else { unit.map(|_| "deg") }, format!("/{list}/{i}/arc/{j}"), &mut out);
                    }
                    continue;
                }
                if let ("axis", J::Array(a)) = (k.as_str(), &mut *v) {
                    if a.len() == 6 {
                        // axis [x, y, z, dx, dy, dz] of a revolve: the direction is plain numbers
                        for (j, y) in a.iter_mut().enumerate().take(3) {
                            walk(y, unit, format!("/{list}/{i}/axis/{j}"), &mut out);
                        }
                        continue;
                    }
                }
                if let ("symbols", "ngon" | "superellipse" | "egg", J::Array(a)) = (list, k.as_str(), &mut *v) {
                    // the last value is a side count or a plain factor
                    let n = a.len().saturating_sub(1);
                    a.iter_mut().take(n).enumerate().for_each(|(j, y)| walk(y, unit, format!("/{list}/{i}/{k}/{j}"), &mut out));
                    continue;
                }
                if let ("forms", "turn", J::Array(a)) = (list, k.as_str(), &mut *v) {
                    // turn [angle, c1, c2, axis]
                    for (j, y) in a.iter_mut().take(3).enumerate() {
                        walk(y, if j == 0 { unit.map(|_| "deg") } else { unit }, format!("/{list}/{i}/turn/{j}"), &mut out);
                    }
                    continue;
                }
                if let ("edges", J::Object(e)) = (k.as_str(), &mut *v) {
                    // edges {round: r} or {chamfer: d | [d1, d2]}: the sizes are lengths
                    for (kk, y) in e.iter_mut().filter(|(kk, _)| matches!(kk.as_str(), "round" | "chamfer")) {
                        walk(y, unit, format!("/{list}/{i}/edges/{kk}"), &mut out);
                    }
                    continue;
                }
                if let ("coil", J::Array(a)) = (k.as_str(), &mut *v) {
                    // coil [r, pitch, turns, cx, cy, z0]: the turns are a plain number
                    for (j, y) in a.iter_mut().enumerate().filter(|(j, _)| *j != 2) {
                        walk(y, unit, format!("/{list}/{i}/coil/{j}"), &mut out);
                    }
                    continue;
                }
                let u = if lens.contains(&k.as_str()) {
                    unit
                } else if angles.contains(&k.as_str()) {
                    unit.map(|_| "deg")
                } else {
                    continue;
                };
                walk(v, u, format!("/{list}/{i}/{k}"), &mut out);
            }
        }
    }
    for (i, it) in list_mut(o, "nests").into_iter().flatten().enumerate() {
        let fam = it["family"].as_str().map(str::to_string);
        let Some(set) = it.get_mut("set").and_then(|s| s.as_object_mut()) else { continue };
        for (k, v) in set.iter_mut() {
            // `of` nests: the parameter as any nested family declares it
            let kind = nested_kinds.iter().find(|x| &x.1 == k && fam.as_ref().map_or(true, |f| *f == x.0)).map(|x| x.2);
            let u = match kind.and_then(dim_of) {
                Some('l') => unit,
                Some('a') => unit.map(|_| "deg"),
                _ => continue,
            };
            walk(v, u, format!("/nests/{i}/set/{k}"), &mut out);
        }
    }
    for list in ["forms", "symbols", "nests", "groups"] {
        for (i, it) in list_mut(o, list).into_iter().flatten().enumerate() {
            match it.get_mut("pattern") {
                Some(J::String(s)) => clause_units(s, unit, &format!("/{list}/{i}/pattern"), &mut out),
                Some(J::Array(a)) => a.iter_mut().for_each(|c| {
                    if let J::String(s) = c {
                        clause_units(s, unit, &format!("/{list}/{i}/pattern"), &mut out);
                    }
                }),
                _ => {}
            }
        }
    }
    match unit {
        _ if out.is_empty() => {}
        Some(unit) => {
            let shown: Vec<&str> = out.iter().take(4).map(|s| s.0.as_str()).collect();
            let more = if out.len() > 4 { format!(" and {} more", out.len() - 4) } else { String::new() };
            p.repairs.push(format!("{} bare numbers read as {unit} (deg for angles): {}{more}", out.len(), shown.join(", ")));
        }
        None => {
            for (path, n) in out {
                // a number in the wrong place of an outline reads as one without a unit
                let usage = path.rsplit('/').find_map(ddc_geom::component::signature);
                let fix = usage.map_or_else(|| NO_UNIT_FIX.to_string(), |u| format!("{NO_UNIT_FIX}; written as {u}"));
                problem(p, path, "unit", format!("{n} has no unit"), Some(fix));
            }
        }
    }
}

/// What the values of a placement clause measure: n a count, l a length, a an angle, - a word
/// or a condition.
fn clause_kinds(w: &str) -> Option<&'static str> {
    Some(match w {
        "array" => "nlll",
        "grid" => "nnll",
        "polar" => "nlla",
        "along" => "nl",
        // between the points of `along`
        "via" | "smooth" | "corner" => "l",
        "arc" => "all-l",
        "turn" => "all",
        "move" => "lll",
        "mirror" | "flip" => "-l",
        _ => return None,
    })
}

/// Bare non-zero numbers in placement clauses take the family unit (or `deg`).
fn clause_units(s: &mut String, unit: Option<&str>, path: &str, out: &mut Vec<(String, String)>) {
    let (mut t, mut rest) = (String::new(), s.as_str());
    while let Some(i) = rest.find('(') {
        let word = rest[..i].rsplit(char::is_whitespace).next().unwrap_or_default();
        let mut depth = 0;
        let end = rest[i..].find(|c: char| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        let (Some(end), kinds) = (end.map(|e| e + i), clause_kinds(word)) else { break };
        t.push_str(&rest[..=i]);
        let mut args = vec![];
        let (mut from, mut d) = (i + 1, 0);
        for (k, c) in rest[..end].char_indices().skip_while(|x| x.0 <= i) {
            d += i32::from(c == '(') - i32::from(c == ')');
            if c == ',' && d == 0 {
                args.push(&rest[from..k]);
                from = k + 1;
            }
        }
        args.push(&rest[from..end]);
        let done: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(k, a)| {
                let kind = kinds.and_then(|x| x.as_bytes().get(k).or(x.as_bytes().last()));
                if word == "along" && a.contains('(') {
                    let mut a = a.to_string();
                    clause_units(&mut a, unit, path, out);
                    return a;
                }
                let u = match kind {
                    Some(b'l') => unit,
                    Some(b'a') => unit.map(|_| "deg"),
                    _ => return a.to_string(),
                };
                match family_parts::bare_number(a).filter(|x| *x != 0.0) {
                    Some(_) => {
                        out.push((path.to_string(), a.trim().to_string()));
                        format!("{}{}", a.trim_end(), u.unwrap_or_default())
                    }
                    None => a.to_string(),
                }
            })
            .collect();
        t.push_str(&done.join(","));
        t.push(')');
        rest = &rest[end + 1..];
    }
    t.push_str(rest);
    *s = t;
}

/// Names the copy numbers of the definition: `each(i, N)`.
fn copy_numbers(v: &J, out: &mut Vec<String>) {
    match v {
        J::String(s) => {
            out.extend(s.split("each(").skip(1).filter_map(|t| t.split(',').next()).map(|n| n.trim().to_string()))
        }
        J::Array(a) => a.iter().for_each(|x| copy_numbers(x, out)),
        J::Object(m) => {
            out.extend(m.get("each").and_then(|e| e[0].as_str()).map(str::to_string));
            m.values().for_each(|x| copy_numbers(x, out))
        }
        _ => {}
    }
}

const WORDS: &[&str] = &[
    "if", "min", "max", "abs", "sqrt", "sin", "cos", "tan", "round", "floor", "ceil", "pi", "and", "or", "not", "true",
    "false", "grid", "array", "polar", "rect", "circle", "poly", "turn", "move", "mirror", "flip", "each", "when", "mod",
    "choose", "along", "arc", "via", "smooth", "corner",
];

/// Rewrites names in an expression that match exactly one known name but for letter case.
fn case_fix(s: &str, known: &[String], fixed: &mut Vec<String>) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let (mut i, mut quoted) = (0, false);
    while i < c.len() {
        let ch = c[i];
        if ch == '"' {
            quoted = !quoted;
        }
        let starts = name::starts(ch) && !quoted;
        let after_word = i > 0 && (name::continues(c[i - 1]) || c[i - 1] == '.');
        if starts && !after_word {
            let j = (i..c.len()).find(|&j| !name::continues(c[j])).unwrap_or(c.len());
            let w: String = c[i..j].iter().collect();
            let low = w.to_lowercase();
            let hits: Vec<&String> = known.iter().filter(|k| k.to_lowercase() == low).collect();
            let is_known = known.contains(&w) || WORDS.contains(&low.as_str()) || unit_alias(&w).is_some();
            match hits.as_slice() {
                [one] if !is_known => {
                    fixed.push(format!("{w} -> {one}"));
                    out.push_str(one);
                }
                _ => out.push_str(&w),
            }
            i = j;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn fix_case(o: &mut Map<String, J>, p: &mut Prepared) {
    let mut known = param_names(o);
    for k in ["refs"] {
        for r in o.get(k).and_then(|v| v.as_array()).into_iter().flatten() {
            if let Some(n) = r["name"].as_str() {
                known.push(n.to_string());
            }
        }
    }
    for t in o.get("tables").and_then(|v| v.as_array()).into_iter().flatten() {
        known.extend(t["name"].as_str().map(str::to_string));
    }
    for list in ["forms", "symbols", "nests", "groups"] {
        o.get(list).into_iter().for_each(|l| copy_numbers(l, &mut known));
    }
    let mut fixed = vec![];
    // a lookup names its key and columns: letter case only
    for it in list_mut(o, "lookup").into_iter().flatten() {
        if let Some(J::String(k)) = it.get_mut("key") {
            *k = case_fix(k, &known, &mut fixed);
        }
        for c in it.get_mut("params").and_then(|c| c.as_array_mut()).into_iter().flatten() {
            if let J::String(c) = c {
                *c = case_fix(c, &known, &mut fixed);
            }
        }
    }
    fn walk(v: &mut J, skip: &[&str], known: &[String], fixed: &mut Vec<String>) {
        match v {
            J::String(s) => *s = case_fix(s, known, fixed),
            J::Array(a) => a.iter_mut().for_each(|x| walk(x, skip, known, fixed)),
            J::Object(m) => m.iter_mut().filter(|(k, _)| !skip.contains(&k.as_str())).for_each(|(_, x)| walk(x, skip, known, fixed)),
            _ => {}
        }
    }
    let skip: &[&str] = &["name", "material", "detail", "views", "dir", "void", "type", "scope", "unit", "default", "kind", "system", "side", "family", "parts", "cuts", "inside", "letters"];
    for list in ["params", "refs", "constraints", "forms", "connectors", "symbols", "nests", "groups"] {
        let Some(items) = list_mut(o, list) else { continue };
        for it in items.iter_mut() {
            if list == "params" {
                if let Some(f) = it.get_mut("formula") {
                    walk(f, skip, &known, &mut fixed);
                }
                continue;
            }
            walk(it, skip, &known, &mut fixed);
        }
    }
    fixed.sort();
    fixed.dedup();
    if !fixed.is_empty() {
        p.repairs.push(format!("names: {}", fixed.join(", ")));
    }
}

fn flip(v: &mut J) {
    if let Some(a) = v.as_array_mut() {
        for x in a.iter_mut() {
            *x = match &*x {
                J::Number(n) => num(-n.as_f64().unwrap_or(0.0)),
                J::String(s) => match family_parts::bare_number(s) {
                    Some(f) if f != 0.0 => json!(format!("{}", -f)),
                    Some(_) => json!(s),
                    None if s.trim().is_empty() => json!(s),
                    None => json!(format!("-({})", s.trim())),
                },
                other => other.clone(),
            };
        }
    }
}

/// `/forms/3/z/0` -> ("forms", 3, "/z/0").
fn split(path: &str) -> Option<(&str, usize, &str)> {
    let rest = path.strip_prefix('/')?;
    let (key, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let (idx, tail) = rest.split_once('/').map_or((rest, ""), |(a, b)| (a, b));
    let i: usize = idx.parse().ok()?;
    let k = *LIST_KEYS.iter().find(|k| **k == key)?;
    Some((k, i, if tail.is_empty() { "" } else { &path[path.len() - tail.len() - 1..] }))
}

fn fix_for(r: &Rejection, known: &[String]) -> Option<String> {
    let m = r.msg.as_str();
    if let Some(i) = m.find("unknown name '") {
        let n = m[i + 14..].split('\'').next().unwrap_or_default();
        return Some(match nearest(n, known) {
            Some(k) => format!("did you mean {k}?"),
            None => format!("declare parameter {n} or use one of: {}", known.join(", ")),
        });
    }
    if let Some(n) = m.strip_prefix("unknown parameter ") {
        return Some(match nearest(n.trim(), known) {
            Some(k) => format!("did you mean {k}?"),
            None => format!("parameters: {}", known.join(", ")),
        });
    }
    Some(
        match r.code {
            "out_of_range" => "keep the value within min..max, or widen the limit",
            "duplicate" => "give each parameter, plane and form its own name",
            "exists" => "choose another family name",
            "connector" if m.contains("off every body") => "put the connector on the face where the pipe meets the body",
            _ if m.contains("has no area") => "the profile needs width and depth: check the corners for every type and test",
            _ if m.contains("no depth") => "z needs two different values for every type and test",
            _ if m.contains("void reaches outside") => "keep the void inside the solids it cuts",
            _ if m.contains("voids exceed") || m.contains("cuts away more") => "make the void smaller than the solid",
            _ if m.contains("crosses itself") => "order the poly points around the outline",
            _ if m.contains("formula cycle") => "compute one of the parameters from the others only",
            _ if m.contains("crosses the axis") => "a revolve profile keeps r >= 0 (x is the radius)",
            _ => return None,
        }
        .to_string(),
    )
}

/// Takes item `i` of list `k` out of the scratch definition and its index map.
fn remove(scratch: &mut J, idx: &mut HashMap<&'static str, Vec<usize>>, k: &str, i: usize) -> bool {
    // a part set aside leaves its group, so the group is not a problem of its own
    if let Some(n) = scratch[k][i]["name"].as_str().filter(|_| k != "types").map(str::to_string) {
        for f in scratch["forms"].as_array_mut().into_iter().flatten() {
            if let Some(a) = f.get_mut("cuts").and_then(|c| c.as_array_mut()) {
                a.retain(|p| p.as_str() != Some(&n));
                if a.is_empty() {
                    a.push("all".into());
                }
            }
        }
        let mut empty = vec![];
        for (j, g) in scratch["groups"].as_array_mut().into_iter().flatten().enumerate() {
            let Some(a) = g.get_mut("parts").and_then(|p| p.as_array_mut()) else { continue };
            let had = a.len();
            a.retain(|p| p.as_str() != Some(&n));
            if a.is_empty() && had > 0 && !(k == "groups" && i == j) {
                empty.push(j);
            }
        }
        for j in empty.into_iter().rev().filter(|_| k != "groups") {
            remove(scratch, idx, "groups", j);
        }
    }
    let ok = scratch[k].as_array_mut().is_some_and(|a| {
        if i < a.len() {
            a.remove(i);
            true
        } else {
            false
        }
    });
    if let (true, Some(v)) = (ok, idx.get_mut(k)) {
        if i < v.len() {
            v.remove(i);
        }
    }
    ok
}

/// Runs the full check (schema, types, tests, connectors) and sets each failing item aside, so
/// one call reports every problem. A connector pointing into its body is turned round.
fn check(p: &mut Prepared, org: &Origins) {
    let mut scratch = p.def.clone();
    let mut idx: HashMap<&'static str, Vec<usize>> = LIST_KEYS
        .iter()
        .map(|k| (*k, (0..scratch[*k].as_array().map_or(0, |a| a.len())).collect()))
        .collect();
    let mut known = param_names(scratch.as_object().cloned().as_ref().unwrap_or(&Map::new()));
    for r in scratch["refs"].as_array().into_iter().flatten() {
        if let Some(n) = r["name"].as_str() {
            known.push(n.to_string());
        }
    }
    let (mut flipped, mut schema_only, mut last) = (vec![], false, String::new());
    // nested families set aside: a nest that then misses one is not a problem of its own
    let mut gone: Vec<String> = vec![];
    for _ in 0..MAX_ROUNDS {
        let (mut r, geo) = match family_def_from_json(&scratch.to_string()) {
            Ok(_) if schema_only => break,
            Ok(d) => match define::define(&d) {
                Ok(_) => break,
                Err(r) => (r, true),
            },
            Err(r) => (r, false),
        };
        // a test of a nested family is not one of the parent's tests
        if let (true, Some(t)) = (r.path.starts_with("/families/"), r.test) {
            r.msg = format!("test {t}: {}", r.msg);
            r.test = None;
        }
        let at = split(&r.path);
        if let (true, Some(("connectors", i, _))) = (geo && r.code == "connector" && r.msg.contains("points into"), at) {
            let o = idx["connectors"].get(i).copied();
            if let Some(o) = o.filter(|o| !flipped.contains(o)) {
                flip(&mut p.def["connectors"][o]["dir"]);
                flip(&mut scratch["connectors"][i]["dir"]);
                let name = p.def["connectors"][o]["name"].as_str().unwrap_or("?").to_string();
                p.repairs.push(format!("connector {name} turned to point out of the body"));
                flipped.push(o);
                continue;
            }
        }
        if let Some(("nests", i, _)) = at.filter(|_| gone.iter().any(|g| r.msg.contains(g.as_str()))) {
            if remove(&mut scratch, &mut idx, "nests", i) {
                continue;
            }
        }
        // the path as sent, and the part that made the item
        let test = r.test.map(|t| idx["tests"].get(t).copied().unwrap_or(t));
        let (path, made_by) = match (at, test) {
            (Some((k, i, tail)), _) if k != "params" || test.is_none() => {
                let o = idx[k].get(i).copied().unwrap_or(i);
                let by = match k {
                    "forms" => org.forms.get(o).copied().flatten(),
                    "connectors" => org.connectors.get(o).copied().flatten(),
                    _ => None,
                };
                match by {
                    Some(part) => (format!("/parts/{part}"), Some(part)),
                    None => (format!("/{k}/{o}{tail}"), None),
                }
            }
            // a test value out of range: the fix is in the test (or the limit)
            (_, Some(t)) => (format!("/tests/{t}"), None),
            _ => (r.path.clone(), None),
        };
        let mut msg = r.msg.clone();
        if let Some(part) = made_by {
            msg = format!("part {} ({}): {msg}", part, org.uses.get(part).map_or("?", |s| s.as_str()));
        }
        if let Some(t) = test {
            msg = format!("test {t}: {msg}");
        }
        let key = format!("{path}|{}|{msg}", r.code);
        if key == last {
            break;
        }
        last = key;
        // the parent's names are no fix for a name inside a nested family
        let nested_name = r.path.starts_with("/families/") && r.msg.contains("unknown");
        let fix = if nested_name { None } else { fix_for(&r, &known) };
        problem(p, path, r.code, msg, fix);
        // set the failing item aside and look for the next problem: a test, else the form,
        // constraint or connector that broke, else the type whose values broke
        if let Some(t) = r.test {
            if remove(&mut scratch, &mut idx, "tests", t) {
                continue;
            }
        }
        if let Some((k @ ("forms" | "constraints" | "connectors" | "types" | "tests" | "symbols" | "lookup" | "nests" | "families" | "groups"), i, _)) = at {
            if k == "families" {
                if let Some(n) = scratch["families"][i]["name"].as_str() {
                    gone.push(n.to_string());
                }
            }
            if remove(&mut scratch, &mut idx, k, i) {
                continue;
            }
            break;
        }
        if let Some(name) = r.msg.strip_prefix("type ").and_then(|m| m.split(':').next()) {
            let i = scratch["types"].as_array().and_then(|a| a.iter().position(|t| t["name"].as_str() == Some(name)));
            if let Some(i) = i {
                if remove(&mut scratch, &mut idx, "types", i) {
                    continue;
                }
            }
        }
        match at {
            Some(("params" | "refs", i, _)) if !geo => {
                schema_only = true;
                let k = if r.path.starts_with("/params") { "params" } else { "refs" };
                if !remove(&mut scratch, &mut idx, k, i) {
                    break;
                }
            }
            Some(_) => break,
            None => match r.path.as_str() {
                "/name" => scratch["name"] = json!("Family"),
                "/category" | "/host" | "/ifc" => {
                    if let Some(m) = scratch.as_object_mut() {
                        m.remove(&r.path[1..]);
                    }
                }
                _ => break,
            },
        }
    }
}

/// Item a path belongs to: `/forms/3/z/0` -> `/forms/3`, `/families/0/forms/3/z` -> `/families/0/forms/3`.
fn head(p: &str) -> String {
    let s: Vec<&str> = p.split('/').collect();
    let mut n = 1;
    while s.get(n) == Some(&"families") && s.len() > n + 2 {
        n += 2;
    }
    s.iter().take(n + 2).copied().collect::<Vec<_>>().join("/")
}

/// Repairs one definition in place, its nested `families` first; a nested one without its own
/// `unit` takes `inherited` (the parent's).
fn repair(o: &mut Map<String, J>, inherited: Option<&str>, p: &mut Prepared) -> Origins {
    let unit = if o.contains_key("unit") { family_unit(o, p) } else { inherited.map(str::to_string) };
    let unit = unit.as_deref();
    for (i, f) in list_mut(o, "families").into_iter().flatten().enumerate() {
        let Some(m) = f.as_object_mut() else { continue };
        let mut q = Prepared::default();
        repair(m, unit, &mut q);
        q.def = J::Object(m.clone());
        named_sizes_hold(&mut q);
        let name = m.get("name").and_then(|n| n.as_str()).unwrap_or("?").to_string();
        for x in q.problems {
            problem(p, format!("/families/{i}{}", x.path), &x.code, x.msg, x.fix);
        }
        p.repairs.extend(q.repairs.into_iter().map(|r| format!("nested {name}: {r}")));
    }
    repair_header(o, p);
    family_tables::expand(o, unit, p);
    repair_params(o, unit, p);
    sizes_to_types(o, p);
    let org = expand_parts(o, unit, p);
    tidy_outlines(o, unit, p);
    repair_values(o, p);
    fill_defaults(o, p);
    part_names(o, p);
    natural_shapes(o, p);
    bare_numbers(o, unit, p);
    named_outlines(o, p);
    smooth_defaults(o, p);
    hollow_rounds(o, p);
    fix_case(o, p);
    org
}

/// Keys of a form whose numbers are counts or factors, never lengths: loft smoothness, sweep
/// stations and scales, helix starts and taper.
pub const PLAIN_FORM_KEYS: [&str; 5] = ["smooth", "at", "scale", "starts", "taper"];

/// Shapes with one meaning only, rewritten to the grammar's own and said back: an outline or path
/// written as one flat list of coordinates, and a pattern clause written as an object.
fn natural_shapes(o: &mut Map<String, J>, p: &mut Prepared) {
    for list in ["forms", "symbols"] {
        for (i, it) in list_mut(o, list).into_iter().flatten().enumerate() {
            flat_outlines(it, &format!("/{list}/{i}"), p);
        }
    }
    for list in ["forms", "symbols", "nests", "groups"] {
        for (i, it) in list_mut(o, list).into_iter().flatten().enumerate() {
            let Some(v) = it.get_mut("pattern") else { continue };
            let said = match v {
                J::Object(_) => clause_text(v),
                J::Array(a) if a.iter().any(J::is_object) => {
                    let all: Option<Vec<String>> =
                        a.iter().map(|c| c.as_str().map(str::to_string).or_else(|| clause_text(c))).collect();
                    all.map(|c| c.join(" "))
                }
                _ => None,
            };
            if let Some(t) = said {
                p.repairs.push(format!("/{list}/{i}/pattern read as \"{t}\""));
                *v = J::String(t);
            }
        }
    }
}

/// A rect or circle written with named values, as the positional list the grammar keeps. After
/// `bare_numbers`: every value has its unit by then.
fn named_outlines(o: &mut Map<String, J>, p: &mut Prepared) {
    fn walk(v: &mut J, path: String, p: &mut Prepared) {
        match v {
            J::Array(a) => a.iter_mut().enumerate().for_each(|(i, x)| walk(x, format!("{path}/{i}"), p)),
            J::Object(m) => {
                for (k, x) in m.iter_mut() {
                    let path = format!("{path}/{k}");
                    let list = x.as_object().and_then(|n| match k.as_str() {
                        "rect" => named_rect(n).inspect(|_| {
                            for size in ["width", "depth"] {
                                let Some(s) = n.get(size).and_then(term) else { continue };
                                let at = format!("{path}/{size}");
                                if s.strip_prefix('-').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()) && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')) {
                                    problem(p, at.clone(), "geometry", format!("width and depth must be positive, got {s}"), Some(SIGN_FIX.into()));
                                }
                                p.sizes.push((at, s));
                            }
                        }),
                        "circle" => named_circle(n),
                        _ => None,
                    });
                    match list {
                        Some(l) => {
                            p.repairs.push(format!("{path} read as {}", J::from(l.clone())));
                            *x = J::from(l);
                        }
                        None => walk(x, path, p),
                    }
                }
            }
            _ => {}
        }
    }
    for list in ["forms", "symbols"] {
        for (i, it) in list_mut(o, list).into_iter().flatten().enumerate() {
            walk(it, format!("/{list}/{i}"), p);
        }
    }
}

const SIGN_FIX: &str = "give the size without a sign; x, y or cx, cy place the rect";

/// A size given by name is above zero at the defaults and in every type: the corners it turns into
/// are put in order, so a negative one would build unnoticed.
fn named_sizes_hold(p: &mut Prepared) {
    if p.sizes.is_empty() || !p.problems.is_empty() {
        return;
    }
    let Ok(d) = family_def_from_json(&p.def.to_string()) else { return };
    let Ok(a) = define::define(&d) else { return };
    let f = &a.family;
    let sizes = std::mem::take(&mut p.sizes);
    let types = f.types.iter().map(|t| (format!("type {}", t.name), t.values.clone()));
    for (when, values) in std::iter::once(("the defaults".to_string(), vec![])).chain(types) {
        let Ok(r) = f.resolve(&values, &[]) else { continue };
        for (path, s) in &sizes {
            // a formula that reads a copy number has no value here
            let Some(v) = expr::parse(s).ok().and_then(|e| e.eval(&|n| r.nums.get(n).copied()).ok()) else { continue };
            if v.v <= 0.0 {
                problem(p, path.clone(), "geometry", format!("width and depth must be positive: {s} is not at {when}"), Some(SIGN_FIX.into()));
            }
        }
    }
}

fn term(v: &J) -> Option<String> {
    match v {
        J::String(s) => Some(s.clone()),
        J::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn is_zero(s: &str) -> bool {
    s.trim_start_matches('0').chars().all(|c| c.is_ascii_alphabetic()) && s.starts_with('0')
}

fn plus(a: &str, b: &str) -> String {
    if is_zero(a) { b.to_string() } else { format!("({a}) + ({b})") }
}

/// `x, y` the corner the size grows from, or `cx, cy` the middle; nothing else is unambiguous.
fn named_rect(n: &Map<String, J>) -> Option<Vec<String>> {
    let get = |k: &str| n.get(k).and_then(term);
    let (w, d) = (get("width")?, get("depth")?);
    if n.len() != 4 {
        return None;
    }
    if let (Some(x), Some(y)) = (get("x"), get("y")) {
        let (x1, y1) = (plus(&x, &w), plus(&y, &d));
        return Some(vec![x, y, x1, y1]);
    }
    let (cx, cy) = (get("cx")?, get("cy")?);
    let edge = |c: &str, size: &str, sign: &str| match (is_zero(c), sign) {
        (true, "-") => format!("-(({size}) / 2)"),
        (true, _) => format!("({size}) / 2"),
        _ => format!("({c}) {sign} ({size}) / 2"),
    };
    Some(vec![edge(&cx, &w, "-"), edge(&cy, &d, "-"), edge(&cx, &w, "+"), edge(&cy, &d, "+")])
}

/// `radius` or `diameter`, the centre as `cx, cy` or `x, y`, both or neither (then 0, 0).
fn named_circle(n: &Map<String, J>) -> Option<Vec<String>> {
    let get = |k: &str| n.get(k).and_then(term);
    let r = match (get("radius"), get("diameter")) {
        (Some(r), None) => r,
        (None, Some(d)) => format!("({d}) / 2"),
        _ => return None,
    };
    let centre = [("cx", "cy"), ("x", "y")].into_iter().find_map(|(a, b)| Some((get(a)?, get(b)?)));
    if n.len() != if centre.is_some() { 3 } else { 1 } {
        return None;
    }
    let (x, y) = centre.unwrap_or_else(|| ("0mm".into(), "0mm".into()));
    Some(vec![x, y, r])
}

/// `{"polar": [6, 0, 0]}` or `{"polar": "6, 0, 0"}` as `polar(6, 0, 0)`. Two keys have no order.
fn clause_text(v: &J) -> Option<String> {
    let m = v.as_object().filter(|m| m.len() == 1)?;
    let (word, a) = m.iter().next()?;
    if !matches!(word.as_str(), "turn" | "move" | "mirror" | "flip" | "array" | "grid" | "polar" | "along" | "each" | "when") {
        return None;
    }
    let one = |x: &J| match x {
        J::String(s) => Some(s.clone()),
        J::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let args = match a {
        J::Array(a) => a.iter().map(one).collect::<Option<Vec<_>>>()?.join(", "),
        x => one(x)?,
    };
    Some(format!("{word}({args})"))
}

fn flat_outlines(v: &mut J, path: &str, p: &mut Prepared) {
    match v {
        J::Object(m) => {
            for (k, x) in m.iter_mut() {
                let path = format!("{path}/{k}");
                let size = match k.as_str() {
                    "poly" => 2,
                    "path" => 3,
                    _ => {
                        flat_outlines(x, &path, p);
                        continue;
                    }
                };
                let Some(a) = x.as_array_mut() else { continue };
                // only a list of plain values that divides into whole points is unambiguous
                let plain = a.iter().all(|q| q.is_number() || q.as_str().is_some_and(|s| !is_step(s)));
                if !plain || a.len() < 2 * size || a.len() % size != 0 {
                    continue;
                }
                let points: Vec<J> = a.chunks(size).map(|c| J::Array(c.to_vec())).collect();
                let at = if size == 2 { "[x, y]" } else { "[x, y, z]" };
                p.repairs.push(format!("{path}: a flat list read as {} points {at}", points.len()));
                *a = points;
            }
        }
        J::Array(a) => a.iter_mut().enumerate().for_each(|(i, x)| flat_outlines(x, &format!("{path}/{i}"), p)),
        _ => {}
    }
}

/// An arc or curve written as text between points, not a coordinate.
fn is_step(s: &str) -> bool {
    ["arc(", "via(", "smooth(", "corner(", "each("].iter().any(|w| s.trim_start().starts_with(w))
}

/// `"round": true` or `"chamfer": true` without a size: a twentieth of the body's extent along
/// its axis, so the edge stays in proportion to the part however large it is.
fn smooth_defaults(o: &mut Map<String, J>, p: &mut Prepared) {
    let t = |v: &J| match v {
        J::String(s) => format!("({s})"),
        v => format!("({v})"),
    };
    for f in list_mut(o, "forms").into_iter().flatten() {
        let Some(m) = f.as_object_mut() else { continue };
        let Some([a, b]) = m.get("z").and_then(J::as_array).filter(|z| z.len() == 2).map(|z| [t(&z[0]), t(&z[1])]) else { continue };
        let name = m.get("name").and_then(J::as_str).unwrap_or("?").to_string();
        for k in ["round", "chamfer"] {
            if m.get(k).and_then(J::as_bool) == Some(true) {
                let size = format!("({b} - {a}) / 20");
                m.insert(k.into(), if k == "round" { json!([size]) } else { json!(size) });
                p.repairs.push(format!("{name}: {k} without a size is a twentieth of the body's extent, {b} - {a}"));
            }
        }
    }
}

/// A rounded or chamfered `ring` or `frame` extrude (a flange, a bezel) cannot be smoothed as a
/// hollow outline: it becomes the full outline, smoothed, with a void through it for the hole.
fn hollow_rounds(o: &mut Map<String, J>, p: &mut Prepared) {
    let t = |v: &J| match v {
        J::String(s) => format!("({s})"),
        v => format!("({v})"),
    };
    let mut names = forms_names(o);
    let mut voids = vec![];
    for f in list_mut(o, "forms").into_iter().flatten() {
        let Some(m) = f.as_object_mut() else { continue };
        let smooth = |k: &str| m.get(k).is_some_and(|v| !v.is_null() && v.as_array().map_or(true, |a| !a.is_empty()));
        if m.get("void").and_then(J::as_bool) == Some(true) || !(smooth("round") || smooth("chamfer")) {
            continue;
        }
        let Some(pr) = m.get("extrude").and_then(J::as_object) else { continue };
        let (solid, hole) = match (pr.get("ring").and_then(J::as_array), pr.get("frame").and_then(J::as_array)) {
            (Some(a), _) if a.len() == 4 => (json!({"circle": [a[0], a[1], a[2]]}), json!({"circle": [a[0], a[1], a[3]]})),
            (_, Some(a)) if a.len() == 5 => {
                let w = t(&a[4]);
                let (x0, y0, x1, y1) = (t(&a[0]), t(&a[1]), t(&a[2]), t(&a[3]));
                (
                    json!({"rect": [a[0], a[1], a[2], a[3]]}),
                    json!({"rect": [format!("{x0} + {w}"), format!("{y0} + {w}"), format!("{x1} - {w}"), format!("{y1} - {w}")]}),
                )
            }
            _ => continue,
        };
        let Some(name) = m.get("name").and_then(J::as_str).map(str::to_string) else { continue };
        let Some([a, b]) = m.get("z").and_then(J::as_array).filter(|z| z.len() == 2).map(|z| [t(&z[0]), t(&z[1])]) else { continue };
        let mut hole_name = format!("{name}Hole");
        while names.iter().any(|n| n.eq_ignore_ascii_case(&hole_name)) {
            hole_name.push('X');
        }
        names.push(hole_name.clone());
        m.insert("extrude".into(), solid);
        // the void runs a little past both ends so no face of it lies on a face of the body
        let mut v = json!({"name": hole_name, "extrude": hole, "z": [format!("{a} - 1mm"), format!("{b} + 1mm")],
                           "void": true, "cuts": [name]});
        for k in ["dir", "pattern", "turn", "visible", "detail"] {
            if let Some(x) = m.get(k) {
                v[k] = x.clone();
            }
        }
        p.repairs.push(format!("{name}: a rounded ring or frame is its full outline rounded with the void {hole_name} through it"));
        voids.push(v);
    }
    if let Some(l) = list_mut(o, "forms") {
        l.extend(voids);
    }
}

fn forms_names(o: &Map<String, J>) -> Vec<String> {
    o.get("forms").and_then(J::as_array).into_iter().flatten().filter_map(|f| f["name"].as_str().map(str::to_string)).collect()
}

/// Prepares a definition: expands, repairs and checks it; `def` is what to store when `ok`.
pub fn prepare(src: &J) -> Prepared {
    let mut p = Prepared::default();
    let Some(o0) = src.as_object() else {
        problem(&mut p, "", "schema", "family must be an object {name, params, forms, ...}", None);
        p.def = src.clone();
        return p;
    };
    let mut o = o0.clone();
    if o.get("name").and_then(|n| n.as_str()).map_or(true, |n| n.trim().is_empty()) {
        problem(&mut p, "/name", "schema", "family needs a name", None);
    }
    let names = crate::family_names::apply(&mut o);
    let org = repair(&mut o, None, &mut p);
    for (path, code, msg) in names {
        // the reader of parts may have refused the same name already
        if !p.problems.iter().any(|x| x.path == path) {
            problem(&mut p, path, code, msg, None);
        }
    }
    p.def = J::Object(o);
    // without its table every formula that reads it fails too: the table is the one problem to fix
    if p.problems.iter().any(|x| x.path.contains("/tables/")) {
        return p;
    }
    // a number read in the wrong unit breaks geometry too: its item is named once, for the unit
    let unit_items: Vec<String> = p.problems.iter().filter(|x| x.code == "unit").map(|x| head(&x.path)).collect();
    let n = p.problems.len();
    check(&mut p, &org);
    let late: Vec<Problem> = p.problems.split_off(n);
    p.problems.extend(late.into_iter().filter(|x| !unit_items.contains(&head(&x.path))));
    named_sizes_hold(&mut p);
    p
}

/// `prepare` of a JSON text.
pub fn prepare_text(src: &str) -> Prepared {
    match serde_json::from_str::<J>(src) {
        Ok(v) => prepare(&v),
        Err(e) => {
            let mut p = Prepared { def: J::Null, ..Default::default() };
            problem(&mut p, "", "schema", format!("JSON: {e}"), None);
            p
        }
    }
}

#[cfg(test)]
#[path = "family_compose_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "family_compose_bench.rs"]
mod bench;
