// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Control branch only, never merged: the wall joint repairs as switches. All are off, so every
//! crate gets the joints without them; a test turns on all but the one it proves.

use std::cell::Cell;

pub(crate) const PASSED: u8 = 1;
pub(crate) const HOSTS: u8 = 2;
pub(crate) const RELAX: u8 = 4;
pub(crate) const STACKED: u8 = 8;
pub(crate) const GROUP: u8 = 16;
pub(crate) const HEIGHTS: u8 = 32;
pub(crate) const OWNER: u8 = 64;

thread_local! {
    static ON: Cell<u8> = const { Cell::new(0) };
}

pub(crate) fn on(repair: u8) -> bool {
    ON.with(|c| c.get() & repair != 0)
}

/// All repairs but `repair` on this thread until the guard is dropped.
#[cfg(test)]
pub(crate) fn all_but(repair: u8) -> Guard {
    ON.with(|c| c.set(!repair));
    Guard
}

#[cfg(test)]
pub(crate) struct Guard;

#[cfg(test)]
impl Drop for Guard {
    fn drop(&mut self) {
        ON.with(|c| c.set(0));
    }
}
