// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pipelines whose shader programs the browser links while the page goes on (see `prelink.js`).
//! On the desktop they are built at once.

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
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn staged<T>(_key: &str, make: impl Fn() -> T) -> Option<T> {
    #[cfg(test)]
    if LINKING.get() > 0 {
        LINKING.set(LINKING.get() - 1);
        return None;
    }
    Some(make())
}

/// How many of the next programs a test on this thread sees as not linked yet.
#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local!(pub(crate) static LINKING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });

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

/// Programs linked and all programs, while some are still being linked.
pub fn waiting() -> Option<(u32, u32)> {
    #[cfg(target_arch = "wasm32")]
    return RUNS.with(|r| {
        let r = r.borrow();
        let all: u32 = r.values().map(|&run| js::size(run)).sum();
        let left: u32 = r.values().map(|&run| js::left(run)).sum();
        (left > 0).then_some((all - left, all))
    });
    #[cfg(not(target_arch = "wasm32"))]
    None
}
