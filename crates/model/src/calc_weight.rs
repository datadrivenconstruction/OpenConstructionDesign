// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Materials without a density: a frame or modal result does not count their own weight.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::{CalcRun, Error, Model};

impl Model {
    /// Names of the materials without a density among the members of the frame calculation now.
    pub fn frame_no_density(&self) -> Result<Vec<String>, Error> {
        let a = self.analytical()?;
        let members =
            a.members.iter().filter(|m| m.role != "excluded" && m.section.is_some() && !m.material.is_empty());
        let names: BTreeSet<&str> = members.map(|m| m.material.as_str()).collect();
        let mut out = vec![];
        for n in names {
            if self.material(n)?.spec.density.is_none_or(|d| d <= 0.0) {
                out.push(n.to_string());
            }
        }
        Ok(out)
    }

    /// Materials whose own weight the stored run left out: none when it counted all of them, an
    /// empty list when the model has no such material any more.
    pub fn calc_run_no_density(&self, r: &CalcRun) -> Result<Option<Vec<String>>, Error> {
        let input = self.calc_blob(r.id, "input")?;
        let input: Option<Value> = input.and_then(|b| serde_json::from_slice(&b).ok());
        let zero = |m: &Value| m[2].as_f64().is_some_and(|d| d <= 0.0);
        let light = input.is_some_and(|j| j["materials"].as_array().is_some_and(|l| l.iter().any(zero)));
        light.then(|| self.frame_no_density()).transpose()
    }
}
