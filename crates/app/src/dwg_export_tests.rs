// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One DWG export behind File > Export, the sheets window, the assistant and the batch tool.

use std::path::{Path, PathBuf};

use super::*;
use crate::editor::Editor;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-dwg-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// An app whose model has one plan sheet per level (two levels). `file`: a model on disk, so
/// the project has a folder.
fn app(file: Option<&Path>) -> EditorApp {
    let m = ddc_model::Model::open(file.map_or(":memory:", |p| p.to_str().unwrap())).unwrap();
    let mut ed = Editor::seeded(m).unwrap();
    ed.model.add_level("Level 2", 3.0).unwrap();
    let levels: Vec<i64> = ed.model.level_list().unwrap().iter().map(|l| l.0).collect();
    let tpl = ddc_model::SheetDef::new("A-101", "Plan");
    ed.model.add_plan_sheet_set("Plans", &tpl, &levels, 100.0, (176.4, 172.3)).unwrap();
    EditorApp::new(ed, None, "test".into())
}

/// Steps the run the command started until it ends.
fn finish(a: &mut EditorApp) -> End {
    let mut r = a.data.dwg.take().expect("the command started a run");
    for _ in 0..4000 {
        if r.finished() {
            break;
        }
        r.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    r.end.take().expect("the run ended")
}

fn done(e: End) -> Written {
    match e {
        End::Done(w) => w,
        End::Failed(m) => panic!("failed: {m}"),
        End::Cancelled => panic!("cancelled"),
    }
}

fn direct(a: &EditorApp) -> Vec<u8> {
    let sheets = a.ed.model.sheets().unwrap();
    ddc_io::sheets::model_to_dwg(&a.ed.model, sheets).unwrap().bytes
}

#[test]
fn menu_ai_and_batch_write_the_same_bytes() {
    let d = dir("same");
    let mut a = app(Some(&d.join("p.ddc")));
    let want = direct(&a);
    assert!(want.starts_with(b"AC1015"));

    request(None, Some(d.join("menu.dwg")));
    assert!(a.run(CMD));
    let w = done(finish(&mut a));
    assert_eq!((w.sheets, w.beside), (2, false));
    assert_eq!(std::fs::read(d.join("menu.dwg")).unwrap(), want, "menu");

    crate::ai::ui::consent::dwg_offer(&mut a, &[], Some("ai.dwg")).unwrap();
    done(finish(&mut a));
    assert_eq!(std::fs::read(d.join("ai.dwg")).unwrap(), want, "assistant");

    // the sheets window sends its picked ids, here all of them
    let ids: Vec<i64> = a.ed.model.sheets().unwrap().iter().map(|s| s.0).collect();
    request(Some(ids), Some(d.join("win")));
    a.run(CMD);
    let w = done(finish(&mut a));
    assert_eq!(w.path, d.join("win.dwg"), "the extension is added");
    assert_eq!(std::fs::read(&w.path).unwrap(), want, "sheets window");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_picked_sheet_is_written_alone() {
    let d = dir("one");
    let mut a = app(None);
    let first = a.ed.model.sheets().unwrap()[0].clone();
    request(Some(vec![first.0]), Some(d.join("one.dwg")));
    a.run(CMD);
    let w = done(finish(&mut a));
    assert_eq!(w.sheets, 1);
    let want = ddc_io::sheets::model_to_dwg(&a.ed.model, vec![first]).unwrap().bytes;
    assert_eq!(std::fs::read(&w.path).unwrap(), want);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn cancel_writes_no_file() {
    let d = dir("cancel");
    let mut a = app(None);
    request(None, Some(d.join("c.dwg")));
    a.run(CMD);
    a.data.dwg.as_mut().unwrap().cancel();
    assert!(matches!(finish(&mut a), End::Cancelled));
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "no file, no staging leftover");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_run_reports_phase_and_count() {
    let mut a = app(None);
    request(None, Some(std::env::temp_dir().join("ddc-dwg-phase.dwg")));
    a.run(CMD);
    let r = a.data.dwg.as_ref().unwrap();
    assert_eq!(r.phase().0, "dwg.stage.compose");
    let (n, of, label) = r.count();
    assert_eq!((n, of), (0, 2));
    assert!(label.starts_with("A-101"), "{label}");
}

#[test]
fn no_sheets_means_a_warning_and_no_run() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    request(None, Some(std::env::temp_dir().join("ddc-dwg-none.dwg")));
    a.run(CMD);
    assert!(a.data.dwg.is_none());
    assert!(Run::start(&a.ed.model, vec![], "x.dwg".into()).is_err());
}

#[test]
fn an_assistant_offer_for_a_missing_sheet_or_unsaved_project_is_refused() {
    let d = dir("refuse");
    let mut a = app(Some(&d.join("p.ddc")));
    let e = crate::ai::ui::consent::dwg_offer(&mut a, &["Z-999".into()], Some("x.dwg")).unwrap_err();
    assert!(e.contains("Z-999"), "{e}");
    assert!(a.data.dwg.is_none());
    let mut mem = app(None);
    assert!(crate::ai::ui::consent::dwg_offer(&mut mem, &[], Some("x.dwg")).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn put_is_atomic_and_cancel_leaves_the_old_file() {
    let d = dir("put");
    let t = d.join("a.dwg");
    std::fs::create_dir(&t).unwrap();
    // a directory sits on the name: the error names the target, nothing is left staged
    assert!(put(&t, b"x", || false).is_err());
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
    let (p, _) = put(&d.join("b.dwg"), b"one", || false).unwrap();
    assert_eq!(std::fs::read(p).unwrap(), b"one");
    assert!(put(&d.join("b.dwg"), b"two", || true).is_err(), "cancelled before the move");
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2, "no staging file left");
    assert_eq!(std::fs::read(d.join("b.dwg")).unwrap(), b"one");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn edits_made_during_the_build_do_not_reach_the_file() {
    let d = dir("snap");
    let mut a = app(Some(&d.join("p.ddc")));
    let want = direct(&a);
    request(None, Some(d.join("snap.dwg")));
    a.run(CMD);
    let mut r = a.data.dwg.take().unwrap();
    r.step();
    assert_eq!(r.count().0, 1, "one sheet composed, one to go");
    // the person keeps working: renames the first sheet, drops the second, adds a level
    let all = a.ed.model.sheets().unwrap();
    let mut first = all[0].1.clone();
    first.name = "Renamed meanwhile".into();
    a.ed.model.update_sheet(all[0].0, &first).unwrap();
    a.ed.model.delete_sheet(all[1].0).unwrap();
    a.ed.model.add_level("Level 3", 6.0).unwrap();
    assert_ne!(direct(&a), want, "the live model really changed");
    let copy = r.snap._files.as_ref().unwrap().0.clone();
    assert!(copy.exists(), "the run reads its own copy");
    for _ in 0..4000 {
        if r.finished() {
            break;
        }
        r.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let end = r.end.take().expect("the run ended");
    drop(r);
    let w = done(end);
    assert_eq!(w.sheets, 2);
    assert_eq!(std::fs::read(&w.path).unwrap(), want, "the bytes are the state at the start");
    assert!(!copy.exists(), "the temporary copy is removed");
    let _ = std::fs::remove_dir_all(&d);
}
