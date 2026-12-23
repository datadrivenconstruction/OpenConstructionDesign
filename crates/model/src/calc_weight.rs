// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own weight of slabs by layers, and what a stored frame or modal result leaves out.

use serde_json::Value;

use crate::{CalcRun, Error, Model};

/// Own weight of a slab as mass per plan area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlabWeight {
    /// Sum of density times thickness over the layers that have a density, kg/m2.
    pub kg_m2: f64,
    /// Materials of the layers without a density, each once.
    pub no_density: Vec<String>,
}

/// Something a reader has to know next to a stored result: a text key with its values.
#[derive(Clone, Debug, PartialEq)]
pub struct RunNote {
    pub key: &'static str,
    /// Value of `{m}`, tonnes.
    pub t: Option<f64>,
    /// Material names, or slabs as `#id`, of `{names}`.
    pub names: Vec<String>,
}

/// Slabs a note names before it only counts them.
const SLABS_NAMED: usize = 12;

impl RunNote {
    /// The English text, for files and the assistant; windows and reports take it by `key`.
    pub fn english(&self) -> String {
        let s = match self.key {
            "calc.modal.old_mass" => "Out of date: this modal result comes from an earlier version and lacks the own weight of slabs. Periods and earthquake forces can be too small. Run the modal analysis again and have the result checked by an engineer.",
            "calc.modal.mass_basis" => "In the mass: own weight of columns, beams and slabs, and permanent loads. Not in the mass: variable loads, walls, and {m} t of slabs and loads that do not rest on the frame.",
            "calc.suspect_lost" => "Check this result: {m} t of slabs and loads found no support and are missing in it.",
            "calc.suspect_edges" => "Check this result: slabs {names} go wholly or mostly to their edge beams or walls. Other columns under them get too little load, so do not design those columns with it.",
            "calc.suspect_balance" => "Check this result: loads and reactions do not balance.",
            _ => "Density not set: {names}. The own weight of these materials is not counted in this result.",
        };
        self.fill(s, &self.names, |t| format!("{t:.1}"))
    }

    /// `text` with the values put in; `names` as the reader's language calls them.
    pub fn fill(&self, text: &str, names: &[String], num: impl Fn(f64) -> String) -> String {
        text.replace("{m}", &num(self.t.unwrap_or(0.0))).replace("{names}", &names.join(", "))
    }
}

impl CalcRun {
    /// What the run leaves out and why it is suspect, the most important first.
    pub fn notes(&self) -> Vec<RunNote> {
        let note = |key, t| RunNote { key, t, names: vec![] };
        let (s, modal) = (&self.stats, &self.stats["modal"]);
        let mut out = vec![];
        if modal.is_object() && !modal["mass"].is_object() {
            out.push(note("calc.modal.old_mass", None));
        }
        if self.status == "suspect" {
            let lost = s["lost"].as_f64().filter(|k| *k > 0.0);
            out.extend(lost.map(|k| note("calc.suspect_lost", Some(k / 1000.0))));
            let ids = s["edge_slabs"].as_array().map_or(&[][..], Vec::as_slice);
            if !ids.is_empty() {
                let mut names: Vec<String> = ids.iter().take(SLABS_NAMED).map(|i| format!("#{i}")).collect();
                if ids.len() > SLABS_NAMED {
                    names.push(format!("(+{})", ids.len() - SLABS_NAMED));
                }
                out.push(RunNote { key: "calc.suspect_edges", t: None, names });
            }
            if (lost.is_none() && ids.is_empty()) || s["balanced"] == Value::Bool(false) {
                out.push(note("calc.suspect_balance", None));
            }
        }
        let l = s["no_density"].as_array().map_or(&[][..], Vec::as_slice);
        let names: Vec<String> = l.iter().filter_map(Value::as_str).map(String::from).collect();
        if !names.is_empty() {
            out.push(RunNote { key: "calc.no_density", t: None, names });
        }
        if modal["mass"].is_object() {
            let kg = |k: &str| modal["mass"][k].as_f64().unwrap_or(0.0);
            out.push(note("calc.modal.mass_basis", Some((kg("walls") + kg("lost")) / 1000.0)));
        }
        out.clear();
        out
    }
}

impl Model {
    /// Own weight of slab `slab`, all its layers: a layer without a density is named, not guessed.
    pub fn slab_weight(&self, slab: i64) -> Result<SlabWeight, Error> {
        let sql = "SELECT l.material, l.thickness FROM slab_type_layer l JOIN slab s ON s.stype=l.stype \
                   WHERE s.id=?1 ORDER BY l.pos";
        let mut st = self.db.prepare_cached(sql)?;
        let layers: Vec<(String, f64)> = st.query_map([slab], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mut w = SlabWeight::default();
        for (name, t) in layers {
            match self.material(&name)?.spec.density.filter(|d| *d > 0.0) {
                Some(d) => w.kg_m2 += d * t,
                None if t > 0.0 && !w.no_density.contains(&name) => w.no_density.push(name),
                None => {}
            }
        }
        Ok(w)
    }
}
