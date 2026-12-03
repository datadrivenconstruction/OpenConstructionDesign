// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway speed probe: checks and the element list an assistant request is built from.
mod speed_common;
use ddc_model::checks::{run_all, CheckScope};
use speed_common::*;

#[test]
#[ignore = "speed probe"]
fn speed_ai() {
    let mut ed = model(false);
    row("ai_rows_cold", |_| {
        ed.revision += 1;
        timed(|| ddc_app::ai::rows::rows(&ed).len())
    });
    row("warnings_after_edit", |_| {
        timed(|| {
            ed.model.wall_warnings().unwrap().len()
                + ed.model.cut_warnings().unwrap().len()
                + ed.model.level_totals().unwrap().len()
        })
    });
    row("checks_all", |_| timed(|| run_all(&ed.model, None, &CheckScope::All, 1000).unwrap().len()));
}
