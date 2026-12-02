// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Suggested cost items for types and materials, from a data table (`data/cost_items.json`).
//!
//! A text that carries the code of an item as a whole word (`wall-ext-03.30.10`) maps to that
//! item. Otherwise the item whose words occur most often among the words of the text wins; a
//! word of four or more letters also matches the start of a longer word. The unit of the item
//! says which quantity of the element is the cost quantity. The result is a suggestion for the
//! estimator to confirm, not a price.

use std::sync::OnceLock;

const BUILTIN: &str = include_str!("../../data/cost_items.json");

#[derive(Clone, Debug, PartialEq)]
pub struct CostItem {
    pub code: String,
    pub name: String,
    /// `m2`, `m3`, `m`, `pcs` or `kg`.
    pub unit: String,
    pub words: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CostTable {
    pub version: u32,
    pub items: Vec<CostItem>,
}

/// How an item was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchBy {
    Code,
    Words,
}

impl MatchBy {
    pub fn as_str(self) -> &'static str {
        match self {
            MatchBy::Code => "code",
            MatchBy::Words => "words",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CostMatch {
    pub item: CostItem,
    pub by: MatchBy,
}

const UNITS: [&str; 5] = ["m2", "m3", "m", "pcs", "kg"];

fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '.'))
        .map(|t| t.trim_matches('.').to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

impl CostTable {
    pub fn parse(json: &str) -> Result<CostTable, String> {
        let j: serde_json::Value =
            serde_json::from_str(json).map_err(|e| format!("cost table: {e}"))?;
        let text = |o: &serde_json::Value, k: &str| o[k].as_str().map(str::to_string);
        let mut items = vec![];
        for o in j["items"].as_array().ok_or("cost table: no items")? {
            let (code, name, unit) = (
                text(o, "code").unwrap_or_default(),
                text(o, "name").unwrap_or_default(),
                text(o, "unit").unwrap_or_default(),
            );
            if code.trim().is_empty() || !UNITS.contains(&unit.as_str()) {
                return Err(format!(
                    "cost table: item '{name}' needs a code and a unit of {UNITS:?}"
                ));
            }
            let words = o["words"]
                .as_array()
                .map(|w| {
                    w.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            items.push(CostItem {
                code,
                name,
                unit,
                words,
            });
        }
        Ok(CostTable {
            version: j["version"].as_u64().unwrap_or(1) as u32,
            items,
        })
    }

    /// The table shipped with the editor.
    pub fn builtin() -> &'static CostTable {
        static T: OnceLock<CostTable> = OnceLock::new();
        T.get_or_init(|| CostTable::parse(BUILTIN).expect("data/cost_items.json is valid"))
    }

    /// Best item for the texts (type name, material, ...) in the order given: a code in any text
    /// first, then words, earlier texts first.
    pub fn find(&self, texts: &[&str]) -> Option<CostMatch> {
        let toks: Vec<Vec<String>> = texts.iter().map(|t| tokens(t)).collect();
        for tk in &toks {
            for it in &self.items {
                let code = it.code.to_lowercase();
                if tk.contains(&code) {
                    return Some(CostMatch {
                        item: it.clone(),
                        by: MatchBy::Code,
                    });
                }
            }
        }
        for tk in &toks {
            let mut best: Option<(usize, &CostItem)> = None;
            for it in &self.items {
                let score = it
                    .words
                    .iter()
                    .filter(|w| {
                        let w = w.to_lowercase();
                        tk.iter()
                            .any(|t| *t == w || (w.chars().count() >= 4 && t.starts_with(&w)))
                    })
                    .count();
                if score > best.map_or(0, |b| b.0) {
                    best = Some((score, it));
                }
            }
            if let Some((_, it)) = best {
                return Some(CostMatch {
                    item: it.clone(),
                    by: MatchBy::Words,
                });
            }
        }
        None
    }
}

/// The quantity a unit asks for; `None` when the element has none of it.
pub fn quantity_for_unit(
    unit: &str,
    area: Option<f64>,
    volume: Option<f64>,
    length: Option<f64>,
    count: Option<f64>,
    mass: Option<f64>,
) -> Option<f64> {
    match unit {
        "m2" => area,
        "m3" => volume,
        "m" => length,
        "pcs" => count,
        "kg" => mass,
        _ => None,
    }
}
