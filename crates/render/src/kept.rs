// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! While a model arrives in the browser and a 3D frame is slow, the picture on screen is kept and
//! drawn again only now and then: each full frame there is time the build waits for. Slowness is
//! measured, never guessed from the adapter.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use web_time::{Duration, Instant};

/// A drawn frame the card has not finished within this is slow; two in a row keep the picture.
const SLOW: Duration = Duration::from_millis(250);
/// Time from a kept picture to the first one in between; each further one takes twice as long.
const FIRST_GAP: Duration = Duration::from_secs(4);

/// What a frame looks like to the decision.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    /// The first build of the model, on the drawing thread, with pieces still missing.
    pub building: bool,
    /// Nothing differs from the picture on screen but pieces that arrived.
    pub only_uploads: bool,
    /// The pieces on the GPU are at least a quarter of the model.
    pub quarter: bool,
}

#[derive(Default)]
pub(crate) struct KeptPicture {
    /// The queue can report finished work: wgpu has no such call on WebGPU, where it panics.
    pub(crate) reports: bool,
    /// A report has arrived at least once; without one an unfinished frame says nothing.
    heard: bool,
    /// The last drawn frame not yet watched: when its own CPU work ended.
    sent: Option<Instant>,
    /// Drawn frames the card has not reported finished, oldest first; the flag is set by the queue.
    flight: VecDeque<(Instant, Arc<AtomicBool>)>,
    long: u8,
    slow: bool,
    /// When the picture on screen was drawn, and whether it shows a quarter of the model.
    drawn: Option<(Instant, bool)>,
    gap: Duration,
    #[cfg(test)]
    pub(crate) forced: Option<bool>,
}

impl KeptPicture {
    /// Forgets the timing: what is in flight says nothing (programs were being linked).
    pub fn forget(&mut self) {
        self.sent = None;
        self.flight.clear();
        self.long = 0;
    }

    /// The flag to set once the card has finished the last drawn frame, while that is watched.
    pub fn watch(&mut self) -> Option<Arc<AtomicBool>> {
        let sent = self.sent.take().filter(|_| self.reports)?;
        let flag = Arc::new(AtomicBool::new(false));
        self.flight.push_back((sent, flag.clone()));
        Some(flag)
    }

    /// The queue has to be polled for this frame.
    pub fn listening(&self, building: bool) -> bool {
        self.reports && (building || !self.heard)
    }

    /// Whether this frame leaves the picture on screen as it is.
    pub fn keep(&mut self, now: Instant, f: Frame) -> bool {
        while let Some((sent, done)) = self.flight.front() {
            if !done.load(Ordering::Relaxed) {
                break;
            }
            // two in a row: one long wait is as likely a pause in the page
            let long = now.saturating_duration_since(*sent) > SLOW;
            self.long = if long { self.long.saturating_add(1) } else { 0 };
            self.slow |= self.long >= 2;
            self.heard = true;
            self.flight.pop_front();
        }
        if !f.building {
            if self.heard {
                self.flight.clear();
            }
            (self.long, self.slow, self.drawn, self.gap) = Default::default();
            // one frame watched until a report is in, so that a build knows the queue answers
            self.sent = (!self.heard && self.flight.is_empty()).then_some(now);
            return false;
        }
        // not waited for: a card seconds behind would by then have every build frame queued
        let stuck = self.flight.iter().filter(|(sent, _)| now.saturating_duration_since(*sent) > SLOW);
        self.slow |= self.heard && usize::from(self.long) + stuck.count() >= 2;
        #[cfg(test)]
        {
            self.slow = self.forced.unwrap_or(self.slow);
        }
        let gap = self.gap.max(FIRST_GAP);
        let due = self.drawn.map_or(true, |(at, _)| now.saturating_duration_since(at) >= gap);
        let may = self.slow && f.only_uploads && self.drawn.is_some_and(|(_, quarter)| quarter);
        let keep = may && !due;
        if may && due {
            self.gap = gap * 2;
        }
        if !keep {
            self.drawn = Some((now, f.quarter));
            self.sent = Some(now);
        }
        keep
    }

