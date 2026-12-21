// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Restore from the window: refused in words when it cannot run, and when it runs the file
//! before it is kept first and the project opens again.

use super::*;
use crate::editor::{Editor, OpFn};
use ddc_model::Model;
use std::sync::Arc;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-versions-win-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A saved project with two kept versions (one level, then two), opened in an app.
fn opened(d: &Path) -> (EditorApp, PathBuf, Vec<Listed>) {
    opened_with(d, false)
}

/// As [`opened`]; with `unkept` the file on disk has a third level no version holds yet.
fn opened_with(d: &Path, unkept: bool) -> (EditorApp, PathBuf, Vec<Listed>) {
    std::fs::create_dir_all(d).unwrap();
    let p = d.join("house.ddc");
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L1", 0.0).unwrap();
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    // within the last day, so thinning keeps both
    versions::record(&p, now_ms() - 120_000, &Keep::default()).unwrap();
    m.add_level("L2", 3.0).unwrap();
    m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    versions::record(&p, now_ms() - 60_000, &Keep::default()).unwrap();
    if unkept {
        m.add_level("L3", 6.0).unwrap();
        m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
    }
    let mut a = EditorApp::new(Editor::start_project().unwrap(), None, "test".into());
    a.prefs.autosave_dir = d.join("auto").display().to_string();
    a.ed.open_project(&p).unwrap();
    let rows = listing(&p).unwrap();
    (a, p, rows)
}

#[test]
fn restore_keeps_the_open_file_first_and_opens_the_version() {
    let d = dir("restore");
    let (mut a, p, rows) = opened_with(&d, true);
    assert_eq!(rows.len(), 2);
    let before = versions::file_hash(&p).unwrap();
    assert!(rows.iter().all(|r| r.version.hash != Some(before)), "the open file is not kept yet");
    let older = rows[1].version.clone();
    assert_eq!(restore_blocked(&a), None);
    let kept = restore_now(&mut a, &older.path).unwrap();
    assert_eq!(kept.hash, Some(before), "the file before the restore is the newest version");
    assert_eq!(versions::file_hash(&p).unwrap(), older.hash.unwrap());
    let now = listing(&p).unwrap();
    assert_eq!(now.len(), 3);
    assert_eq!(now[0].version, kept);
    let levels = now[0].tables.iter().find(|(t, _)| t == "level").map(|(_, n)| *n);
    assert_eq!(levels, Some(3), "the kept file counts what was open: {:?}", now[0].tables);
    assert!(a.project_ui.busy() || a.project_ui.modal(), "the restored file opens again");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn restore_is_refused_in_words() {
    let d = dir("refused");
    let mut a = EditorApp::new(Editor::start_project().unwrap(), None, "test".into());
    a.prefs.autosave_dir = d.join("auto").display().to_string();
    let why = restore_blocked(&a).expect("no file");
    assert_eq!(why, a.sh.cat.t("versions.why.no_file"));
    let stray = d.join("x.ddc");
    let e = restore_now(&mut a, &stray).unwrap_err();
    assert_eq!(e, why, "the button and the assistant get the same reason");

    let (mut a, p, rows) = opened(&d.join("dirty"));
    let op = OpFn(Arc::new(|m: &mut Model| m.add_level("L3", 6.0).map(|_| ())));
    a.ed.run_op(op).unwrap();
    let why = restore_blocked(&a).expect("unsaved edits");
    assert_eq!(why, a.sh.cat.t("versions.why.unsaved"));
    let e = restore_now(&mut a, &rows[1].version.path).unwrap_err();
    assert_eq!(e, why);
    assert_eq!(listing(&p).unwrap().len(), 2, "nothing kept, nothing restored");

    let (mut a, _p, _) = opened(&d.join("read_only"));
    a.ed.project.set_read_only_for_test();
    let why = restore_blocked(&a).expect("read-only open");
    assert_eq!(why, a.sh.cat.t("versions.why.opened_read_only"));
    let _ = std::fs::remove_dir_all(d);
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_is_named_in_the_window() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("rofolder");
    let (a, p, _) = opened(&d);
    let folder = p.parent().unwrap();
    let back = std::fs::metadata(folder).unwrap().permissions();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    let probe = folder.join(".rw_probe");
    if std::fs::File::create(&probe).is_ok() {
        // A process with DAC override (root) can still write: read-only cannot be expressed here.
        let _ = std::fs::remove_file(&probe);
        std::fs::set_permissions(folder, back).unwrap();
        let _ = std::fs::remove_dir_all(d);
        return;
    }
    let why = restore_blocked(&a);
    let listed = folder_blocked(&a, &p);
    std::fs::set_permissions(folder, back).unwrap();
    let why = why.expect("a read-only folder");
    let place = versions::versions_dir(&p).display().to_string();
    assert_eq!(why, a.sh.cat.tf("versions.why.read_only", &[("folder", &place)]));
    assert!(why.contains(&place), "{why}");
    assert_eq!(listed.as_deref(), Some(why.as_str()));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn two_marked_versions_compare_newer_against_older() {
    let d = dir("pair");
    let (a, _p, rows) = opened(&d);
    let mut w = VersionsWin { rows: rows.clone(), ..VersionsWin::default() };
    assert_eq!(pair_of(&w), None, "nothing marked");
    w.marked = vec![rows[1].id(), rows[0].id()];
    let (n, o) = pair_of(&w).unwrap();
    assert_eq!((n, o), (rows[0].version.path.clone(), rows[1].version.path.clone()));
    assert!(counts_text(&a, &rows[0].tables).contains('2'), "{:?}", rows[0].tables);
    drop(a);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_named_version_is_kept_from_the_window_and_listed_with_its_note() {
    let d = dir("named");
    let (a, p, rows) = opened_with(&d, true);
    assert_eq!(rows.len(), 2);
    let e = keep_named(&a, "  ", "").unwrap_err();
    assert!(e.contains("name"), "an empty name is refused in words: {e}");
    let v = keep_named(&a, "Issued for tender", "doors renumbered").unwrap();
    assert_eq!(v.hash, Some(versions::file_hash(&p).unwrap()), "it holds the saved file");
    let now = listing(&p).unwrap();
    assert_eq!(now.len(), 3);
    let n = now[0].version.note.clone().expect("the newest carries the note");
    assert_eq!((n.name.as_str(), n.message.as_str()), ("Issued for tender", "doors renumbered"));
    assert_eq!(n.author, author().trim());
    let _ = std::fs::remove_dir_all(&d);
}
