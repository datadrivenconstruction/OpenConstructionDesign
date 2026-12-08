// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Demolish command and the assistant's demolish_elements, on twin models: the wall carries
//! the same demolished phase, and each is one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::{Editor, OpFn, Sel};
use ddc_app::phase_ui::demolish_selected;
use ddc_model::{PhaseFilter, ViewKey, ViewPhase};
use e2e_ai_common::*;
use e2e_common::{assert_same, dump_except, journal_len};
use serde_json::json;
use std::sync::Arc;

/// Two walls with the plan view in the third phase; the ids and phases are the same in every copy.
fn fixture() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let w = add_wall(&mut ed, level, (0.0, 0.0), (10.0, 0.0));
    add_wall(&mut ed, level, (0.0, 5.0), (10.0, 5.0));
    let phase = ed.model.phases().unwrap()[2].id;
    let vp = ViewPhase { phase, filter: PhaseFilter::All };
    ed.run_op(OpFn(Arc::new(move |m| m.set_view_phase(ViewKey::Plan(level), vp)))).unwrap();
    (ed, w, phase)
}

#[test]
fn demolish_by_the_command_and_by_the_ai_gives_the_same_phase_in_one_step() {
    let (mut a, w, phase) = fixture();
    a.selection = vec![Sel::Wall(w)];
    let ops = journal_len(&a.model);
    demolish_selected(&mut a, true);
    assert_eq!(journal_len(&a.model), ops + 1, "the command is one undo step: {:?}", a.status);
    assert_eq!(a.model.element_phase("wall", w).unwrap().demolished, Some(phase));

    let (mut b, twin, _) = fixture();
    assert_eq!(w, twin);
    let call = tool("demolish_elements", json!({"title": "Demolish", "target": {"refs": [format!("wall:{w}")]}}));
    let (mut s, provider) = run(&mut b, vec![call]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    // one journal row for the whole item: apply_and_check asserts it
    apply_and_check(&mut s, &mut b);
    assert_eq!(b.model.element_phase("wall", w).unwrap().demolished, Some(phase));
    assert_eq!(b.model.element_phase("wall", w + 1).unwrap().demolished, None);
    assert_same(&dump_except(&b.model, NOT_MODEL), &dump_except(&a.model, NOT_MODEL), "demolish");
}
