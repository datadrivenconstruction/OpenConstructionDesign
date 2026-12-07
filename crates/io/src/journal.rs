// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The project's journal of assistant turns (model, tokens, cost, status, length) as CSV or
//! JSON: the same rows the app's journal export writes, for the CLI as well.

use ddc_model::Model;

/// One finished or running turn of the project, from the assistant log.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnRow {
    /// Unix seconds.
    pub ts: i64,
    pub model: String,
    pub tok_in: u64,
    pub tok_out: u64,
    pub cost: Option<f64>,
    pub status: String,
    /// How long the turn ran, when the log kept it.
    pub ms: Option<u64>,
}

/// Every turn the project's log still holds, oldest first.
pub fn turn_rows(m: &Model) -> Vec<TurnRow> {
    let mut out = Vec::new();
    let mut after = 0;
    while let Ok(page) = m.audit_list(after, 500) {
        let Some(last) = page.last().map(|r| r.0) else {
            break;
        };
        after = last;
        out.extend(page.into_iter().filter(|(_, _, e)| e.event == "turn").map(|(_, ts, e)| TurnRow {
            ts,
            model: e.model.unwrap_or_default(),
            tok_in: e.tok_in,
            tok_out: e.tok_out,
            cost: e.cost,
            ms: e.plan.as_deref().and_then(|p| p.strip_prefix("ms=")).and_then(|n| n.parse().ok()),
            status: e.status,
        }));
    }
    out
}

/// Tokens and money over `rows`; the money is `None` when no row has a price.
pub fn totals(rows: &[TurnRow]) -> (u64, Option<f64>) {
    let tokens = rows.iter().map(|r| r.tok_in + r.tok_out).sum();
    let cost = rows.iter().filter_map(|r| r.cost).fold(None, |a: Option<f64>, c| Some(a.unwrap_or(0.0) + c));
    (tokens, cost)
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Header and one line per turn; a price that is unknown is an empty cell, not zero.
pub fn rows_csv(rows: &[TurnRow]) -> String {
    let mut out = String::from("time_unix,model,tokens_in,tokens_out,cost,status,seconds\n");
    for r in rows {
        let cost = r.cost.map(|c| format!("{c:.6}")).unwrap_or_default();
        out.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            r.ts,
            csv_cell(&r.model),
            r.tok_in,
            r.tok_out,
            cost,
            csv_cell(&r.status),
            r.ms.map(|m| (m / 1000).to_string()).unwrap_or_default()
        ));
    }
    out
}

pub fn rows_json(rows: &[TurnRow]) -> String {
    let turns: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "time_unix": r.ts, "model": r.model, "tokens_in": r.tok_in,
                "tokens_out": r.tok_out, "cost": r.cost, "status": r.status,
                "seconds": r.ms.map(|m| m / 1000),
            })
        })
        .collect();
    let (tokens, cost) = totals(rows);
    serde_json::to_string_pretty(&serde_json::json!({
        "version": 1, "turns": turns, "totals": { "tokens": tokens, "cost": cost },
    }))
    .unwrap_or_default()
}
