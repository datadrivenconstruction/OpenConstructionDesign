// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An operation queued for the next frame writes into the project, and onto the history, it was
//! asked of, or not at all.

use super::*;
use crate::shell::EditorApp;
use ddc_model::Model;
use std::sync::atomic::{AtomicU8, Ordering};

fn app() -> EditorApp {
    EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
}

fn queue(a: &mut EditorApp) -> Arc<AtomicU8> {
    let said = Arc::new(AtomicU8::new(0));
    let out = said.clone();
    let op = OpFn(Arc::new(|m: &mut Model| m.add_level("Queued", 9.0).map(|_| ())));
    request_job(&mut a.ed, "cmd.edit.undo", op, Box::new(move |_, r| out.store(1 + u8::from(r.is_err()), Ordering::Relaxed)));
    said
}

fn names(a: &EditorApp) -> Vec<String> {
    a.ed.model.level_list().unwrap().into_iter().map(|l| l.1).collect()
}

#[test]
fn a_queued_write_is_dropped_with_its_project() {
    let mut a = app();
    let said = queue(&mut a);
    let mut other = Model::open(":memory:").unwrap();
    other.add_level("N1", 0.0).unwrap();
    a.ed.swap_model(other, None).unwrap();
    assert!(!busy());
    settle(&mut a);
    assert_eq!(names(&a), ["N1"]);
    assert_eq!(said.load(Ordering::Relaxed), 0, "the old project's reply never runs on the new one");
}

#[test]
fn a_queued_write_is_refused_after_another_write() {
    let mut a = app();
    let said = queue(&mut a);
    a.ed.model.add_level("Between", 6.0).unwrap();
    settle(&mut a);
    assert!(names(&a).contains(&"Between".to_string()));
    assert!(!names(&a).contains(&"Queued".to_string()), "{:?}", names(&a));
    assert_eq!(said.load(Ordering::Relaxed), 2);
}
