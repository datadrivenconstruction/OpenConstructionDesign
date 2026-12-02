// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Offline cost estimate of the layer rows: quantity of the unit of the material rate times the
//! rate. Used where no ERP is linked; the ERP stays the source of prices. A layer whose material
//! has no rate, or whose rate unit asks for a quantity a layer does not have (length, pieces),
//! is listed as unpriced and counts for nothing, so the total never hides a gap.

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Estimate {
    pub lines: Vec<EstimateLine>,
    pub total: f64,
    /// Materials that have a quantity but no usable rate, sorted.
    pub unpriced: Vec<String>,
}

impl Estimate {
    /// Cost per (storey, material), storeys and materials sorted; no storey is the empty string.
    pub fn by_storey_material(&self) -> BTreeMap<(String, String), f64> {
        let mut out = BTreeMap::new();
        for l in &self.lines {
            *out.entry((
                l.layer.storey.clone().unwrap_or_default(),
                l.layer.material.clone(),
            ))
            .or_insert(0.0) += l.cost;
        }
        out
    }
}

pub fn estimate(m: &Model, layers: &[LayerRow]) -> Result<Estimate, String> {
    let mut rates = BTreeMap::new();
    let mut est = Estimate::default();
    let mut unpriced = BTreeSet::new();
    for l in layers {
        if !rates.contains_key(&l.material) {
            rates.insert(
                l.material.clone(),
                m.material_rate(&l.material).map_err(|e| e.to_string())?,
            );
        }
        let Some(r) = &rates[&l.material] else {
            unpriced.insert(l.material.clone());
            continue;
        };
        match quantity_for_unit(
            &r.unit,
            Some(l.area_net_m2),
            Some(l.volume_m3),
            None,
            None,
            l.mass_kg,
        ) {
            Some(qty) => {
                let cost = qty * r.value;
                est.total += cost;
                est.lines.push(EstimateLine {
                    layer: l.clone(),
                    unit: r.unit.clone(),
                    qty,
                    rate: r.value,
                    cost,
                });
            }
            None => {
                unpriced.insert(l.material.clone());
            }
        }
    }
    est.unpriced = unpriced.into_iter().collect();
    Ok(est)
}
