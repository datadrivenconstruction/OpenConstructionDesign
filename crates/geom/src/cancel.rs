// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cooperative cancellation for long kernel work. The caller runs the work inside
//! [`scope`] with a [`Token`]; kernel loops call [`requested`] and stop early. A function that
//! returns `Result` turns a stop into its own "cancelled" error; one that does not only leaves
//! its loop, and its nearest fallible caller checks [`requested`] right after it, so a partial
//! result never escapes. Outside a scope nothing is ever cancelled.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use web_time::Instant;

/// Shared stop flag; clones see the same flag.
#[derive(Clone, Debug, Default)]
pub struct Token {
    flag: Arc<AtomicBool>,
    /// Other owners' stops this token follows (a turn around one of its calls).
    also: Vec<Arc<AtomicBool>>,
    end: Option<Instant>,
    /// Some work under the token was told to stop, so its result may be partial.
    heard: Arc<AtomicBool>,
    meter: Option<Arc<Meter>>,
}

/// Work counted against a limit, one count for every thread under the token.
#[derive(Debug)]
struct Meter {
    spent: AtomicU64,
    max: u64,
}

impl Token {
    pub fn new() -> Self {
        Self::default()
    }

    /// A token over an existing flag (job progress, bridge options).
    pub fn from_flag(f: Arc<AtomicBool>) -> Self {
        Self { flag: f, ..Self::default() }
    }

    /// [`Token::from_flag`] where the owner of the flag also says when a person asked: the clock
    /// writes `flag` too, so it cannot tell that by itself.
    pub fn from_flags(flag: Arc<AtomicBool>, asked: Arc<AtomicBool>) -> Self {
        Self { flag, asked, ..Self::default() }
    }

    /// This token with an end: the first look after `at` cancels it for every clone. It needs no
    /// second thread, so the browser build keeps the same time limits.
    pub fn until(&self, at: Instant) -> Self {
        Self { end: Some(at), ..self.clone() }
    }

    /// This token, the same stop and meter, that also ends at `at` if that is sooner.
    pub fn within(&self, at: Instant) -> Self {
        Self { end: Some(self.end.map_or(at, |e| e.min(at))), ..self.clone() }
    }

    /// This token, cancelled with `flag` too; cancelling the token leaves `flag` alone.
    pub fn following(&self, flag: Arc<AtomicBool>) -> Self {
        let mut t = self.clone();
        t.also.push(flag);
        t
    }

    /// A token for optional work inside this one's: it ends at `at`, or with this token, and
    /// meeting its stop is not heard here, so what was done before that work stays whole.
    pub fn part(&self, at: Instant) -> Self {
        let mut also = self.also.clone();
        also.push(self.flag.clone());
        let meter = self.meter.clone();
        Self { also, end: Some(self.end.map_or(at, |e| e.min(at))), meter, ..Self::default() }
    }

    /// This token, cancelled once more than `max` work is charged under it ([`charge`]).
    pub fn metered(&self, max: u64) -> Self {
        Self { meter: Some(Arc::new(Meter { spent: AtomicU64::new(0), max })), ..self.clone() }
    }

    /// Whether more work was charged than [`Token::metered`] allows.
    pub fn over_work(&self) -> bool {
        self.meter.as_ref().is_some_and(|m| m.spent.load(Ordering::Relaxed) > m.max)
    }

    /// Whether any work under the token met the stop. Work that ended without meeting it is whole.
    pub fn heard(&self) -> bool {
        self.heard.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.asked.store(true, Ordering::Relaxed);
        self.flag.store(true, Ordering::Relaxed);
    }

    /// The time of the work ran out. It stops like [`Token::cancel`], but a commit of work that
    /// never met the stop is still made ([`before_commit`]).
    pub fn expire(&self) {
        if !self.flag.load(Ordering::Relaxed) {
            self.late.store(true, Ordering::Relaxed);
        }
        self.flag.store(true, Ordering::Relaxed);
    }

    /// Whether a change must not be committed: the result may be partial, or someone asked.
    fn refuses_commit(&self) -> bool {
        self.is_cancelled()
            && (self.heard()
                || self.asked.load(Ordering::Relaxed)
                || !self.late.load(Ordering::Relaxed)
                || self.over_work()
                || self.also.iter().any(|f| f.load(Ordering::Relaxed)))
    }

