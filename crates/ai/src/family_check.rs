// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a family tool gets the report of a text. A host with no thread to wait on (the browser)
//! checks the text a step a frame before the call ([`keep`]); inside [`stepped`] nothing checks
//! in place.

use std::cell::{Cell, RefCell};
use ddc_geom::component::repair::Repaired;
use ddc_geom::component::validate::{validate, Finding, Limits, Report, Severity};

thread_local! {
    static STEPPED: Cell<bool> = const { Cell::new(false) };
    /// Oldest first; the flag: the check was stopped, so the report serves one set of calls.
    static KEPT: RefCell<Vec<(String, Report, bool)>> = const { RefCell::new(Vec::new()) };
    static REPAIRS: RefCell<Vec<(String, Option<Repaired>)>> = const { RefCell::new(Vec::new()) };
}

/// Reports kept between calls; one turn asks for a few texts.
const KEEP: usize = 32;

/// Runs `f` as a host that never waits for a check.
pub fn stepped<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            STEPPED.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(STEPPED.with(|s| s.replace(true)));
    f()
}

pub fn is_stepped() -> bool {
    STEPPED.with(Cell::get)
}

/// The finished check of `text`.
pub fn keep(text: &str, report: Report) {
    put(text, report, false);
}

/// The report of a check that was stopped: gone at the next [`forget_stopped`].
pub fn keep_stopped(text: &str, report: Report) {
    put(text, report, true);
}

pub fn forget_stopped() {
    KEPT.with(|k| k.borrow_mut().retain(|e| !e.2));
}

fn put(text: &str, report: Report, stopped: bool) {
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        k.retain(|e| e.0 != text);
        if k.len() >= KEEP {
            k.remove(0);
        }
        k.push((text.to_string(), report, stopped));
    });
}

pub fn kept(text: &str) -> Option<Report> {
    KEPT.with(|k| k.borrow().iter().find(|e| e.0 == text).map(|e| e.1.clone()))
}

/// The local repair of `text` once made; the inner `None`: it changes nothing.
pub fn kept_repair(text: &str) -> Option<Option<Repaired>> {
    REPAIRS.with(|r| r.borrow().iter().find(|e| e.0 == text).map(|e| e.1.clone()))
}

pub(crate) fn keep_repair(text: &str, fixed: Option<Repaired>) {
    REPAIRS.with(|r| {
        let mut r = r.borrow_mut();
        if r.len() >= KEEP {
            r.remove(0);
        }
        r.push((text.to_string(), fixed));
    });
}

pub(crate) fn report(text: &str) -> Report {
    if !is_stepped() {
        return validate(text, &Limits::default());
    }
    kept(text).unwrap_or_else(|| {
        let f = Finding {
            code: "eval_timeout",
            severity: Severity::Error,
            lines: vec![],
            msg: "the check did not run for this text; call the tool again".into(),
            hint: String::new(),
        };
        Report { ok: false, findings: vec![f], stats: Default::default() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stepped_host_never_checks_in_place() {
        let text = "family Box\nextrude A rect(0, 0, 100mm, 100mm) z(0, 100mm)\n";
        let missed = stepped(|| report(text));
        assert!(!missed.ok && missed.findings[0].msg.contains("did not run"), "{missed:?}");
        let done = report(text);
        keep(text, done.clone());
        assert_eq!(stepped(|| report(text)), done);
        assert!(!is_stepped());
    }

    #[test]
    fn the_oldest_report_goes_first_and_a_stopped_one_is_not_kept() {
        let r = Report { ok: true, findings: vec![], stats: Default::default() };
        for i in 0..KEEP + 1 {
            keep(&format!("t{i}"), r.clone());
        }
        assert!(kept("t0").is_none() && kept("t1").is_some() && kept(&format!("t{KEEP}")).is_some());
        keep_stopped("cut", r);
        assert!(kept("cut").is_some(), "the calls that waited for it read it");
        forget_stopped();
        assert!(kept("cut").is_none() && kept("t2").is_some());
    }
}
