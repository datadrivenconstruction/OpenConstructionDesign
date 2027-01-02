// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A long read watches the memory the machine really has free and stops itself before the
//! machine runs out: the job's own cancel is raised (every stage already unwinds on it, the
//! project stays as it was) and [`Progress::out_of_memory`] says why.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::job::Progress;

const MIB: u64 = 1 << 20;
const EVERY: Duration = Duration::from_millis(100);

/// Free physical memory and the total, where the system says.
fn probe() -> Option<(u64, u64)> {
    if let Some(m) = crate::bridge::limit::memory() {
        return Some((m.available, m.total));
    }
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_meminfo(&text)
}

fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        let row = text.lines().find_map(|l| l.strip_prefix(name))?;
        row.split_whitespace().next()?.parse::<u64>().ok().map(|k| k * 1024)
    };
    Some((field("MemAvailable:")?, field("MemTotal:")?))
}

/// The memory that must stay free: a twentieth of the machine, 384 MiB to 1.5 GiB.
pub fn default_floor(total: u64) -> u64 {
    (total / 20).clamp(384 * MIB, 1536 * MIB)
}

/// Free memory a job on this thread must leave, in place of [`default_floor`] (tests).
pub fn with_floor<T>(bytes: u64, f: impl FnOnce() -> T) -> T {
    let before = FLOOR.with(|c| c.replace(bytes));
    let r = f();
    FLOOR.with(|c| c.set(before));
    r
}

thread_local! {
    static FLOOR: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn floor_of(ctl: &Progress, total: u64) -> u64 {
    match ctl.memory_floor() {
        0 => match FLOOR.with(std::cell::Cell::get) {
            0 => default_floor(total),
            f => f,
        },
        f => f,
    }
}

/// What an IFC import of `file` bytes needs on top of the running program (measured peaks
/// stay below this); a zipped file is taken as six times its size.
pub fn ifc_need(file: u64, zipped: bool) -> u64 {
    let text = if zipped { file.saturating_mul(6) } else { file };
    text.saturating_mul(3).saturating_add(256 * MIB)
}

/// What a DXF or DWG of `file` bytes needs at least: its text, and that text again as code pairs
/// (32 bytes and a string of its own for about 15 bytes of file).
pub fn drawing_need(file: u64) -> u64 {
    file.saturating_mul(4)
}

const NEED: [&str; 3] = [
    "the import needs about ",
    " MB of free memory, ",
    " MB is free; the project is unchanged",
];
const LOW: &str = "import stopped: free memory ran low; the project is unchanged";

/// Where a text holds what [`reason`] wrote, and its two figures (needed, free) if it has them;
/// for a caller that says it in another language.
pub fn find_reason(text: &str) -> Option<(std::ops::Range<usize>, Option<(u64, u64)>)> {
    if let Some(at) = text.find(LOW) {
        return Some((at..at + LOW.len(), None));
    }
    let at = text.find(NEED[0])?;
    let (need, rest) = text[at + NEED[0].len()..].split_once(NEED[1])?;
    let (free, after) = rest.split_once(NEED[2])?;
    let figures = (need.parse::<u64>().ok()?, free.parse::<u64>().ok()?);
    Some((at..text.len() - after.len(), Some(figures)))
}

/// Why the guard stopped the job of `ctl`, if it did.
pub fn reason(ctl: &Progress) -> Option<String> {
    match ctl.shortfall() {
        Some((need, free)) => Some(format!("{}{need}{}{free}{}", NEED[0], NEED[1], NEED[2])),
        None => ctl
            .out_of_memory()
            .then(|| LOW.into()),
    }
}

/// Before a job starts: refuses it on `ctl` when `need` bytes and the floor do not fit into
/// free memory. False = refused.
pub fn admit(ctl: &Progress, need: u64) -> bool {
    admit_with(ctl, need, probe())
}

fn admit_with(ctl: &Progress, need: u64, seen: Option<(u64, u64)>) -> bool {
    let Some((free, total)) = seen else { return true };
    let wanted = need.saturating_add(floor_of(ctl, total));
    if free >= wanted {
        return true;
    }
    ctl.refuse_memory(wanted.div_ceil(MIB), free / MIB);
    false
}

/// Watches until dropped.
pub struct MemoryGuard {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MemoryGuard {
    /// Watches free memory for the job of `ctl`, against [`Progress::memory_floor`] or
    /// [`default_floor`]. Looks once before returning, so a job on a full machine never starts.
    pub fn watch(ctl: &Arc<Progress>) -> Self {
        Self::watch_with(ctl, probe)
    }

    fn watch_with(
        ctl: &Arc<Progress>,
        probe: impl Fn() -> Option<(u64, u64)> + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mut guard = Self { stop: stop.clone(), thread: None };
        // the browser has no threads and no way to ask
        if cfg!(target_arch = "wasm32") {
            return guard;
        }
        let Some((free, total)) = probe() else { return guard };
        let floor = floor_of(ctl, total);
        if free < floor {
            ctl.run_out_of_memory();
            return guard;
        }
        let ctl = ctl.clone();
        // without the thread the job runs unwatched, as before
        guard.thread = std::thread::Builder::new()
            .name("memory-guard".into())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    std::thread::park_timeout(EVERY);
                    if probe().is_some_and(|(free, _)| free < floor) {
                        ctl.run_out_of_memory();
                        break;
                    }
                }
            })
            .ok();
        guard
    }
}

