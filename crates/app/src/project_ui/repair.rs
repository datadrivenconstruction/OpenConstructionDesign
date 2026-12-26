// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Infinite or not-a-number values in a project: which elements hold them, and a repaired copy
//! without those elements. The file they came from is only read.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_model::{Affected, Repair};
use ddc_ui::notify::Level;
use ddc_ui::Catalog;

use super::damaged::Damaged;
use super::{EditorApp, Notice, Running};
use crate::jobs::{Job, Poll, Progress};

/// Elements named one by one; the rest are counted.
const SHOWN: usize = 6;

pub(super) struct RepairJob {
    pub job: Job<Repair>,
    pub src: PathBuf,
    pub dst: PathBuf,
}

pub(super) type Scan = Job<Vec<Affected>>;

/// Looks for the elements of the file at `path` with a bad number, off the UI thread: every
/// table is read. None in the browser; a file that cannot be scanned names none.
pub(super) fn scan(path: &Path) -> Option<Scan> {
    if crate::web_files::in_browser() {
        return None;
    }
    let path = path.to_path_buf();
    Some(Job::spawn("job.title.open", move |_| {
        Ok(ddc_model::affected_elements(&path).unwrap_or_default())
    }))
}

/// Moves a finished search into the dialog.
pub(super) fn take_scan(d: &mut Damaged) {
    let Some(job) = d.scan.as_mut() else { return };
    match job.poll_finished() {
        Poll::Running => return,
        Poll::Done(v) => d.affected = v,
        Poll::Cancelled | Poll::Failed(_) => {}
    }
    d.scan = None;
}

#[cfg(test)]
fn settle(d: &mut Damaged) {
    let end = web_time::Instant::now() + std::time::Duration::from_secs(60);
    while d.scan.is_some() {
        assert!(web_time::Instant::now() < end, "the search did not end");
        take_scan(d);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn category(c: &Catalog, table: &str) -> String {
    match table {
        "wall" | "slab" | "opening" | "curtain_wall" => c.t(&format!("warn.cat.{table}")),
        t => t.to_string(),
    }
}

fn name(c: &Catalog, table: &str, id: i64) -> String {
    format!("{} #{id}", category(c, table))
}

fn list<'a>(c: &Catalog, of: impl Iterator<Item = (&'a str, i64)>) -> String {
    let all: Vec<_> = of.collect();
    let mut s = all
        .iter()
        .take(SHOWN)
        .map(|(t, id)| name(c, t, *id))
        .collect::<Vec<_>>()
        .join(", ");
    if all.len() > SHOWN {
        let n = (all.len() - SHOWN).to_string();
        s = format!(
            "{s} {}",
            c.tf("project.repair.more", &[("count", n.as_str())])
        );
    }
    s
}

/// What the copy left out, what went with it and what it still holds.
pub(super) fn report(c: &Catalog, file: &str, done: &Repair) -> String {
    let l = list(c, done.removed.iter().map(|(t, id)| (t.as_str(), *id)));
    let mut s = c.tf(
        "project.repair.done",
        &[("name", file), ("list", l.as_str())],
    );
    if !done.also_removed.is_empty() {
        let l = done
            .also_removed
            .iter()
            .map(|(t, n)| format!("{} \u{00d7}{n}", category(c, t)));
        let l = l.collect::<Vec<_>>().join(", ");
        s = format!(
            "{s} {}",
            c.tf("project.repair.also", &[("list", l.as_str())])
        );
    }
    if !done.left.is_empty() {
        let l = list(c, done.left.iter().map(|a| (a.table.as_str(), a.id)));
        s = format!(
            "{s} {}",
            c.tf("project.repair.manual", &[("list", l.as_str())])
        );
    }
    s
}

/// The dialog lines about the bad numbers: who holds them and what a copy would do.
pub(super) fn lines(c: &Catalog, affected: &[Affected], opened: bool) -> Vec<String> {
    let of = |removable: bool| affected.iter().filter(move |a| a.removable == removable);
    let mut v = vec![];
    if of(true).next().is_some() {
        let l = list(c, of(true).map(|a| (a.table.as_str(), a.id)));
        v.push(c.tf("project.repair.found", &[("list", l.as_str())]));
        v.push(c.t("project.repair.plan"));
    }
    if opened && of(true).next().is_some() {
        v.push(c.t("project.repair.saved_file"));
    }
    if !affected.is_empty() {
        v.push(c.t("project.repair.unchecked"));
    }
    if of(false).next().is_some() {
        let l = list(c, of(false).map(|a| (a.table.as_str(), a.id)));
        v.push(c.tf("project.repair.manual", &[("list", l.as_str())]));
    }
    v
}

