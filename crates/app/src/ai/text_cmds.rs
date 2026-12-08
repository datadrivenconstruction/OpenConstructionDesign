// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Handler of `replace_text`: Find and replace through the model call of its Replace all
//! (`Model::replace_text`). One plan item; Apply is one undo step.

use super::modify_cmds::{add_op, bad};
use super::modify_plan::{Made, ToolAct};
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::{Error, FindOpts, Model, PARAM_CATEGORIES};
use serde_json::Value as J;

/// Replace all with every value fixed, as the dialog passes it.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceStep {
    pub opts: FindOpts,
    pub with: String,
}

impl ReplaceStep {
    /// The dialog's model call, inside the plan's transaction.
    pub fn run(&self, m: &mut Model) -> Result<Made, Error> {
        m.replace_text_in(&self.opts, &self.with, None)?;
        Ok(vec![])
    }
}

fn flag(a: &J, k: &str) -> Result<bool, String> {
    match &a[k] {
        J::Null => Ok(false),
        v => v.as_bool().ok_or_else(|| bad(k, "needs true or false")),
    }
}

fn step_of(c: &Core, a: &J) -> Result<ReplaceStep, String> {
    let query = a["find"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| bad("find", "needs the text to find"))?;
    let with = a["with"].as_str().ok_or_else(|| bad("with", "needs the new text (empty removes it)"))?;
    let category = match &a["category"] {
        J::Null => None,
        v => {
            let k = v.as_str().map(str::trim).unwrap_or_default();
            let known = k == "annotation" || PARAM_CATEGORIES.iter().any(|(n, _)| *n == k);
            if !known {
                return Err(bad("category", "needs annotation or a parameter category such as wall, door, room"));
            }
            Some(k.to_string())
        }
    };
    let level = match &a["level"] {
        J::Null => None,
        v => Some(super::render_req::resolve_level(v, &c.ed.levels()).map_err(|e| bad("level", &e))?),
    };
    let opts = FindOpts {
        query: query.to_string(),
        match_case: flag(a, "match_case")?,
        whole_word: flag(a, "whole_word")?,
        category,
        level,
    };
    let pre = c.ed.model.replace_preview(&opts, with, None).map_err(|e| e.to_string())?;
    if pre.replaced == 0 {
        let why = format!(
            "nothing to replace: {} pinned, {} locked, {} not valid after the change",
            pre.pinned, pre.locked, pre.invalid
        );
        return Err(CmdError::wire(ErrorCode::NoEffect, why));
    }
    let _ = ReplaceStep { opts, with: with.to_string() };
    Err(bad("find", "replace_text is not wired"))
}

/// Find and replace across the model.
pub fn replace_text(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let step = step_of(c, a)?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ReplaceText(step)))
}
