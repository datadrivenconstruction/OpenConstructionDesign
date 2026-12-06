// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One-click fix of a check finding, without a plan: one journal row, one undo step.

use super::exec::{apply_one, Direct, ModelStep};
use crate::editor::Editor;
use ddc_model::checks::Finding;

pub fn fix_now(ed: &mut Editor, f: &Finding) -> Result<(), super::AiError> {
    apply_one(ed, ModelStep::Direct(Direct::CheckFix(f.fix.clone())))
}
