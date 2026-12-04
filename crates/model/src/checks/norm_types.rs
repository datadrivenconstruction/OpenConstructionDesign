// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type library of a country pack (`<id>/types.json`): typical build-ups of walls, slabs and
//! roofs, door and window sizes, stair norms, pipe and duct sizes. Data, not code. Every type
//! names its source, its confidence and whether a number was checked against its clause; a
//! value nobody checked says so (`verified: false`) and never claims `high` confidence.
//! Lengths are metres; `orig` keeps the figure as the country writes it (mm, in, ft).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as J;

use super::norm_pack::{orig_problem, unit_problem};

pub const KINDS: [&str; 8] = ["door", "duct", "pipe", "roof", "slab", "stair", "wall", "window"];
pub const CONFIDENCE: [&str; 3] = ["high", "medium", "low"];
/// How a pipe is named: ISO/EN nominal diameter, DN with the inch size, JIS "A" size,
/// outside diameter in mm (copper, plastics), NPS inch size.
pub const PIPE_SYSTEMS: [&str; 5] = ["dn", "dn_inch", "jis_a", "metric_od", "nps"];

/// Layered kinds carry `layers`; the others carry `values`.
pub fn layered(kind: &str) -> bool {
    matches!(kind, "wall" | "slab" | "roof")
}

/// (key, lowest, highest, required) of the numbers of a sized kind, in metres.
fn fields(kind: &str) -> &'static [(&'static str, f64, f64, bool)] {
    match kind {
        "door" => &[("width", 0.5, 3.5, true), ("height", 1.5, 3.5, true)],
        "window" => &[("width", 0.2, 6.0, true), ("height", 0.2, 4.0, true), ("sill", 0.0, 2.0, true)],
        "stair" => &[("riser_max", 0.05, 0.30, true), ("going_min", 0.15, 0.50, true), ("width_min", 0.5, 3.0, false)],
        "pipe" => &[("od", 0.005, 1.5, true)],
        "duct" => &[("diameter", 0.05, 2.5, false), ("width", 0.05, 3.0, false), ("height", 0.05, 3.0, false)],
        _ => &[],
    }
}

/// One type of a country's library.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibType {
    pub id: String,
    pub kind: String,
    pub name: String,
    /// (material, thickness m), outside first; walls, slabs and roofs.
    pub layers: Vec<(String, f64)>,
    /// Sizes in metres by key (see `fields`); doors, windows, stairs, pipes, ducts.
    pub values: BTreeMap<String, f64>,
    /// Pipes: the name the trade uses ("DN 50", "NPS 2", "15A").
    pub designation: String,
    pub system: String,
    pub source: String,
    /// The standard or practice the figures follow, in our words.
    pub basis: String,
    pub clause: String,
    pub verified: bool,
    pub confidence: String,
    pub note: String,
    /// The pack that owns the entry.
    pub pack: String,
}

impl LibType {
    pub fn total_thickness(&self) -> f64 {
        self.layers.iter().map(|l| l.1).sum()
    }
}

