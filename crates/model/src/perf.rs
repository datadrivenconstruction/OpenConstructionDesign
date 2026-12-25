// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Phase timings for benches and timing tests: off until [`enable`], then every [`span`] adds
//! its wall time and one call to its phase, process-wide; [`take`] reads and clears them.
//! [`scoped`] records only the calling thread's own spans, whatever other threads or the
//! process-wide switch do. Off, a span costs one atomic load.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use web_time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
static ACC: Mutex<Vec<Phase>> = Mutex::new(Vec::new());
/// Threads inside [`scoped`]; keeps the thread-local lookup off the hot path when zero.
static SCOPES: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static OWN: RefCell<Option<Vec<Phase>>> = const { RefCell::new(None) };
}

/// One phase: name, total wall time in milliseconds, number of spans.
#[derive(Clone, Debug, PartialEq)]
pub struct Phase {
    pub name: &'static str,
    pub ms: f64,
    pub calls: u64,
}

/// Turns the recording on or off (the totals stay until [`take`]).
pub fn enable(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Times the enclosing scope as phase `name` when recording is on.
#[must_use = "the span measures until it is dropped"]
pub struct Span(Option<(&'static str, Instant, bool)>);

pub fn span(name: &'static str) -> Span {
    let global = ON.load(Ordering::Relaxed);
    let own = SCOPES.load(Ordering::Relaxed) > 0 && OWN.with(|o| o.borrow().is_some());
    Span((global || own).then(|| (name, Instant::now(), global)))
}

/// Runs `f` as phase `name`.
pub fn timed<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    let _s = span(name);
    f()
}

/// Notes `n` things made as calls of phase `name`, without time.
pub fn count(name: &'static str, n: usize) {
    let n = n as u64;
    if SCOPES.load(Ordering::Relaxed) > 0 {
        OWN.with(|o| o.borrow_mut().as_mut().map(|v| add(v, name, 0.0, n)));
    }
    if ON.load(Ordering::Relaxed) {
        if let Ok(mut acc) = ACC.lock() {
            add(&mut acc, name, 0.0, n);
        }
    }
}

fn add(acc: &mut Vec<Phase>, name: &'static str, ms: f64, calls: u64) {
    match acc.iter_mut().find(|p| p.name == name) {
        Some(p) => {
            p.ms += ms;
            p.calls += calls;
        }
        None => acc.push(Phase { name, ms, calls }),
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        let Some((name, t, global)) = self.0.take() else {
            return;
        };
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        if SCOPES.load(Ordering::Relaxed) > 0 {
            OWN.with(|o| o.borrow_mut().as_mut().map(|v| add(v, name, ms, 1)));
        }
        if global {
            if let Ok(mut acc) = ACC.lock() {
                add(&mut acc, name, ms, 1);
            }
        }
    }
}

/// Runs `f` and returns what it recorded on this thread only: spans of other threads, and the
/// process-wide switch, do not matter. The process-wide totals are fed as before. Scopes nest:
/// what an inner one recorded is also added to the outer one.
pub fn scoped<R>(f: impl FnOnce() -> R) -> (R, Vec<Phase>) {
    struct Guard(Option<Vec<Phase>>);
    impl Drop for Guard {
        fn drop(&mut self) {
            OWN.with(|o| *o.borrow_mut() = self.0.take());
            SCOPES.fetch_sub(1, Ordering::Relaxed);
        }
    }
    SCOPES.fetch_add(1, Ordering::Relaxed);
    let mut _g = Guard(OWN.with(|o| o.borrow_mut().replace(Vec::new())));
    let r = f();
    let got = OWN.with(|o| o.borrow_mut().replace(Vec::new())).unwrap_or_default();
    if let Some(outer) = _g.0.as_mut() {
        for p in &got {
            match outer.iter_mut().find(|q| q.name == p.name) {
                Some(q) => {
                    q.ms += p.ms;
                    q.calls += p.calls;
                }
                None => outer.push(p.clone()),
            }
        }
    }
    (r, got)
}

/// The phases recorded since the last call, in first-seen order; clears them.
pub fn take() -> Vec<Phase> {
    ACC.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default()
}

/// Held by every test that turns recording on: the switch and the totals are process-wide.
#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// CPU time of the calling thread in a unit of the platform's own (cycles or nanoseconds):
/// for ratios of timing tests, which a loaded machine must not move. Wall clock is not used.
#[cfg(all(test, windows))]
pub(crate) fn thread_cpu() -> f64 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    let mut c = 0u64;
    // SAFETY: the pseudo handle of the current thread is always valid; `c` is owned.
    let ok = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
    assert!(ok != 0, "QueryThreadCycleTime failed");
    c as f64
}

#[cfg(all(test, target_pointer_width = "64", any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
pub(crate) fn thread_cpu() -> f64 {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    extern "C" {
        fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    const CLOCK_THREAD_CPUTIME_ID: i32 = 16;
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
    let mut t = Timespec { sec: 0, nsec: 0 };
    // SAFETY: `t` is a valid out parameter of the C `struct timespec` layout on 64-bit targets.
    let ok = unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut t) };
    assert!(ok == 0, "clock_gettime(thread cpu) failed");
    t.sec as f64 * 1e9 + t.nsec as f64
}

