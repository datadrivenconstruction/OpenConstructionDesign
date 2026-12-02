// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Takeoff: material layers of walls, slabs, roofs and ceilings, suggested cost items, and the
//! offline estimate. The ERP export (`elements_parquet`) and the estimate workbook read the same
//! rows from here.

mod cost_map;
mod estimate;
mod layers;
mod workbook;

#[cfg(test)]
mod tests;

pub use cost_map::{quantity_for_unit, CostItem, CostMatch, CostTable, MatchBy};
pub use estimate::{estimate, Estimate, EstimateLine};
pub use layers::{
    collect_layers, collect_layers_ro, layer_function, layers_json, CostSuggestion, LayerRow,
    LAYERS_FORMAT, LAYERS_PROP,
};
pub use workbook::write_estimate_xlsx;

use ddc_model::Model;
use rusqlite::types::Value;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn has_table(m: &Model, t: &str) -> bool {
    m.sql()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [t],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false)
}

pub fn run(m: &Model, sql: &str) -> Result<Vec<Vec<Value>>, String> {
    let mut st = m.sql().prepare(sql).map_err(err)?;
    let n = st.column_count();
    let mut q = st.query([]).map_err(err)?;
    let mut out = vec![];
    while let Some(r) = q.next().map_err(err)? {
        out.push(
            (0..n)
                .map(|i| r.get::<_, Value>(i))
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?,
        );
    }
    Ok(out)
}

pub fn f(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Real(x) => Some(*x),
        _ => None,
    }
}

pub fn i(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(*i),
        Value::Real(x) if x.fract() == 0.0 => Some(*x as i64),
        _ => None,
    }
}

pub fn s(v: &Value) -> Option<String> {
    match v {
        Value::Text(t) if !t.is_empty() => Some(t.clone()),
        _ => None,
    }
}
