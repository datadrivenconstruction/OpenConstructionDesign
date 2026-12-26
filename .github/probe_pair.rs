// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// probe, never merged: appended to elem/scale_budget.rs of both trees

mod probe_pair {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);
    struct Counting;
    fn grow(n: usize) {
        PEAK.fetch_max(LIVE.fetch_add(n, Relaxed) + n, Relaxed);
    }
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            grow(l.size());
            System.alloc(l)
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            grow(l.size());
            System.alloc_zeroed(l)
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            LIVE.fetch_sub(l.size(), Relaxed);
            System.dealloc(p, l)
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            grow(n);
            LIVE.fetch_sub(l.size(), Relaxed);
            System.realloc(p, l, n)
        }
    }
    #[global_allocator]
    static A: Counting = Counting;

    #[cfg(windows)]
    struct PrivatePeak;

    #[cfg(windows)]
    impl PrivatePeak {
        fn start() -> Self {
            Self
        }

        fn bytes(self) -> Option<u64> {
            /// PROCESS_MEMORY_COUNTERS: `sizes[7]` is PeakPagefileUsage.
            #[repr(C)]
            struct Counters {
                cb: u32,
                page_faults: u32,
                sizes: [usize; 8],
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn GetCurrentProcess() -> isize;
                fn K32GetProcessMemoryInfo(h: isize, c: *mut Counters, cb: u32) -> i32;
            }
            let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, page_faults: 0, sizes: [0; 8] };
            // SAFETY: `c` is a properly sized, writable PROCESS_MEMORY_COUNTERS.
            let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
            (ok != 0 && c.sizes[7] > 0).then_some(c.sizes[7] as u64)
        }
    }

    /// Linux keeps no such peak: a thread reads the current value every 20 ms.
    #[cfg(not(windows))]
    struct PrivatePeak {
        stop: std::sync::mpsc::Sender<()>,
        thread: std::thread::JoinHandle<u64>,
    }

    #[cfg(not(windows))]
    impl PrivatePeak {
        fn now() -> u64 {
            let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
            let kb = |l: &str| l.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            s.lines().filter(|l| l.starts_with("RssAnon:") || l.starts_with("VmSwap:")).map(kb).sum::<u64>() * 1024
        }

        fn start() -> Self {
            let (stop, stopped) = std::sync::mpsc::channel::<()>();
            let thread = std::thread::spawn(move || {
                let mut top = Self::now();
                while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                    stopped.recv_timeout(std::time::Duration::from_millis(20))
                {
                    top = top.max(Self::now());
                }
                top.max(Self::now())
            });
            Self { stop, thread }
        }

        fn bytes(self) -> Option<u64> {
            let _ = self.stop.send(());
            self.thread.join().ok().filter(|b| *b > 0)
        }
    }

    #[test]
    #[ignore]
    fn probe_pair() {
        let private = PrivatePeak::start();
        super::scale_budget_line();
        let private = private.bytes().unwrap_or(0) >> 20;
        let ws = crate::headless_file::peak_memory().unwrap_or(0) >> 20;
        eprintln!("PAIR live_peak {} private_peak {private} ws_peak {ws}", PEAK.load(Relaxed) >> 20);
    }
}
