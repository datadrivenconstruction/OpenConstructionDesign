// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family draft or an edit in place is open and the program ends without closing: the restored
//! copy has it open again, and Load, Finish, Cancel, Save and Undo go on from there.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ddc_model::Model;

use super::{poll_job, request_restore, start_save};
use crate::editor::{Editor, Sel};
use crate::family_editor as fe;
use crate::family_inplace as inplace;
use crate::shell::recover_win::pending_recoveries;
use crate::shell::EditorApp;

const PLAIN: &str = "ddcf 2\nfamily Plain\ncategory furniture\nhost floor\ntype \"P\"\n\
    extrude Body rect(-200mm, -200mm, 200mm, 200mm) z(0mm, 400mm) show(3d, elev)\n";

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-drafts-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("dead")).unwrap();
    d
}

/// A program just started: nothing of an earlier window is in memory.
fn started(d: &Path) -> EditorApp {
    let mut a = EditorApp::new(Editor::start_project().unwrap(), None, "test".into());
    a.prefs.autosave_dir = d.join("auto").display().to_string();
    fe::with(|s| *s = Default::default());
    inplace::swapped(&mut a);
    a
}

fn save(a: &mut EditorApp, to: &Path) {
    assert!(start_save(a, Some(to.to_path_buf())));
    let end = std::time::Instant::now() + Duration::from_secs(120);
    while a.project_ui.busy() {
        assert!(std::time::Instant::now() < end, "the save did not finish");
        std::thread::sleep(Duration::from_millis(5));
        poll_job(a);
    }
}

/// The next frame of an idle window.
fn frame(a: &mut EditorApp) {
    a.autosave_tick(&egui::Context::default());
}

/// The program is killed now: its files stay as they are, a new window restores what is offered.
fn killed_and_restored(a: EditorApp, d: &Path) -> EditorApp {
    let live = a.ed.project.work_path().unwrap().to_path_buf();
    let dead = d.join("dead").join("9-0-9.ddc");
    let beside = |p: &Path, x: &str| PathBuf::from(format!("{}{x}", p.display()));
    for x in ["", "-wal", ".drafts"] {
        if beside(&live, x).exists() {
            std::fs::copy(beside(&live, x), beside(&dead, x)).unwrap();
        }
    }
    crate::project::write_note(&dead, a.ed.project.path());
    drop(a);
    let mut b = started(d);
    let auto = d.join("auto");
    assert!(crate::project::sweep_dir(&d.join("dead"), &auto).kept.is_empty());
    assert!(!beside(&dead, ".drafts").exists(), "the copy holds it now");
    restore(&mut b, &auto);
    b
}

fn restore(b: &mut EditorApp, auto: &Path) {
    let r = pending_recoveries(auto).pop().expect("offered");
    let snap = r.snaps[0].path.clone();
    request_restore(b, r, snap);
    assert!(b.project_ui.prompt.is_none() && b.ed.is_dirty(), "restored");
}

