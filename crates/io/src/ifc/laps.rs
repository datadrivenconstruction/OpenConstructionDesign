// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall time per stage of an IFC open, read by the open-time tests of this crate; outside
//! tests [`mark`] compiles to nothing.

#[cfg(test)]
mod imp {
    use std::cell::RefCell;
    use web_time::Instant;

    thread_local! {
        static LAPS: RefCell<Option<Vec<(&'static str, Instant)>>> = const { RefCell::new(None) };
    }

    /// Starts recording on this thread (marks of other threads are not seen).
    pub(crate) fn start() {
        LAPS.with(|l| *l.borrow_mut() = Some(vec![("start", Instant::now())]));
    }

    pub(crate) fn mark(stage: &'static str) {
        LAPS.with(|l| {
            if let Some(v) = l.borrow_mut().as_mut() {
                v.push((stage, Instant::now()));
            }
        });
    }

    /// (stage, seconds since the previous mark) in order; recording stops.
    pub(crate) fn take() -> Vec<(&'static str, f64)> {
        let v = LAPS.with(|l| l.borrow_mut().take()).unwrap_or_default();
        v.windows(2)
            .map(|w| (w[1].0, (w[1].1 - w[0].1).as_secs_f64()))
            .collect()
    }
}

#[cfg(test)]
pub(crate) use imp::{mark, start, take};

#[cfg(not(test))]
#[inline(always)]
pub(crate) fn mark(_: &'static str) {}
