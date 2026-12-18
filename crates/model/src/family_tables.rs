// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `tables` of a `define_family` JSON: a catalogue goes in once, as CSV, and comes out as a size
//! table of the family, the parameters that read it and one type per row.
//!
//! ```json
//! {"name": "Coupling", "unit": "mm",
//!  "tables": [{"name": "Sizes", "key": "DN", "match": "exact", "types": "DN{DN}",
//!              "csv": "DN (mm),D (mm),Bolts\n50,165,4\n80,200,8"}],
//!  "forms": [{"name": "Body", "extrude": {"circle": [0, 0, "D / 2"]}, "z": [0, "DN"]}]}
//! ```
//! `key` names one column or several (the first column when left out), `match` is exact, lower,
//! upper or linear, `types` is a name pattern, or false for no types; a row joins the listed type
//! of its name, which keeps its other values. A column without a
//! parameter of its name gets one; a parameter with a formula of its own keeps it.

use std::collections::HashMap;

use ddc_geom::component::catalog::{self, CatalogError};
use ddc_geom::component::define::Rejection;
use ddc_geom::component::table::{self, Mode, Table, MAX_TYPES};
use ddc_geom::component::{Kind, Value};
use serde_json::{json, Map, Value as J};

use crate::family_compose::{kind_of, problem, Prepared};

/// The table of one `tables` item; `kind` tells the kind of the parameter a column is named after.
pub(crate) fn read(
    v: &J,
    path: &str,
    length: &str,
    kind: &dyn Fn(&str) -> Option<Kind>,
) -> Result<(Table, Vec<CatalogError>), Rejection> {
    let no = |at: &str, msg: String| Rejection { path: format!("{path}{at}"), code: "table", msg, test: None };
    let name = v["name"].as_str().unwrap_or("Sizes");
    let csv = match &v["csv"] {
        J::String(s) => s.clone(),
        J::Array(a) => a.iter().filter_map(|l| l.as_str()).collect::<Vec<_>>().join("\n"),
        _ => return Err(no("/csv", "csv is the table as text: a header \"DN (mm),D (mm),N\", then one line per row".into())),
    };
    let keys: Vec<String> = match &v["key"] {
        J::Null => vec![],
        J::String(s) => s.split(',').map(|k| k.trim().to_string()).collect(),
        J::Array(a) if a.iter().all(|k| k.is_string()) => a.iter().filter_map(|k| k.as_str().map(str::to_string)).collect(),
        _ => return Err(no("/key", "key is a column name or a list of them".into())),
    };
    let bad = |e: CatalogError| {
        let line = if e.line > 0 { format!("line {}: ", e.line) } else { String::new() };
        no("/csv", format!("{line}{}", e.msg))
    };
    let sheet = catalog::read_sheet(&csv).map_err(bad)?;
    let num = catalog::plain_num(&sheet);
    table::import(&sheet, &table::Import { name, keys: &keys, length, num: &num, kind }).map_err(bad)
}

