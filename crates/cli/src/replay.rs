// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc replay <from.ddc> <into.ddc> [--after SEQ]`: the journal entries of `from` after SEQ are
//! applied, oldest first, onto `into`, each as one undo step with its original actor, as far as
//! the setting of `into` allows (`--ignore-ai-access`: whatever it says).
//! Exit 0 all replayed, 1 stopped early (entry without forward ops or refused), 2 a file failed.

use std::path::Path;

use ddc_model::ReplayStop;
use serde_json::json;

use crate::{EXIT_FAILED, EXIT_OK, EXIT_PARTIAL};

pub fn run(from: &Path, into: &Path, after: i64, ignore_access: bool, json_out: bool) -> (String, i32) {
    let res = (|| -> Result<_, String> {
        let src = crate::load::load(from)?;
        if crate::load::ext_of(into) != "ddc" {
            return Err(format!("{}: replay writes into a .ddc project", into.display()));
        }
        let mut dst = crate::load::load(into)?;
        let access = crate::access_of(&dst.model, ignore_access)?;
        let work = ddc_model::tool_steps::ToolWork::begin(&dst.model).map_err(|e| e.to_string())?;
        let r = src.model.replay_kept(after, &mut dst.model, &access).map_err(|e| e.to_string())?;
        if !r.applied.is_empty() {
            work.end(&dst.model, false).map_err(|e| e.to_string())?;
            crate::run::save(&mut dst.model, into, true)?;
        }
        Ok(r)
    })();
    match res {
        Ok(r) => {
            let stop = match &r.stop {
                None => json!(null),
                Some(ReplayStop::NoSource { seq, kind }) => json!({"kind": "no_source", "seq": seq, "op": kind}),
                Some(ReplayStop::Rejected { seq, reason }) => json!({"kind": "rejected", "seq": seq, "reason": reason}),
            };
            let code = if r.stop.is_none() { EXIT_OK } else { EXIT_PARTIAL };
            let applied: Vec<_> = r.applied.iter().map(|(a, b)| json!({"from": a, "into": b})).collect();
            let text = if json_out {
                json!({"applied": applied, "stop": stop}).to_string()
            } else {
                let mut t = format!("replayed {} entries", r.applied.len());
                if !stop.is_null() {
                    t += &format!("; stopped: {stop}");
                }
                t
            };
            (text, code)
        }
        Err(e) if json_out => (json!({ "error": e }).to_string(), EXIT_FAILED),
        Err(e) => {
            eprintln!("error: replay: {e}");
            (String::new(), EXIT_FAILED)
        }
    }
}