#[cfg(all(
    test,
    not(windows),
    not(all(target_pointer_width = "64", any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))
))]
compile_error!("perf::thread_cpu has no implementation for this target: add one, do not fall back to wall clock");

/// CPU time `f` took on this thread (see [`thread_cpu`]).
#[cfg(test)]
pub(crate) fn cpu_of<R>(f: impl FnOnce() -> R) -> (R, f64) {
    let c0 = thread_cpu();
    let r = f();
    (r, thread_cpu() - c0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_add_up_only_while_on() {
        let _g = test_lock();
        enable(false);
        take();
        drop(span("perf.test.off"));
        enable(true);
        drop(span("perf.test.on"));
        drop(span("perf.test.on"));
        enable(false);
        let got = take();
        assert!(got.iter().all(|p| p.name != "perf.test.off"));
        let on = got.iter().find(|p| p.name == "perf.test.on").unwrap();
        assert_eq!(on.calls, 2);
        assert!(on.ms >= 0.0);
    }

    #[test]
    fn a_scope_counts_things_made() {
        let (r, got) = scoped(|| {
            count("perf.test.made", 3);
            timed("perf.test.work", || count("perf.test.made", 4));
            7
        });
        assert_eq!(r, 7);
        let calls = |n: &str| got.iter().find(|p| p.name == n).map(|p| p.calls);
        assert_eq!((calls("perf.test.made"), calls("perf.test.work")), (Some(7), Some(1)));
    }

    #[test]
    fn a_scope_sees_only_its_own_threads_spans() {
        use std::sync::mpsc::channel;
        let _g = test_lock();
        take();
        enable(true);
        let (_, got) = std::thread::scope(|s| {
            // made inside the scope: they drop when its body ends or unwinds, before the join
            let (go_tx, go_rx) = channel::<()>();
            let (done_tx, done_rx) = channel::<()>();
            s.spawn(move || {
                while go_rx.recv().is_ok() {
                    for _ in 0..50 {
                        drop(span("perf.test.other"));
                    }
                    if done_tx.send(()).is_err() {
                        break;
                    }
                }
            });
            scoped(|| {
                drop(span("perf.test.own"));
                go_tx.send(()).unwrap();
                done_rx.recv().expect("the other thread panicked");
                let (_, inner) = scoped(|| drop(span("perf.test.own")));
                assert_eq!(inner.len(), 1);
            })
        });
        enable(false);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].name, got[0].calls), ("perf.test.own", 2));
        let all = take();
        assert_eq!(all.iter().find(|p| p.name == "perf.test.other").map(|p| p.calls), Some(50));
        assert_eq!(all.iter().find(|p| p.name == "perf.test.own").map(|p| p.calls), Some(2));
    }

    #[test]
    fn thread_cpu_counts_work_and_not_waiting() {
        let (_, idle) = cpu_of(|| std::thread::sleep(std::time::Duration::from_millis(60)));
        let (x, busy) = cpu_of(|| (0..4_000_000u64).fold(0u64, |a, i| std::hint::black_box(a ^ i.wrapping_mul(31))));
        std::hint::black_box(x);
        assert!(busy > 0.0, "work did not advance the thread's CPU time");
        assert!(idle * 5.0 < busy, "waiting advanced it too: idle {idle} vs busy {busy}");
    }
}
