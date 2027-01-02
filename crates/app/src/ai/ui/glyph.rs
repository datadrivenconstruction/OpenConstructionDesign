// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every control icon the AI panels draw, named by what it means, so one test can hold the set
//! to one rule: an AI control never borrows the icon of an editor command with another meaning.

/// Composer: attach files (drawings, briefs, photos).
pub const ATTACH: &str = "attach";
/// Composer: attach a picture or PDF to compare the draft with.
pub const REFERENCE: &str = "picture";
/// Composer: answer settings, when the labelled button does not fit.
pub const ANSWER_SETTINGS: &str = "chevron-up";
/// Header: move the panel to the other side of the window.
pub const DOCK_SWAP: &str = "dock-side";
/// Step row: the step finished.
pub const STEP_OK: &str = "check-mark";
/// Step row: the step failed.
pub const STEP_FAILED: &str = "error";
/// Step row: the step was stopped.
pub const STEP_CANCELLED: &str = "close";
/// Applied card: the apply was taken back.
pub const RECEIPT_UNDONE: &str = "undo";
/// Applied card: later edits sit on top, only a rollback can take it back.
pub const RECEIPT_LATER: &str = "history";

/// (meaning, icon) of every glyph above, for the tests and the design sheet.
pub const ALL: [(&str, &str); 9] = [
    ("attach", ATTACH),
    ("reference", REFERENCE),
    ("answer_settings", ANSWER_SETTINGS),
    ("dock_swap", DOCK_SWAP),
    ("step_ok", STEP_OK),
    ("step_failed", STEP_FAILED),
    ("step_cancelled", STEP_CANCELLED),
    ("receipt_undone", RECEIPT_UNDONE),
    ("receipt_later", RECEIPT_LATER),
];

#[cfg(test)]
#[path = "glyph_tests.rs"]
mod tests;
