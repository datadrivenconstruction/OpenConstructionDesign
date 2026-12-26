// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall weight by layers: the volume of each layer (`wall_qty`) times the density of its material.

use std::collections::HashMap;

use super::Editor;

impl Editor {
    /// Weight in kg of every wall with at least one layer whose material has a density.
    /// Layers without a density add nothing; `missing` counts them per wall.
    pub fn wall_masses(&self) -> HashMap<i64, WallMass> {
        self.wall_mass_rows(None).unwrap_or_default()
    }

    /// Weight of one wall; `None` when none of its layers has a density.
    pub fn wall_mass(&self, wall: i64) -> Option<WallMass> {
        let one = || -> Result<_, ddc_model::Error> { Ok(self.wall_mass_rows(Some(wall))?.remove(&wall)) };
        self.model.read_cached("wall_mass", wall, 0, one).ok().flatten()
    }

    fn wall_mass_rows(&self, only: Option<i64>) -> Result<HashMap<i64, WallMass>, ddc_model::Error> {
        let mut out: HashMap<i64, WallMass> = HashMap::new();
        let db = self.model.sql();
        let mut q = db.prepare_cached(
            "SELECT wall, material, volume FROM wall_qty WHERE ?1 IS NULL OR wall=?1",
        )?;
        let rows = q.query_map([only], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<f64>>(2)?))
        })?;
        let mut rho: HashMap<String, Option<f64>> = HashMap::new();
        let mut missing: HashMap<i64, usize> = HashMap::new();
        for row in rows {
            let (wall, mat, vol) = row?;
            let vol = vol.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
            let mat = mat.unwrap_or_default();
            let d = match rho.get(&mat) {
                Some(d) => *d,
                None => {
                    let d = self.model.material(&mat)?.spec.density.filter(|d| d.is_finite() && *d > 0.0);
                    rho.insert(mat.clone(), d);
                    d
                }
            };
            match d {
                Some(d) => out.entry(wall).or_default().kg += vol * d,
                None if vol > 0.0 => *missing.entry(wall).or_default() += 1,
                None => {}
            }
        }
        for (w, n) in missing {
            if let Some(m) = out.get_mut(&w) {
                m.missing = n;
            }
        }
        Ok(out)
    }
}

/// Weight of a wall and the number of its layers left out for want of a density.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WallMass {
    pub kg: f64,
    pub missing: usize,
}