/// The file at `p` as another program would see it.
fn stored<T>(p: &Path, read: impl FnOnce(&Model) -> T) -> T {
    let m = Model::open_copy(p.to_str().unwrap()).unwrap();
    let extra: i64 = m
        .sql()
        .query_row("SELECT count(*) FROM sqlite_schema WHERE name LIKE 'recovery%'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(extra, 0, "a project file holds no drafts");
    read(&m)
}

fn parts_in(m: &Model, parts: &[(&'static str, i64)]) -> usize {
    let there = |t: &str, id: i64| -> bool {
        m.sql().query_row(&format!("SELECT count(*)>0 FROM {t} WHERE id=?1"), [id], |r| r.get(0)).unwrap()
    };
    parts.iter().filter(|(t, id)| there(t, *id)).count()
}

fn edited_family(d: &Path) -> (EditorApp, i64) {
    let mut a = started(d);
    let fam = fe::seed_overwrite_for_test(&mut a.ed, &a.sh.cat);
    let file = d.join("house.ddc");
    save(&mut a, &file);
    (a, fam)
}

fn load_save_and_undo(b: &mut EditorApp, d: &Path, fam: i64) {
    assert_eq!(fe::draft_names(), ["Crate"], "the draft is open again");
    assert!((fe::type_w_for_test(&b.ed.model, fam) - 1.0).abs() < 1e-9, "not loaded by itself");
    assert!(!fe::save_drafts(&mut b.ed, &b.sh.cat) && fe::asks_overwrite(), "still asks first");
    fe::answer_overwrite_for_test(&mut b.ed, &b.sh.cat, true);
    assert!((fe::type_w_for_test(&b.ed.model, fam) - 2.0).abs() < 1e-9);
    assert!(fe::draft_names().is_empty());
    let file = d.join("after.ddc");
    save(b, &file);
    let w = stored(&file, |m| fe::type_w_for_test(m, fam));
    assert!((w - 2.0).abs() < 1e-9, "saved and read again");
    b.ed.undo();
    assert!((fe::type_w_for_test(&b.ed.model, fam) - 1.0).abs() < 1e-9, "one undo step");
}

#[test]
fn a_family_draft_survives_a_kill() {
    let d = scratch("kill");
    let (mut a, fam) = edited_family(&d);
    frame(&mut a);
    let mut b = killed_and_restored(a, &d);
    load_save_and_undo(&mut b, &d, fam);
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

/// A caught panic writes the last copy itself, before any frame wrote the draft.
#[test]
fn a_family_draft_survives_a_caught_panic() {
    let d = scratch("panic");
    let (mut a, fam) = edited_family(&d);
    a.crash_flush();
    drop(a);
    let mut b = started(&d);
    restore(&mut b, &d.join("auto"));
    load_save_and_undo(&mut b, &d, fam);
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

/// Text of the Text tab that was not applied comes back as typed text, also when it is wrong.
#[test]
fn typed_family_text_survives_a_kill() {
    let d = scratch("typed");
    let (mut a, _) = edited_family(&d);
    let typed = fe::with(|s| {
        let k = &mut s.docs[0];
        k.f.raw_for = k.doc.text().to_string();
        k.f.raw = format!("{}half a li", k.f.raw_for);
        k.f.raw.clone()
    });
    frame(&mut a);
    let b = killed_and_restored(a, &d);
    fe::with(|s| {
        assert_eq!(s.docs.len(), 1, "the draft is open again");
        assert_eq!(s.docs[0].f.raw, typed);
        assert_eq!(s.docs[0].f.raw_for, s.docs[0].doc.text(), "not applied, not dropped");
    });
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

/// Loaded or discarded drafts do not come back.
#[test]
fn a_settled_family_draft_is_not_offered_again() {
    let d = scratch("settled");
    let (mut a, _) = edited_family(&d);
    frame(&mut a);
    fe::discard_drafts();
    frame(&mut a);
    let b = killed_and_restored(a, &d);
    assert!(fe::draft_names().is_empty());
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

/// A saved project with one instance of a family that is edited in place; the edit is open.
fn editing_in_place(d: &Path) -> (EditorApp, i64, Vec<(&'static str, i64)>) {
    let mut a = started(d);
    let lv = a.ed.level;
    let fam = a.ed.model.load_family(PLAIN).unwrap();
    let ct = a.ed.model.comp_types(fam).unwrap()[0].0;
    let part = a.ed.model.add_component(&ddc_model::CompSpec::at(lv, ct, 0.0, 0.0)).unwrap();
    let cat = ddc_geom::component::Category::Furniture;
    let (_, inst) = a.ed.model.family_capture("Set", cat, &[("comp", part)]).unwrap();
    a.ed.reload().unwrap();
    let file = d.join("set.ddc");
    save(&mut a, &file);
    let parts = inplace::begin_for_test(&mut a, inst);
    assert!(inplace::editing() && !parts.is_empty(), "{:?}", a.ed.status);
    frame(&mut a);
    (a, inst, parts)
}

fn goes_on(b: &EditorApp, inst: i64, parts: &[(&'static str, i64)]) {
    assert!(inplace::editing(), "the edit is open again");
    assert_eq!(inplace::draft_name().as_deref(), Some("Set"), "and asked about like before");
    assert!(!b.plan.b.vis.visible(&b.ed, Sel::Comp(inst)), "no instance over its own parts");
    assert_eq!(parts_in(&b.ed.model, parts), parts.len());
}

#[test]
fn an_edit_in_place_survives_a_kill_and_finishes() {
    let d = scratch("inplace");
    let (a, inst, parts) = editing_in_place(&d);
    let mut b = killed_and_restored(a, &d);
    goes_on(&b, inst, &parts);
    inplace::finish_for_test(&mut b);
    assert!(!inplace::editing(), "{:?}", b.ed.status);
    assert_eq!(parts_in(&b.ed.model, &parts), 0);
    assert!(b.plan.b.vis.visible(&b.ed, Sel::Comp(inst)));
    let file = d.join("after.ddc");
    save(&mut b, &file);
    let (left, there) = stored(&file, |m| (parts_in(m, &parts), m.component(inst).is_ok()));
    assert!(left == 0 && there, "saved and read again: only the instance");
    b.ed.undo();
    assert_eq!(parts_in(&b.ed.model, &parts), parts.len(), "Finish is one undo step");
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

/// Cancel goes back to before the edit, though this window never made its first steps.
#[test]
fn an_edit_in_place_survives_a_kill_and_cancels() {
    let d = scratch("inplace-cancel");
    let (a, inst, parts) = editing_in_place(&d);
    let mut b = killed_and_restored(a, &d);
    goes_on(&b, inst, &parts);
    let own = b.ed.run_op(crate::editor::OpFn(std::sync::Arc::new(|m: &mut Model| {
        m.add_level("while editing", 9.0).map(|_| ())
    })));
    own.unwrap();
    inplace::discard(&mut b);
    assert!(!inplace::editing(), "{:?}", b.ed.status);
    assert_eq!(parts_in(&b.ed.model, &parts), 0, "nothing of the edit is left");
    assert!(!b.ed.model.level_list().unwrap().iter().any(|l| l.1 == "while editing"));
    assert!(b.ed.model.component(inst).is_ok() && b.plan.b.vis.visible(&b.ed, Sel::Comp(inst)));
    assert_eq!(b.ed.undo_depth(), 0, "no step of what is gone");
    let file = d.join("after.ddc");
    save(&mut b, &file);
    assert_eq!(stored(&file, |m| parts_in(m, &parts)), 0);
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

/// A finished edit is over: its parts are gone, so a restore opens no edit.
#[test]
fn a_finished_edit_in_place_does_not_come_back() {
    let d = scratch("inplace-done");
    let (mut a, inst, _) = editing_in_place(&d);
    inplace::finish_for_test(&mut a);
    assert!(!inplace::editing(), "{:?}", a.ed.status);
    frame(&mut a);
    let b = killed_and_restored(a, &d);
    assert!(!inplace::editing());
    assert!(b.plan.b.vis.visible(&b.ed, Sel::Comp(inst)));
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

fn told_after_restore(b: &EditorApp, what: &str) {
    assert!(b.sh.toasts.history.iter().any(|t| t.1.contains(what)), "{what}: {:?}", b.sh.toasts.history);
}

#[test]
fn a_restore_names_the_draft_it_opens() {
    let d = scratch("named");
    let (mut a, _) = edited_family(&d);
    frame(&mut a);
    let b = killed_and_restored(a, &d);
    told_after_restore(&b, "Crate");
    drop(b);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_failed_write_of_a_draft_is_tried_again() {
    let d = scratch("retry");
    let (mut a, _) = edited_family(&d);
    let file = PathBuf::from(format!("{}.drafts", a.ed.project.work_path().unwrap().display()));
    // a folder in its place: the file cannot be written
    std::fs::create_dir(&file).unwrap();
    frame(&mut a);
    assert!(file.is_dir());
    std::fs::remove_dir(&file).unwrap();
    std::thread::sleep(Duration::from_millis(2200));
    frame(&mut a);
    assert!(file.is_file(), "written without another edit");
    drop(a);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_drafts_file_that_cannot_be_read_is_kept_and_named() {
    let d = scratch("unread");
    let (mut a, _) = edited_family(&d);
    frame(&mut a);
    let live = a.ed.project.work_path().unwrap().to_path_buf();
    let dead = d.join("dead").join("9-0-9.ddc");
    let beside = |p: &Path, x: &str| PathBuf::from(format!("{}{x}", p.display()));
    for x in ["", "-wal"] {
        if beside(&live, x).exists() {
            std::fs::copy(beside(&live, x), beside(&dead, x)).unwrap();
        }
    }
    let broken = [0xff, 0xfe, 0xfd];
    std::fs::write(beside(&dead, ".drafts"), broken).unwrap();
    crate::project::write_note(&dead, a.ed.project.path());
    let swept = crate::project::sweep_dir(&d.join("dead"), &d.join("auto"));
    assert!(!dead.exists(), "the project itself is in the copy");
    assert_eq!(swept.stranded.len(), 1);
    assert_eq!(std::fs::read(&swept.stranded[0]).unwrap(), broken);
    drop(a);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_draft_in_an_unchanged_read_only_project_leaves_a_copy() {
    let d = scratch("readonly");
    let proj = d.join("a.ddc");
    let mut owner = Editor::start_project().unwrap();
    owner.save_project_as(&proj).unwrap();
    let mut a = started(&d);
    a.ed.open_project_read_only(&proj).unwrap();
    assert!(a.flush_autosave().is_none(), "nothing open, nothing to keep");
    fe::seed_broken_for_test();
    a.crash_flush();
    assert!(a.autosave.last_path.as_ref().is_some_and(|p| p.exists()));
    drop(a);
    fe::with(|s| *s = Default::default());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_profile_sketch_survives_a_kill() {
    let d = scratch("sketch");
    let (mut a, _) = edited_family(&d);
    let was = fe::with(|s| {
        let psk = &mut s.docs[0].psk;
        psk.act(|sk| {
            let (p, q) = (sk.point(0.0, 0.0), sk.point(1.0, 0.0));
            sk.seg(p, q, false);
            Ok::<_, ()>(sk.analyze())
        })
        .unwrap();
        psk.sk.clone()
    });
    frame(&mut a);
    let b = killed_and_restored(a, &d);
    fe::with(|s| assert_eq!(s.docs[0].psk.sk, was));
    drop(b);
    fe::with(|s| *s = Default::default());
    let _ = std::fs::remove_dir_all(d);
}
