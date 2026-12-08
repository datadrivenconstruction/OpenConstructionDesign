// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A run end connected or pulled free: the connect and disconnect tools and the assistant's
//! `elem_set` of a run's `link_end` store the same network, each as one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::shell::EditorApp;
use ddc_app::wall_tool::{Event, Key, Mode};
use ddc_geom::v2;
use ddc_model::TypeScope;
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

fn click(a: &mut EditorApp, x: f64, y: f64) {
    a.ed.handle(Event::Move(v2(x, y)));
    a.ed.handle(Event::Click(v2(x, y)));
}

/// A duct drawn by the tool along y = 0 and a branch from (4, 3) down onto its middle; `open`:
/// the branch end is pulled free. (app, main run, branch)
fn fixture(open: bool) -> (EditorApp, i64, i64) {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.ed.set_mode(Mode::Select);
    assert!(a.run("mep.duct"));
    click(&mut a, 0.0, 0.0);
    click(&mut a, 8.0, 0.0);
    a.ed.handle(Event::Key(Key::Enter));
    a.ed.set_mode(Mode::Select);
    let main = a.ed.model.mep_runs(None).unwrap()[0];
    let mut s = a.ed.model.mep_run(main).unwrap();
    let z = s.points[0].2;
    s.points = vec![(4.0, 3.0, z), (4.0, 0.0, z)];
    let br = a.ed.model.add_mep_run(&s).unwrap();
    if open {
        a.ed.model.mep_detach_end(br, 1).unwrap();
    }
    a.ed.reload().unwrap();
    (a, main, br)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0.starts_with("mep")).map(|t| (t.0, t.1)).collect()
}

fn link(ed: &Editor, run: i64) -> String {
    api::own_value(&ed.model, "mep_run", run, "link_end").and_then(|r| r.value).expect("mep_run.link_end")
}

fn end_xy(ed: &Editor, run: i64) -> (f64, f64) {
    let p = *ed.model.mep_run(run).unwrap().points.last().unwrap();
    (p.0, p.1)
}

/// The tool `cmd` clicked on the branch end on copy A (one undo step, undone exactly), the
/// assistant on copy B; the stored networks are the same and both read back `value`.
fn same(cmd: &str, open: bool, value: impl Fn(i64) -> String) {
    let (mut a, main, br) = fixture(open);
    let start = stored(&a.ed);
    let (n, ops) = (a.ed.undo_len(), journal_len(&a.ed.model));
    let (x, y) = end_xy(&a.ed, br);
    assert!(a.run(cmd), "{cmd} runs");
    click(&mut a, x, y);
    a.ed.set_mode(Mode::Select);
    assert_eq!(a.ed.undo_len(), n + 1, "{cmd}: one undo step: {:?}", a.ed.status);
    assert_eq!(journal_len(&a.ed.model), ops + 1);
    let done = stored(&a.ed);
    assert_ne!(done, start, "{cmd}: the tool changed nothing");
    let read = link(&a.ed, br);
    assert_eq!(read, value(main), "{cmd}: the tool's end reads back as the assistant writes it");
    a.ed.undo();
    assert_eq!(stored(&a.ed), start, "{cmd}: undo takes it back");

    let (mut b, main, br) = fixture(open);
    let (mut s, provider) = run(
        &mut b.ed,
        vec![tool("elem_set", json!({"title": "Link", "ref": format!("mep_run:{br}"), "name": "link_end", "value": value(main)}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{cmd}: {}", results[0].0);
    apply_and_check(&mut s, &mut b.ed);
    assert_eq!(stored(&b.ed), done, "{cmd}: the assistant stores what the tool stores");
    assert_eq!(link(&b.ed, br), read);
}

#[test]
fn a_run_end_connected_by_the_tool_and_by_the_assistant_is_the_same() {
    same("mep.connect", true, |main| format!("run {main}"));
}

#[test]
fn a_run_end_pulled_free_by_the_tool_and_by_the_assistant_is_the_same() {
    same("mep.disconnect", false, |_| "open".into());
}

#[test]
fn link_values_read_back_and_a_wrong_one_changes_nothing() {
    let (mut a, main, br) = fixture(true);
    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "mep_run", br, "link_end", v, &TypeScope::Auto);
    assert_eq!(link(&a.ed, br), "open");
    assert_eq!(api::own_value(&a.ed.model, "mep_run", br, "link_start").and_then(|r| r.value).as_deref(), Some("open"));
    let ops = journal_len(&a.ed.model);
    set(&mut a.ed, "open").unwrap();
    assert_eq!(journal_len(&a.ed.model), ops, "open on an open end writes nothing");
    for bad in [format!("run {br}"), "run 9999".into(), "wall 1".into(), "".into()] {
        assert!(set(&mut a.ed, &bad).is_err(), "{bad} is refused");
        assert_eq!(journal_len(&a.ed.model), ops, "{bad} changed the model");
    }
    set(&mut a.ed, "nearest").unwrap();
    assert_eq!(link(&a.ed, br), format!("run {main}"));
    let ops = journal_len(&a.ed.model);
    set(&mut a.ed, &format!("run:{main}")).unwrap();
    set(&mut a.ed, "nearest").unwrap();
    assert_eq!(journal_len(&a.ed.model), ops, "the same link writes nothing");
}
