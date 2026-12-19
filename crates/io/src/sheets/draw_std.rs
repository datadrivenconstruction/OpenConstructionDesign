// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Graphic standard of a drawing: line weights by role and scale, line types and the dimension
//! terminator of one drafting tradition (`data/graphic_standards.json`). The project's country
//! picks it; without a country, the sheet's own standard (ISO by default). A sheet with a pen
//! set of its own keeps that set's weights.

use std::sync::OnceLock;

use ddc_model::Model;
use serde_json::Value;

use super::{num, PenRow, PenSet, SheetError, Weights};

const DATA: &str = include_str!("../../data/graphic_standards.json");

/// Name prefix of the pen set a sheet draws with when it has none of its own.
pub const STD_PREFIX: &str = "std:";

/// Paper pattern (mm, on/off) of a hidden line and of a chain line when a profile names none.
const HIDDEN: [f64; 2] = [3.0, 1.5];
const CHAIN: [f64; 4] = [12.0, 3.0, 1.0, 3.0];

fn data() -> &'static Value {
    static PARSED: OnceLock<Value> = OnceLock::new();
    PARSED.get_or_init(|| serde_json::from_str(DATA).expect("graphic_standards.json is valid"))
}

/// One drafting tradition.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawStd {
    pub id: String,
    /// The norms it follows, for the legend and the AI.
    pub norm: String,
    /// `arrow`, `tick` or `dot`.
    pub terminator: String,
    /// Dash pattern of hidden and overhead lines, paper mm: on, off, ...
    pub hidden: Vec<f64>,
    /// Dash pattern of axes and centre lines, paper mm.
    pub chain: Vec<f64>,
    /// Weights by scale, as a pen set named `std:<id>`.
    pub pens: PenSet,
}

/// Ids of every profile, sorted.
pub fn profiles() -> Vec<String> {
    let mut v: Vec<String> = data()["profiles"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    v.sort();
    v
}

/// Profile of a country id (`us-ca` falls back to `us`); ISO for a country no tradition names.
pub fn profile_of_country(country: &str) -> String {
    let map = &data()["countries"];
    let c = country.trim().to_ascii_lowercase();
    let head = c.split('-').next().unwrap_or("");
    map.get(c.as_str())
        .or_else(|| map.get(head))
        .and_then(Value::as_str)
        .unwrap_or("iso")
        .to_string()
}

fn pattern(v: &Value, fallback: &[f64]) -> Vec<f64> {
    let p: Vec<f64> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .filter(|x| x.is_finite() && *x > 0.0)
        .collect();
    if p.len() >= 2 && p.len() % 2 == 0 {
        p
    } else {
        fallback.to_vec()
    }
}

impl DrawStd {
    /// The profile `id`.
    pub fn get(id: &str) -> Result<DrawStd, SheetError> {
        let Some(p) = data()["profiles"].get(id) else {
            return Err(SheetError(format!("unknown graphic standard '{id}'; allowed: {}", profiles().join(", "))));
        };
        let rows = p["rows"].as_array().cloned().unwrap_or_default();
        let n = rows.len();
        Ok(DrawStd {
            id: id.to_string(),
            norm: p["norm"].as_str().unwrap_or_default().to_string(),
            terminator: p["terminator"].as_str().unwrap_or("arrow").to_string(),
            hidden: pattern(&p["hidden"], &HIDDEN),
            chain: pattern(&p["chain"], &CHAIN),
            pens: PenSet {
                name: format!("{STD_PREFIX}{id}"),
                base: id.to_string(),
                rows: rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| PenRow { max: (i + 1 < n).then(|| num(r, "max")), w: Weights::of_row(r) })
                    .collect(),
            },
        })
    }

    /// The profile of the project's country; without one, that of the sheet's `standard`
    /// (ISO when the standard has no profile of its own).
    pub fn of_model(m: &Model, standard: &str) -> Result<DrawStd, SheetError> {
        let country = m.project_country().map_err(|e| SheetError(e.to_string()))?;
        let id = if country.is_empty() {
            if data()["profiles"].get(standard).is_some() {
                standard.to_string()
            } else {
                "iso".to_string()
            }
        } else {
            profile_of_country(&country)
        };
        DrawStd::get(&id)
    }

    /// The profile a sheet's pen set stands for: only the set a standard gave, not one a user made.
    pub fn of_pens(p: Option<&PenSet>) -> Option<DrawStd> {
        let id = p?.name.strip_prefix(STD_PREFIX)?;
        DrawStd::get(id).ok()
    }
}

/// Screen width in px of a paper weight at `px_per_mm`: true to scale when zoomed in; when the
/// sheet is small on screen, a floor that keeps the weights in their paper ratio.
pub fn screen_width(weight_mm: f64, px_per_mm: f64) -> f32 {
    let w = weight_mm.max(0.0);
    let floor = w / 0.13 * 0.45;
    (w * px_per_mm).max(floor).clamp(0.35, 8.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_has_a_hierarchy_at_every_scale() {
        for id in profiles() {
            let s = DrawStd::get(&id).unwrap();
            assert_eq!(s.pens.rows.len(), 4, "{id}");
            assert!(["arrow", "tick", "dot"].contains(&s.terminator.as_str()), "{id}");
            for r in &s.pens.rows {
                let w = &r.w;
                assert!(w.cut >= 1.39 * w.outline && w.outline > w.thin && w.thin >= w.hatch && w.hatch > 0.0, "{id} {w:?}");
                assert!(w.cut >= 1.9 * w.thin, "{id}: cut and thin lines must differ at a glance: {w:?}");
            }
            // coarser scales draw finer lines
            for p in s.pens.rows.windows(2) {
                assert!(p[0].w.cut > p[1].w.cut, "{id}");
            }
        }
    }

    #[test]
    fn each_country_maps_to_its_tradition_and_iso_is_the_fallback() {
        let pairs = [("de", "din"), ("uk", "bs"), ("us", "ncs"), ("us-ca", "ncs"), ("jp", "jis"), ("au", "as"), ("fr", "nf"), ("cn", "gb"), ("es", "iso"), ("xx", "iso"), ("", "iso")];
        for (c, want) in pairs {
            assert_eq!(profile_of_country(c), want, "{c}");
        }
        for id in data()["countries"].as_object().unwrap().values() {
            assert!(DrawStd::get(id.as_str().unwrap()).is_ok(), "{id}");
        }
        assert!(DrawStd::get("nope").is_err());
    }

    #[test]
    fn a_profile_pen_set_is_known_by_its_name_and_a_user_set_is_not() {
        let s = DrawStd::get("din").unwrap();
        assert_eq!(DrawStd::of_pens(Some(&s.pens)).map(|d| d.id), Some("din".to_string()));
        let own = PenSet { name: "din".into(), ..s.pens.clone() };
        assert!(DrawStd::of_pens(Some(&own)).is_none());
        assert!(DrawStd::of_pens(None).is_none());
    }

    #[test]
    fn the_screen_keeps_the_weights_apart_when_the_sheet_is_small() {
        // a whole A1 sheet in a 800 px window: about one px per mm
        let (cut, thin) = (screen_width(0.5, 0.95), screen_width(0.13, 0.95));
        assert!(cut >= 3.0 * thin, "{cut} {thin}");
        // zoomed in, true to scale
        assert!((screen_width(0.5, 10.0) - 5.0).abs() < 1e-6);
        assert!(screen_width(5.0, 10.0) <= 8.0);
    }
}
