// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cooperative jobs. The browser has one thread, so a job written as one closure holds the page
//! until it ends: its card cannot repaint and Cancel cannot be read. A job written as small steps
//! ([`Job::spawn_steps`](super::Job::spawn_steps)) is driven by a [`Stepper`]: every frame runs steps
//! until [`FRAME_BUDGET`] is used up, then yields; the next frame goes on. Cancel is looked at before
//! every step. Natively the same steps run to the end on the job's own thread, so both targets give
//! the same result.

use std::sync::Arc;

use ddc_io::job::{Progress, CANCELLED};

/// Time one frame may spend inside a job's steps, s (a 60 Hz frame is 16.6 ms; the rest is drawing).
pub const FRAME_BUDGET: f64 = 0.008;

/// What one step reports.
pub enum Step<T> {
    /// More work is left; the next step continues where this one stopped.
    More,
    /// The job is over, with its result.
    Done(Result<T, String>),
}

/// A job as a state machine. One step should take well under a millisecond or a few at most:
/// the budget is only checked between steps.
pub struct Stepper<T> {
    step: Box<dyn FnMut(&Arc<Progress>) -> Step<T> + Send>,
    ctl: Arc<Progress>,
    /// Frames that ran steps (tests, diagnostics).
    pub frames: u32,
    /// Steps run so far.
    pub steps: u64,
}

impl<T> Stepper<T> {
    pub fn new(ctl: Arc<Progress>, step: impl FnMut(&Arc<Progress>) -> Step<T> + Send + 'static) -> Self {
        Self { step: Box::new(step), ctl, frames: 0, steps: 0 }
    }

    /// One frame: steps run until `budget` seconds of `now()` are used (at least one step runs, so
    /// every frame makes progress). `Some` when the job ended; a cancel seen before a step ends it
    /// with the cancel marker and no further step runs.
    pub fn frame(&mut self, budget: f64, now: &mut dyn FnMut() -> f64) -> Option<Result<T, String>> {
        self.frames += 1;
        let t0 = now();
        loop {
            if self.ctl.is_cancelled() {
                return Some(Err(CANCELLED.to_string()));
            }
            self.steps += 1;
            if let Step::Done(r) = (self.step)(&self.ctl) {
                return Some(r);
            }
            if now() - t0 >= budget {
                return None;
            }
        }
    }

    /// All steps at once (the native thread): the same sequence of steps, no budget.
    pub fn run_all(&mut self) -> Result<T, String> {
        loop {
            if let Some(r) = self.frame(f64::INFINITY, &mut || 0.0) {
                return r;
            }
        }
    }
}

/// The steps of "do `f` for every item": one item per step, progress counted in items.
pub fn for_each<I, T>(
    ctl: &Arc<Progress>,
    items: Vec<I>,
    mut f: impl FnMut(I) -> Result<(), String> + Send + 'static,
    finish: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Stepper<T>
where
    I: Send + 'static,
    T: 'static,
{
    ctl.set_total(items.len() as u64);
    let mut items = items.into_iter();
    let mut finish = Some(finish);
    Stepper::new(ctl.clone(), move |c| match items.next() {
        Some(i) => match f(i) {
            Ok(()) => {
                c.add(1);
                Step::More
            }
            Err(e) => Step::Done(Err(e)),
        },
        None => Step::Done(finish.take().map(|g| g()).unwrap_or_else(|| Err("finished twice".into()))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A clock that moves by `tick` s every time it is read.
    fn fake(tick: f64) -> impl FnMut() -> f64 {
        let t = Cell::new(0.0);
        move || {
            t.set(t.get() + tick);
            t.get()
        }
    }

    fn sum_job(n: u64, ctl: &Arc<Progress>) -> Stepper<u64> {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(0u64));
        let s2 = seen.clone();
        for_each(ctl, (1..=n).collect(), move |i| {
            *s2.lock().unwrap() += i;
            Ok(())
        }, move || Ok(*seen.lock().unwrap()))
    }

    #[test]
    fn a_job_is_spread_over_frames_and_its_progress_advances() {
        let ctl = Progress::new();
        let mut s = sum_job(100, &ctl);
        let mut clock = fake(0.001); // each clock read costs 1 ms: ~8 steps per 8 ms frame
        let mut last = 0u64;
        let mut result = None;
        let mut guard = 0;
        while result.is_none() {
            result = s.frame(FRAME_BUDGET, &mut clock);
            let done = ctl.counts().0;
            assert!(done > last || result.is_some(), "a frame made no progress");
            last = done;
            guard += 1;
            assert!(guard < 1000);
        }
        assert!(s.frames > 5, "one frame ran everything: {}", s.frames);
        assert!(s.frames < 100);
        assert_eq!(result.unwrap(), Ok(5050));
        assert_eq!(ctl.counts(), (100, 100));
    }

    #[test]
    fn every_frame_runs_at_least_one_step_even_when_the_clock_is_slow() {
        let ctl = Progress::new();
        let mut s = sum_job(10, &ctl);
        let mut clock = fake(1.0); // a step "takes" a second: one step per frame
        let mut frames = 0;
        while s.frame(FRAME_BUDGET, &mut clock).is_none() {
            frames += 1;
            assert!(frames < 100);
        }
        assert_eq!(s.steps, 11); // ten items and the finishing step
    }

    #[test]
    fn cancel_stops_between_steps_and_runs_no_more() {
        let ctl = Progress::new();
        let mut s = sum_job(1000, &ctl);
        let mut clock = fake(0.001);
        assert!(s.frame(FRAME_BUDGET, &mut clock).is_none());
        let steps_before = s.steps;
        let done_before = ctl.counts().0;
        ctl.cancel();
        let r = s.frame(FRAME_BUDGET, &mut clock);
        assert_eq!(r, Some(Err(CANCELLED.to_string())));
        assert_eq!(s.steps, steps_before, "a step ran after Cancel");
        assert_eq!(ctl.counts().0, done_before);
        assert!(done_before > 0 && done_before < 1000);
    }

    #[test]
    fn the_stepped_result_equals_the_one_shot_result() {
        let ctl = Progress::new();
        let one_shot = sum_job(777, &ctl).run_all();
        let ctl2 = Progress::new();
        let mut s = sum_job(777, &ctl2);
        let mut clock = fake(0.0005);
        let framed = loop {
            if let Some(r) = s.frame(FRAME_BUDGET, &mut clock) {
                break r;
            }
        };
        assert_eq!(one_shot, framed);
        assert_eq!(framed, Ok(777 * 778 / 2));
        assert!(s.frames > 1);
    }

    #[test]
    fn a_failing_step_ends_the_job_with_its_error() {
        let ctl = Progress::new();
        let mut s = for_each(&ctl, vec![1, 2, 3, 4], |i| if i == 3 { Err("bad item".to_string()) } else { Ok(()) }, || Ok(()));
        assert_eq!(s.run_all(), Err("bad item".to_string()));
        assert_eq!(ctl.counts().0, 2);
    }

    #[test]
    fn an_empty_job_finishes_in_one_frame() {
        let ctl = Progress::new();
        let mut s = sum_job(0, &ctl);
        assert_eq!(s.frame(FRAME_BUDGET, &mut fake(0.001)), Some(Ok(0)));
        assert_eq!(s.frames, 1);
    }
}
