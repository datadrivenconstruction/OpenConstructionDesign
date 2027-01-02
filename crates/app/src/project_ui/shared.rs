// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Several people, one project file: an own copy while somebody else has it open, the way of its
//! changes back through the merge preview, and the question when the file changed meanwhile.

use std::path::{Path, PathBuf};

use ddc_ui::notify::Level;
use ddc_ui::theme::{layout, space, Theme};
use ddc_ui::Catalog;
use egui::{self, RichText};

use super::{
    bound_target, file_name, guard, h_save_as, kept, plain, right_to_left, save_fail, start_open,
    start_save, status, Notice, Pending,
};
use crate::project::{file_stamp, outside, same_path, MergeStep};
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// What happens once the shared file is open.
pub(super) enum Then {
    /// It is saved as the person's own copy.
    Copy { shared: PathBuf, target: PathBuf },
    /// The own copy is merged into it.
    Bring { shared: PathBuf, copy: PathBuf },
}

/// A version from outside, set aside at `kept`, while its merge preview is up.
pub(super) struct Merging {
    kept: PathBuf,
    target: PathBuf,
    stamp: String,
}

/// List of own copies in the program's data folder: "copy<tab>shared file" per line.
fn list() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(ddc_model::temp_dir().join(format!("ddc-test-own-copies-{}.txt", ddc_model::process_id())));
    }
    crate::gfx::data_dir().map(|d| d.join("own_copies.txt"))
}

fn pairs(list: &Path) -> Vec<(PathBuf, PathBuf)> {
    let text = std::fs::read_to_string(list).unwrap_or_default();
    let parse = |l: &str| l.split_once('\t').map(|(c, s)| (PathBuf::from(c), PathBuf::from(s)));
    text.lines().filter_map(parse).collect()
}

fn remember(copy: &Path, shared: &Path) {
    let Some(list) = list() else { return };
    let mut all = pairs(&list);
    all.retain(|(c, _)| c != copy);
    all.push((copy.to_path_buf(), shared.to_path_buf()));
    let text: String = all.iter().map(|(c, s)| format!("{}\t{}\n", c.display(), s.display())).collect();
    let tmp = list.with_extension("tmp");
    // a lost line only means the shared file is asked for again
    let _ = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &list));
}

fn shared_of(copy: &Path) -> Option<PathBuf> {
    pairs(&list()?).into_iter().find(|(c, _)| c == copy).map(|(_, s)| s)
}

/// `<name> (<person>).<ext>`; without a known person a number.
fn copy_name(shared: &Path, person: &str) -> String {
    let stem = shared.file_stem().unwrap_or_default().to_string_lossy();
    let person: String = person.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).collect();
    let person = if person.trim().is_empty() { "2" } else { person.trim() };
    format!("{stem} ({person}).{}", ddc_model::PROJECT_EXT)
}

/// The button of the "in use" messages, with what it is good for.
pub(super) fn offer(ui: &mut egui::Ui, c: &Catalog, th: &Theme) -> bool {
    ui.label(RichText::new(c.t("project.own_copy.hint")).color(th.c("text.secondary")));
    let pressed = kit::secondary_button(ui, c.t("cmd.file.own_copy")).clicked();
    ui.add_space(space::SM);
    pressed
}

/// Command `file.own_copy`: the open project goes on as the person's own copy.
pub(super) fn h_own_copy(a: &mut EditorApp) {
    match a.ed.project.path().map(Path::to_path_buf) {
        Some(p) => ask_copy(a, p),
        None => status(a, "project.bring.no_copy"),
    }
}

/// Asks for the name of the own copy of `shared` and opens it.
pub(super) fn ask_copy(a: &mut EditorApp, shared: PathBuf) {
    let filter = a.sh.cat.t("project.filter");
    let name = copy_name(&shared, &super::lock_name::given(&a.prefs));
    let dir = shared.parent().filter(|d| !d.as_os_str().is_empty());
    let picked = crate::project::ask_project_path(|again| {
        let mut d = crate::file_pick::Dlg::new()
            .add_filter(filter.clone(), &[ddc_model::PROJECT_EXT])
            .set_file_name(again.and_then(Path::file_name).map_or_else(|| name.clone(), |n| n.to_string_lossy().into_owned()));
        if let Some(dir) = again.and_then(Path::parent).or(dir) {
            d = d.set_directory(dir);
        }
        d.save_file()
    });
    if let Some(target) = picked {
        copy_to(a, shared, target);
    }
}

