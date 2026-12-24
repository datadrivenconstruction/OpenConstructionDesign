// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Material values the frame calculation works with, and whether a stored run used other ones.
//! A stored result is never changed by an edit of a material: it is only said to be outdated.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{CalcRun, Error, Model};

/// E and G (Pa) and density (kg/m3) of one material in the frame calculation.
pub type FrameMaterial = [f64; 3];

/// How the material values of a stored run compare with those of the model now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunValues {
    #[default]
    Same,
    Other,
    /// The run was stored without them.
    Unknown,
}

impl RunValues {
    /// Fixed code in files and answers.
    pub fn code(self) -> &'static str {
        match self {
            RunValues::Same => "same",
            RunValues::Other => "other",
            RunValues::Unknown => "not_known",
        }
    }

    /// Text key of the warning beside the results of the run.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            RunValues::Same => None,
            RunValues::Other => Some("materials.run_outdated"),
            RunValues::Unknown => Some("materials.run_unknown"),
        }
    }
}

fn same(a: &FrameMaterial, b: &FrameMaterial) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()))
}

/// The run names its materials without a density.
fn names_no_density(r: &CalcRun) -> bool {
    r.stats["no_density"].as_array().is_some_and(|a| !a.is_empty())
}

fn read(v: &Value) -> Option<FrameMaterial> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?])
}

impl Model {
    /// E, G and density of a material: the material row, else the class defaults. A class whose
    /// typical G does not follow from E and nu (timber) keeps its ratio of G to E.
    pub fn frame_material(&self, name: &str) -> Result<Option<FrameMaterial>, Error> {
        let mech = self.material_mech(name)?;
        let def = crate::mat_mech::mech_defaults(name);
        let Some(e) = mech.e.or(def.map(|d| d.e)) else {
            return Ok(None);
        };
        let iso = |e: f64, nu: f64| e / (2.0 * (1.0 + nu));
        let g = match (mech.g, def, mech.nu.or(def.map(|d| d.nu))) {
            (Some(g), ..) => g,
            (None, Some(d), _) if (d.g / iso(d.e, d.nu) - 1.0).abs() > 1e-6 => d.g * (e / d.e),
            (None, _, Some(nu)) => iso(e, nu),
            _ => return Ok(None),
        };
        let density = self.material(name)?.spec.density.unwrap_or(0.0);
        Ok(Some([e, g, density]))
    }

    /// Which of E, G and density in [`Model::frame_material`] are the program's typical values.
    /// G counts as typical as long as any part of it is.
    pub fn frame_material_typical(&self, name: &str) -> Result<[bool; 3], Error> {
        let mech = self.material_mech(name)?;
        let e = mech.e.is_none();
        let ratio = crate::mat_mech::mech_defaults(name)
            .is_some_and(|d| (d.g / (d.e / (2.0 * (1.0 + d.nu))) - 1.0).abs() > 1e-6);
        let g = mech.g.is_none() && (e || ratio || mech.nu.is_none());
        let given = self.material_values(name)?[crate::MatKey::Density as usize].given;
        let density = self.material(name)?.spec.density;
        let typical = |d: f64| crate::typical_density_class(name, d).is_some();
        Ok([e, g, !given && density.is_some_and(typical)])
    }

    /// Values of every material the frame calculation meets in the model as it is now.
    pub fn frame_materials(&self) -> Result<BTreeMap<String, FrameMaterial>, Error> {
        let mut out = BTreeMap::new();
        for m in &self.analytical()?.members {
            let used = m.role != "excluded" && m.section.is_some() && m.nodes.iter().any(|n| *n != m.nodes[0]);
            if used && !out.contains_key(&m.material) {
                if let Some(v) = self.frame_material(&m.material)? {
                    out.insert(m.material.clone(), v);
                }
            }
        }
        Ok(out)
    }

    /// The values the run was calculated with: by name, else those of its stored input.
    fn run_materials(&self, r: &CalcRun) -> Result<Vec<FrameMaterial>, Error> {
        if let Some(o) = r.stats["materials"].as_object() {
            return Ok(o.values().filter_map(read).collect());
        }
        let input = self.calc_blob(r.id, "input")?;
        let input: Option<Value> = input.and_then(|b| serde_json::from_slice(&b).ok());
        let list = input.as_ref().and_then(|j| j["materials"].as_array());
        Ok(list.into_iter().flatten().filter_map(read).collect())
    }

    /// A material of the run had no density, so its own weight is missing in the results.
    pub fn calc_run_lacks_weight(&self, r: &CalcRun) -> Result<bool, Error> {
        let skipped = r.stats["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w["code"] == "no_density"));
        Ok(skipped || names_no_density(r) || self.run_materials(r)?.iter().any(|m| m[2] <= 0.0))
    }

    /// Text keys of the warnings that stand beside the results of the run; what a modal run says
    /// by name in [`CalcRun::notes`] is not said again.
    pub fn calc_run_warnings(&self, r: &CalcRun) -> Result<Vec<&'static str>, Error> {
        let mut out: Vec<&'static str> = self.calc_run_values(r)?.warning().into_iter().collect();
        if self.calc_run_lacks_weight(r)? && !(r.stats["modal"].is_object() && names_no_density(r)) {
            out.push("materials.run_no_density");
        }
        out.extend(self.calc_run_origin_warnings(r)?);
        Ok(out)
    }

    /// Text keys saying that a material of the run holds values the AI agent entered or values
    /// given without a source.
    pub fn calc_run_origin_warnings(&self, r: &CalcRun) -> Result<Vec<&'static str>, Error> {
        let (mut agent, mut unsourced) = (false, false);
        for name in r.stats["materials"].as_object().into_iter().flatten().map(|(k, _)| k) {
            for v in self.material_values(name)? {
                agent |= v.agent;
                unsourced |= (v.given || v.agent) && v.source.is_empty();
            }
        }
        let keys = [(agent, "materials.run_values_agent"), (unsourced, "materials.run_values_unsourced")];
        Ok(keys.into_iter().filter(|k| k.0).map(|k| k.1).collect())
    }

    /// Whether the run was calculated with the material values the model has now. A run without
    /// the names of its materials is judged by the values in its input.
    pub fn calc_run_values(&self, r: &CalcRun) -> Result<RunValues, Error> {
        let now = self.frame_materials()?;
        if now.is_empty() {
            return Ok(RunValues::Same);
        }
        let named = r.stats["materials"].as_object();
        let had = self.run_materials(r)?;
        if had.is_empty() {
            return Ok(RunValues::Unknown);
        }
        let other = now.iter().any(|(name, now)| match named.and_then(|o| o.get(name)).and_then(read) {
            Some(then) => !same(&then, now),
            None => !had.iter().any(|then| same(then, now)),
        });
        Ok(if other { RunValues::Other } else { RunValues::Same })
    }
}

#[cfg(test)]
#[path = "calc_outdated_tests.rs"]
mod calc_outdated_tests;
