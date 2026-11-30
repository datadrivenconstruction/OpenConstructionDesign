// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Owners of threads kept in a `thread_local`. Thread-local destructors run while the thread
//! exits, on Windows under the loader lock, which the owned thread needs for its own exit.

use std::cell::RefCell;
use std::ops::Deref;

/// Tells the owned threads to stop and lets go of them, waiting for nothing.
pub trait Detach {
    fn detach(&mut self);
}

impl<T: Detach> Detach for Option<T> {
    fn detach(&mut self) {
        if let Some(x) = self {
            x.detach();
        }
    }
}

/// The cell of a thread-local that owns threads: what is still inside at thread exit is detached
/// before it is dropped. An ordinary end takes the value out while the thread body runs.
pub struct ThreadOwned<T: Detach>(RefCell<T>);

impl<T: Detach> ThreadOwned<T> {
    pub const fn new(v: T) -> Self {
        ThreadOwned(RefCell::new(v))
    }
}

impl<T: Detach> Deref for ThreadOwned<T> {
    type Target = RefCell<T>;
    fn deref(&self) -> &RefCell<T> {
        &self.0
    }
}

impl<T: Detach> Drop for ThreadOwned<T> {
    fn drop(&mut self) {
        self.0.get_mut().detach();
    }
}
