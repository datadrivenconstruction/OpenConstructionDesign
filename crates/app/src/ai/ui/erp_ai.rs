// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the host page (the ERP) says about its AI: the chat names the model it answers with, or
//! offers the way to set the AI up there. The key never reaches the page, only a model name.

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

    #[test]
    fn the_setup_request_is_taken_once() {
        ask_setup();
        assert!(take_setup());
        assert!(!take_setup());
    }
}
