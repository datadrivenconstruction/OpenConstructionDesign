// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Command "Run modal analysis": the analytical model of the building, mass from the member
//! densities and the permanent load cases, a real modal run stored with the project. The shapes
//! then show in the Design values window and over the 3D view.

use ddc_calc::{CalcError, ModalSpec, RunOptions};
use ddc_model::LoadCase;

use crate::shell::EditorApp;
use crate::status::Severity;

/// Natural modes asked for: enough for the sway and twist of a small building.
pub const MODES: usize = 6;

/// Load cases whose loads become mass, full weight: the permanent ones. A case that also carries
/// the self weight is left out, as the member density already gives that mass.
pub fn mass_cases(cases: &[LoadCase]) -> Vec<(String, f64)> {
    cases.iter().filter(|c| c.category == "permanent" && !c.self_weight).map(|c| (c.name.clone(), 1.0)).collect()
}

/// Text key of the reason a run was refused, from the codes of its blocking issues: the cause a
/// person fixes first wins.
pub fn refusal(codes: &[&str]) -> &'static str {
    let has = |c: &[&str]| codes.iter().any(|x| c.contains(x));
    if has(&["no_members"]) {
        "modal.err.no_members"
    } else if has(&["no_section", "no_material"]) {
        "modal.err.no_section"
    } else if has(&["unstable", "unsupported"]) {
        "modal.err.unstable"
    } else {
        "modal.err.other"
    }
}

/// Text key of a modal step that failed after the static run, from the solver's note.
pub fn failure(note: &str) -> &'static str {
    if note.contains("no mass") || note.contains("no mode with mass") {
        "modal.err.no_mass"
    } else if note.contains("singular") {
        "modal.err.unstable"
    } else {
        "modal.err.other"
    }
}

fn spec(m: &ddc_model::Model) -> ModalSpec {
    ModalSpec {
        modes: MODES,
        mass: ddc_fem::MassModel::Consistent,
        mass_cases: mass_cases(&m.load_cases().unwrap_or_default()),
        // the spectrum only when the country profile names every value it needs
        seismic: ddc_calc::seismic_from_profile(m).ok(),
    }
}

fn h_run(a: &mut EditorApp) {
    let o = RunOptions { modal: Some(spec(&a.ed.model)), ..RunOptions::default() };
    let why = match ddc_calc::run(&a.ed.model, &o) {
        Ok(out) => match &out.modal {
            Some(m) => {
                let t = m.modal.modes.first().map_or(0.0, |x| x.period);
                let n = m.modal.modes.len().to_string();
                a.hvac_values.forget();
                a.hvac_values.open = true;
                a.hvac_values.seek_loads = crate::room_loads::SEEK_FRAMES;
                crate::mode_shapes::with(|v| v.on = true);
                let t = format!("{t:.3}");
                a.ed.say(Severity::Info, crate::tr("modal.done", &[("n", &n), ("t", &t)]));
                return;
            }
            None => {
                let note = out.issues.iter().find(|i| i.code == "modal_failed").map_or("", |i| i.note.as_str());
                (failure(note), note.to_string())
            }
        },
        Err(CalcError::Blocked(v)) => {
            let codes: Vec<&str> = v.iter().filter(|i| i.blocking).map(|i| i.code).collect();
            let notes: Vec<String> = v.iter().filter(|i| i.blocking).map(|i| format!("{} {}", i.key, i.note)).collect();
            (refusal(&codes), notes.join("; "))
        }
        Err(e) => ("modal.err.other", e.to_string()),
    };
    a.ed.say(Severity::Refusal, crate::tr(why.0, &[("why", &why.1)]));
}

pub fn register(a: &mut EditorApp) {
    a.register_command("str.modal_run", h_run);
}

#[cfg(test)]
#[path = "modal_run_tests.rs"]
mod tests;
