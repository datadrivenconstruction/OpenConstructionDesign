// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `run_modal_analysis`: the command "Run modal analysis" for the assistant. The modes are solved
//! on the session's copy for the answer; the open project then runs the same command and shows
//! the asked mode in the Design values window and over the 3D view. The design is unchanged.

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

fn run_modal_analysis(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let mode = mode_arg(a)?;
    let (md, _) = crate::modal_run::solve(&c.ed.model).map_err(|(key, why)| format!("{}: {why}", refusal_text(key)))?;
    let n = md.modal.modes.len();
    if mode > n {
        return Err(format!("mode: got {mode}, the run has modes 1 to {n}"));
    }
    c.send(FromWorker::View(ViewCmd::ModalRun { mode: mode - 1 }));
    let mut o = Out::new(c.max_chars);
    let j = crate::modal_run::result_json(&md, mode);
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
    o.put_own("note", &J::from("the open project runs the same analysis and shows shown_mode; the design is unchanged"));
    Ok(o.finish().into())
}
