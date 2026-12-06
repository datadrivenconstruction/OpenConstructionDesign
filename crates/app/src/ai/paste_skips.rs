// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the last paste step could not place; a result slot read by the compile that ran it.

use std::cell::RefCell;

type Skipped = Vec<(String, i64, String)>;

thread_local! {
    /// (table, id, reason) of each element the last paste left out.
    static PASTE_SKIPS: RefCell<Skipped> = const { RefCell::new(Vec::new()) };
}

pub fn set(skipped: Skipped) {
    PASTE_SKIPS.with(|s| *s.borrow_mut() = skipped);
}

pub fn take() -> Skipped {
    PASTE_SKIPS.with(|s| s.take())
}