    /// The CPU time the frame `keep` just saw has taken: the card gets its commands after it.
    pub fn done(&mut self, cpu: Duration) {
        if let Some(sent) = self.sent.as_mut() {
            *sent += cpu;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: Frame = Frame { building: true, only_uploads: true, quarter: true };

    /// A card that takes `cost` for each drawn frame, one after another.
    struct Card {
        k: KeptPicture,
        t: Instant,
        free: Instant,
        busy: Vec<(Instant, Arc<AtomicBool>)>,
        cost: Duration,
    }

    impl Card {
        fn new(cost: u64) -> Self {
            let t = Instant::now();
            Card { k: KeptPicture { reports: true, heard: true, ..Default::default() }, t, free: t, busy: Vec::new(), cost: Duration::from_millis(cost) }
        }

        /// One frame `at` ms after the start, with `cpu` ms of its own work: whether it is kept.
        fn frame(&mut self, at: u64, cpu: u64, f: Frame) -> bool {
            let now = self.t + Duration::from_millis(at);
            if let Some(flag) = self.k.watch() {
                self.busy.push((self.free, flag));
            }
            for (ready, flag) in &self.busy {
                flag.store(*ready <= now, Ordering::Relaxed);
            }
            let keep = self.k.keep(now, f);
            let cpu = Duration::from_millis(cpu);
            self.k.done(cpu);
            if !keep {
                self.free = self.free.max(now + cpu) + self.cost;
            }
            keep
        }

        /// How many of `n` frames `every` ms apart are drawn.
        fn drawn(&mut self, every: u64, n: u64) -> usize {
            (0..n).filter(|&i| !self.frame(every * i, 0, F)).count()
        }
    }

    #[test]
    fn a_fast_card_draws_every_frame() {
        assert_eq!(Card::new(10).drawn(16, 200), 200);
        // one hiccup, a long pause or the tab being away is not a slow card
        for gap in [300, 3000, 60_000] {
            let mut c = Card::new(10);
            for at in [0, 16, 32, 32 + gap, 48 + gap, 64 + gap] {
                assert!(!c.frame(at, 0, F), "gap {gap}, at {at}");
            }
        }
        // a frame whose time is its own CPU work is not waiting for the card
        let mut c = Card::new(10);
        for i in 0..5 {
            assert!(!c.frame(900 * i, 890, F));
        }
    }

    /// The measured time of a full frame decides: below the limit every piece is drawn as it arrives.
    #[test]
    fn only_a_long_full_frame_keeps_the_picture() {
        assert_eq!(Card::new(30).drawn(40, 20), 20, "a fast card");
        assert_eq!(Card::new(230).drawn(240, 20), 20, "just under the limit");
        assert!(Card::new(260).drawn(270, 20) < 20, "just over it, twice in a row");
    }

    /// The browser hands frames to a slow card faster than it draws them.
    #[test]
    fn frames_queued_ahead_of_a_slow_card_are_seen() {
        let mut c = Card::new(2000);
        assert!(c.drawn(300, 8) <= 3);
    }

    #[test]
    fn a_slow_card_keeps_the_picture_and_draws_in_growing_steps() {
        let mut c = Card::new(2000);
        assert!(!c.frame(0, 0, F));
        assert!(!c.frame(2000, 0, F), "one long wait is not enough");
        assert!(c.frame(4000, 0, F));
        // kept frames follow each other fast: the picture stays for 4 s, then 8, then 16
        let at: Vec<u64> = (1..600).map(|i| 4000 + 50 * i).filter(|&at| !c.frame(at, 0, F)).collect();
        assert_eq!(at, [6000, 14000, 30000]);
    }

    /// No report, ever: every frame is drawn as before.
    #[test]
    fn a_queue_that_never_reports_keeps_nothing() {
        let t = Instant::now();
        for reports in [false, true] {
            let mut k = KeptPicture { reports, ..Default::default() };
            for i in 0..20 {
                let _unset = k.watch();
                assert!(!k.keep(t + Duration::from_secs(i), F), "reports {reports}, frame {i}");
            }
        }
    }

    #[test]
    fn a_frame_before_the_build_brings_the_first_report() {
        let mut c = Card::new(10);
        c.k.heard = false;
        assert!(!c.frame(0, 0, Frame { building: false, ..F }));
        assert!(!c.frame(16, 0, Frame { building: false, ..F }));
        assert!(c.k.heard);
    }

    #[test]
    fn a_change_or_the_end_draws_at_once() {
        let mut c = Card::new(2000);
        c.frame(0, 0, F);
        c.frame(1000, 0, F);
        assert!(c.frame(2000, 0, F));
        assert!(!c.frame(2100, 0, Frame { only_uploads: false, ..F }), "camera or selection");
        assert!(c.frame(2200, 0, F));
        assert!(!c.frame(2250, 0, Frame { building: false, ..F }), "the queue is empty");
        // the next build starts from scratch
        assert!(!c.frame(4000, 0, F));
    }

    #[test]
    fn nothing_is_kept_before_a_quarter_of_the_model_is_on_screen() {
        let mut c = Card::new(2000);
        let few = Frame { quarter: false, ..F };
        for i in 0..4 {
            assert!(!c.frame(1000 * i, 0, few));
        }
        assert!(!c.frame(4000, 0, F), "the first frame with a quarter is drawn");
        assert!(c.frame(5000, 0, F));
    }
}
