// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The count of a drawing set at work: a set of a whole building composes many views, and whoever
//! waits for it hears how many are done.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Hears (done, total) steps: every level read, view drawn, view measured and plan tagged.
pub type Tell = Rc<dyn Fn(usize, usize)>;

#[derive(Clone)]
struct Count {
    tell: Tell,
    done: usize,
    total: usize,
}

thread_local! {
    static COUNT: RefCell<Option<Count>> = const { RefCell::new(None) };
    static MEASURED: Cell<u64> = const { Cell::new(0) };
}

/// Runs `f`; `tell` hears the steps of a set planned in it on this thread.
pub fn counting<T>(tell: Tell, f: impl FnOnce() -> T) -> T {
    Counter::new(tell).within(f)
}

/// The count of one set, kept from one piece of a stepped plan to the next.
pub struct Counter(Option<Count>);

impl Counter {
    pub fn new(tell: Tell) -> Counter {
        Counter(Some(Count { tell, done: 0, total: 0 }))
    }

    /// [`counting`] that goes on where the last call left off.
    pub fn within<T>(&mut self, f: impl FnOnce() -> T) -> T {
        struct Restore<'a>(&'a mut Option<Count>, Option<Count>);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                let prev = self.1.take();
                *self.0 = COUNT.with(|c| std::mem::replace(&mut *c.borrow_mut(), prev));
            }
        }
        let prev = COUNT.with(|c| std::mem::replace(&mut *c.borrow_mut(), self.0.take()));
        let _restore = Restore(&mut self.0, prev);
        f()
    }
}

/// Views composed on this thread to measure them, each once per scale: the work of a set.
pub fn views_measured() -> u64 {
    MEASURED.with(Cell::get)
}

#[cfg(test)]
thread_local! {
    /// Views drawn again at another scale on this thread.
    pub(super) static REDRAWN: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn measured() {
    MEASURED.with(|m| m.set(m.get() + 1));
}

/// A plan of a set starts, with `total` steps.
pub(super) fn start(total: usize) {
    change(|c| (c.done, c.total) = (0, total));
}

/// `n` steps fall away: levels without a plan of their own.
pub(super) fn less(n: usize) {
    change(|c| c.total = c.total.saturating_sub(n).max(c.done));
}

/// The plan is made: a view counted ahead that needed no drawing of its own falls away.
pub(super) fn end() {
    change(|c| c.total = c.done);
}

/// One step is done; a view nobody counted before adds itself.
pub(super) fn step() {
    change(|c| {
        c.done += 1;
        c.total = c.total.max(c.done);
    });
}

fn change(f: impl FnOnce(&mut Count)) {
    // told outside the borrow: the listener may be anything
    let now = COUNT.with(|c| {
        let mut c = c.borrow_mut();
        c.as_mut().map(|c| {
            f(c);
            c.clone()
        })
    });
    if let Some(c) = now {
        (c.tell)(c.done, c.total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_in_pieces_goes_on_where_it_stopped() {
        let seen = Rc::new(RefCell::new(vec![]));
        let to = seen.clone();
        let mut count = Counter::new(Rc::new(move |d, t| to.borrow_mut().push((d, t))));
        count.within(|| {
            start(2);
            step();
        });
        step();
        count.within(step);
        assert_eq!(*seen.borrow(), [(0, 2), (1, 2), (2, 2)]);
    }

    #[test]
    fn the_count_never_passes_its_total_and_ends_with_its_scope() {
        let seen = Rc::new(RefCell::new(vec![]));
        let to = seen.clone();
        step();
        counting(Rc::new(move |d, t| to.borrow_mut().push((d, t))), || {
            start(3);
            step();
            less(1);
            step();
            step();
        });
        step();
        assert_eq!(*seen.borrow(), [(0, 3), (1, 3), (1, 2), (2, 2), (3, 3)]);
    }
}