fn copy_to(a: &mut EditorApp, shared: PathBuf, target: PathBuf) {
    if same_path(&shared, &target) {
        status(a, "ai.copy.same");
    } else if a.ed.is_own_file(&shared) {
        save_copy(a, &shared, target);
    } else {
        a.project_ui.then = Some(Then::Copy { shared: shared.clone(), target });
        start_open(a, shared, true);
    }
}

/// The open project becomes the own copy `target`; a file of that name may hold changes nobody
/// brought back yet, so it is set aside first.
fn save_copy(a: &mut EditorApp, shared: &Path, target: PathBuf) {
    if let Some(now) = file_stamp(&target) {
        match outside::set_aside(&target, &now) {
            Ok(k) => kept::tell(a, &target, vec![k]),
            Err(e) => {
                save_fail::report_foreign(a, &e, target);
                return;
            }
        }
    }
    if start_save(a, Some(target.clone())) {
        remember(&target, shared);
        let (text, action) = (a.sh.cat.t("project.own_copy.hint"), a.sh.cat.t("cmd.file.bring_changes"));
        a.sh.toasts.push_cmd(Level::Info, text, action, "file.bring_changes");
    }
}

/// Command `file.bring_changes`.
pub(super) fn h_bring(a: &mut EditorApp) {
    let Some(copy) = bound_target(a) else {
        status(a, "project.bring.no_copy");
        return;
    };
    let known = shared_of(&copy).filter(|s| s.exists());
    let shared = known.or_else(|| {
        crate::file_pick::Dlg::new()
            .set_title(a.sh.cat.t("project.bring.pick"))
            .add_filter(a.sh.cat.t("project.filter"), &[ddc_model::PROJECT_EXT])
            .pick_file()
    });
    let Some(shared) = shared else { return };
    if same_path(&shared, &copy) {
        status(a, "ai.copy.same");
        return;
    }
    // unsaved edits are asked about first: only what is in the file can be brought over
    guard(a, Pending::Bring { copy, shared });
}

pub(super) fn bring(a: &mut EditorApp, copy: PathBuf, shared: PathBuf) {
    a.project_ui.then = Some(Then::Bring { shared: shared.clone(), copy });
    start_open(a, shared, false);
}

pub(super) fn bringing(a: &EditorApp) -> bool {
    matches!(a.project_ui.then, Some(Then::Bring { .. }))
}

/// An open begins: a plan for another file, or a merge into a file nobody may write, is over.
pub(super) fn opening(a: &mut EditorApp, path: &Path, read_only: bool) {
    let stays = match &a.project_ui.then {
        Some(Then::Copy { shared, .. }) => shared == path,
        Some(Then::Bring { shared, .. }) => shared == path && !read_only,
        None => false,
    };
    if !stays {
        a.project_ui.then = None;
    }
}

/// The project at `path` is open; true when the own copy is being written.
pub(super) fn opened(a: &mut EditorApp, path: &Path, read_only: bool) -> bool {
    match a.project_ui.then.take() {
        Some(Then::Copy { shared, target }) if shared == path => {
            save_copy(a, &shared, target);
            true
        }
        Some(Then::Bring { shared, copy }) if shared == path && !read_only => {
            a.project_ui.brought = Some((copy.clone(), shared));
            crate::collab::merge_with(a, copy);
            false
        }
        _ => false,
    }
}

/// The file was written by somebody since it was opened or saved here.
pub(super) struct Changed {
    target: PathBuf,
    stamp: String,
    /// What waited for the save.
    after: Option<Pending>,
    sketches: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    Merge,
    SaveAs,
    /// Mine is saved, theirs stays beside it.
    Beside,
    Cancel,
}

