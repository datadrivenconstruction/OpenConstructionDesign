// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Spare threads shared by the whole process. Every parallel loop (family checks, component
//! bodies, scenes) borrows from one budget of cores − 1 threads, so many loops at once (tests,
//! agents, a big import) never run more builds than there are cores. A loop that finds no spare
//! thread runs on its caller. The browser has no threads: there every loop runs on its caller.

/// Fewer jobs than this run on the calling thread: threads would not pay off.
pub const PAR_MIN: usize = 8;

#[cfg(not(target_arch = "wasm32"))]
static SPARE: std::sync::OnceLock<std::sync::atomic::AtomicUsize> = std::sync::OnceLock::new();

/// Threads lent from the budget; given back when dropped.
#[must_use]
pub struct Lease(usize);

impl Lease {
    /// No threads.
    pub const fn none() -> Lease {
        Lease(0)
    }

    /// Extra threads lent (besides the caller).
    pub fn count(&self) -> usize {
        self.0
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.0 > 0 {
            if let Some(pool) = SPARE.get() {
                pool.fetch_add(self.0, std::sync::atomic::Ordering::AcqRel);
            }
        }
    }
}

/// Takes up to `want` spare threads; none when other loops hold them all.
pub fn take(want: usize) -> Lease {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::Ordering::{Acquire, AcqRel};
        if want == 0 {
            return Lease(0);
        }
        let pool = SPARE.get_or_init(|| {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
            std::sync::atomic::AtomicUsize::new(cores.saturating_sub(1))
        });
        let mut got = 0;
        let _ = pool.fetch_update(AcqRel, Acquire, |free| {
            got = free.min(want);
            Some(free - got)
        });
        Lease(got)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = want;
        Lease(0)
    }
}

/// Extra threads for a loop of `jobs` jobs: none below [`PAR_MIN`], at most `cap`, else what is spare.
pub fn lease_for(jobs: usize, cap: usize) -> Lease {
    if jobs < PAR_MIN {
        return Lease(0);
    }
    take((jobs - 1).min(cap))
}

/// `one` of every job, in job order, on the calling thread plus up to `extra` threads; the result
/// does not depend on `extra`. Workers keep the caller's stop; a panic in a job reaches the caller.
/// `extra` is not checked against the budget: take it with [`lease_for`] and hold the lease.
pub fn each<J: Sync, R: Send>(jobs: &[J], extra: usize, one: impl Fn(&J) -> R + Sync) -> Vec<R> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let extra = extra.min(jobs.len().saturating_sub(1));
        if extra > 0 {
            let token = crate::cancel::current();
            let tok = token.as_ref();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let (next, one) = (&next, &one);
            let work = move || {
                let mut got = vec![];
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(j) = jobs.get(i) else { break got };
                    got.push((i, one(j)));
                }
            };
            let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
                let hs: Vec<_> = (0..extra).map(|_| s.spawn(move || crate::cancel::adopt(tok, work))).collect();
                let mut all = work();
                for h in hs {
                    all.extend(h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)));
                }
                all
            });
            done.sort_by_key(|x| x.0);
            return done.into_iter().map(|x| x.1).collect();
        }
    }
    let _ = extra;
    jobs.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_result_is_in_job_order_for_any_thread_count() {
        let jobs: Vec<u64> = (0..100).collect();
        let one = each(&jobs, 0, |j| j * j);
        for extra in [1, 3, 7, 200] {
            assert_eq!(each(&jobs, extra, |j| j * j), one, "extra={extra}");
        }
        assert!(each(&[] as &[u64], 4, |j| *j).is_empty());
    }

    #[test]
    fn a_short_loop_takes_no_threads() {
        assert_eq!(lease_for(PAR_MIN - 1, usize::MAX).count(), 0);
        assert_eq!(lease_for(100, 0).count(), 0, "a cap of 0 keeps the loop on its caller");
    }

    #[test]
    fn a_lease_never_exceeds_the_cores_and_is_given_back() {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let a = take(usize::MAX);
        let b = take(usize::MAX);
        assert!(a.count() + b.count() < cores.max(2), "{} + {} threads on {cores} cores", a.count(), b.count());
        assert!(lease_for(1000, 3).count() <= 3);
        drop((a, b));
    }

    #[test]
    fn workers_keep_the_callers_stop() {
        let tok = crate::cancel::Token::new();
        tok.cancel();
        let jobs: Vec<u32> = (0..32).collect();
        let seen = crate::cancel::scope(&tok, || each(&jobs, 4, |_| crate::cancel::requested()));
        assert!(seen.iter().all(|s| *s));
    }
}