    pub fn is_cancelled(&self) -> bool {
        if self.flag.load(Ordering::Relaxed) {
            return true;
        }
        let over = self.over_work()
            || self.also.iter().any(|f| f.load(Ordering::Relaxed))
            || self.end.is_some_and(|at| Instant::now() >= at);
        if over {
            self.cancel();
            return true;
        }
        let late = self.end.is_some_and(|at| Instant::now() >= at);
        if late {
            self.expire();
        }
        late
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Token>> = const { RefCell::new(None) };
    /// Calls to `requested` on this thread, cancelled or not (tests count kernel work with it).
    static CHECKS: Cell<u64> = const { Cell::new(0) };
    /// Those of [`CHECKS`] asked right before a model change is committed.
    static COMMITS: Cell<u64> = const { Cell::new(0) };
    /// Test hook: the scope cancels itself on this check number.
    static TRIP_AT: Cell<Option<u64>> = const { Cell::new(None) };
    /// The trip is the clock running out, not a cancel.
    static TRIP_LATE: Cell<bool> = const { Cell::new(false) };
    /// Test hook: what happens right after the clock ran out by a trip.
    static AFTER_EXPIRY: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

type Listener = std::rc::Rc<dyn Fn(&'static str, usize, usize)>;

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

/// Runs `f` with `on` told of every stage of long work on this thread ([`stage`]).
pub fn listen<R>(on: impl Fn(&'static str, usize, usize) + 'static, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Listener>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            LISTENER.with(|c| *c.borrow_mut() = prev);
        }
    }
    let _restore = Restore(LISTENER.with(|c| c.borrow_mut().replace(std::rc::Rc::new(on))));
    f()
}

/// The work here is at `done` of `total` of the stage `name`.
pub fn stage(name: &'static str, done: usize, total: usize) {
    let on = LISTENER.with(|c| c.borrow().clone());
    if let Some(on) = on {
        on(name, done, total);
    }
}

type Listener = std::rc::Rc<dyn Fn(&'static str, usize, usize)>;

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

/// Runs `f` with `on` told of every stage of long work on this thread ([`stage`]).
pub fn listen<R>(on: impl Fn(&'static str, usize, usize) + 'static, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Listener>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            LISTENER.with(|c| *c.borrow_mut() = prev);
        }
    }
    let _restore = Restore(LISTENER.with(|c| c.borrow_mut().replace(std::rc::Rc::new(on))));
    f()
}

/// The work here is at `done` of `total` of the stage `name`.
pub fn stage(name: &'static str, done: usize, total: usize) {
    let on = LISTENER.with(|c| c.borrow().clone());
    if let Some(on) = on {
        on(name, done, total);
    }
}

/// Runs `f` with `t` as this thread's token; the previous token comes back afterwards.
pub fn scope<R>(t: &Token, f: impl FnOnce() -> R) -> R {
    under(Some(t.clone()), f)
}

fn under<R>(t: Option<Token>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Token>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            CURRENT.with(|c| *c.borrow_mut() = prev);
        }
    }
    let prev = CURRENT.with(|c| std::mem::replace(&mut *c.borrow_mut(), t));
    let _restore = Restore(prev);
    f()
}

/// Runs `f` out of reach of any stop: taking a stopped change back must run to its end.
pub fn shielded<R>(f: impl FnOnce() -> R) -> R {
    under(None, f)
}