/// Puts the question up when a save to `target` meets a version from outside; the answer
/// `Beside` lets the same version pass once.
pub(super) fn asks(a: &mut EditorApp, target: &Path) -> bool {
    let let_by = a.project_ui.beside.take();
    let Some(stamp) = a.ed.outside_stamp(target) else {
        return false;
    };
    if let_by.as_ref() == Some(&stamp) {
        return false;
    }
    a.project_ui.notice = Some(Notice::Changed(Changed {
        target: target.to_path_buf(),
        stamp,
        // the others hold a value that goes back when the save does not start
        after: a.project_ui.after_save.clone().filter(|p| {
            use Pending::{Bring, Close, New, Open, Sample};
            matches!(p, New | Open(_) | Close | Sample | Bring { .. })
        }),
        sketches: a.project_ui.sketches_after_save,
    }));
    true
}

/// Layout probe seam: the question about a file changed from outside, for a long name.
#[cfg(test)]
pub(crate) fn layout_changed(a: &mut EditorApp, ctx: &egui::Context, first: bool) -> bool {
    if first {
        let target = PathBuf::from("Riverside quarter, building B, structure and services.ocd");
        let n = Changed { target, stamp: String::new(), after: None, sketches: false };
        a.project_ui.notice = Some(Notice::Changed(n));
    }
    if let Some(Notice::Changed(n)) = a.project_ui.notice.take() {
        window(a, ctx, n);
    }
    a.project_ui.notice.is_some()
}

pub(super) fn window(a: &mut EditorApp, ctx: &egui::Context, n: Changed) {
    let (c, th) = (&a.sh.cat, &a.sh.theme);
    let name = file_name(&n.target);
    let mut answer = None;
    let m = kit::modal_dialog("project.changed", ctx, |ui| {
        ui.set_width(layout::DIALOG_FORM);
        kit::modal_title(ui, c.t("project.changed.title"));
        let body = c.tf("project.changed.body", &[("name", name.as_str())]);
        ui.label(RichText::new(body).color(th.c("text.secondary")));
        ui.add_space(space::SM);
        if kit::primary_action(ui, c.t("project.changed.merge"), None) {
            answer = Some(Answer::Merge);
        }
        if kit::secondary_button(ui, c.t("cmd.file.save_as")).clicked() {
            answer = Some(Answer::SaveAs);
        }
        if kit::secondary_button(ui, c.t("project.changed.beside")).clicked() {
            answer = Some(Answer::Beside);
        }
        ui.add_space(space::SM);
        right_to_left(ui, |ui| {
            if kit::cancel_button(ui, c.t("project.btn.cancel")).clicked() {
                answer = Some(Answer::Cancel);
            }
        });
    });
    match answer.or_else(|| m.should_close().then_some(Answer::Cancel)) {
        None => a.project_ui.notice = Some(Notice::Changed(n)),
        Some(answer) => run(a, n, answer),
    }
}

fn run(a: &mut EditorApp, n: Changed, answer: Answer) {
    match answer {
        Answer::Cancel => {}
        Answer::SaveAs => h_save_as(a),
        Answer::Beside => {
            a.project_ui.beside = Some(n.stamp);
            a.project_ui.sketches_after_save = n.sketches;
            a.project_ui.after_save = n.after;
            if !start_save(a, Some(n.target)) {
                a.project_ui.after_save = None;
                a.project_ui.sketches_after_save = false;
            }
        }
        // the copy is read, not the file: it may change again under the preview
        Answer::Merge => match outside::set_aside(&n.target, &n.stamp) {
            Ok(kept) => {
                kept::tell(a, &n.target, vec![kept.clone()]);
                crate::collab::merge_with(a, kept.clone());
                a.project_ui.merging = Some(Merging { kept, target: n.target, stamp: n.stamp });
            }
            Err(e) => {
                let detail = e.to_string();
                plain(a, "project.open_failed.title", "project.open_failed.body", &detail);
            }
        },
    }
}

/// The merge of `source` was applied, or there was nothing in it to apply: the next save need not
/// ask about that version again while `step` is not undone.
pub(crate) fn merged(a: &mut EditorApp, source: &Path, step: MergeStep) {
    // only a file the copy really belongs to is taken without asking the next time
    if let Some((copy, shared)) = a.project_ui.brought.take_if(|(c, _)| c == source) {
        // a preview closed earlier says nothing about a merge into another file
        if a.ed.is_own_file(&shared) {
            remember(&copy, &shared);
        }
    }
    let Some(m) = a.project_ui.merging.take_if(|m| m.kept == source) else {
        return;
    };
    if a.ed.is_own_file(&m.target) {
        a.ed.merged_version(m.stamp, step);
    }
}