/// Reads every table, gives each column its parameter and makes the types. What is left in
/// `tables` is the table alone, its units written out.
pub(crate) fn expand(o: &mut Map<String, J>, unit: Option<&str>, p: &mut Prepared) {
    let Some(items) = o.remove("tables") else { return };
    let items = match items {
        J::Array(a) => a,
        one @ J::Object(_) => vec![one],
        _ => return problem(p, "/tables/0", "schema", "tables is a list of {name, csv, key, match, types}", None),
    };
    let mut params = o.get("params").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut types = o.get("types").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let own_types = !types.is_empty() || o.contains_key("sizes");
    let mut out = vec![];
    for (i, v) in items.iter().enumerate() {
        let path = format!("/tables/{i}");
        let find = |n: &str| {
            let same = |q: &&J| q["name"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(n));
            params.iter().find(|q| q["name"].as_str() == Some(n)).or_else(|| params.iter().find(same))
        };
        let kind = |n: &str| find(n).and_then(kind_of);
        let (mut t, notes) = match read(v, &path, unit.unwrap_or_default(), &kind) {
            Ok(t) => t,
            Err(r) => {
                problem(p, r.path, r.code, r.msg, None);
                continue;
            }
        };
        p.repairs.extend(notes.into_iter().map(|n| format!("table {}: {}", t.name, n.msg)));
        for c in &mut t.cols {
            if let Some(n) = find(&c.name).and_then(|q| q["name"].as_str()) {
                c.name = n.to_string();
            }
        }
        let mode = match v["match"].as_str() {
            None => Mode::Exact,
            Some(m) => match Mode::parse(m) {
                Some(m) => m,
                None => {
                    problem(p, format!("{path}/match"), "schema", format!("unknown match {m}"), Some("exact, lower, upper or linear".into()));
                    continue;
                }
            },
        };
        let keys: Vec<String> = t.keys().map(|c| c.name.clone()).collect();
        declare(&mut params, &t, mode, &keys);
        let pattern = v["types"].as_str();
        let wanted = match &v["types"] {
            J::Null => !own_types && types.is_empty(),
            x => x.as_bool() != Some(false),
        };
        if wanted {
            if t.rows() + types.len() > MAX_TYPES {
                let m = format!("{} rows give too many types, {MAX_TYPES} at most", t.rows());
                problem(p, format!("{path}/types"), "schema", m, Some("\"types\": false, then list the types in use".into()));
                continue;
            }
            let mut listed: HashMap<String, usize> =
                types.iter().enumerate().filter_map(|(k, q)| Some((q["name"].as_str()?.replace('"', "'"), k))).collect();
            let mut joined = 0;
            for r in 0..t.rows() {
                match table::type_name(&t, r, pattern) {
                    // taken once: two rows of one name stay an error
                    Ok(n) if listed.get(&n).is_some_and(|k| join(&mut types[*k], key_values(&t, r))) => {
                        listed.remove(&n);
                        joined += 1;
                    }
                    Ok(n) => types.push(json!({"name": n, "values": key_values(&t, r)})),
                    Err(m) => {
                        problem(p, format!("{path}/types"), "schema", m, None);
                        break;
                    }
                }
            }
            let with = if joined > 0 { format!(", {joined} of them joined with the listed type of that name") } else { String::new() };
            p.repairs.push(format!("table {}: {} types{with}", t.name, t.rows()));
        }
        out.push(json!({"name": t.name, "key": keys, "csv": t.csv()}));
    }
    if !types.is_empty() {
        o.insert("types".into(), J::Array(types));
    }
    o.insert("params".into(), J::Array(params));
    o.insert("tables".into(), J::Array(out));
}

/// Sets the row's values on a listed type and keeps its others.
fn join(ty: &mut J, row: Map<String, J>) -> bool {
    let Some(o) = ty.as_object_mut() else { return false };
    let Some(values) = o.entry("values").or_insert_with(|| json!({})).as_object_mut() else { return false };
    values.retain(|n, _| !row.keys().any(|k| k.eq_ignore_ascii_case(n)));
    values.extend(row);
    true
}

/// Key cells of a row, each with the unit of its column.
fn key_values(t: &Table, row: usize) -> Map<String, J> {
    t.cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.key)
        .map(|(k, c)| (c.name.clone(), cell(t, row, k)))
        .collect()
}

fn cell(t: &Table, row: usize, col: usize) -> J {
    let c = &t.cols[col];
    match t.value(row, col) {
        Some(Value::Num(_)) if !c.unit.is_empty() => json!(format!("{}{}", t.cell(row, col), c.unit)),
        Some(Value::Num(x)) => json!(x),
        // a type keeps its texts between double quotes
        _ => json!(t.cell(row, col).replace('"', "'")),
    }
}

/// A parameter per column: a key takes the first row as its default, the others read the table.
fn declare(params: &mut Vec<J>, t: &Table, mode: Mode, keys: &[String]) {
    for (k, c) in t.cols.iter().enumerate() {
        let at = params.iter().position(|q| q["name"].as_str() == Some(c.name.as_str()));
        let at = at.unwrap_or_else(|| {
            params.push(json!({"name": c.name, "type": c.kind.name()}));
            if c.key && !c.unit.is_empty() {
                params.last_mut().expect("pushed")["unit"] = json!(c.unit);
            }
            params.len() - 1
        });
        let Some(q) = params[at].as_object_mut() else { continue };
        let has = |q: &Map<String, J>, n: &str| q.get(n).is_some_and(|v| !v.is_null());
        if !has(q, "type") && !has(q, "kind") {
            q.insert("type".into(), json!(c.kind.name()));
        }
        if ["formula", "expression", "expr"].iter().any(|n| has(q, n)) {
            continue;
        }
        if c.key {
            if !has(q, "default") && !has(q, "value") {
                q.insert("default".into(), cell(t, 0, k));
            }
            continue;
        }
        let mode = if c.kind.is_text() && mode == Mode::Linear { Mode::Exact } else { mode };
        q.remove("default");
        q.remove("value");
        q.insert("formula".into(), json!(table::formula(t, &c.name, mode, keys)));
    }
}

#[cfg(test)]
#[path = "family_tables_tests.rs"]
mod tests;
