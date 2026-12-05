// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Offline cost estimate of the layer rows: quantity of the unit of the material rate times the
//! rate. Used where no ERP is linked; the ERP stays the source of prices. A layer whose material
//! has no rate, or whose rate unit asks for a quantity a layer does not have (length, pieces),
//! is listed as unpriced with its quantity and counts for nothing, so the total never hides a gap:
//! `Estimate::complete` is false and `Estimate::note` says how much of the volume is priced.

use std::collections::{BTreeMap, BTreeSet};

use ddc_model::Model;

use super::{quantity_for_unit, LayerRow};

#[derive(Clone, Debug, PartialEq)]
pub struct EstimateLine {
    pub layer: LayerRow,
    pub unit: String,
    pub qty: f64,
    pub rate: f64,
    pub cost: f64,
}

/// Why a material is not in the total.
#[derive(Clone, Debug, PartialEq)]
pub enum GapReason {
    /// The material has no rate.
    NoRate,
    /// The rate is per `unit`, a quantity the layers do not have (length, pieces, mass without density).
    UnitNotAvailable(String),
}

/// One material left out of the total, with the quantity that was not priced.
#[derive(Clone, Debug, PartialEq)]
pub struct EstimateGap {
    pub material: String,
    pub reason: GapReason,
    pub layers: usize,
    pub area_m2: f64,
    pub volume_m3: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Estimate {
    pub lines: Vec<EstimateLine>,
    pub total: f64,
    /// Materials that have a quantity but no usable rate, sorted.
    pub unpriced: Vec<String>,
    /// The same materials with their quantities, sorted by material.
    pub gaps: Vec<EstimateGap>,
    /// Volume of all layers and of the layers that are priced, m3.
    pub volume_m3: f64,
    pub priced_volume_m3: f64,
}

impl Estimate {
    /// True when every layer is priced: only then is `total` the cost of the model.
    pub fn complete(&self) -> bool {
        self.gaps.is_empty()
    }

    /// Share of the layer volume that is priced, 0..=100; 100 when there is no volume.
    pub fn priced_percent(&self) -> f64 {
        if self.volume_m3 > 0.0 {
            (100.0 * self.priced_volume_m3 / self.volume_m3).clamp(0.0, 100.0)
        } else if self.complete() {
            100.0
        } else {
            0.0
        }
    }

    /// The warning that goes with the total in `lang` (a locale such as `de`); `None` when complete.
    pub fn note(&self, lang: &str) -> Option<String> {
        if self.complete() {
            return None;
        }
        let list = self.gaps.iter().map(|g| format!("{} ({:.2} m3)", g.material, g.volume_m3)).collect::<Vec<_>>().join(", ");
        let pct = format!("{:.0}", self.priced_percent().floor());
        Some(crate::words::text_with(
            lang,
            "io.w.est_incomplete",
            &[("n", &self.gaps.len().to_string()), ("list", &list), ("pct", &pct)],
        ))
    }

    /// Cost per (storey, material), storeys and materials sorted; no storey is the empty string.
    pub fn by_storey_material(&self) -> BTreeMap<(String, String), f64> {
        let mut out = BTreeMap::new();
        for l in &self.lines {
            *out.entry((l.layer.storey.clone().unwrap_or_default(), l.layer.material.clone())).or_insert(0.0) += l.cost;
        }
        out
    }
}

pub fn estimate(m: &Model, layers: &[LayerRow]) -> Result<Estimate, String> {
    let mut rates = BTreeMap::new();
    let mut est = Estimate::default();
    let mut unpriced = BTreeSet::new();
    let mut gaps: BTreeMap<String, EstimateGap> = BTreeMap::new();
    for l in layers {
        est.volume_m3 += l.volume_m3;
        if !rates.contains_key(&l.material) {
            rates.insert(l.material.clone(), m.material_rate(&l.material).map_err(|e| e.to_string())?);
        }
        let Some(r) = &rates[&l.material] else {
            unpriced.insert(l.material.clone());
            leave_out(&mut gaps, l, GapReason::NoRate);
            continue;
        };
        match quantity_for_unit(&r.unit, Some(l.area_net_m2), Some(l.volume_m3), None, None, l.mass_kg) {
            Some(qty) => {
                let cost = qty * r.value;
                est.total += cost;
                est.priced_volume_m3 += l.volume_m3;
                est.lines.push(EstimateLine { layer: l.clone(), unit: r.unit.clone(), qty, rate: r.value, cost });
            }
            None => {
                unpriced.insert(l.material.clone());
                leave_out(&mut gaps, l, GapReason::UnitNotAvailable(r.unit.clone()));
            }
        }
    }
    est.unpriced = unpriced.into_iter().collect();
    est.gaps = gaps.into_values().collect();
    Ok(est)
}

fn leave_out(gaps: &mut BTreeMap<String, EstimateGap>, l: &LayerRow, reason: GapReason) {
    let g = gaps.entry(l.material.clone()).or_insert_with(|| EstimateGap {
        material: l.material.clone(),
        reason,
        layers: 0,
        area_m2: 0.0,
        volume_m3: 0.0,
    });
    g.layers += 1;
    g.area_m2 += l.area_net_m2;
    g.volume_m3 += l.volume_m3;
}
