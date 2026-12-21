// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quantities and cost between two versions: volume and area by material (all levels), each
//! side priced by its own material rate, so a changed rate shows as a cost change too.

use std::collections::BTreeMap;
use std::path::Path;

use crate::{Error, Model};

/// One material on both sides; zero where a side has none of it.
#[derive(Clone, Debug, PartialEq)]
pub struct QtyDelta {
    pub material: String,
    pub volume: [f64; 2],
    pub area: [f64; 2],
    /// Price by the side's rate in m3 or m2; `None` without a rate or with another unit.
    pub cost: [Option<f64>; 2],
}

impl QtyDelta {
    pub fn volume_change(&self) -> f64 {
        self.volume[1] - self.volume[0]
    }
    pub fn area_change(&self) -> f64 {
        self.area[1] - self.area[0]
    }
    /// Cost change when both sides are priced (a side without the material costs 0).
    pub fn cost_change(&self) -> Option<f64> {
        Some(self.cost[1]? - self.cost[0]?)
    }
}

/// Below this a quantity counts as unchanged (rounding of derived quantities).
const EPS: f64 = 1e-9;

fn totals(m: &Model) -> Result<BTreeMap<String, (f64, f64, Option<f64>)>, Error> {
    let mut by: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for q in m.material_totals(None)? {
        let e = by.entry(q.material).or_default();
        e.0 += q.volume;
        e.1 += q.area;
    }
    let mut out = BTreeMap::new();
    for (name, (v, a)) in by {
        let cost = match m.material_rate(&name)? {
            Some(r) if r.unit == "m3" => Some(r.value * v),
            Some(r) if r.unit == "m2" => Some(r.value * a),
            _ => None,
        };
        out.insert(name, (v, a, cost));
    }
    Ok(out)
}

/// Changes from `from` to `to`, by material name; unchanged materials are left out.
pub fn quantity_delta(from: &Model, to: &Model) -> Result<Vec<QtyDelta>, Error> {
    let (a, b) = (totals(from)?, totals(to)?);
    let names: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let mut out = vec![];
    for n in names {
        let x = a.get(n).copied();
        let y = b.get(n).copied();
        // a side without the material costs nothing when the other side is priced
        let price = |s: Option<(f64, f64, Option<f64>)>, o: Option<(f64, f64, Option<f64>)>| match s {
            Some(s) => s.2,
            None => o.and_then(|o| o.2).map(|_| 0.0),
        };
        let d = QtyDelta {
            material: n.clone(),
            volume: [x.map_or(0.0, |s| s.0), y.map_or(0.0, |s| s.0)],
            area: [x.map_or(0.0, |s| s.1), y.map_or(0.0, |s| s.1)],
            cost: [price(x, y), price(y, x)],
        };
        let moved = d.volume_change().abs() > EPS
            || d.area_change().abs() > EPS
            || d.cost_change().is_some_and(|c| c.abs() > EPS)
            || d.cost[0].is_some() != d.cost[1].is_some();
        if moved {
            out.push(d);
        }
    }
    Ok(out)
}

/// As [`quantity_delta`] for two files (kept versions or projects); neither is written.
pub fn compare_quantities(older: &Path, newer: &Path, work: &Path) -> Result<Vec<QtyDelta>, Error> {
    std::fs::create_dir_all(work)?;
    let a = Model::open_snapshot(older, &work.join("qty-older.ddc"))?;
    let b = Model::open_snapshot(newer, &work.join("qty-newer.ddc"))?;
    quantity_delta(&a, &b)
}
