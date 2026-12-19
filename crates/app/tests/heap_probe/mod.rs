// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A counting allocator for a test binary: live and peak bytes of the Rust heap (SQLite's own
//! memory is not in it; `sqlite3_memory_used` has that).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub struct Counting;

static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);

fn add(n: usize) {
    let v = LIVE.fetch_add(n as u64, Relaxed) + n as u64;
    PEAK.fetch_max(v, Relaxed);
}

// SAFETY: every call is passed to the system allocator unchanged; only counters are touched.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size() as u64, Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = System.realloc(p, l, new);
        if !q.is_null() {
            LIVE.fetch_sub(l.size() as u64, Relaxed);
            add(new);
        }
        q
    }
}

/// (live MB, peak MB) of the Rust heap.
pub fn probe() -> (u64, u64) {
    (LIVE.load(Relaxed) >> 20, PEAK.load(Relaxed) >> 20)
}
