// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The reads a window keeps between frames are fresh after every way the file changes.

use ddc_app::editor::{Editor, OpFn};
use ddc_model::Model;
use std::sync::Arc;

fn names(m: &Model) -> Vec<String> {
    m.level_list().unwrap().into_iter().map(|l| l.1).collect()
}

/// What a frame does: keep the reads, read.
fn seen(ed: &Editor) -> Vec<String> {
    ed.model.keep_reads();
    names(&ed.model)
}

fn add(ed: &mut Editor, name: &'static str, z: f64) {
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        m.add_level(name, z).map(|_| ())
    })))
    .unwrap();
}

#[test]
fn edit_undo_and_redo_are_seen_in_the_next_frame() {
    let mut ed = Editor::new_in_memory().unwrap();
    let start = seen(&ed);
    add(&mut ed, "kept-edit", 41.0);
    assert!(seen(&ed).iter().any(|n| n == "kept-edit"), "edit");
    ed.undo();
    assert_eq!(seen(&ed), start, "undo");
    ed.redo();
    assert!(seen(&ed).iter().any(|n| n == "kept-edit"), "redo");
}

#[test]
fn another_project_is_read_afresh() {
    let mut ed = Editor::new_in_memory().unwrap();
    seen(&ed);
    let mut other = Model::open(":memory:").unwrap();
    other.add_level("kept-other", 0.0).unwrap();
    other.keep_reads();
    names(&other);
    ed.replace_model(other).unwrap();
    assert!(seen(&ed).iter().any(|n| n == "kept-other"));
}

/// Import and the assistant's Apply move the model to a worker, write in bulk and put it back.
#[test]
fn a_write_on_a_worker_is_seen_when_the_model_comes_back() {
    let mut ed = Editor::new_in_memory().unwrap();
    seen(&ed);
    let mut m = std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap());
    let m = std::thread::spawn(move || {
        m.add_level("kept-worker", 52.0).unwrap();
        m
    })
    .join()
    .unwrap();
    ed.model = m;
    assert!(seen(&ed).iter().any(|n| n == "kept-worker"));
}

#[test]
fn a_commit_of_a_second_connection_is_seen_in_the_next_frame() {
    let dir = std::env::temp_dir().join(format!("ddc_kept_reads_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("second.ddc");
    let _ = std::fs::remove_file(&file);
    let mut m = Model::open(file.to_str().unwrap()).unwrap();
    let level = m.add_level("kept-first", 41.0).unwrap();
    m.keep_reads();
    names(&m);
    // stays open, and its second commit goes into the same place of a reused WAL
    let mut second = Model::open(file.to_str().unwrap()).unwrap();
    second
        .sql()
        .query_row("PRAGMA wal_checkpoint(RESTART)", [], |_| Ok(()))
        .unwrap();
    for name in ["kept-aaaaa", "kept-bbbbb"] {
        second.update_level(level, name, 41.0).unwrap();
        m.keep_reads();
        assert!(names(&m).iter().any(|n| n == name), "{name}");
    }
    drop((m, second));
    let _ = std::fs::remove_dir_all(&dir);
}