/// The open project has a bad number: say which elements and offer the copy.
pub(crate) fn offer(a: &mut EditorApp) {
    if a.project_ui.modal() || a.project_ui.busy() {
        return;
    }
    let Some(path) = a.ed.project.path().map(Path::to_path_buf) else {
        return;
    };
    let scan = scan(&path);
    if scan.is_none() {
        return;
    }
    a.project_ui.notice = Some(Notice::Damaged(Damaged {
        path,
        detail: String::new(),
        prev: None,
        snaps: None,
        since: None,
        affected: vec![],
        scan,
        opened: true,
    }));
}

/// `<stem> (repaired).<ext>` beside the file, numbered when taken.
pub(super) fn copy_name(c: &Catalog, of: &Path) -> String {
    let stem = of
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let ext = of.extension().map_or_else(
        || ddc_model::PROJECT_EXT.to_string(),
        |e| e.to_string_lossy().into_owned(),
    );
    let base = c.tf("project.repair.name", &[("name", stem.as_str())]);
    let dir = of.parent().unwrap_or(Path::new(""));
    let mut name = format!("{base}.{ext}");
    let mut n = 2;
    while dir.join(&name).exists() {
        name = format!("{base} ({n}).{ext}");
        n += 1;
    }
    name
}

/// Asks where the copy goes; `None`: the dialog was cancelled.
pub(super) fn pick(a: &EditorApp, of: &Path) -> Option<PathBuf> {
    let mut d = crate::file_pick::Dlg::new()
        .add_filter(a.sh.cat.t("project.filter"), &[ddc_model::PROJECT_EXT])
        .set_file_name(copy_name(&a.sh.cat, of));
    if let Some(dir) = of.parent().filter(|d| !d.as_os_str().is_empty()) {
        d = d.set_directory(dir);
    }
    d.save_file().map(crate::project::with_project_ext)
}

pub(super) fn start(a: &mut EditorApp, src: PathBuf, dst: PathBuf) {
    if a.project_ui.busy() {
        return;
    }
    let (from, out) = (src.clone(), dst.clone());
    let job = Job::spawn("job.title.repair", move |c: &Arc<Progress>| {
        let mut step = |done: u64, total: u64| {
            c.set_total(total);
            c.set(done);
            super::check_cancel(c)
        };
        let lock = ddc_model::ProjectLock::acquire(&out)
            .map_err(|_| ddc_model::ProjectError::Locked(out.clone()).to_string())?;
        let done = ddc_model::save_repaired_copy(&from, &out, &mut step).map_err(|e| e.to_string());
        drop(lock);
        c.finish();
        done
    });
    a.project_ui.job = Some(Running::Repair(RepairJob { job, src, dst }));
}

