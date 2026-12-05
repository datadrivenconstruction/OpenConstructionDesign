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
        SPANS.with(|s| s.borrow_mut().clear());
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

    thread_local! {
        static SPANS: RefCell<Vec<(&'static str, f64, u64)>> = const { RefCell::new(Vec::new()) };
    }

    /// Time until drop, summed per key while recording (inner steps of a loop).
    pub(crate) struct Span(&'static str, Instant);

    pub(crate) fn span(key: &'static str) -> Span {
        Span(key, Instant::now())
    }

    impl Drop for Span {
        fn drop(&mut self) {
            if !LAPS.with(|l| l.borrow().is_some()) {
                return;
            }
            let dt = self.1.elapsed().as_secs_f64();
            SPANS.with(|s| {
                let mut s = s.borrow_mut();
                match s.iter_mut().find(|x| x.0 == self.0) {
                    Some(x) => {
                        x.1 += dt;
                        x.2 += 1;
                    }
                    None => s.push((self.0, dt, 1)),
                }
            });
        }
    }

    /// (key, seconds, count) of the spans so far, in first-seen order; cleared.
    pub(crate) fn take_spans() -> Vec<(&'static str, f64, u64)> {
        SPANS.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }
}

#[cfg(test)]
pub(crate) use imp::{mark, span, start, take, take_spans};

#[cfg(not(test))]
#[inline(always)]
pub(crate) fn mark(_: &'static str) {}

#[cfg(not(test))]
pub(crate) struct Span;

#[cfg(not(test))]
#[inline(always)]
pub(crate) fn span(_: &'static str) -> Span {
    Span
}
