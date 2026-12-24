// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pipelines that are built while frames go on: the browser links their shader programs (see
//! `prelink.js`), a desktop window compiles them on threads of their own ([`Jobs`]).

#[cfg(target_arch = "wasm32")]
mod js {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/src/prelink.js")]
    extern "C" {
        pub fn start();
        pub fn reuse(run: u32);
        pub fn stop() -> u32;
        pub fn forget(run: u32);
        pub fn left(run: u32) -> u32;
        pub fn size(run: u32) -> u32;
    }
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static RUNS: std::cell::RefCell<std::collections::HashMap<String, u32>> = Default::default();
}

/// What `make` builds, or `None` while its programs are still being linked: ask again on the next
/// frame with the same `key`.
#[cfg(target_arch = "wasm32")]
pub(crate) fn staged<T>(key: &str, make: impl Fn() -> T) -> Option<T> {
    let Some(run) = RUNS.with(|r| r.borrow().get(key).copied()) else {
        js::start();
        drop(make());
        let run = js::stop();
        RUNS.with(|r| r.borrow_mut().insert(key.to_string(), run));
        return None;
    };
    if js::left(run) > 0 {
        return None;
    }
    js::reuse(run);
    let out = make();
    js::stop();
    js::forget(run);
    RUNS.with(|r| r.borrow_mut().remove(key));
    Some(out)
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};

    pub(super) static ACTIVE: AtomicBool = AtomicBool::new(false);
    pub(super) static STARTED: AtomicU32 = AtomicU32::new(0);
    pub(super) static ENDED: AtomicU32 = AtomicU32::new(0);

    /// Counts a job as ended however its thread ends, and wakes the window to collect it.
    pub(super) struct Ended;
    impl Drop for Ended {
        fn drop(&mut self) {
            ENDED.fetch_add(1, SeqCst);
            crate::perf::wake();
        }
    }

    pub(super) fn started() {
        // a new round counts from zero again
        if ENDED.load(SeqCst) == STARTED.load(SeqCst) {
            ENDED.store(0, SeqCst);
            STARTED.store(0, SeqCst);
        }
        STARTED.fetch_add(1, SeqCst);
    }
}

/// Whether pipelines of this process are built beside the frames, so the window has to watch [`waiting`].
pub fn active() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return native::ACTIVE.load(std::sync::atomic::Ordering::SeqCst);
    #[cfg(target_arch = "wasm32")]
    true
}

/// The pipeline jobs of one renderer. Off (the default): everything is built where it is asked for.
#[derive(Default)]
#[cfg_attr(not(feature = "gpu"), allow(dead_code))]
pub(crate) struct Jobs {
    on: bool,
    #[cfg(not(target_arch = "wasm32"))]
    running: std::collections::HashMap<String, std::thread::JoinHandle<Box<dyn std::any::Any + Send>>>,
}

#[cfg_attr(not(feature = "gpu"), allow(dead_code))]
impl Jobs {
    pub(crate) fn on(&self) -> bool {
        self.on
    }

    pub(crate) fn start_using(&mut self) {
        self.on = true;
        #[cfg(not(target_arch = "wasm32"))]
        native::ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Jobs started and not yet collected.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        #[cfg(not(target_arch = "wasm32"))]
        return self.running.len();
        #[cfg(target_arch = "wasm32")]
        0
    }

    /// What `make` builds, or `None` while it is being built: ask again with the same `key`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn staged<T: Send + 'static>(&mut self, key: &str, make: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        if !self.on {
            return Some(make());
        }
        match self.running.get(key).map(std::thread::JoinHandle::is_finished) {
            Some(false) => None,
            Some(true) => {
                let out = self.running.remove(key)?.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
                out.downcast::<T>().ok().map(|v| *v)
            }
            None => {
                native::started();
                let job = std::thread::spawn(move || {
                    let _ended = native::Ended;
                    Box::new(make()) as Box<dyn std::any::Any + Send>
                });
                self.running.insert(key.to_string(), job);
                // the card is put up on the next frame, also in a window that was idle
                crate::perf::wake();
                None
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn staged<T>(&mut self, key: &str, make: impl Fn() -> T) -> Option<T> {
        staged(key, make)
    }
}

/// Programs built and all programs, while some are still being built.
pub fn waiting() -> Option<(u32, u32)> {
    #[cfg(target_arch = "wasm32")]
    return RUNS.with(|r| {
        let r = r.borrow();
        let all: u32 = r.values().map(|&run| js::size(run)).sum();
        let left: u32 = r.values().map(|&run| js::left(run)).sum();
        (left > 0).then_some((all - left, all))
    });
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::Ordering::SeqCst;
        let (done, all) = (native::ENDED.load(SeqCst), native::STARTED.load(SeqCst));
        (done < all).then_some((done, all))
    }
}
