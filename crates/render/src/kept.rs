// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! While a model arrives in the browser and a 3D frame is slow, the picture on screen is kept and
//! drawn again only now and then: each full frame there is time the build waits for. Slowness is
//! measured, never guessed from the adapter.

use web_time::{Duration, Instant};

/// The wait for a drawn frame that counts as slow when two come in a row.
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
    /// The last frame: when it began, its own CPU time, whether it drew.
    last: Option<(Instant, Duration, bool)>,
    long: u8,
    slow: bool,
    /// When the picture on screen was drawn, and whether it shows a quarter of the model.
    drawn: Option<(Instant, bool)>,
    gap: Duration,
    #[cfg(test)]
    pub(crate) forced: Option<bool>,
}

impl KeptPicture {
    /// Forgets the timing: the next frame's wait says nothing (programs were being linked).
    pub fn forget(&mut self) {
        self.last = None;
    }

    /// Whether this frame leaves the picture on screen as it is.
    pub fn keep(&mut self, now: Instant, f: Frame) -> bool {
        if !f.building {
            (self.last, self.long, self.slow, self.drawn, self.gap) = Default::default();
            return false;
        }
        // the time between a drawn frame and the next, without its own CPU work, is the card's
        if let Some((at, cpu, true)) = self.last {
            let wait = now.saturating_duration_since(at).saturating_sub(cpu);
            // two in a row: one long wait is as likely a pause in the page
            self.long = if wait > SLOW { self.long.saturating_add(1) } else { 0 };
            self.slow |= self.long >= 2;
        }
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
        }
        self.last = Some((now, Duration::ZERO, !keep));
        keep
    }

    /// The CPU time the frame `keep` just saw has taken.
    pub fn done(&mut self, cpu: Duration) {
        if let Some(l) = self.last.as_mut() {
            l.1 = cpu;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: Frame = Frame { building: true, only_uploads: true, quarter: true };

    /// Frames `every` apart for `n` frames: how many are drawn.
    fn drawn(k: &mut KeptPicture, from: Instant, every: Duration, n: u32) -> Vec<u32> {
        (0..n).filter(|&i| !k.keep(from + every * i, F)).collect()
    }

    #[test]
    fn a_fast_card_draws_every_frame() {
        let ms = Duration::from_millis;
        let t = Instant::now();
        assert_eq!(drawn(&mut KeptPicture::default(), t, ms(16), 200).len(), 200);
        // one hiccup is not a slow card
        let mut k = KeptPicture::default();
        for at in [0, 16, 32, 332, 348, 364] {
            assert!(!k.keep(t + ms(at), F), "at {at}");
        }
        // nor is one long pause, or the tab being away for a while
        for gap in [3000, 60_000] {
            let mut k = KeptPicture::default();
            for at in [0, 16, 32, 32 + gap, 48 + gap, 64 + gap] {
                assert!(!k.keep(t + ms(at), F), "gap {gap}, at {at}");
            }
        }
        // a frame whose time is its own CPU work is not waiting for the card
        let mut k = KeptPicture::default();
        for i in 0..5 {
            assert!(!k.keep(t + ms(900) * i, F));
            k.done(ms(890));
        }
    }

    /// The measured time of a full frame decides, not the browser: below the limit every piece is
    /// drawn as it arrives.
    #[test]
    fn only_a_long_full_frame_keeps_the_picture() {
        let t = Instant::now();
        let run = |wait: u64| {
            let mut k = KeptPicture::default();
            let every = Duration::from_millis(wait);
            // kept frames are fast: what follows a kept one is not a full frame
            (0..20).filter(|&i| !k.keep(t + every * i, F)).count()
        };
        assert_eq!(run(40), 20, "a fast card");
        assert_eq!(run(240), 20, "just under the limit");
        assert!(run(260) < 20, "just over it, twice in a row");
    }

    #[test]
    fn a_slow_card_keeps_the_picture_and_draws_in_growing_steps() {
        let ms = Duration::from_millis;
        let t = Instant::now();
        let mut k = KeptPicture::default();
        assert!(!k.keep(t, F));
        assert!(!k.keep(t + ms(2000), F), "one long wait is not enough");
        assert!(k.keep(t + ms(4000), F));
        // kept frames follow each other fast: the picture stays for 4 s, then 8, then 16
        let at: Vec<u128> = (1..1000u32)
            .filter(|&i| !k.keep(t + ms(4000) + ms(50) * i, F))
            .map(|i| (4000 + 50 * i) as u128)
            .collect();
        assert_eq!(at, [6000, 14000, 30000]);
    }

    #[test]
    fn a_change_or_the_end_draws_at_once() {
        let t = Instant::now();
        let s = Duration::from_secs(1);
        let mut k = KeptPicture::default();
        k.keep(t, F);
        k.keep(t + s, F);
        assert!(k.keep(t + s * 2, F));
        assert!(!k.keep(t + s * 2 + s / 10, Frame { only_uploads: false, ..F }), "camera or selection");
        assert!(k.keep(t + s * 2 + s / 5, F));
        assert!(!k.keep(t + s * 2 + s / 4, Frame { building: false, ..F }), "the queue is empty");
        // the next build starts from scratch
        assert!(!k.keep(t + s * 4, F));
    }

    #[test]
    fn nothing_is_kept_before_a_quarter_of_the_model_is_on_screen() {
        let t = Instant::now();
        let mut k = KeptPicture::default();
        let few = Frame { quarter: false, ..F };
        for i in 0..4 {
            assert!(!k.keep(t + Duration::from_secs(i), few));
        }
        assert!(!k.keep(t + Duration::from_secs(4), F), "the first frame with a quarter is drawn");
        assert!(k.keep(t + Duration::from_secs(5), F));
    }
}
