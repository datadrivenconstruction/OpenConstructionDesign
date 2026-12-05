// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the host page (the ERP) says about its AI: the chat names the model it answers with, or
//! offers the way to set the AI up there. The key never reaches the page, only a model name.

use crate::ai::erp_read;
use ddc_ai::convo::UsageTotals;
use ddc_ui::Catalog;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// An AI is set up in the ERP.
    pub available: bool,
    /// The ERP answers chat requests with tools (an older ERP only drafts briefs).
    pub chat: bool,
    /// Name to show; no key.
    pub model: String,
}

/// What the chat header says about the host's AI.
#[derive(Debug, PartialEq, Eq)]
pub enum Shown {
    Nothing,
    /// "AI from ERP: <model>" (the model may be empty).
    From(String),
    /// A button to the AI settings of the ERP.
    Setup,
}

static INFO: Mutex<Option<Info>> = Mutex::new(None);
static SETUP: AtomicBool = AtomicBool::new(false);
static REVISION: AtomicBool = AtomicBool::new(false);
static ATTACH_ASK: AtomicBool = AtomicBool::new(false);
/// Files the page read for the chat: (name, bytes).
static ATTACHED: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(Vec::new());

pub fn set(info: Option<Info>) {
    *INFO.lock().unwrap_or_else(|e| e.into_inner()) = info;
}

