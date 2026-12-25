// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! After a large Apply or a closed AI session freed memory goes back to the system: glibc keeps
//! it inside its arenas, gigabytes after a large change. Nothing to do elsewhere.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(all(target_os = "linux", target_env = "gnu"))]
/// Below this resident size a pause of the allocator is not worth it.
const LARGE: u64 = 1 << 30;

static DUE: AtomicBool = AtomicBool::new(false);
#[cfg(all(target_os = "linux", target_env = "gnu"))]
static RUNNING: AtomicBool = AtomicBool::new(false);
/// Resident size the last trim left: only growth above it is worth another one.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
static FLOOR: AtomicU64 = AtomicU64::new(0);
/// A small edit of a large model grows it by less than this.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const GROWN: u64 = 256 << 20;

/// A large operation may have ended: the next [`run_if_due`] trims.
pub fn due() {
    DUE.store(true, Ordering::Relaxed);
}

pub fn run_if_due() {
    // asked for during a running trim: stays due for a later frame
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if RUNNING.load(Ordering::Acquire) {
        return;
    }
    if DUE.swap(false, Ordering::Relaxed) {
        run();
    }
}

/// Trims on a thread of its own when the process is large and has grown; one at a time.
fn run() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let Some(now) = resident() else { return };
        let floor = FLOOR.fetch_min(now, Ordering::Relaxed).min(now);
        if now < LARGE.max(floor + GROWN) || RUNNING.swap(true, Ordering::AcqRel) {
            return;
        }
        let done = || {
            FLOOR.store(resident().unwrap_or(0), Ordering::Relaxed);
            RUNNING.store(false, Ordering::Release);
        };
        let work = move || {
            trim();
            done();
        };
        if crate::jobs::spawn_guarded("heap-trim", work, move |_| done()).is_err() {
            done();
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim() {
    extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    let _s = ddc_model::perf::span("app.heap_trim");
    // SAFETY: glibc's own call, safe from any thread.
    unsafe { malloc_trim(64 << 20) };
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn resident() -> Option<u64> {
    extern "C" {
        fn getpagesize() -> i32;
    }
    let s = std::fs::read_to_string("/proc/self/statm").ok()?;
    // SAFETY: glibc's own call, no arguments.
    let page = unsafe { getpagesize() } as u64;
    Some(s.split_whitespace().nth(1)?.parse::<u64>().ok()? * page)
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod tests {
    use super::*;

    /// Resident size belongs to the whole process: measured in a child that runs nothing else.
    #[test]
    fn a_trim_gives_freed_memory_back() {
        let module = module_path!().split_once("::").unwrap().1;
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg(format!("{module}::measured_alone"))
            .args(["--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&child.stdout);
        let err = String::from_utf8_lossy(&child.stderr);
        eprint!("{err}");
        assert!(
            child.status.success() && out.contains("1 passed"),
            "{out}{err}"
        );
    }

    #[test]
    #[ignore = "run by a_trim_gives_freed_memory_back in a process of its own"]
    fn measured_alone() {
        // small blocks under one that stays in use: free() alone cannot shrink the heap
        let mut blocks: Vec<Box<[u8; 1000]>> =
            (0..600_000).map(|_| Box::new([1u8; 1000])).collect();
        let top = blocks.pop();
        drop(blocks);
        let held = resident().unwrap();
        let t = std::time::Instant::now();
        trim();
        let (left, took) = (resident().unwrap(), t.elapsed());
        eprintln!("heap trim: {} -> {} MB in {took:?}", held >> 20, left >> 20);
        assert!(
            left + (300 << 20) < held,
            "{} -> {} MB",
            held >> 20,
            left >> 20
        );
        drop(top);
    }
}
