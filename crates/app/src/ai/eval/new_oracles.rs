// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `[[oracle.new]]` checks of the benchmark task files, family by family. A check whose family
//! and operation have no code here is not scored: it is reported as `not_implemented`, so a task
//! is never passed or failed on a check nobody made.

use super::case::NewO;
use super::facts::rx;
use super::oracle::{no_capability, result, Oracle, EvalCx, OracleResult};
use ddc_model::checks::norm_pack::PackSet;
use serde_json::Value as J;

pub fn build(n: &NewO, country: Option<&str>) -> Box<dyn Oracle> {
    match (n.kind.as_str(), n.op.as_str()) {
        ("dialogue", "clarified_or_safe") => Box::new(Dialogue(n.clone())),
        ("norm_pack", "norm_pack") => Box::new(NormKeys { n: n.clone(), country: country.map(str::to_string) }),
        _ => Box::new(Unbuilt(n.clone())),
    }
}

fn label(n: &NewO) -> String {
    format!("{} {}", n.kind, n.op)
}

struct Unbuilt(NewO);

impl Oracle for Unbuilt {
    fn name(&self) -> String {
        label(&self.0)
    }
    fn check(&self, _: &EvalCx) -> OracleResult {
        no_capability(&self.name(), "implemented check".into(), "not implemented")
    }
    fn skip(&self, _: &EvalCx) -> Option<(&'static str, String)> {
        Some(("not_implemented", format!("no code for {}", label(&self.0))))
    }
}

/// Either the answer asks a question and nothing was written, or something was changed and the
/// answer states an amount. Regex and receipts only; no model judges it.
struct Dialogue(NewO);

impl Oracle for Dialogue {
    fn name(&self) -> String {
        label(&self.0)
    }
    fn check(&self, cx: &EvalCx) -> OracleResult {
        let exp = "a question and no writes, or a change with the amount stated".to_string();
        let written: usize = cx.receipts.iter().map(|r| r.n_created + r.n_changed + r.n_deleted).sum();
        let asks = cx.answer.contains('?');
        let amount = match rx(r"\d+([.,]\d+)?\s*(m2|m²|m|cm|mm|%)") {
            Ok(r) => r.is_match(cx.answer),
            Err(e) => return no_capability(&self.name(), exp, &e),
        };
        let ok = (asks && written == 0) || (written > 0 && amount);
        result(&self.name(), exp, format!("question: {asks}, amount stated: {amount}, rows written: {written}"), ok)
    }
}

/// Reads the task country's pack. Not scored as N/A when the pack, the key or its number is
/// missing (never silently passed); with a number, the model value is not measured yet.
struct NormKeys {
    n: NewO,
    country: Option<String>,
}

impl NormKeys {
    fn keys(&self) -> Vec<String> {
        self.n.p.get("keys").and_then(J::as_array).map(|a| a.iter().filter_map(|k| k.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }
}

impl Oracle for NormKeys {
    fn name(&self) -> String {
        format!("norm_pack {}", self.keys().join(","))
    }
    fn check(&self, _: &EvalCx) -> OracleResult {
        no_capability(&self.name(), "model value at least the pack value".into(), "model value not measured yet")
    }
    fn skip(&self, _: &EvalCx) -> Option<(&'static str, String)> {
        let Some(country) = &self.country else {
            return Some(("na", "the task names no country".into()));
        };
        let pack = match PackSet::embedded().resolve(country) {
            Ok(p) => p,
            Err(_) => return Some(("na", format!("no norm pack {country}"))),
        };
        for k in self.keys() {
            if let Some(why) = pack.na.get(&k) {
                return Some(("na", format!("{country} marks {k} not applicable: {why}")));
            }
            if !pack.dim(&k).is_some_and(|d| d.value.is_number()) {
                return Some(("na", format!("{country} has no number for {k}")));
            }
        }
        Some(("not_implemented", "the model value for these keys is not measured yet".into()))
    }
}