/// This thread's token, for kernel helpers that fan work out to their own threads.
pub fn current() -> Option<Token> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Runs `f` under `t` when there is one (a fan-out worker adopting its caller's token).
pub fn adopt<R>(t: Option<&Token>, f: impl FnOnce() -> R) -> R {
    match t {
        Some(t) => scope(t, f),
        None => f(),
    }
}

/// Counts `n` units of work (triangles) against the limit of this thread's token, if it has one.
pub fn charge(n: usize) {
    CURRENT.with(|c| {
        if let Some(m) = c.borrow().as_ref().and_then(|t| t.meter.as_ref()) {
            m.spent.fetch_add(n as u64, Ordering::Relaxed);
        }
    });
}

/// Whether the work running on this thread should stop.
pub fn requested() -> bool {
    poll(Token::is_cancelled)
}

/// One counted look at this thread's token; `true` from `stops` is remembered as heard.
fn poll(stops: fn(&Token) -> bool) -> bool {
    let n = CHECKS.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    CURRENT.with(|c| {
        let c = c.borrow();
        let Some(t) = c.as_ref() else { return false };
        if TRIP_AT.with(|a| a.get()).is_some_and(|at| n >= at) {
            TRIP_AT.with(|a| a.set(None));
            if TRIP_LATE.with(|a| a.get()) {
                t.expire();
                if let Some(f) = AFTER_EXPIRY.with(|a| a.borrow_mut().take()) {
                    f();
                }
            } else {
                t.cancel();
            }
        }
        let stop = stops(t);
        if stop {
            t.heard.store(true, Ordering::Relaxed);
        }
        stop
    })
}

/// [`requested`] for work done before and taken whole now (a kept drawing): the checks it made
/// count again, so a stop asked for within them still ends the work here.
pub fn passed(checks: u64) -> bool {
    if checks == 0 {
        return false;
    }
    CHECKS.with(|c| c.set(c.get() + checks - 1));
    requested()
}

/// Whether work under this thread's token already met a stop ([`Token::heard`]).
pub fn met() -> bool {
    CURRENT.with(|c| c.borrow().as_ref().is_some_and(Token::heard))
}

/// `Err(Cancelled)` once a stop is requested.
pub fn check() -> Result<(), Cancelled> {
    if requested() {
        Err(Cancelled)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// Checks made on this thread so far.
pub fn checks() -> u64 {
    CHECKS.with(|c| c.get())
}

/// [`requested`] asked right before a model change is committed: no kernel work led to it.
pub fn before_commit() -> bool {
    COMMITS.with(|c| c.set(c.get() + 1));
    requested()
}

/// Checks of [`before_commit`] on this thread so far; [`checks`] counts them too.
pub fn commit_checks() -> u64 {
    COMMITS.with(|c| c.get())
}

/// Test hook: the token of the scope on this thread trips once, at the first check under a scope
/// from number `n` on (counted by [`checks`]), so a test can stop the work at any point without sleeps. `None` clears it.
pub fn trip_at(n: Option<u64>) {
    TRIP_LATE.with(|a| a.set(false));
    TRIP_AT.with(|a| a.set(n));
}

/// Test hook: like [`trip_at`], but the time of the token runs out at that check.
pub fn expire_at(n: Option<u64>) {
    trip_at(n);
    TRIP_LATE.with(|a| a.set(true));
}

/// Test hook: `f` runs once, right after the next [`expire_at`] trip.
pub fn after_expiry(f: Option<Box<dyn FnOnce()>>) {
    AFTER_EXPIRY.with(|a| *a.borrow_mut() = f);
}

/// Test hook: a trip is set and has not happened yet.
pub fn trip_pending() -> bool {
    TRIP_AT.with(|a| a.get()).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_scope_is_per_thread_and_nested_scopes_restore() {
        assert!(!requested(), "no scope, never cancelled");
        let t = Token::new();
        scope(&t, || {
            assert!(!requested());
            t.cancel();
            assert!(requested());
            assert_eq!(check(), Err(Cancelled));
            let inner = Token::new();
            scope(&inner, || assert!(!requested()));
            assert!(requested(), "outer token back");
            let other = std::thread::spawn(requested).join().unwrap();
            assert!(!other, "another thread has no scope");
        });
        assert!(!requested());
    }

    #[test]
    fn optional_work_stops_alone_and_with_its_owner() {
        let far = Instant::now() + std::time::Duration::from_secs(3600);
        let turn = Arc::new(AtomicBool::new(false));
        let call = Token::new().following(turn.clone()).until(far);
        let part = call.part(Instant::now());
        scope(&call, || scope(&part, || assert!(requested())));
        assert!(part.heard() && !call.heard() && !call.is_cancelled(), "the call goes on whole");
        let part = call.part(far);
        assert!(!part.is_cancelled());
        turn.store(true, Ordering::Relaxed);
        assert!(part.is_cancelled(), "the stop of the turn reaches it");
        let call = Token::new().until(Instant::now());
        assert!(call.part(far).is_cancelled(), "so does the end of the call");
    }

    #[test]
    fn cancel_token_with_an_end_stops_its_work_but_not_shielded_work() {
        let t = Token::new();
        let far = Instant::now() + std::time::Duration::from_secs(3600);
        scope(&t.until(far), || assert!(!requested()));
        scope(&t.until(Instant::now()), || {
            assert!(requested());
            shielded(|| assert!(!requested(), "the way back runs to its end"));
            let worker = current();
            assert!(std::thread::spawn(move || adopt(worker.as_ref(), requested)).join().unwrap());
        });
        assert!(t.is_cancelled(), "every clone sees it");
    }

    #[test]
    fn cancel_token_follows_its_turn_and_knows_whether_work_met_the_stop() {
        let turn = Arc::new(AtomicBool::new(false));
        let t = Token::new().following(turn.clone());
        scope(&t, || assert!(!requested()));
        turn.store(true, Ordering::Relaxed);
        assert!(t.is_cancelled() && !t.heard(), "no work met it: the result is whole");
        scope(&t, || assert!(requested()));
        assert!(t.heard());
        let call = Token::new().following(Arc::new(AtomicBool::new(false)));
        call.cancel();
        assert!(!call.also[0].load(Ordering::Relaxed), "the turn goes on");
    }

    #[test]
    fn cancel_trip_hook_stops_at_the_given_check() {
        let t = Token::new();
        let start = checks();
        trip_at(Some(start + 3));
        scope(&t, || {
            assert!(!requested());
            assert!(!requested());
            assert!(requested());
        });
        trip_at(None);
        assert!(t.is_cancelled());
    }
}