pub fn get() -> Option<Info> {
    INFO.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn shown(i: &Info) -> Shown {
    match (i.available, i.chat) {
        (false, _) => Shown::Setup,
        (true, true) => Shown::From(i.model.trim().to_string()),
        // an ERP that only drafts briefs from words has nothing to name
        (true, false) => Shown::Nothing,
    }
}

/// The person pressed "Set up in ERP": the page is told after the frame.
pub fn ask_setup() {
    SETUP.store(true, Ordering::Relaxed);
}

pub fn take_setup() -> bool {
    SETUP.swap(false, Ordering::Relaxed)
}

/// The person pressed "Create revision": the page saves the draft and opens the ERP's step.
pub fn ask_revision() {
    REVISION.store(true, Ordering::Relaxed);
}

pub fn take_revision() -> bool {
    REVISION.swap(false, Ordering::Relaxed)
}

/// The browser has no file dialog: the page opens its own and hands the bytes back.
pub fn ask_attach() {
    ATTACH_ASK.store(true, Ordering::Relaxed);
}

pub fn take_attach_ask() -> bool {
    ATTACH_ASK.swap(false, Ordering::Relaxed)
}

/// A file the page read: waits for the chat to take it. The size is the page's to limit; the
/// chat refuses what its own limits do not allow.
pub fn push_attached(name: &str, bytes: Vec<u8>) {
    ATTACHED.lock().unwrap_or_else(|e| e.into_inner()).push((name.chars().take(200).collect(), bytes));
}

pub fn take_attached() -> Vec<(String, Vec<u8>)> {
    std::mem::take(&mut *ATTACHED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The "Create revision" button: not offered, or offered with its reason when it cannot be pressed.
#[derive(Debug, PartialEq, Eq)]
pub enum RevisionBtn {
    Hidden,
    Off(&'static str),
    On,
}

pub fn revision_btn(caps: &erp_read::Caps, busy: bool, steps: usize) -> RevisionBtn {
    match (caps.create_revision, busy, steps) {
        (false, ..) => RevisionBtn::Hidden,
        (true, true, _) => RevisionBtn::Off("ai.erp.revision_busy"),
        (true, false, 0) => RevisionBtn::Off("ai.erp.revision_none"),
        (true, false, _) => RevisionBtn::On,
    }
}

fn amount(cat: &Catalog, v: f64) -> String {
    // whole units where the sum is large; a small sum keeps its cents
    let dec = if v.abs() >= 10_000.0 { 0 } else { 2 };
    crate::units::fmt_num_lang(v, dec, cat.lang)
}

/// "Estimate: 1,500.50 EUR (+300.00)": the ERP's price of the model and what the last answer
/// changed. None until the ERP has priced the model.
pub fn estimate_text(cat: &Catalog, s: &erp_read::State) -> Option<String> {
    let e = s.estimate.as_ref()?;
    let total = amount(cat, e.total);
    let cur = e.currency.as_str();
    match erp_read::delta(s) {
        Some(d) => {
            let sign = if d < 0.0 { "\u{2212}" } else { "+" };
            let change = format!("{sign}{}", amount(cat, d.abs()));
            Some(cat.tf("ai.erp.estimate_delta", &[("total", &total), ("cur", cur), ("change", &change)]))
        }
        None => Some(cat.tf("ai.erp.estimate", &[("total", &total), ("cur", cur)])),
    }
}

/// "This answer: 1.2k tokens": only what the ERP reported for the turn; an estimate is not shown.
pub fn turn_text(cat: &Catalog, u: &UsageTotals) -> Option<String> {
    if !u.reported || u.turn.total() == 0 {
        return None;
    }
    let n = u.turn.total();
    let tokens = if n < 1000 { n.to_string() } else { format!("{}k", crate::units::fmt_num_lang(n as f64 / 1000.0, 1, cat.lang)) };
    Some(match u.turn.charged() {
        Some(c) => cat.tf("ai.erp.turn_cost", &[("n", &tokens), ("cost", &crate::units::fmt_num_lang(c, 2, cat.lang))]),
        None => cat.tf("ai.erp.turn", &[("n", &tokens)]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(available: bool, chat: bool, model: &str) -> Info {
        Info { available, chat, model: model.into() }
    }

    #[test]
    fn the_header_names_the_model_or_offers_the_setup() {
        assert_eq!(shown(&info(true, true, " gpt-x ")), Shown::From("gpt-x".into()));
        assert_eq!(shown(&info(true, true, "")), Shown::From(String::new()));
        assert_eq!(shown(&info(false, false, "")), Shown::Setup);
        assert_eq!(shown(&info(false, true, "m")), Shown::Setup);
        assert_eq!(shown(&info(true, false, "")), Shown::Nothing, "an older ERP: nothing to name");
    }

    use ddc_ai::Usage;
    use ddc_ui::Lang;
    use serde_json::json;

    fn priced(total: f64, before: Option<f64>) -> erp_read::State {
        erp_read::State {
            estimate: erp_read::parse_estimate(&json!({"currency": "EUR", "total": total})),
            before: before.map(|b| ("EUR".to_string(), b)),
            ..Default::default()
        }
    }

    #[test]
    fn the_estimate_line_names_the_total_and_the_change_of_the_last_answer() {
        let cat = Catalog::new(Lang::En);
        let first = estimate_text(&cat, &priced(1500.5, None)).unwrap();
        assert!(first.contains("1,500.50") && first.contains("EUR") && !first.contains('('), "{first}");
        let up = estimate_text(&cat, &priced(1500.5, Some(1200.5))).unwrap();
        assert!(up.contains("(+300.00)"), "{up}");
        let down = estimate_text(&cat, &priced(900.0, Some(1000.0))).unwrap();
        assert!(down.contains("(\u{2212}100.00)"), "{down}");
        let big = estimate_text(&cat, &priced(1_234_567.4, Some(1_000_000.0))).unwrap();
        assert!(big.contains("1,234,567") && !big.contains(".40"), "{big}");
        assert_eq!(estimate_text(&cat, &erp_read::State::default()), None);
    }

    #[test]
    fn the_turn_line_shows_only_what_the_erp_reported() {
        let cat = Catalog::new(Lang::En);
        let used = |input, charged| {
            let u = Usage { input_tokens: input, output_tokens: 200, charged_micros: charged, ..Usage::default() };
            UsageTotals { session: u, turn: u, cost: None, reported: true }
        };
        assert!(turn_text(&cat, &used(300, None)).unwrap().contains("500"));
        let long = turn_text(&cat, &used(1300, Some(30_000))).unwrap();
        assert!(long.contains("1.5k") && long.contains("0.03"), "{long}");
        let estimated = UsageTotals { reported: false, ..used(300, None) };
        assert_eq!(turn_text(&cat, &estimated), None, "an estimate is hidden, not shown as a count");
        assert_eq!(turn_text(&cat, &UsageTotals { reported: true, ..UsageTotals::default() }), None);
    }

    #[test]
    fn the_revision_button_is_hidden_without_the_erp_and_says_why_it_waits() {
        let off = erp_read::Caps::default();
        let on = erp_read::Caps { create_revision: true, ..Default::default() };
        assert_eq!(revision_btn(&off, false, 3), RevisionBtn::Hidden);
        assert_eq!(revision_btn(&on, true, 3), RevisionBtn::Off("ai.erp.revision_busy"));
        assert_eq!(revision_btn(&on, false, 0), RevisionBtn::Off("ai.erp.revision_none"));
        assert_eq!(revision_btn(&on, false, 1), RevisionBtn::On);
    }

    #[test]
    fn the_revision_and_attach_asks_are_taken_once_and_files_in_order() {
        ask_revision();
        assert!(take_revision());
        assert!(!take_revision());
        ask_attach();
        assert!(take_attach_ask() && !take_attach_ask());
        push_attached("a.pdf", vec![1]);
        push_attached(&"n".repeat(500), vec![2]);
        let got = take_attached();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], ("a.pdf".to_string(), vec![1]));
        assert_eq!(got[1].0.chars().count(), 200);
        assert!(take_attached().is_empty());
    }

    #[test]
    fn the_setup_request_is_taken_once() {
        ask_setup();
        assert!(take_setup());
        assert!(!take_setup());
    }
}
