// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Modal and response-spectrum part of a run: mass from chosen load cases, the code spectrum
//! from the country profile (project values first), results as run stats and a `modes` blob.
//! Every result carries `ddc_fem::CHECK_NOTE`; the stored run is reviewed with the static one.

use ddc_fem::{
    modal, response_spectrum, Combination, MassModel, ModalOptions, ModalResult, Options,
    RsOptions, RsResult, SoilClass, Spectrum, CHECK_NOTE,
};
use ddc_model::Model;
use serde_json::{json, Value as J};

use crate::adapter::CalcInput;
use crate::blob::write_blob;
use crate::G;

#[derive(Clone, Debug, PartialEq)]
pub struct SeismicSpec {
    pub spectrum: Spectrum,
    pub combination: Combination,
    pub damping: f64,
    /// Excitation directions: 0 = X, 1 = Y.
    pub dirs: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModalSpec {
    pub modes: usize,
    pub mass: MassModel,
    /// Load cases by name whose gravity loads become mass, with a factor (e.g. psi2 on live).
    pub mass_cases: Vec<(String, f64)>,
    pub seismic: Option<SeismicSpec>,
}

impl Default for ModalSpec {
    fn default() -> Self {
        ModalSpec { modes: 12, mass: MassModel::Consistent, mass_cases: vec![], seismic: None }
    }
}

impl ModalSpec {
    /// Canonical JSON, part of the input hash: other settings make another result.
    pub fn json(&self) -> J {
        json!({
            "modes": self.modes,
            "mass": format!("{:?}", self.mass),
            "mass_cases": self.mass_cases.iter().map(|(n, f)| json!([n, f])).collect::<Vec<_>>(),
            "seismic": self.seismic.as_ref().map(|s| json!({
                "spectrum": format!("{:?}", s.spectrum),
                "combination": format!("{:?}", s.combination),
                "damping": s.damping,
                "dirs": s.dirs,
            })),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModalOutcome {
    pub modal: ModalResult,
    pub rs: Vec<RsResult>,
}

fn num(m: &Model, key: &str) -> Result<Option<f64>, String> {
    let f = m.country_field(key).map_err(|e| e.to_string())?;
    Ok(f.plain().and_then(|v| v.value.as_num()))
}

fn word(m: &Model, key: &str) -> Result<Option<String>, String> {
    let f = m.country_field(key).map_err(|e| e.to_string())?;
    Ok(f.plain().and_then(|v| v.value.as_word().map(String::from)))
}

fn soil(w: &str) -> Option<SoilClass> {
    Some(match w {
        "ground_a" => SoilClass::A,
        "ground_b" => SoilClass::B,
        "ground_c" => SoilClass::C,
        "ground_d" => SoilClass::D,
        "ground_e" => SoilClass::E,
        _ => return None,
    })
}

/// Code spectrum from the profile in m/s2. `q`: behaviour factor (EC8) or R / Ie (ASCE 7);
/// 1 gives the elastic spectrum. Err names the value that is missing.
pub fn spectrum_from_profile(m: &Model, q: f64, damping: f64) -> Result<Spectrum, String> {
    let kind = word(m, "seismic.spectrum")?.ok_or("seismic.spectrum is not set")?;
    let need = |k: &str| -> Result<f64, String> { num(m, k)?.ok_or(format!("{k} is not set")) };
    match kind.as_str() {
        "ec8_type1" | "ec8_type2" => {
            let ag = need("seismic.pga")? * G;
            let t = if kind == "ec8_type1" { 1 } else { 2 };
            let sc = word(m, "seismic.soil")?.ok_or("seismic.soil is not set")?;
            let sc = soil(&sc).ok_or(format!("seismic.soil {sc} is no EN 1998-1 ground type"))?;
            let [s0, tb0, tc0, td0] = Spectrum::ec8_params(t, sc);
            // National annex values replace the recommended ones where the profile has them.
            let s = num(m, "seismic.s")?.unwrap_or(s0);
            let tb = num(m, "seismic.tb")?.unwrap_or(tb0);
            let tc = num(m, "seismic.tc")?.unwrap_or(tc0);
            let td = num(m, "seismic.td")?.unwrap_or(td0);
            Ok(Spectrum::Ec8 { s, tb, tc, td, ag, q, damping, beta: 0.2 })
        }
        "asce7" => Ok(Spectrum::Asce7 {
            sds: need("seismic.sds")?,
            sd1: need("seismic.sd1")?,
            tl: need("seismic.tl")?,
            r: q.max(1.0),
            ie: 1.0,
            g: G,
        }),
        other => Err(format!("seismic.spectrum {other} is not supported")),
    }
}

/// Natural modes, then one response-spectrum analysis per direction.
pub fn solve_modal(inp: &CalcInput, opt: &Options, spec: &ModalSpec) -> Result<ModalOutcome, String> {
    let mut mass_cases = vec![];
    for (name, f) in &spec.mass_cases {
        let i = inp.frame.cases.iter().position(|c| &c.name == name);
        mass_cases.push((i.ok_or(format!("mass case {name} does not exist"))?, *f));
    }
    let mo = ModalOptions { modes: spec.modes, mass: spec.mass, mass_cases, g: G, ..ModalOptions::default() };
    let r = modal(&inp.frame, opt, &mo).map_err(|e| e.to_string())?;
    let mut rs = vec![];
    if let Some(s) = &spec.seismic {
        for &dir in &s.dirs {
            let ro = RsOptions {
                spectrum: s.spectrum.clone(),
                dir,
                combination: s.combination,
                damping: s.damping,
                scale: 1.0,
            };
            rs.push(response_spectrum(&inp.frame, &r, &ro).map_err(|e| e.to_string())?);
        }
    }
    Ok(ModalOutcome { modal: r, rs })
}

const AXIS: [&str; 3] = ["X", "Y", "Z"];

/// Run stats: periods, participation, Sturm check, base shears, storeys; marked for review.
pub fn modal_stats(o: &ModalOutcome) -> J {
    let r = &o.modal;
    json!({
        "check": CHECK_NOTE,
        "converged": r.converged,
        "iterations": r.iterations,
        "sturm": { "shift": r.sturm.shift, "below": r.sturm.below, "found": r.sturm.found, "ok": r.sturm.ok },
        "total_mass": r.total_mass,
        "cum_ratio": r.cum_ratio,
        "modes": r.modes.iter().map(|m| json!({
            "period": m.period, "freq": m.freq, "ratio": m.ratio, "eff_mass": m.eff_mass,
        })).collect::<Vec<_>>(),
        "seismic": o.rs.iter().map(|s| json!({
            "dir": AXIS[s.dir.min(2)],
            "base_shear": s.base_shear,
            "modal_sa": s.modal_sa,
            "storeys": s.storeys.iter().map(|t| json!({
                "z_bottom": t.z_bottom, "z_top": t.z_top, "shear": t.shear,
                "disp": t.disp, "drift": t.drift, "drift_ratio": t.drift_ratio,
            })).collect::<Vec<_>>(),
            "check": s.check,
        })).collect::<Vec<_>>(),
    })
}

/// Mode shapes (mass-normalized) per node: sets `mode:<n>`, rows node keys, cols ux..rz.
pub fn modes_blob(inp: &CalcInput, o: &ModalOutcome) -> Vec<u8> {
    let mut data = vec![];
    for m in &o.modal.modes {
        data.extend(m.shape.iter().flatten());
    }
    let sets: Vec<String> = (1..=o.modal.modes.len()).map(|i| format!("mode:{i}")).collect();
    let periods: Vec<f64> = o.modal.modes.iter().map(|m| m.period).collect();
    let h = json!({ "v": 1, "part": "modes", "layout": "set,row,col", "sets": sets,
        "rows": inp.node_keys, "cols": ["ux", "uy", "uz", "rx", "ry", "rz"], "units": "SI",
        "periods": periods, "check": CHECK_NOTE });
    write_blob(&h, &data)
}

/// Spectrum of the profile with the defaults of a run: elastic (q = 1), 5 % damping, CQC, X and Y.
pub fn seismic_from_profile(m: &Model) -> Result<SeismicSpec, String> {
    Ok(SeismicSpec {
        spectrum: spectrum_from_profile(m, 1.0, 0.05)?,
        combination: Combination::Cqc,
        damping: 0.05,
        dirs: vec![0, 1],
    })
}

