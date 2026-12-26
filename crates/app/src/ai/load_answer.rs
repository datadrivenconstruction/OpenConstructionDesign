// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the last compiled load step or group update did, for the answer of its call.

thread_local! {
    static ANSWER: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn take() -> Option<String> {
    ANSWER.with(|a| a.borrow_mut().take())
}

pub(super) fn put(text: String) {
    ANSWER.with(|a| *a.borrow_mut() = Some(text));
}