fn st(v: &J, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// Reads one entry that passed `type_problems`.
pub fn lib_type(v: &J) -> LibType {
    LibType {
        id: st(v, "id"),
        kind: st(v, "kind"),
        name: st(v, "name"),
        layers: v["layers"]
            .as_array()
            .map(|a| a.iter().map(|l| (st(l, "material"), l["thickness"].as_f64().unwrap_or(0.0))).collect())
            .unwrap_or_default(),
        values: v["values"]
            .as_object()
            .map(|m| m.iter().filter_map(|(k, x)| x.as_f64().map(|n| (k.clone(), n))).collect())
            .unwrap_or_default(),
        designation: st(v, "designation"),
        system: st(v, "system"),
        source: st(v, "source"),
        basis: st(v, "basis"),
        clause: st(v, "clause"),
        verified: v["verified"].as_bool().unwrap_or(false),
        confidence: st(v, "confidence"),
        note: st(v, "note"),
        pack: st(v, "_pack"),
    }
}

fn need(v: &J, k: &str, at: &str, out: &mut Vec<String>) {
    if v[k].as_str().is_none_or(|x| x.trim().is_empty()) {
        out.push(format!("{at}: `{k}` is required"));
    }
}

/// Schema problems of one pack's `types.json`: ids, kinds, units, ranges, source, confidence.
pub fn type_problems(pack: &str, items: &[J]) -> Vec<String> {
    let mut out = vec![];
    let mut seen = BTreeSet::new();
    for (i, v) in items.iter().enumerate() {
        let id = st(v, "id");
        let at = format!("{pack}/types.json #{i} {id}");
        need(v, "id", &at, &mut out);
        if !id.is_empty() && !seen.insert(id.clone()) {
            out.push(format!("{at}: id used twice"));
        }
        if v["disabled"].as_bool() == Some(true) {
            continue;
        }
        let kind = st(v, "kind");
        if !KINDS.contains(&kind.as_str()) {
            out.push(format!("{at}: kind {kind:?} is not one of {KINDS:?}"));
            continue;
        }
        need(v, "name", &at, &mut out);
        need(v, "source", &at, &mut out);
        need(v, "basis", &at, &mut out);
        if st(v, "name").chars().count() > 80 || st(v, "basis").chars().count() > 200 || st(v, "note").chars().count() > 300 {
            out.push(format!("{at}: name, basis or note too long"));
        }
        let verified = match v["verified"].as_bool() {
            Some(b) => b,
            None => {
                out.push(format!("{at}: `verified` must be true or false"));
                false
            }
        };
        let conf = st(v, "confidence");
        if !CONFIDENCE.contains(&conf.as_str()) {
            out.push(format!("{at}: confidence {conf:?} is not one of {CONFIDENCE:?}"));
        } else if verified && st(v, "clause").trim().is_empty() {
            out.push(format!("{at}: a verified type names its clause"));
        } else if !verified && conf == "high" {
            out.push(format!("{at}: an unverified type is never high confidence"));
        }
        if !verified && st(v, "note").trim().is_empty() {
            out.push(format!("{at}: an unverified type says in `note` what is unchecked"));
        }
        if ["quote", "verbatim", "excerpt", "source_text"].iter().any(|k| !v[*k].is_null()) {
            out.push(format!("{at}: store figures and our own words, never the text of a standard"));
        }
        if layered(&kind) {
            layer_problems(v, &at, &mut out);
        } else {
            value_problems(&kind, v, &at, &mut out);
        }
    }
    out
}

fn layer_problems(v: &J, at: &str, out: &mut Vec<String>) {
    if !v["values"].is_null() {
        out.push(format!("{at}: a layered type has `layers`, not `values`"));
    }
    let Some(layers) = v["layers"].as_array().filter(|a| !a.is_empty() && a.len() <= 12) else {
        out.push(format!("{at}: `layers` holds 1 to 12 layers"));
        return;
    };
    let mut total = 0.0;
    for (n, l) in layers.iter().enumerate() {
        need(l, "material", &format!("{at} layer {n}"), out);
        match l["thickness"].as_f64() {
            Some(t) if (0.001..=2.0).contains(&t) => total += t,
            _ => out.push(format!("{at} layer {n}: thickness is a number of metres, 0.001 to 2 (mm typed as m?)")),
        }
    }
    if total > 2.0 {
        out.push(format!("{at}: the layers add up to {total} m"));
    }
}

fn value_problems(kind: &str, v: &J, at: &str, out: &mut Vec<String>) {
    if !v["layers"].is_null() {
        out.push(format!("{at}: a {kind} has `values`, not `layers`"));
    }
    let Some(vals) = v["values"].as_object() else {
        out.push(format!("{at}: `values` is required"));
        return;
    };
    let table = fields(kind);
    for k in vals.keys() {
        if !table.iter().any(|f| f.0 == k) {
            out.push(format!("{at}: `{k}` is not a {kind} size"));
        }
    }
    for (k, lo, hi, req) in table {
        match vals.get(*k) {
            None if *req => out.push(format!("{at}: `{k}` is required")),
            None => {}
            Some(x) => {
                if let Some(p) = unit_problem("m", x) {
                    out.push(format!("{at}: {k}: {p}"));
                } else if !x.as_f64().is_some_and(|n| n >= *lo && n <= *hi) {
                    out.push(format!("{at}: {k} {x} m is outside {lo}..{hi} m"));
                } else if let Some(o) = v["orig"].get(*k).filter(|o| !o.is_null()) {
                    if let Some(p) = orig_problem(o, x, "m") {
                        out.push(format!("{at}: {k}: {p}"));
                    }
                }
            }
        }
    }
    if let Some(o) = v["orig"].as_object() {
        for k in o.keys() {
            if !vals.contains_key(k) {
                out.push(format!("{at}: orig `{k}` has no value"));
            }
        }
    }
    if kind == "duct" {
        let has = |k: &str| vals.contains_key(k);
        if has("diameter") == (has("width") || has("height")) || has("width") != has("height") {
            out.push(format!("{at}: a duct is round (`diameter`) or rectangular (`width` and `height`)"));
        }
    }
    if kind == "pipe" {
        need(v, "designation", at, out);
        let sys = st(v, "system");
        if !PIPE_SYSTEMS.contains(&sys.as_str()) {
            out.push(format!("{at}: pipe system {sys:?} is not one of {PIPE_SYSTEMS:?}"));
        }
    }
}
