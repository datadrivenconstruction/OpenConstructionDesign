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
        "modal.err.no_mass" => "the model has no mass: give the materials a density",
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

fn run_modal_analysis(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let mode = mode_arg(a)?;
    c.ed.model.set_load_filters(super::modify_plan::load_filters(&c.ed));
    let g = crate::modal_run::ensure(&c.ed.model).map_err(|(key, why)| format!("{}: {why}", refusal_text(key)))?;
    let (n, _) = crate::modal_run::count_and_period(&g.stats);
    if mode > n {
        return Err(format!("mode: got {mode}, the run has modes 1 to {n}"));
    }
    let run = Box::new(crate::modal_run::carry(&c.ed.model, g.id)?);
    c.send(FromWorker::View(ViewCmd::ModalRun { mode: mode - 1, run }));
    let mut o = Out::new(c.max_chars);
    if let Some(r) = c.ed.model.calc_run(g.id).map_err(|e| e.to_string())? {
        let notes: Vec<String> = r.notes().iter().map(ddc_model::RunNote::english).collect();
        o.put_own("run_status", &J::from(r.status));
        o.put_own("result_notes", &J::from(notes.join(" ")));
    }
    let filtered = c.ed.model.filter_loads_acting();
    if filtered > 0 {
        o.put_own("filter_loads", &J::from(super::struct_tools::filter_note(filtered)));
    }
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