/// Test seam: the question is up and "beside" is pressed.
#[cfg(test)]
pub(super) fn answer_beside(a: &mut EditorApp) {
    let Some(Notice::Changed(n)) = a.project_ui.notice.take() else {
        panic!("the question about the other version");
    };
    run(a, n, Answer::Beside);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{add_level, app, wait_for_job};
    use super::*;
    use crate::collab::{press_merge_apply, probe, WinProbe};
    use ddc_model::Model;

    /// Frames until the merge window shows its preview.
    fn preview(a: &mut EditorApp) -> PathBuf {
        let ctx = ddc_ui::theme::headless_ctx();
        for _ in 0..2000 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| crate::collab::frame(a, ctx));
            match probe(a).0 {
                WinProbe::Shown { source, .. } => return source,
                WinProbe::Refused(why) => panic!("{why}"),
                _ => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
        }
        panic!("no preview");
    }

    fn levels(p: &Path) -> Vec<String> {
        // a copy: looking must not touch the file's own time
        let look = p.with_extension("look");
        std::fs::copy(p, &look).unwrap();
        let m = Model::open_working(look.to_str().unwrap()).unwrap();
        let mut q = m.sql().prepare("SELECT name FROM level ORDER BY name").unwrap();
        let rows = q.query_map([], |r| r.get::<_, String>(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn has(p: &Path, names: &[&str]) -> bool {
        let all = levels(p);
        names.iter().all(|n| all.iter().filter(|l| l.as_str() == *n).count() == 1)
    }

    /// One person has the file; the other works in a copy and brings the changes in, twice.
    #[test]
    fn an_own_copy_goes_back_into_the_shared_file_and_adds_nothing_twice() {
        let (mut b, d) = app("owncopy");
        let (shared, mine) = (d.join("house.ddc"), d.join("house (B).ddc"));
        let (mut first, d2) = app("owncopy-a");
        assert!(start_save(&mut first, Some(shared.clone())));
        wait_for_job(&mut first);
        start_open(&mut b, shared.clone(), false);
        assert!(matches!(b.project_ui.notice.take(), Some(Notice::Locked(_))));
        copy_to(&mut b, shared.clone(), mine.clone());
        wait_for_job(&mut b);
        wait_for_job(&mut b);
        assert_eq!(b.ed.project.path(), Some(mine.as_path()));
        assert!(!b.ed.project.read_only());
        assert_eq!(shared_of(&mine), Some(shared.clone()));

        add_level(&mut first, "from A", 30.0);
        assert!(start_save(&mut first, None));
        wait_for_job(&mut first);
        add_level(&mut b, "from B", 40.0);
        assert!(start_save(&mut b, None));
        wait_for_job(&mut b);
        // still in use: nothing opens, the copy stays open
        h_bring(&mut b);
        assert!(matches!(b.project_ui.notice.take(), Some(Notice::Locked(_))));
        assert_eq!(b.ed.project.path(), Some(mine.as_path()));
        drop(first);

        for round in 0..2 {
            if round == 1 {
                b.project_ui.then = None;
                start_open(&mut b, mine.clone(), false);
                wait_for_job(&mut b);
            }
            h_bring(&mut b);
            wait_for_job(&mut b);
            assert_eq!(b.ed.project.path(), Some(shared.as_path()));
            assert_eq!(preview(&mut b), mine);
            assert!(!has(&shared, &["from B"]) || round == 1, "nothing is written before the answer");
            let _ = press_merge_apply(&mut b);
            start_save(&mut b, None);
            wait_for_job(&mut b);
            assert!(has(&shared, &["from A", "from B"]), "round {round}: {:?}", levels(&shared));
        }
        assert!(has(&mine, &["from B"]), "the copy is untouched");
        drop(b);
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(d2);
    }

    /// Without a lock, as in a synchronised folder: the save asks, a merge keeps both sides.
    #[test]
    fn a_save_over_a_version_from_outside_asks_and_merges() {
        let (mut a, d) = app("changedask");
        let (p, other) = (d.join("house.ddc"), d.join("other.ddc"));
        assert!(start_save(&mut a, Some(p.clone())));
        wait_for_job(&mut a);
        std::fs::copy(&p, &other).unwrap();
        let mut theirs = Model::open_working(other.to_str().unwrap()).unwrap();
        theirs.add_level("theirs", 50.0).unwrap();
        theirs.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        drop(theirs);
        add_level(&mut a, "mine", 60.0);
        let before = std::fs::read(&p).unwrap();
        assert!(!start_save(&mut a, None), "asked, not saved");
        let Some(Notice::Changed(n)) = a.project_ui.notice.take() else {
            panic!("the question");
        };
        assert_eq!(std::fs::read(&p).unwrap(), before);
        run(&mut a, n, Answer::Merge);
        let source = preview(&mut a);
        assert!(crate::project::is_kept_version(&source));
        assert!(press_merge_apply(&mut a));
        assert!(start_save(&mut a, None), "not asked again");
        wait_for_job(&mut a);
        assert!(has(&p, &["mine", "theirs"]), "{:?}", levels(&p));
        drop(a);
        let _ = std::fs::remove_dir_all(d);
    }

    /// The project with "mine" and, merged but not saved, "theirs" from the file at the path.
    fn merged_in(tag: &str) -> (EditorApp, PathBuf, PathBuf) {
        let (mut a, d) = app(tag);
        let (p, other) = (d.join("house.ddc"), d.join("other.ddc"));
        assert!(start_save(&mut a, Some(p.clone())));
        wait_for_job(&mut a);
        std::fs::copy(&p, &other).unwrap();
        let mut theirs = Model::open_working(other.to_str().unwrap()).unwrap();
        theirs.add_level("theirs", 50.0).unwrap();
        theirs.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        drop(theirs);
        add_level(&mut a, "mine", 60.0);
        assert!(!start_save(&mut a, None));
        let Some(Notice::Changed(n)) = a.project_ui.notice.take() else {
            panic!("the question");
        };
        run(&mut a, n, Answer::Merge);
        preview(&mut a);
        assert!(press_merge_apply(&mut a));
        (a, d, p)
    }

    /// "Keep both" after an undone merge is an answer: it saves and does not ask in a circle.
    #[test]
    fn keeping_both_after_an_undone_merge_saves() {
        let (mut a, d, p) = merged_in("mergeundobeside");
        let before = std::fs::read(&p).unwrap();
        a.ed.undo();
        assert!(!start_save(&mut a, None));
        answer_beside(&mut a);
        wait_for_job(&mut a);
        assert!(a.project_ui.notice.is_none(), "not asked again");
        assert!(has(&p, &["mine"]) && !has(&p, &["theirs"]));
        let kept = a.project_ui.kept_version.clone().expect("told");
        assert_eq!(std::fs::read(kept).unwrap(), before);
        drop(a);
        let _ = std::fs::remove_dir_all(d);
    }

    /// An undone merge took their version out again: every way of saving asks, until the redo.
    #[test]
    fn an_undone_merge_asks_again_and_a_redone_one_does_not() {
        for closing in [false, true] {
            let (mut a, d, p) = merged_in(if closing { "mergeundoclose" } else { "mergeundo" });
            let before = std::fs::read(&p).unwrap();
            let work = a.ed.project.work_path().unwrap().to_path_buf();
            assert!(!crate::project::written_since_note(&work, &p));

            a.ed.undo();
            a.ed.follow_merge();
            assert!(crate::project::written_since_note(&work, &p), "the note after a crash knows it too");
            a.prefs.autosave = true;
            a.prefs.autosave_dir = d.join("auto").display().to_string();
            assert!(a.flush_autosave().is_some());
            assert_eq!(std::fs::read(&p).unwrap(), before, "autosave leaves the shared file alone");
            if closing {
                super::super::save_then_close(&mut a, p.clone());
                assert!(!a.project_ui.close_now);
            } else {
                assert!(!start_save(&mut a, None));
            }
            assert!(matches!(a.project_ui.notice.take(), Some(Notice::Changed(_))), "asked again");
            assert_eq!(std::fs::read(&p).unwrap(), before);

            a.ed.redo();
            // undone between the start of a save and its copy
            let go = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
            assert!(start_save(&mut a, None));
            a.ed.undo();
            go.store(true, std::sync::atomic::Ordering::Relaxed);
            wait_for_job(&mut a);
            assert!(matches!(a.project_ui.notice.take(), Some(Notice::Changed(_))), "asked, not written");
            assert_eq!(std::fs::read(&p).unwrap(), before);

            a.ed.redo();
            a.ed.follow_merge();
            assert!(!crate::project::written_since_note(&work, &p));
            assert!(a.flush_autosave().is_some());
            if closing {
                super::super::save_then_close(&mut a, p.clone());
            } else {
                assert!(start_save(&mut a, None), "not asked");
            }
            wait_for_job(&mut a);
            assert!(a.project_ui.notice.is_none());
            assert_eq!(a.project_ui.close_now, closing);
            assert!(has(&p, &["mine", "theirs"]), "{:?}", levels(&p));
            drop(a);
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn mine_is_saved_and_theirs_stays_beside_only_when_chosen() {
        let (mut a, d) = app("changedbeside");
        let p = d.join("house.ddc");
        assert!(start_save(&mut a, Some(p.clone())));
        wait_for_job(&mut a);
        add_level(&mut a, "mine", 9.0);
        std::fs::write(&p, b"from another machine").unwrap();
        for answer in [Answer::Cancel, Answer::Beside] {
            assert!(!start_save(&mut a, None));
            let Some(Notice::Changed(n)) = a.project_ui.notice.take() else {
                panic!("the question");
            };
            assert_eq!(std::fs::read(&p).unwrap(), b"from another machine");
            run(&mut a, n, answer);
        }
        wait_for_job(&mut a);
        assert!(has(&p, &["mine"]));
        let kept = a.project_ui.kept_version.clone().expect("told");
        assert_eq!(std::fs::read(kept).unwrap(), b"from another machine");
        drop(a);
        let _ = std::fs::remove_dir_all(d);
    }

    /// The action that waited for the save runs after the answer, not only a close.
    #[test]
    fn a_new_project_still_comes_after_the_question() {
        let (mut a, d) = app("changednew");
        let p = d.join("house.ddc");
        assert!(start_save(&mut a, Some(p.clone())));
        wait_for_job(&mut a);
        add_level(&mut a, "mine", 9.0);
        std::fs::write(&p, b"from another machine").unwrap();
        a.project_ui.after_save = Some(Pending::New);
        assert!(!start_save(&mut a, None));
        super::super::forget_pending(&mut a);
        answer_beside(&mut a);
        wait_for_job(&mut a);
        assert!(has(&p, &["mine"]));
        assert_eq!(a.ed.project.path(), None, "the new project is open");
        drop(a);
        let _ = std::fs::remove_dir_all(d);
    }

    /// Nothing is known about a file before its merge, and a refused open leaves no plan behind.
    #[test]
    fn a_file_is_remembered_after_its_merge_and_a_failed_open_ends_the_plan() {
        let (mut a, d) = app("bringfail");
        let (copy, shared) = (d.join("mine.ddc"), d.join("wrong.ddc"));
        std::fs::write(&shared, b"no project").unwrap();
        bring(&mut a, copy.clone(), shared.clone());
        wait_for_job(&mut a);
        assert!(!bringing(&a));
        assert_eq!(shared_of(&copy), None);
        a.project_ui.brought = Some((copy.clone(), shared));
        merged(&mut a, &copy, MergeStep::default());
        assert_eq!(shared_of(&copy), None, "merged into another project than that one");
        let shared = d.join("house.ddc");
        assert!(start_save(&mut a, Some(shared.clone())));
        wait_for_job(&mut a);
        a.project_ui.brought = Some((copy.clone(), shared.clone()));
        merged(&mut a, Path::new("other.ddc"), MergeStep::default());
        assert_eq!(shared_of(&copy), None);
        merged(&mut a, &copy, MergeStep::default());
        assert_eq!(shared_of(&copy), Some(shared));
        drop(a);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_copy_name_is_a_file_name() {
        let p = Path::new("house.ddc");
        assert_eq!(copy_name(p, "Anna"), "house (Anna).ddc");
        assert_eq!(copy_name(p, "OFFICE\\Anna"), "house (OFFICEAnna).ddc");
        assert_eq!(copy_name(p, " "), "house (2).ddc");
    }
}