/// The job's next state; `Some` puts it back to wait.
pub(super) fn poll(a: &mut EditorApp, mut r: RepairJob) -> Option<RepairJob> {
    match r.job.poll() {
        Poll::Running => return Some(r),
        Poll::Done(done) => {
            let msg = report(&a.sh.cat, &super::file_name(&r.dst), &done);
            a.sh.toasts.push(Level::Info, msg, None);
            // with unsaved edits in the source, its "save?" question would offer to write it
            if a.ed.project.path() != Some(r.src.as_path()) || !a.ed.is_dirty() {
                super::request_open(a, r.dst);
            }
        }
        Poll::Cancelled => super::status(a, "job.cancelled"),
        Poll::Failed(e) => super::plain(
            a,
            "project.repair.failed.title",
            "project.repair.failed.body",
            &e,
        ),
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_ui::damaged::{actions, find as damaged, lines as dialog, Act};
    use ddc_ui::Lang;
    use std::time::Duration;
    use web_time::Instant;

    /// A project with one wall whose end is infinite, without the stamp of this program.
    fn broken(tag: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("ddc-reui-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("a.ddc");
        {
            let mut m = ddc_model::Model::open(":memory:").unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let t = m
                .add_wall_type(
                    "w",
                    &[ddc_model::LayerSpec {
                        material: "brick".into(),
                        thickness: 0.2,
                    }],
                )
                .unwrap();
            m.add_wall(&ddc_model::WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
            m.sql().execute("UPDATE wall SET bx = 9e999", []).unwrap();
            // the save writes no seal over a bad number; dropping the stamp makes the file foreign
            m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
            let db = rusqlite::Connection::open(&file).unwrap();
            db.execute("DELETE FROM meta WHERE key IN ('writer_stamp', 'content_checksum', 'content_checksum2')", [])
                .unwrap();
        }
        (d, file)
    }

    #[test]
    fn the_damaged_dialog_names_the_wall_and_offers_a_repaired_copy() {
        let (d, file) = broken("dlg");
        let mut dm = damaged(&file, "non-finite number in wall, row 1".into(), None);
        settle(&mut dm);
        assert_eq!(actions(&dm), vec![Act::Repair, Act::Close]);
        let c = Catalog::new(Lang::En);
        let text = dialog(&c, &dm, false).join("\n");
        assert!(
            text.contains("Wall #1") && text.contains("original file is not changed"),
            "{text}"
        );
        assert!(text.contains(&c.t("project.repair.unchecked")), "{text}");
        assert_eq!(copy_name(&c, &file), "a (repaired).ddc");
        std::fs::write(d.join("a (repaired).ddc"), b"x").unwrap();
        assert_eq!(copy_name(&c, &file), "a (repaired) (2).ddc");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn saving_the_repaired_copy_opens_it_and_leaves_the_original() {
        let (d, file) = broken("run");
        let dst = d.join("b.ddc");
        let bytes = std::fs::read(&file).unwrap();
        let mut a = EditorApp::new(
            crate::editor::Editor::new_in_memory().unwrap(),
            None,
            "test".into(),
        );
        start(&mut a, file.clone(), dst.clone());
        let ctx = ddc_ui::theme::headless_ctx();
        let end = Instant::now() + Duration::from_secs(60);
        while a.ed.project.path() != Some(dst.as_path()) {
            assert!(Instant::now() < end, "the copy was not opened");
            let _ = ctx.run(Default::default(), |c| crate::project_ui::frame(&mut a, c));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert_eq!(a.ed.model.finite_problem(), None);
        assert!(a
            .sh
            .toasts
            .history
            .iter()
            .any(|t| t.1.contains("Left out") && t.1.contains("#1")));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_report_names_what_went_along_and_what_stayed() {
        let done = Repair {
            removed: vec![("wall".into(), 3)],
            also_removed: vec![("opening".into(), 2)],
            left: vec![Affected {
                table: "wall_type_layer".into(),
                id: 1,
                columns: vec![],
                removable: false,
            }],
        };
        let text = report(&Catalog::new(Lang::En), "b.ddc", &done);
        for part in ["Wall #3", "Opening \u{00d7}2", "wall_type_layer #1"] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    #[test]
    fn an_opened_project_with_a_bad_number_offers_the_copy() {
        let (d, file) = broken("own");
        rusqlite::Connection::open(&file)
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('writer_stamp', 'ddc test')",
                [],
            )
            .unwrap();
        let mut a = EditorApp::new(
            crate::editor::Editor::new_in_memory().unwrap(),
            None,
            "test".into(),
        );
        crate::project_ui::request_open(&mut a, file.clone());
        let ctx = ddc_ui::theme::headless_ctx();
        let end = Instant::now() + Duration::from_secs(60);
        while a.ed.project.path() != Some(file.as_path()) {
            assert!(Instant::now() < end, "the project was not opened");
            let _ = ctx.run(Default::default(), |c| crate::project_ui::frame(&mut a, c));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!a.project_ui.modal());
        offer(&mut a);
        let Some(Notice::Damaged(dm)) = &mut a.project_ui.notice else {
            panic!("no offer");
        };
        settle(dm);
        assert!(dm.opened);
        assert_eq!(actions(dm), vec![Act::Repair, Act::Close]);
        let text = dialog(&Catalog::new(Lang::En), dm, false).join("\n");
        assert!(
            text.contains("Wall #1") && !text.contains("could not be read"),
            "{text}"
        );
        assert!(text.contains("unsaved changes are not in it"), "{text}");
        let _ = std::fs::remove_dir_all(d);
    }
}
