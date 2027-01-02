// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Progress of a long model step for the caller that waits for it: the step tells (what, done,
//! of total) and the caller, which installed [`with_ticks`] on this thread, shows it.
//! Nothing installed: nothing is told.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// (kind of work, done, total); called from any thread that works for the step.
pub type TickFn = Arc<dyn Fn(&'static str, u64, u64) + Send + Sync>;

thread_local! {
    static TICK: RefCell<Option<TickFn>> = const { RefCell::new(None) };
    /// The loops now told are part (k, of): their counts go on over all parts.
    static PART: Cell<(usize, usize)> = const { Cell::new((0, 1)) };
}

/// One step of a long loop: stops on a cancel, tells the count now and then.
pub(crate) fn step(what: &'static str, done: usize, total: usize) -> Result<(), crate::Error> {
    ddc_geom::cancel::check().map_err(|_| crate::Error::Cancelled)?;
    if done % 64 == 0 || done + 1 == total {
        if let Some(t) = current() {
            let (k, of) = PART.get();
            t(what, (k * total + done + 1) as u64, (of * total) as u64);
        }
    }
    Ok(())
}

/// Runs `run` as part `k` of `of` equal parts of one count, or of the part under way.
pub fn part<R>(k: usize, of: usize, run: impl FnOnce() -> R) -> R {
    struct Restore((usize, usize));
    impl Drop for Restore {
        fn drop(&mut self) {
            PART.set(self.0);
        }
    }
    let (outer, parts) = PART.get();
    let _restore = Restore(PART.replace((outer * of + k, parts * of)));
    run()
}

/// Runs `run` with `f` hearing the ticks of the steps it starts on this thread.
pub fn with_ticks<R>(f: TickFn, run: impl FnOnce() -> R) -> R {
    struct Restore(Option<TickFn>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            TICK.with(|t| *t.borrow_mut() = prev);
        }
    }
    let prev = TICK.with(|t| t.borrow_mut().replace(f));
    let _restore = Restore(prev);
    run()
}

/// The listener of this thread, to hand to the workers a step starts.
pub(crate) fn current() -> Option<TickFn> {
    TICK.with(|t| t.borrow().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parts within a part go on with its count: a bar over them never runs back.
    #[test]
    fn a_part_within_a_part_goes_on_with_the_count() {
        let told = Arc::new(std::sync::Mutex::new(vec![]));
        let t = told.clone();
        let tick: TickFn = Arc::new(move |_, done, total| t.lock().unwrap().push((done, total)));
        with_ticks(tick, || {
            for k in 0..2 {
                part(k, 2, || (0..3).for_each(|j| part(j, 3, || step("x", 0, 1).unwrap())));
            }
            step("x", 0, 1).unwrap();
        });
        assert_eq!(*told.lock().unwrap(), [(1, 6), (2, 6), (3, 6), (4, 6), (5, 6), (6, 6), (1, 1)]);
    }
}