impl Drop for MemoryGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn the_floor_follows_the_machine_within_limits() {
        assert_eq!(default_floor(4096 * MIB), 384 * MIB);
        assert_eq!(default_floor(16_384 * MIB), 16_384 * MIB / 20);
        assert_eq!(default_floor(131_072 * MIB), 1536 * MIB);
        let text = "MemTotal:  100 kB\nMemFree: 1 kB\nMemAvailable:    40 kB\n";
        assert_eq!(parse_meminfo(text), Some((40 * 1024, 100 * 1024)));
    }

    #[test]
    fn memory_that_runs_low_during_the_job_stops_it() {
        let ctl = Progress::new();
        ctl.set_memory_floor(500);
        let free = Arc::new(AtomicU64::new(1000));
        let seen = free.clone();
        let _g = MemoryGuard::watch_with(&ctl, move || Some((seen.load(Ordering::Relaxed), 2000)));
        std::thread::sleep(3 * EVERY);
        assert!(!ctl.is_cancelled() && !ctl.out_of_memory());
        free.store(100, Ordering::Relaxed);
        for _ in 0..100 {
            if ctl.is_cancelled() {
                break;
            }
            std::thread::sleep(EVERY);
        }
        assert!(ctl.is_cancelled() && ctl.out_of_memory());
    }

    #[test]
    fn a_full_machine_is_noticed_before_the_job_starts() {
        let ctl = Progress::new();
        ctl.set_memory_floor(500);
        let _g = MemoryGuard::watch_with(&ctl, || Some((499, 2000)));
        assert!(ctl.out_of_memory() && ctl.is_cancelled());
    }

    #[test]
    fn a_job_that_does_not_fit_is_refused_with_both_figures() {
        let ctl = Progress::new();
        ctl.set_memory_floor(100 * MIB);
        assert!(admit_with(&ctl, 50 * MIB, Some((150 * MIB, 1000 * MIB))));
        assert!(!ctl.is_cancelled());
        assert!(!admit_with(&ctl, 51 * MIB, Some((150 * MIB, 1000 * MIB))));
        assert_eq!(ctl.shortfall(), Some((151, 150)));
        assert!(ctl.out_of_memory() && ctl.is_cancelled());
    }

    #[test]
    fn a_user_cancel_is_not_a_memory_stop() {
        let ctl = Progress::new();
        ctl.cancel();
        assert!(!ctl.out_of_memory());
    }
}
