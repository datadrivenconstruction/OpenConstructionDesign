// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the last paste step could not place, and what else a copy step has to tell; result slots
//! read by the compile or the call that ran it.

use std::cell::RefCell;

type Skipped = Vec<(String, i64, String)>;

thread_local! {
    /// (table, id, reason) of each element the last paste left out.
    static PASTE_SKIPS: RefCell<Skipped> = const { RefCell::new(Vec::new()) };
}

thread_local! {
    /// One field for the answer of the call.
    static NOTE: RefCell<Option<(&'static str, serde_json::Value)>> = const { RefCell::new(None) };
}

/// The last distribution put loose elements beside the members of these groups.
pub fn note_loose(groups: &[String]) {
    let text = "the new openings are loose elements, not members of the group";
    let note = (!groups.is_empty()).then(|| ("loose", serde_json::json!({"groups": groups, "note": text})));
    NOTE.with(|n| *n.borrow_mut() = note);
}

/// The last paste made standing copies of elements the original has marked as demolished.
pub fn note_demolished(rep: &ddc_model::PasteReport) {
    let phases: Vec<serde_json::Value> = rep
        .demolition_dropped
        .iter()
        .map(|(phase, n)| serde_json::json!({"phase": phase, "elements": n}))
        .collect();
    let text = "marked as demolished in the original, pasted without the mark";
    let note = (!phases.is_empty()).then(|| ("demolition_dropped", serde_json::json!({"phases": phases, "note": text})));
    NOTE.with(|n| *n.borrow_mut() = note);
}

pub fn take_note() -> Option<(&'static str, serde_json::Value)> {
    NOTE.with(|n| n.borrow_mut().take())
}

pub fn set(skipped: Skipped) {
    PASTE_SKIPS.with(|s| *s.borrow_mut() = skipped);
}

pub fn take() -> Skipped {
    PASTE_SKIPS.with(|s| s.take())
}
