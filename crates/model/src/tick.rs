// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Progress of a long model step for the caller that waits for it: the step tells (what, done,
//! of total) and the caller, which installed [`with_ticks`] on this thread, shows it.
//! Nothing installed: nothing is told.

use std::cell::RefCell;
use std::sync::Arc;

/// (kind of work, done, total); called from any thread that works for the step.
pub type TickFn = Arc<dyn Fn(&'static str, u64, u64) + Send + Sync>;

thread_local! {
    static TICK: RefCell<Option<TickFn>> = const { RefCell::new(None) };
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
