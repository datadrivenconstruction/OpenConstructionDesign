// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `run_modal_analysis`: the command "Run modal analysis" for the assistant. The modes are solved
//! once on the session's copy (or its stored run for the same input is reused); the run is handed
//! to the open project, which stores it and shows the asked mode. The design is unchanged.

use ddc_ai::CallCx;
use serde_json::Value as J;

use super::fmt::Out;
use super::session::{Core, Done, FromWorker, Handler};
use super::view_tools::ViewCmd;

pub const HANDLERS: &[(&str, Handler)] = &[("run_modal_analysis", run_modal_analysis)];

/// The refusal as the assistant reads it, from the text key of [`crate::modal_run::solve`].
pub fn refusal_text(key: &str) -> &'static str {
    match key {
        "modal.err.no_members" => "the building has no load-bearing column, beam or brace",
        "modal.err.no_section" => "a member has no section or material: give it a type",
        "modal.err.unstable" => "the frame is not supported or is unstable: add footings or supports (place_footings)",
        "modal.err.no_mass" => "the model has no mass: give the materials a density or add permanent loads",
        _ => "the modal run failed",
    }
}

/// `mode` from 1; none: the first.
fn mode_arg(a: &J) -> Result<usize, String> {
    match a.get("mode") {
        None | Some(J::Null) => Ok(1),
        Some(v) => match v.as_u64() {
            Some(n) if n >= 1 => Ok(n as usize),
            _ => Err(format!("mode: got {v}, expected a mode number from 1")),
        },
    }
}

/// `calc.modal.members_only` and `calc.no_density` as the assistant reads them.
fn limits(m: &ddc_model::Model, run: i64) -> Result<String, ddc_model::Error> {
    let only = "Only the mass of columns, beams and braces is included. Slabs, walls and loads are missing. Do not use the periods or seismic forces for design.";
    let light = m.calc_run(run)?.map(|r| m.calc_run_no_density(&r)).transpose()?.flatten();
    Ok(match light {
        None => only.to_string(),
        Some(l) if l.is_empty() => format!("{only} The density of at least one material was not set."),
        Some(l) => format!("{only} Density not set: {}. The own weight of these materials is not counted in this result.", l.join(", ")),
    })
}

fn run_modal_analysis(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let mode = mode_arg(a)?;
    let g = crate::modal_run::ensure(&c.ed.model).map_err(|(key, why)| format!("{}: {why}", refusal_text(key)))?;
    let (n, _) = crate::modal_run::count_and_period(&g.stats);
    if mode > n {
        return Err(format!("mode: got {mode}, the run has modes 1 to {n}"));
    }
    let run = Box::new(crate::modal_run::carry(&c.ed.model, g.id)?);
    c.send(FromWorker::View(ViewCmd::ModalRun { mode: mode - 1, run }));
    let mut o = Out::new(c.max_chars);
    o.put_own("mass_limits", &J::from(limits(&c.ed.model, g.id).map_err(|e| e.to_string())?));
    let j = crate::modal_run::result_json(&g.stats, mode);
    if let Some(m) = j.as_object() {
        for (k, v) in m {
            match v.as_array() {
                Some(items) => {
                    o.list(k, items);
                }
                None => {
                    o.put_own(k, v);
                }
            }
        }
    }
    o.put_own("note", &J::from("the open project stores this run and shows shown_mode; the design is unchanged"));
    Ok(o.finish().into())
}
