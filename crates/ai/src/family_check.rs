// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a family tool gets the report of a text. A host with no thread to wait on (the browser)
//! checks the text a step a frame before the call ([`keep`]); inside [`stepped`] nothing checks
//! in place.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use ddc_geom::component::validate::{validate, Finding, Limits, Report, Severity};

thread_local! {
    static STEPPED: Cell<bool> = const { Cell::new(false) };
    static KEPT: RefCell<HashMap<String, Report>> = RefCell::new(HashMap::new());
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
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if k.len() >= KEEP {
            k.clear();
        }
        k.insert(text.to_string(), report);
    });
}

pub fn kept(text: &str) -> Option<Report> {
    KEPT.with(|k| k.borrow().get(text).cloned())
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
}
