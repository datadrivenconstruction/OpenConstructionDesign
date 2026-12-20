// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Offline cost estimate of the layer rows: quantity of the unit of the material rate times the
//! rate. Used where no ERP is linked; the ERP stays the source of prices. A layer whose material
//! has no rate, or whose rate unit asks for a quantity a layer does not have (length, pieces),
//! is listed as unpriced with its quantity and counts for nothing, so the total never hides a gap:
//! `Estimate::complete` is false and `Estimate::note` says how much of the volume is priced.
//! Members (columns, beams) are priced like layers: one row each with its volume, surface,
//! length, mass (volume times the density of its material) and one piece. A material with a
//! piece volume (a brick with its joint) turns the volume of its layers into pieces.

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

/// One column or beam as a whole, from the member quantity tables.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberQty {
    pub element_key: String,
    /// `Column` or `Beam`.
    pub element_type: String,
    pub storey: Option<String>,
    pub type_name: String,
    pub material: String,
    pub length_m: Option<f64>,
    pub surface_m2: f64,
    pub volume_m3: f64,
}

pub fn estimate(m: &Model, layers: &[LayerRow]) -> Result<Estimate, String> {
    estimate_with(m, layers, &[])
}

/// The estimate of layers and members together; a member line carries a layer row with
/// `layer_index` 0 and no thickness.
pub fn estimate_with(m: &Model, layers: &[LayerRow], members: &[MemberQty]) -> Result<Estimate, String> {
    let mut rates = BTreeMap::new();
    let mut est = Estimate::default();
    let mut unpriced = BTreeSet::new();
    let mut gaps: BTreeMap<String, EstimateGap> = BTreeMap::new();
    let mut piece: BTreeMap<String, Option<f64>> = BTreeMap::new();
    let mut density: BTreeMap<String, Option<f64>> = BTreeMap::new();
    let mut items: Vec<(LayerRow, Option<f64>, Option<f64>)> = Vec::with_capacity(layers.len() + members.len());
    for l in layers {
        if !piece.contains_key(&l.material) {
            piece.insert(l.material.clone(), m.material_piece(&l.material).map_err(|e| e.to_string())?);
        }
        let pcs = piece[&l.material].map(|p| l.volume_m3 / p);
        items.push((l.clone(), None, pcs));
    }
    for q in members {
        if !density.contains_key(&q.material) {
            let d = m.material(&q.material).ok().and_then(|x| x.spec.density).filter(|d| d.is_finite() && *d > 0.0);
            density.insert(q.material.clone(), d);
        }
        let row = LayerRow {
            element_key: q.element_key.clone(),
            element_type: q.element_type.clone(),
            storey: q.storey.clone(),
            type_name: q.type_name.clone(),
            layer_index: 0,
            material: q.material.clone(),
            function: Some("structure".into()),
            function_source: Some("stored".into()),
            thickness_m: 0.0,
            area_net_m2: q.surface_m2,
            volume_m3: q.volume_m3,
            mass_kg: density[&q.material].map(|d| q.volume_m3 * d),
            cost: None,
        };
        items.push((row, q.length_m, Some(1.0)));
    }
    for (l, length, pcs) in &items {
        est.volume_m3 += l.volume_m3;
        if !rates.contains_key(&l.material) {
            rates.insert(l.material.clone(), m.material_rate(&l.material).map_err(|e| e.to_string())?);
        }
        let Some(r) = &rates[&l.material] else {
            unpriced.insert(l.material.clone());
            leave_out(&mut gaps, l, GapReason::NoRate);
            continue;
        };
        match quantity_for_unit(&r.unit, Some(l.area_net_m2), Some(l.volume_m3), *length, *pcs, l.mass_kg) {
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
