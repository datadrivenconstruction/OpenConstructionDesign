// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The engineer's check status in the replies of the tools that return calculation or load
//! results: a field `engineer_check` at the end of the JSON answer.

use ddc_model::Model;
use serde_json::{json, Value as J};

const NOTE: &str =
    "Calculated values are a design aid: a qualified engineer must check them before use.";

/// `text` (a JSON object) with `engineer_check` added; unchanged when it is no object.
pub(super) fn with_field(text: &str, v: &J) -> String {
    match text.trim_end().strip_suffix('}') {
        Some(head) => format!("{head},\"engineer_check\":{v}}}"),
        None => text.to_string(),
    }
}

/// The status of every stored result of the project; None when it has none.
pub(super) fn stored(m: &Model) -> Option<J> {
    let items = m.review_json().ok()?;
    items
        .as_array()
        .is_some_and(|a| !a.is_empty())
        .then(|| json!({ "results": items, "note": NOTE }))
}

/// The status of a result this reply is about to produce: nobody has checked it yet.
pub(super) fn fresh() -> J {
    json!({ "status": "unchecked", "note": NOTE })
}
