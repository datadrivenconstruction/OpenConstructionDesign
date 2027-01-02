// SPDX-License-Identifier: AGPL-3.0-or-later
//! The set planner in steps, for a thread that has to draw frames in between. One code path:
//! [`finish`] runs the same planner to its end at once.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use super::SheetError;

/// Whether this frame's time is up; the argument counts the attempts at one stage, each of
/// which may run twice as long as the one before.
pub type Over = Rc<dyn Fn(u32) -> bool>;

thread_local! {
    static PACE: RefCell<Option<Over>> = const { RefCell::new(None) };
    /// The attempt number while a stage that can be run again is running.
    static ATTEMPT: Cell<Option<u32>> = const { Cell::new(None) };
    static STOPPED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f`, one poll of a stepped plan, against the clock `over`.
pub fn paced<T>(over: Over, f: impl FnOnce() -> T) -> T {
    let was = PACE.with(|p| p.borrow_mut().replace(over));
    let out = f();
    PACE.with(|p| *p.borrow_mut() = was);
    out
}

fn over(attempt: u32) -> bool {
    PACE.with(|p| p.borrow().clone()).is_some_and(|o| o(attempt))
}

/// Before a costly piece of work whose result is kept: ends the attempt once the time is up.
pub(super) fn interrupt() -> Result<(), SheetError> {
    let Some(attempt) = ATTEMPT.with(Cell::get) else { return Ok(()) };
    if STOPPED.with(Cell::get) || over(attempt) {
        STOPPED.with(|s| s.set(true));
        return Err(SheetError("yield".into()));
    }
    Ok(())
}

struct Yield(bool);

impl Future for Yield {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if std::mem::replace(&mut self.0, true) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

/// Between two independent pieces: gives the frame back if its time is up.
pub(crate) async fn pause() {
    if over(0) {
        Yield(false).await;
    }
}

/// Gives the frame back in any case: before a long piece, so that its name is on screen first.
pub(crate) async fn next_frame() {
    Yield(false).await;
}

/// A stage run again until it gets through; what it measured before is kept by its items.
/// `stage` must leave nothing else behind when it is cut short.
pub(super) async fn retry<T>(mut stage: impl FnMut() -> Result<T, SheetError>) -> Result<T, SheetError> {
    let mut attempt = 0;
    loop {
        STOPPED.with(|s| s.set(false));
        ATTEMPT.with(|a| a.set(Some(attempt)));
        let out = stage();
        ATTEMPT.with(|a| a.set(None));
        // also when `Ok`: a cut may have been taken for "does not fit" on the way
        if !STOPPED.with(|s| s.replace(false)) {
            return out;
        }
        attempt += 1;
        Yield(false).await;
    }
}

struct Idle;

impl std::task::Wake for Idle {
    fn wake(self: Arc<Self>) {}
}

/// Polls `f` once; a pending plan asks to be polled again, it wakes nobody.
pub fn poll<F: Future + ?Sized>(f: Pin<&mut F>) -> Option<F::Output> {
    let waker = Waker::from(Arc::new(Idle));
    match f.poll(&mut Context::from_waker(&waker)) {
        Poll::Ready(v) => Some(v),
        Poll::Pending => None,
    }
}

/// Runs a stepped plan to its end at once.
pub fn finish<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    loop {
        if let Some(v) = poll(f.as_mut()) {
            return v;
        }
    }
}
